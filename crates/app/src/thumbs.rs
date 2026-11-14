//! Les vignettes et les pages de PDF de l'explorateur (jalons 14 et 15), sans
//! Tauri.
//!
//! **Deux threads de travail** (jalon 15), en priorité basse (CPU et disque),
//! produisent les images : une vignette demande à Windows de lire le fichier,
//! et un PDF lent (jusqu'à 15 s) ne doit plus retarder toutes les autres. Ils
//! partagent une file à deux étages : les pages de PDF (l'aperçu en grand,
//! demandé par l'utilisateur) passent avant les vignettes. Les fichiers d'une
//! même demande sont mis en file **ensemble**, pour que les deux threads s'en
//! partagent le travail.
//!
//! Chaque demande de vignettes porte une **génération** (l'interface l'augmente
//! quand elle change de dossier) : les demandes plus anciennes encore en file
//! sont sautées, sans lire le disque.
//!
//! Deux caches, dans cet ordre :
//! - **en mémoire**, les images déjà envoyées (texte `data:`), dans un budget
//!   d'octets ; au-delà, les plus anciennes partent ;
//! - **sur le disque** (jalon 15, [`DiskCache`]), les vraies vignettes et les
//!   pages de PDF, pour ne pas les refaire à chaque lancement (Windows garde un
//!   cache de ses vignettes, mais pas des pages de PDF rendues ici).
//!
//! La clé contient le chemin, la taille, la page, la longueur et la date de
//! modification du fichier : un fichier modifié refait son image.

use std::collections::{HashMap, VecDeque};
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex, mpsc};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use indexfiles_core::icons;
use serde::Serialize;

use crate::explorer::base64;

/// Budget du cache en mémoire, en octets de texte `data:` (environ 40 Mo).
const CACHE_BYTES: usize = 40 << 20;
/// Taille demandée au plus (côté, en pixels).
pub const MAX_SIZE: u32 = 1600;
/// Threads de travail (jalon 15).
const WORKERS: usize = 2;
/// Les pages de l'aperçu en grand sont rendues à une taille arrondie à ce pas
/// (la hauteur de la fenêtre varie) : moins de doublons dans les caches.
const PAGE_STEP: u32 = 200;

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

/// Le travail d'un thread.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Work {
    Thumb { path: PathBuf, size: u32 },
    Page { path: PathBuf, page: u32, size: u32 },
}

/// Une image faite : PNG, dimensions, vraie vignette ou icône, nombre de pages
/// (PDF seulement).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Image {
    pub png: Vec<u8>,
    pub width: u32,
    pub height: u32,
    pub real: bool,
    pub page_count: u32,
}

enum Done {
    Image(Option<Image>),
    Skipped,
}

/// Ce que fait un thread d'une demande : Windows en vrai, autre chose dans les
/// tests.
type Runner = Arc<dyn Fn(&Work) -> Option<Image> + Send + Sync>;

fn windows_runner(work: &Work) -> Option<Image> {
    match work {
        Work::Thumb { path, size } => icons::thumbnail(path, *size).map(|t| Image {
            png: t.png,
            width: t.width,
            height: t.height,
            real: t.real,
            page_count: 0,
        }),
        Work::Page { path, page, size } => icons::pdf_page(path, *page, *size).map(|p| Image {
            png: p.png,
            width: p.width,
            height: p.height,
            real: true,
            page_count: p.page_count,
        }),
    }
}

struct Job {
    generation: u64,
    work: Work,
    /// Le rang de la réponse dans la demande.
    index: usize,
    reply: mpsc::Sender<(usize, Done)>,
}

/// La file à deux étages : les pages d'abord.
#[derive(Default)]
struct Queue {
    pages: VecDeque<Job>,
    thumbs: VecDeque<Job>,
    closed: bool,
}

struct Shared {
    queue: Mutex<Queue>,
    ready: Condvar,
    /// La plus haute génération vue.
    generation: AtomicU64,
}

