//! Les vignettes et les pages de PDF de l'explorateur (jalon 14), sans Tauri.
//!
//! Un seul thread de travail, en priorité basse (CPU et disque), produit les
//! images : une vignette demande à Windows de lire le fichier, et l'interface
//! en veut des dizaines à chaque dossier ouvert. Chaque demande de vignettes
//! porte une **génération** (l'interface l'augmente quand elle change de
//! dossier) : les demandes plus anciennes encore en file sont sautées, sans
//! lire le disque.
//!
//! Le cache garde les images déjà faites, par chemin, taille, longueur et date
//! de modification du fichier (un fichier modifié refait sa vignette), dans
//! un budget d'octets ; au-delà, les plus anciennes partent.

use std::collections::{HashMap, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, mpsc};
use std::time::UNIX_EPOCH;

use indexfiles_core::icons;
use serde::Serialize;

use crate::explorer::base64;

/// Budget du cache, en octets de texte `data:` (environ 40 Mo).
const CACHE_BYTES: usize = 40 << 20;
/// Taille demandée au plus (côté, en pixels).
pub const MAX_SIZE: u32 = 1600;

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ThumbView {
    pub path: String,
    /// `data:image/png;base64,…`, ou `None` (fichier disparu, illisible).
    pub image: Option<String>,
    /// Vraie vignette ; sinon, une grande icône.
    pub real: bool,
    pub width: u32,
    pub height: u32,
    /// Demande périmée (dossier quitté), pas faite : à redemander au besoin.
    pub skipped: bool,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PageView {
    pub path: String,
    pub page: u32,
    /// 0 si le PDF n'a pas pu être lu.
    pub page_count: u32,
    pub image: Option<String>,
    pub width: u32,
    pub height: u32,
}

enum Work {
    Thumb { path: PathBuf, size: u32 },
    Page { path: PathBuf, page: u32, size: u32 },
}

enum Done {
    Thumb(Option<icons::FileThumbnail>),
    Page(Option<icons::PdfPage>),
    Skipped,
}

struct Job {
    generation: u64,
    work: Work,
    reply: mpsc::Sender<Done>,
}

/// Les images faites, avec leur ordre d'arrivée pour l'éviction.
#[derive(Default)]
struct Cache {
    map: HashMap<String, Cached>,
    order: VecDeque<String>,
    bytes: usize,
}

#[derive(Clone)]
enum Cached {
    Thumb(ThumbView),
    Page(PageView),
}

impl Cached {
    fn bytes(&self) -> usize {
        let image = match self {
            Cached::Thumb(t) => &t.image,
            Cached::Page(p) => &p.image,
        };
        image.as_ref().map_or(0, String::len) + 64
    }
}

impl Cache {
    fn get(&self, key: &str) -> Option<Cached> {
        self.map.get(key).cloned()
    }

    fn put(&mut self, key: String, value: Cached) {
        let bytes = value.bytes();
        if bytes > CACHE_BYTES / 4 {
            return;
        }
        if let Some(old) = self.map.insert(key.clone(), value) {
            self.bytes -= old.bytes();
        } else {
            self.order.push_back(key);
        }
        self.bytes += bytes;
        while self.bytes > CACHE_BYTES {
            let Some(oldest) = self.order.pop_front() else {
                break;
            };
            if let Some(old) = self.map.remove(&oldest) {
                self.bytes -= old.bytes();
            }
        }
    }
}

pub struct Thumbnails {
    jobs: Mutex<mpsc::Sender<Job>>,
    generation: Arc<AtomicU64>,
    cache: Mutex<Cache>,
}

impl Default for Thumbnails {
    fn default() -> Self {
        Thumbnails::new()
    }
}

impl Thumbnails {
    pub fn new() -> Thumbnails {
        let (tx, rx) = mpsc::channel::<Job>();
        let generation = Arc::new(AtomicU64::new(0));
        let current = generation.clone();
        std::thread::Builder::new()
            .name("indexfiles-vignettes".into())
            .spawn(move || {
                let _ = indexfiles_core::watch::background_thread();
                for job in rx {
                    let done = match job.work {
                        Work::Thumb { .. } if job.generation < current.load(Ordering::SeqCst) => {
                            Done::Skipped
                        }
                        Work::Thumb { path, size } => Done::Thumb(icons::thumbnail(&path, size)),
                        Work::Page { path, page, size } => Done::Page(icons::pdf_page(&path, page, size)),
                    };
                    let _ = job.reply.send(done);
                }
            })
            .expect("thread des vignettes");
        Thumbnails {
            jobs: Mutex::new(tx),
            generation,
            cache: Mutex::new(Cache::default()),
        }
    }

    fn send(&self, generation: u64, work: Work) -> Option<Done> {
        let (reply, answer) = mpsc::channel();
        self.jobs
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .send(Job {
                generation,
                work,
                reply,
            })
            .ok()?;
        answer.recv().ok()
    }

    /// Les vignettes de `paths`, dans l'ordre, dans un carré de `size` pixels.
    /// `generation` : celle de l'interface ; une plus récente périme celle-ci.
    pub fn thumbnails(&self, generation: u64, paths: &[String], size: u32) -> Vec<ThumbView> {
        let size = size.clamp(16, MAX_SIZE);
        self.generation.fetch_max(generation, Ordering::SeqCst);
        paths
            .iter()
            .map(|path| {
                let blank = ThumbView {
                    path: path.clone(),
                    image: None,
                    real: false,
                    width: 0,
                    height: 0,
                    skipped: false,
                };
                let Some(key) = key(Path::new(path), size, 0) else {
                    return blank;
                };
                if let Some(Cached::Thumb(hit)) =
                    self.cache.lock().unwrap_or_else(|e| e.into_inner()).get(&key)
                {
                    return hit;
                }
                let work = Work::Thumb {
                    path: PathBuf::from(path),
                    size,
                };
                match self.send(generation, work) {
                    Some(Done::Thumb(Some(t))) => {
                        let view = ThumbView {
                            image: Some(format!("data:image/png;base64,{}", base64(&t.png))),
                            real: t.real,
                            width: t.width,
                            height: t.height,
                            ..blank
                        };
                        self.cache
                            .lock()
                            .unwrap_or_else(|e| e.into_inner())
                            .put(key, Cached::Thumb(view.clone()));
                        view
                    }
                    Some(Done::Skipped) => ThumbView {
                        skipped: true,
                        ..blank
                    },
                    _ => blank,
                }
            })
            .collect()
    }

    /// La page `page` (à partir de 0) d'un PDF, dans un carré de `size` pixels.
    pub fn pdf_page(&self, path: &str, page: u32, size: u32) -> PageView {
        let size = size.clamp(16, MAX_SIZE);
        let blank = PageView {
            path: path.to_string(),
            page,
            page_count: 0,
            image: None,
            width: 0,
            height: 0,
        };
        let Some(key) = key(Path::new(path), size, page + 1) else {
            return blank;
        };
        if let Some(Cached::Page(hit)) = self.cache.lock().unwrap_or_else(|e| e.into_inner()).get(&key) {
            return hit;
        }
        let work = Work::Page {
            path: PathBuf::from(path),
            page,
            size,
        };
        // Une page n'est jamais périmée : génération maximale.
        match self.send(u64::MAX, work) {
            Some(Done::Page(Some(p))) => {
                let view = PageView {
                    page_count: p.page_count,
                    image: Some(format!("data:image/png;base64,{}", base64(&p.png))),
                    width: p.width,
                    height: p.height,
                    ..blank
                };
                self.cache
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .put(key, Cached::Page(view.clone()));
                view
            }
            _ => blank,
        }
    }
}

/// La clé du cache : chemin, taille, page (0 = vignette), et l'état du
/// fichier sur le disque. `None` : fichier absent.
fn key(path: &Path, size: u32, page: u32) -> Option<String> {
    let meta = std::fs::metadata(path).ok()?;
    let modified = meta
        .modified()
        .ok()
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .map_or(0, |d| d.as_nanos());
    Some(format!(
        "{size}|{page}|{}|{modified}|{}",
        meta.len(),
        path.display()
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cache_borne() {
        let mut cache = Cache::default();
        let big = "x".repeat(CACHE_BYTES / 5);
        for i in 0..10 {
            cache.put(
                format!("k{i}"),
                Cached::Thumb(ThumbView {
                    path: String::new(),
                    image: Some(big.clone()),
                    real: true,
                    width: 1,
                    height: 1,
                    skipped: false,
                }),
            );
        }
        assert!(cache.bytes <= CACHE_BYTES);
        assert!(cache.get("k9").is_some(), "le plus récent reste");
        assert!(cache.get("k0").is_none(), "le plus ancien est parti");
        assert_eq!(cache.map.len(), cache.order.len());
    }

    #[cfg(windows)]
    #[test]
    fn vignette_et_page_de_pdf() {
        let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures");
        let pdf = root.join("corpus/cours/signal.pdf").display().to_string();
        let thumbs = Thumbnails::new();
        let t = thumbs.thumbnails(1, std::slice::from_ref(&pdf), 128);
        assert!(
            t[0].image
                .as_deref()
                .unwrap()
                .starts_with("data:image/png;base64,")
        );
        assert!(t[0].real, "un PDF a une vraie vignette (moteur PDF de Windows)");
        assert!(t[0].width.max(t[0].height) <= 128);
        let page = thumbs.pdf_page(&pdf, 0, 400);
        assert!(page.page_count >= 1 && page.image.is_some());
        assert!(thumbs.pdf_page(&pdf, 999, 400).image.is_none(), "page absente");
        // Génération périmée : la demande est sautée, sans lire le fichier.
        thumbs.thumbnails(5, &[], 128);
        let other = root.join("ocr/tableau_rolle.png").display().to_string();
        assert!(thumbs.thumbnails(4, &[other], 128)[0].skipped);
    }
}