impl Shared {
    fn lock(&self) -> std::sync::MutexGuard<'_, Queue> {
        self.queue.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Prochaine demande (pages d'abord), ou `None` à la fermeture.
    fn next(&self) -> Option<Job> {
        let mut queue = self.lock();
        loop {
            if queue.closed {
                return None;
            }
            if let Some(job) = queue.pages.pop_front().or_else(|| queue.thumbs.pop_front()) {
                return Some(job);
            }
            queue = self.ready.wait(queue).unwrap_or_else(|e| e.into_inner());
        }
    }
}

fn worker(shared: Arc<Shared>, run: Runner) {
    let _ = indexfiles_core::watch::background_thread();
    while let Some(job) = shared.next() {
        let stale = matches!(job.work, Work::Thumb { .. })
            && job.generation < shared.generation.load(Ordering::SeqCst);
        let done = if stale {
            Done::Skipped
        } else {
            // Un module de vignettes qui panique ne doit pas tuer le thread.
            let work = job.work.clone();
            let run = run.clone();
            Done::Image(
                std::panic::catch_unwind(std::panic::AssertUnwindSafe(move || run(&work)))
                    .ok()
                    .flatten(),
            )
        };
        let _ = job.reply.send((job.index, done));
    }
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

    fn clear(&mut self) {
        *self = Cache::default();
    }
}

pub struct Thumbnails {
    shared: Arc<Shared>,
    cache: Mutex<Cache>,
    disk: Option<DiskCache>,
}

impl Drop for Thumbnails {
    fn drop(&mut self) {
        self.shared.lock().closed = true;
        self.shared.ready.notify_all();
    }
}

impl Thumbnails {
    /// `disk` : le dossier du cache sur le disque (`None` : pas de cache disque).
    pub fn new(disk: Option<PathBuf>) -> Thumbnails {
        Thumbnails::with_runner(disk, Arc::new(windows_runner))
    }

    fn with_runner(disk: Option<PathBuf>, run: Runner) -> Thumbnails {
        let shared = Arc::new(Shared {
            queue: Mutex::new(Queue::default()),
            ready: Condvar::new(),
            generation: AtomicU64::new(0),
        });
        for i in 0..WORKERS {
            let shared = shared.clone();
            let run = run.clone();
            std::thread::Builder::new()
                .name(format!("indexfiles-vignettes-{i}"))
                .spawn(move || worker(shared, run))
                .expect("thread des vignettes");
        }
        Thumbnails {
            shared,
            cache: Mutex::new(Cache::default()),
            disk: disk.map(DiskCache::new),
        }
    }

    fn memory(&self) -> std::sync::MutexGuard<'_, Cache> {
        self.cache.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Met ces demandes en file ensemble et rend les réponses dans l'ordre.
    fn run(&self, generation: u64, works: Vec<Work>) -> Vec<Option<Done>> {
        let count = works.len();
        let (reply, answers) = mpsc::channel();
        {
            let mut queue = self.shared.lock();
            for (index, work) in works.into_iter().enumerate() {
                let job = Job {
                    generation,
                    index,
                    reply: reply.clone(),
                    work,
                };
                match job.work {
                    Work::Page { .. } => queue.pages.push_back(job),
                    Work::Thumb { .. } => queue.thumbs.push_back(job),
                }
            }
        }
        drop(reply);
        self.shared.ready.notify_all();
        let mut out: Vec<Option<Done>> = (0..count).map(|_| None).collect();
        for (index, done) in answers.iter().take(count) {
            out[index] = Some(done);
        }
        out
    }

    /// Les vignettes de `paths`, dans l'ordre, dans un carré de `size` pixels.
    /// `generation` : celle de l'interface ; une plus récente périme celle-ci.
    pub fn thumbnails(&self, generation: u64, paths: &[String], size: u32) -> Vec<ThumbView> {
        let size = size.clamp(16, MAX_SIZE);
        self.shared.generation.fetch_max(generation, Ordering::SeqCst);
        let blank = |path: &String| ThumbView {
            path: path.clone(),
            image: None,
            real: false,
            width: 0,
            height: 0,
            skipped: false,
        };
        let mut views: Vec<ThumbView> = paths.iter().map(blank).collect();
        // Les manquantes : (rang, clé).
        let mut missing: Vec<(usize, String)> = Vec::new();
        for (i, path) in paths.iter().enumerate() {
            let Some(key) = key(Path::new(path), size, 0) else {
                continue;
            };
            if let Some(Cached::Thumb(hit)) = self.memory().get(&key) {
                views[i] = hit;
                continue;
            }
            if let Some(image) = self.disk.as_ref().and_then(|d| d.get(&key)) {
                let view = thumb_view(path, &image);
                self.memory().put(key, Cached::Thumb(view.clone()));
                views[i] = view;
                continue;
            }
            missing.push((i, key));
        }
        let works = missing
            .iter()
            .map(|(i, _)| Work::Thumb {
                path: PathBuf::from(&paths[*i]),
                size,
            })
            .collect();
        for ((i, key), done) in missing.into_iter().zip(self.run(generation, works)) {
            match done {
                Some(Done::Image(Some(image))) => {
                    let view = thumb_view(&paths[i], &image);
                    // Sur le disque, les vraies vignettes seulement : une icône
                    // se refait vite, et c'est elle qu'on a pour un fichier dans
                    // le nuage, qu'on n'a jamais lu.
                    if image.real
                        && let Some(disk) = &self.disk
                    {
                        disk.put(&key, &image);
                    }
                    self.memory().put(key, Cached::Thumb(view.clone()));
                    views[i] = view;
                }
                Some(Done::Skipped) => views[i].skipped = true,
                _ => {}
            }
        }
        views
    }

    /// La page `page` (à partir de 0) d'un PDF, dans un carré de `size` pixels
    /// (arrondi au pas de [`PAGE_STEP`] au-delà de ce pas).
    pub fn pdf_page(&self, path: &str, page: u32, size: u32) -> PageView {
        let size = page_size(size);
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
        if let Some(Cached::Page(hit)) = self.memory().get(&key) {
            return hit;
        }
        let image = match self.disk.as_ref().and_then(|d| d.get(&key)) {
            Some(image) => Some(image),
            None => {
                let work = Work::Page {
                    path: PathBuf::from(path),
                    page,
                    size,
                };
                // Une page n'est jamais périmée : génération maximale.
                match self.run(u64::MAX, vec![work]).pop().flatten() {
                    Some(Done::Image(Some(image))) => {
                        if let Some(disk) = &self.disk {
                            disk.put(&key, &image);
                        }
                        Some(image)
                    }
                    _ => None,
                }
            }
        };
        let Some(image) = image else {
            return blank;
        };
        let view = PageView {
            page_count: image.page_count,
            image: Some(data_url(&image.png)),
            width: image.width,
            height: image.height,
            ..blank
        };
        self.memory().put(key, Cached::Page(view.clone()));
        view
    }

    /// Le cache sur le disque : nombre d'images et octets.
    pub fn disk_usage(&self) -> (u64, u64) {
        self.disk.as_ref().map_or((0, 0), DiskCache::usage)
    }

    /// Vide les deux caches.
    pub fn clear(&self) -> io::Result<()> {
        self.memory().clear();
        match &self.disk {
            Some(disk) => disk.clear(),
            None => Ok(()),
        }
    }
}

fn data_url(png: &[u8]) -> String {
    format!("data:image/png;base64,{}", base64(png))
}

fn thumb_view(path: &str, image: &Image) -> ThumbView {
    ThumbView {
        path: path.to_string(),
        image: Some(data_url(&image.png)),
        real: image.real,
        width: image.width,
        height: image.height,
        skipped: false,
    }
}

/// La taille de rendu d'une page : bornée, et arrondie au pas au-dessus pour
/// les grandes (l'aperçu suit la hauteur de la fenêtre) ; les petites (les
/// vignettes de pages) restent telles quelles.
fn page_size(size: u32) -> u32 {
    let size = size.clamp(16, MAX_SIZE);
    if size <= PAGE_STEP {
        size
    } else {
        size.div_ceil(PAGE_STEP).saturating_mul(PAGE_STEP).min(MAX_SIZE)
    }
}

/// La clé des caches : chemin, taille, page (0 = vignette), et l'état du
/// fichier sur le disque. `None` : fichier absent.
fn key(path: &Path, size: u32, page: u32) -> Option<String> {
    let meta = fs::metadata(path).ok()?;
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

// ---------------------------------------------------------------------------
// Jalon 15 : le cache des vignettes sur le disque.
// ---------------------------------------------------------------------------

/// Budget du cache sur le disque (256 Mo).
const DISK_BYTES: u64 = 256 << 20;
/// Après une éviction, le cache redescend à cette part du budget.
const DISK_LOW: u64 = DISK_BYTES / 10 * 8;
/// Une image lue plus vieille que ce délai est « touchée » (date de
/// modification remise à maintenant) : l'éviction retire les moins utilisées.
const TOUCH_AFTER: Duration = Duration::from_secs(24 * 3600);
const MAGIC: &[u8; 4] = b"IFV1";
const EXT: &str = "vgn";
/// Les 12 derniers octets de tout PNG : le bloc `IEND` vide et son CRC.
const PNG_END: &[u8] = b"\0\0\0\0IEND\xAE\x42\x60\x82";

/// Une image par fichier `<empreinte>.vgn`, dans un dossier à soi
/// (`<données>/vignettes`). Contenu :
///
/// ```text
/// "IFV1" | longueur de la clé (u32 LE) | clé (UTF-8)
///        | largeur | hauteur | nombre de pages (u32 LE) | vraie (u8) | PNG
/// ```
///
/// L'empreinte (FNV-1a 64 bits de la clé) nomme le fichier ; la clé complète,
/// relue et comparée, écarte une collision. Un fichier abîmé ou tronqué est
/// un simple échec de lecture (il est retiré). Écriture par fichier temporaire
/// puis renommage : une coupure ne laisse jamais d'image à moitié écrite sous
/// le vrai nom.
pub struct DiskCache {
    dir: PathBuf,
    budget: u64,
    low: u64,
    /// Octets occupés ; `None` tant que le dossier n'a pas été parcouru.
    used: Mutex<Option<u64>>,
    /// Numéro des fichiers temporaires (deux threads peuvent écrire).
    tmp: AtomicU64,
}

impl DiskCache {
    pub fn new(dir: PathBuf) -> DiskCache {
        DiskCache {
            dir,
            budget: DISK_BYTES,
            low: DISK_LOW,
            used: Mutex::new(None),
            tmp: AtomicU64::new(0),
        }
    }

    fn file(&self, key: &str) -> PathBuf {
        self.dir.join(format!("{:016x}.{EXT}", fnv1a(key.as_bytes())))
    }

    pub fn get(&self, key: &str) -> Option<Image> {
        let file = self.file(key);
        let bytes = fs::read(&file).ok()?;
        match decode(&bytes) {
            Some((stored, image)) if stored == key => {
                let old = fs::metadata(&file)
                    .and_then(|m| m.modified())
                    .ok()
                    .and_then(|t| t.elapsed().ok())
                    .is_some_and(|age| age > TOUCH_AFTER);
                if old && let Ok(f) = fs::File::options().write(true).open(&file) {
                    let _ = f.set_modified(SystemTime::now());
                }
                Some(image)
            }
            // Une autre clé (collision) : on la laisse, elle est valide.
            Some(_) => None,
            None => {
                self.forget(&file, bytes.len() as u64);
                None
            }
        }
    }

    pub fn put(&self, key: &str, image: &Image) {
        let bytes = encode(key, image);
        let len = bytes.len() as u64;
        if len > self.budget / 16 || fs::create_dir_all(&self.dir).is_err() {
            return;
        }
        let file = self.file(key);
        let previous = fs::metadata(&file).map_or(0, |m| m.len());
        let n = self.tmp.fetch_add(1, Ordering::Relaxed);
        let tmp = self.dir.join(format!("{n}-{}.tmp", std::process::id()));
        if fs::write(&tmp, &bytes).is_err() || fs::rename(&tmp, &file).is_err() {
            let _ = fs::remove_file(&tmp);
            return;
        }
        let mut used = self.used.lock().unwrap_or_else(|e| e.into_inner());
        let total = used
            .unwrap_or_else(|| self.scan_bytes())
            .saturating_add(len)
            .saturating_sub(previous);
        *used = Some(if total > self.budget {
            self.evict(self.low)
        } else {
            total
        });
    }

    fn forget(&self, file: &Path, len: u64) {
        if fs::remove_file(file).is_ok() {
            let mut used = self.used.lock().unwrap_or_else(|e| e.into_inner());
            if let Some(u) = used.as_mut() {
                *u = u.saturating_sub(len);
            }
        }
    }

    /// Les images du cache : (chemin, octets, date de modification).
    fn entries(&self) -> Vec<(PathBuf, u64, SystemTime)> {
        let Ok(read) = fs::read_dir(&self.dir) else {
            return Vec::new();
        };
        read.flatten()
            .filter_map(|e| {
                let path = e.path();
                let meta = e.metadata().ok()?;
                let ours = path.extension().is_some_and(|x| x == EXT || x == "tmp");
                (ours && meta.is_file()).then(|| (path, meta.len(), meta.modified().unwrap_or(UNIX_EPOCH)))
            })
            .collect()
    }

    fn scan_bytes(&self) -> u64 {
        self.entries().iter().map(|e| e.1).sum()
    }

    /// Retire les images les moins récemment utilisées jusqu'à `target`
    /// octets ; rend ce qui reste.
    fn evict(&self, target: u64) -> u64 {
        let mut entries = self.entries();
        entries.sort_by_key(|e| e.2);
        let mut total: u64 = entries.iter().map(|e| e.1).sum();
        for (path, len, _) in entries {
            if total <= target {
                break;
            }
            if fs::remove_file(&path).is_ok() {
                total -= len;
            }
        }
        total
    }

    pub fn usage(&self) -> (u64, u64) {
        let entries = self.entries();
        (entries.len() as u64, entries.iter().map(|e| e.1).sum())
    }

    pub fn clear(&self) -> io::Result<()> {
        let mut used = self.used.lock().unwrap_or_else(|e| e.into_inner());
        let mut first_error = None;
        for (path, _, _) in self.entries() {
            if let Err(e) = fs::remove_file(&path)
                && e.kind() != io::ErrorKind::NotFound
            {
                first_error.get_or_insert(e);
            }
        }
        *used = None;
        first_error.map_or(Ok(()), Err)
    }
}

/// FNV-1a 64 bits : une empreinte pour nommer un fichier, pas une sécurité.
fn fnv1a(bytes: &[u8]) -> u64 {
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for &b in bytes {
        hash ^= u64::from(b);
        hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
    }
    hash
}

fn encode(key: &str, image: &Image) -> Vec<u8> {
    let mut out = Vec::with_capacity(4 + 4 + key.len() + 13 + image.png.len());
    out.extend_from_slice(MAGIC);
    out.extend_from_slice(&(key.len() as u32).to_le_bytes());
    out.extend_from_slice(key.as_bytes());
    for n in [image.width, image.height, image.page_count] {
        out.extend_from_slice(&n.to_le_bytes());
    }
    out.push(u8::from(image.real));
    out.extend_from_slice(&image.png);
    out
}

/// L'inverse d'[`encode`] ; `None` si le fichier est abîmé, sans paniquer.
fn decode(bytes: &[u8]) -> Option<(&str, Image)> {
    let rest = bytes.strip_prefix(MAGIC)?;
    let u32_at = |b: &[u8], at: usize| -> Option<u32> {
        Some(u32::from_le_bytes(b.get(at..at + 4)?.try_into().ok()?))
    };
    let key_len = u32_at(rest, 0)? as usize;
    let key = std::str::from_utf8(rest.get(4..4usize.checked_add(key_len)?)?).ok()?;
    let rest = &rest[4 + key_len..];
    let (width, height, page_count) = (u32_at(rest, 0)?, u32_at(rest, 4)?, u32_at(rest, 8)?);
    let real = *rest.get(12)? != 0;
    let png = rest.get(13..)?;
    // Début et fin d'un PNG : un fichier tronqué perd son bloc `IEND`.
    if !png.starts_with(b"\x89PNG") || !png.ends_with(PNG_END) {
        return None;
    }
    Some((
        key,
        Image {
            png: png.to_vec(),
            width,
            height,
            real,
            page_count,
        },
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Instant;

    fn scratch(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join("indexfiles-thumbs-tests").join(name);
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn image(len: usize) -> Image {
        let mut png = b"\x89PNG\r\n\x1a\n".to_vec();
        png.resize(len.max(20) - PNG_END.len(), 7);
        png.extend_from_slice(PNG_END);
        Image {
            png,
            width: 10,
            height: 20,
            real: true,
            page_count: 3,
        }
    }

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

    #[test]
    fn tailles_de_page_arrondies() {
        assert_eq!(page_size(120), 120, "les petites restent");
        assert_eq!(page_size(601), 800);
        assert_eq!(page_size(800), 800);
        assert_eq!(page_size(5000), MAX_SIZE);
        assert_eq!(page_size(0), 16);
    }

    #[test]
    fn disque_aller_retour_et_fichiers_abimes() {
        let dir = scratch("disque");
        let disk = DiskCache::new(dir.clone());
        assert!(disk.get("a").is_none());
        disk.put("a", &image(100));
        assert_eq!(disk.get("a"), Some(image(100)));
        assert!(disk.get("b").is_none());
        // Même empreinte, autre clé : écartée (collision simulée).
        let file = disk.file("a");
        let other = encode("autre", &image(100));
        fs::write(&file, &other).unwrap();
        assert!(disk.get("a").is_none(), "clé différente");
        assert!(file.exists(), "une entrée valide n'est pas retirée");
        // Tronqué : échec de lecture, fichier retiré, jamais de panique.
        let good = encode("a", &image(100));
        for cut in [0, 3, 6, 20, good.len() - 95] {
            fs::write(&file, &good[..cut]).unwrap();
            assert!(disk.get("a").is_none());
            assert!(!file.exists());
        }
        assert!(decode(b"IFV1\xff\xff\xff\xff").is_none(), "longueur absurde");
        disk.put("a", &image(100));
        assert_eq!(disk.usage().0, 1);
        disk.clear().unwrap();
        assert_eq!(disk.usage(), (0, 0));
    }

    #[test]
    fn disque_borne() {
        let dir = scratch("borne");
        let mut disk = DiskCache::new(dir);
        disk.budget = 10_000;
        disk.low = 6_000;
        let now = SystemTime::now();
        for i in 0..30 {
            let key = format!("k{i}");
            disk.put(&key, &image(500));
            // Dates croissantes (l'ordre d'éviction ne dépend pas de la
            // résolution de l'horloge du disque).
            let f = fs::File::options().write(true).open(disk.file(&key)).unwrap();
            f.set_modified(now - Duration::from_secs(1000 - i)).unwrap();
        }
        let (_, bytes) = disk.usage();
        assert!(bytes <= 10_000, "{bytes} octets");
        assert!(disk.get("k29").is_some(), "la plus récente reste");
        assert!(disk.get("k0").is_none(), "la plus ancienne est partie");
    }

    /// Un travail lent (un gros PDF) ne retarde plus les autres : deux threads.
    #[test]
    fn un_travail_lent_ne_bloque_pas_les_autres() {
        let run: Runner = Arc::new(|work: &Work| {
            let Work::Thumb { path, .. } = work else {
                return None;
            };
            if path.ends_with("lent") {
                std::thread::sleep(Duration::from_millis(1500));
            }
            Some(image(10))
        });
        let thumbs = Arc::new(Thumbnails::with_runner(None, run));
        let dir = scratch("lent");
        let (slow, fast) = (dir.join("lent"), dir.join("vite"));
        fs::write(&slow, "x").unwrap();
        fs::write(&fast, "x").unwrap();
        let t = thumbs.clone();
        let slow = slow.display().to_string();
        let background = std::thread::spawn(move || t.thumbnails(1, &[slow], 64));
        std::thread::sleep(Duration::from_millis(100));
        let started = Instant::now();
        let v = thumbs.thumbnails(1, &[fast.display().to_string()], 64);
        assert!(v[0].image.is_some());
        assert!(
            started.elapsed() < Duration::from_millis(1000),
            "attendu derrière le lent : {:?}",
            started.elapsed()
        );
        assert!(background.join().unwrap()[0].image.is_some());
    }

    /// Les fichiers d'une même demande sont partagés entre les threads, et
    /// les réponses reviennent dans l'ordre.
    #[test]
    fn une_demande_se_partage_et_garde_l_ordre() {
        let run: Runner = Arc::new(|work: &Work| {
            std::thread::sleep(Duration::from_millis(300));
            let Work::Thumb { path, .. } = work else {
                return None;
            };
            let n: usize = path.file_name()?.to_str()?.parse().ok()?;
            Some(image(10 + n))
        });
        let thumbs = Thumbnails::with_runner(None, run);
        let dir = scratch("ordre");
        let paths: Vec<String> = (0..4)
            .map(|i| {
                let p = dir.join(i.to_string());
                fs::write(&p, "x").unwrap();
                p.display().to_string()
            })
            .collect();
        let started = Instant::now();
        let views = thumbs.thumbnails(1, &paths, 64);
        // 4 × 300 ms sur un thread ; 2 × 300 ms sur deux.
        assert!(
            started.elapsed() < Duration::from_millis(1000),
            "{:?}",
            started.elapsed()
        );
        for (i, v) in views.iter().enumerate() {
            assert_eq!(v.path, paths[i]);
            assert!(v.image.is_some());
        }
        let lens: Vec<usize> = views.iter().map(|v| v.image.as_ref().unwrap().len()).collect();
        assert!(lens.windows(2).all(|w| w[0] <= w[1]), "dans l'ordre : {lens:?}");
    }

    #[cfg(windows)]
    #[test]
    fn vignette_et_page_de_pdf() {
        let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures");
        let pdf = root.join("corpus/cours/signal.pdf").display().to_string();
        let cache = scratch("pdf");
        let thumbs = Thumbnails::new(Some(cache.clone()));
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
        // Sur le disque : la vignette et la page, relues par un autre service.
        assert_eq!(DiskCache::new(cache.clone()).usage().0, 2);
        let again = Thumbnails::new(Some(cache));
        let t2 = again.thumbnails(1, std::slice::from_ref(&pdf), 128);
        assert_eq!(t2[0].image, t[0].image, "relue du disque");
        assert_eq!(again.pdf_page(&pdf, 0, 400).page_count, page.page_count);
        // Génération périmée : la demande est sautée, sans lire le fichier.
        thumbs.thumbnails(5, &[], 128);
        let other = root.join("ocr/tableau_rolle.png").display().to_string();
        assert!(thumbs.thumbnails(4, &[other], 128)[0].skipped);
    }
}
