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
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use indexfiles_core::icons;
use serde::Serialize;

/// Budget du cache en mémoire, en octets de PNG (24 Mo ; la WebView garde aussi
/// les images décodées, jalon 16).
const CACHE_BYTES: usize = 24 << 20;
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
    /// L'adresse de l'image (`http://ifimg.localhost/<id>.png`, jalon 16), ou
    /// `None` (fichier disparu, illisible).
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
    /// Mise en file (jalon 17 : trace du temps d'attente).
    queued: Instant,
    /// Le rang de la réponse dans la demande.
    index: usize,
    reply: mpsc::Sender<(usize, Done)>,
}

impl Work {
    /// Un rendu par le moteur PDF de Windows (le plus lourd).
    fn is_pdf(&self) -> bool {
        match self {
            Work::Page { .. } => true,
            Work::Thumb { path, .. } => path.extension().is_some_and(|e| e.eq_ignore_ascii_case("pdf")),
        }
    }
}

/// La file à deux étages : les pages d'abord.
#[derive(Default)]
struct Queue {
    pages: VecDeque<Job>,
    thumbs: VecDeque<Job>,
    /// Un PDF est en cours de rendu (jalon 16) : un seul à la fois.
    pdf_busy: bool,
    closed: bool,
}

impl Queue {
    /// La première demande permise : un PDF seulement si aucun n'est en cours.
    fn take(&mut self) -> Option<Job> {
        let busy = self.pdf_busy;
        for line in [&mut self.pages, &mut self.thumbs] {
            if let Some(at) = line.iter().position(|j| !(busy && j.work.is_pdf())) {
                return line.remove(at);
            }
        }
        None
    }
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

    /// Prochaine demande (pages d'abord, un seul PDF à la fois), ou `None` à
    /// la fermeture.
    fn next(&self) -> Option<Job> {
        let mut queue = self.lock();
        loop {
            if queue.closed {
                return None;
            }
            if let Some(job) = queue.take() {
                if job.work.is_pdf() {
                    queue.pdf_busy = true;
                }
                return Some(job);
            }
            queue = self.ready.wait(queue).unwrap_or_else(|e| e.into_inner());
        }
    }

    fn pdf_done(&self) {
        self.lock().pdf_busy = false;
        self.ready.notify_all();
    }
}

/// Jalon 17 : une ligne de trace par demande faite par un thread (type de
/// fichier, attente en file, durée chez Windows et encodage, résultat), pour
/// voir si un lot lent cache un seul fichier lent.
fn trace_job(job: &Job, done: &Done, started: Instant) {
    let (what, path) = match &job.work {
        Work::Thumb { path, .. } => ("vignette", path),
        Work::Page { path, .. } => ("page", path),
    };
    let ext = path
        .extension()
        .map(|e| e.to_string_lossy().to_lowercase())
        .unwrap_or_default();
    let result = match done {
        Done::Skipped => "périmée".to_string(),
        Done::Image(None) => "rien".to_string(),
        Done::Image(Some(i)) => format!(
            "{}×{} {}, {} octets",
            i.width,
            i.height,
            if i.real { "vraie" } else { "icône" },
            i.png.len()
        ),
    };
    crate::trace(format_args!(
        "{what} .{ext} : attente {} ms, travail {} ms, {result}",
        started.duration_since(job.queued).as_millis(),
        started.elapsed().as_millis()
    ));
}

fn worker(shared: Arc<Shared>, run: Runner) {
    let _ = indexfiles_core::watch::background_thread();
    while let Some(job) = shared.next() {
        let pdf = job.work.is_pdf();
        let stale = matches!(job.work, Work::Thumb { .. })
            && job.generation < shared.generation.load(Ordering::SeqCst);
        let started = Instant::now();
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
        trace_job(&job, &done, started);
        if pdf {
            shared.pdf_done();
        }
        let _ = job.reply.send((job.index, done));
    }
}

/// L'adresse des images pour la page (jalon 16) : un protocole de
/// l'application (`ifimg`), que WebView2 sert sous `http://ifimg.localhost`
/// sans réseau. La page reçoit une adresse courte au lieu de l'image en
/// base64 : pas de grosse chaîne dans le JSON ni dans le JavaScript, et la
/// WebView décode et garde l'image elle-même.
pub const IMAGE_ORIGIN: &str = "http://ifimg.localhost";

/// L'identifiant d'une image : l'empreinte de sa clé, celle qui nomme aussi
/// son fichier sur le disque.
fn image_id(key: &str) -> String {
    format!("{:016x}", fnv1a(key.as_bytes()))
}

fn image_url(key: &str) -> String {
    format!("{IMAGE_ORIGIN}/{}.png", image_id(key))
}

/// Les images faites, avec leur ordre d'arrivée pour l'éviction.
#[derive(Default)]
struct Cache {
    map: HashMap<String, Cached>,
    /// Identifiant → clé (les adresses que la page demande).
    ids: HashMap<String, String>,
    order: VecDeque<String>,
    bytes: usize,
}

#[derive(Clone)]
enum View {
    Thumb(ThumbView),
    Page(PageView),
}

#[derive(Clone)]
struct Cached {
    view: View,
    png: Arc<Vec<u8>>,
}

impl Cached {
    fn bytes(&self) -> usize {
        self.png.len() + 256
    }
}

impl Cache {
    fn get(&self, key: &str) -> Option<View> {
        self.map.get(key).map(|c| c.view.clone())
    }

    fn png(&self, id: &str) -> Option<Arc<Vec<u8>>> {
        let key = self.ids.get(id)?;
        self.map.get(key).map(|c| c.png.clone())
    }

    fn put(&mut self, key: String, view: View, png: Vec<u8>) {
        let value = Cached {
            view,
            png: Arc::new(png),
        };
        let bytes = value.bytes();
        if bytes > CACHE_BYTES / 4 {
            return;
        }
        self.ids.insert(image_id(&key), key.clone());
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
                self.ids.remove(&image_id(&oldest));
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
                    queued: Instant::now(),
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

    /// Le PNG d'une adresse donnée à la page (`<id>.png`), pour le protocole
    /// `ifimg` : en mémoire, sinon sur le disque.
    pub fn image(&self, id: &str) -> Option<Arc<Vec<u8>>> {
        let id = id.strip_suffix(".png").unwrap_or(id);
        if id.len() != 16 || !id.bytes().all(|b| b.is_ascii_hexdigit()) {
            return None;
        }
        if let Some(png) = self.memory().png(id) {
            return Some(png);
        }
        self.disk.as_ref()?.get_by_id(id).map(|image| Arc::new(image.png))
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
        // Les manquantes : (rangs, clé). Plusieurs rangs pour une même clé (des
        // dossiers ordinaires, jalon 17) : un seul travail.
        let mut missing: Vec<(Vec<usize>, String)> = Vec::new();
        for (i, path) in paths.iter().enumerate() {
            let Some(key) = thumb_key(Path::new(path), size) else {
                continue;
            };
            if let Some(View::Thumb(hit)) = self.memory().get(&key) {
                views[i] = ThumbView {
                    path: path.clone(),
                    ..hit
                };
                continue;
            }
            if let Some(image) = self.disk.as_ref().and_then(|d| d.get(&key)) {
                let view = thumb_view(path, &key, &image);
                self.memory().put(key, View::Thumb(view.clone()), image.png);
                views[i] = view;
                continue;
            }
            match missing.iter_mut().find(|(_, k)| *k == key) {
                Some((ranks, _)) => ranks.push(i),
                None => missing.push((vec![i], key)),
            }
        }
        let works = missing
            .iter()
            .map(|(ranks, _)| Work::Thumb {
                path: PathBuf::from(&paths[ranks[0]]),
                size,
            })
            .collect();
        for ((ranks, key), done) in missing.into_iter().zip(self.run(generation, works)) {
            match done {
                Some(Done::Image(Some(image))) => {
                    let first = &paths[ranks[0]];
                    // Sur le disque : les vraies vignettes, et depuis le jalon 17
                    // les icônes aussi (une icône de repli coûte un essai de
                    // vignette raté, jusqu'à 150 ms, refait à chaque lancement),
                    // sauf quand l'icône peut n'être qu'un échec passager.
                    if (image.real || icon_lasts(Path::new(first)))
                        && let Some(disk) = &self.disk
                    {
                        disk.put(&key, &image);
                    }
                    let view = thumb_view(first, &key, &image);
                    self.memory().put(key, View::Thumb(view.clone()), image.png);
                    for i in ranks {
                        views[i] = ThumbView {
                            path: paths[i].clone(),
                            ..view.clone()
                        };
                    }
                }
                Some(Done::Skipped) => ranks.into_iter().for_each(|i| views[i].skipped = true),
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
        let Some(key) = page.checked_add(1).and_then(|n| key(Path::new(path), size, n)) else {
            return blank;
        };
        if let Some(View::Page(hit)) = self.memory().get(&key) {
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
            image: Some(image_url(&key)),
            width: image.width,
            height: image.height,
            ..blank
        };
        self.memory().put(key, View::Page(view.clone()), image.png);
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

    /// Oublie les images de ces fichiers (mis à la Corbeille, jalon 16) : en
    /// mémoire et sur le disque, toutes tailles et pages confondues.
    pub fn forget_files(&self, paths: &[PathBuf]) {
        // Le chemin est le dernier champ de la clé (un chemin Windows n'a pas de `|`).
        // Un dossier mis à la Corbeille emporte les images de tout ce qu'il contenait.
        let gone_paths: Vec<String> = paths
            .iter()
            .map(|p| p.display().to_string().to_lowercase())
            .collect();
        let gone = |key: &str| {
            let Some(path) = key.splitn(5, '|').nth(4) else {
                return false;
            };
            let path = path.to_lowercase();
            gone_paths.iter().any(|g| {
                path == *g
                    || path
                        .strip_prefix(g.as_str())
                        .is_some_and(|rest| rest.starts_with('\\'))
            })
        };
        {
            let mut memory = self.memory();
            let keys: Vec<String> = memory.map.keys().filter(|k| gone(k)).cloned().collect();
            for key in keys {
                if let Some(old) = memory.map.remove(&key) {
                    memory.bytes -= old.bytes();
                }
                memory.ids.remove(&image_id(&key));
                memory.order.retain(|k| k != &key);
            }
        }
        if let Some(disk) = &self.disk {
            disk.forget_where(gone);
        }
    }
}

fn thumb_view(path: &str, key: &str, image: &Image) -> ThumbView {
    ThumbView {
        path: path.to_string(),
        image: Some(image_url(key)),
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
    Some(key_of(path, size, page, &meta))
}

/// Jalon 17 : la clé de la vignette de `path`. Un dossier ordinaire n'a que
/// l'icône de dossier de Windows (sa vignette lirait ses fichiers) : tous les
/// dossiers ordinaires partagent donc une seule image par taille, au lieu d'un
/// appel à Windows par dossier, refait chaque fois que le contenu du dossier
/// change sa date. (Champs vides : `forget_files` n'y trouve aucun chemin.)
fn thumb_key(path: &Path, size: u32) -> Option<String> {
    let meta = fs::metadata(path).ok()?;
    if plain_folder(&meta) {
        return Some(format!("{size}|0|dossier|0|"));
    }
    Some(key_of(path, size, 0, &meta))
}

/// Les types qui ont d'habitude une vraie vignette (moteur PDF de Windows,
/// modules d'images, de vidéos, d'Office) : pour eux, une icône est un échec
/// (fichier ouvert et verrouillé, PDF illisible ce jour-là), à réessayer au
/// prochain lancement.
const THUMBNAIL_EXPECTED: &[&str] = &[
    "pdf", "jpg", "jpeg", "png", "gif", "bmp", "webp", "heic", "heif", "tif", "tiff", "ico", "svg", "mp4",
    "mkv", "mov", "avi", "wmv", "webm", "m4v", "doc", "docx", "xls", "xlsx", "ppt", "pptx", "odt", "ods",
    "odp",
];

/// Jalon 17 : l'icône de repli de `path` peut être gardée sur le disque. Pas
/// pour un type qui a d'habitude une vraie vignette (voir
/// [`THUMBNAIL_EXPECTED`]), ni pour un fichier dans le nuage (une fois
/// téléchargé, avec la même date donc la même clé, il aura une vraie vignette).
fn icon_lasts(path: &Path) -> bool {
    let ext = path
        .extension()
        .map(|e| e.to_string_lossy().to_lowercase())
        .unwrap_or_default();
    !THUMBNAIL_EXPECTED.contains(&ext.as_str()) && !icons::cloud_only(path)
}

/// Un dossier sans icône à lui. Windows ne lit le `desktop.ini` d'un dossier
/// (icône personnalisée, dossiers connus comme Téléchargements) que s'il porte
/// l'attribut lecture seule ou système (`PathIsSystemFolder`) : sans eux, son
/// icône est celle de tous les dossiers.
fn plain_folder(meta: &fs::Metadata) -> bool {
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        const FILE_ATTRIBUTE_READONLY: u32 = 0x1;
        const FILE_ATTRIBUTE_SYSTEM: u32 = 0x4;
        meta.is_dir() && meta.file_attributes() & (FILE_ATTRIBUTE_READONLY | FILE_ATTRIBUTE_SYSTEM) == 0
    }
    #[cfg(not(windows))]
    {
        meta.is_dir()
    }
}

fn key_of(path: &Path, size: u32, page: u32, meta: &fs::Metadata) -> String {
    let modified = meta
        .modified()
        .ok()
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .map_or(0, |d| d.as_nanos());
    format!("{size}|{page}|{}|{modified}|{}", meta.len(), path.display())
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

    /// L'image d'un identifiant (`<id>.vgn`), pour le protocole des images :
    /// l'identifiant vient d'une clé déjà vérifiée par [`DiskCache::get`].
    pub fn get_by_id(&self, id: &str) -> Option<Image> {
        let bytes = fs::read(self.dir.join(format!("{id}.{EXT}"))).ok()?;
        decode(&bytes).map(|(_, image)| image)
    }

    /// Retire les images dont la clé vérifie `gone` (fichiers mis à la
    /// Corbeille). Ne lit que l'en-tête de chaque fichier.
    pub fn forget_where(&self, gone: impl Fn(&str) -> bool) {
        use std::io::Read;
        for (path, len, _) in self.entries() {
            let mut head = vec![0u8; 8];
            let Ok(mut file) = fs::File::open(&path) else {
                continue;
            };
            if file.read_exact(&mut head).is_err() || &head[..4] != MAGIC {
                continue;
            }
            let key_len = u32::from_le_bytes([head[4], head[5], head[6], head[7]]) as usize;
            if key_len > 64 * 1024 {
                continue;
            }
            let mut key = vec![0u8; key_len];
            if file.read_exact(&mut key).is_err() {
                continue;
            }
            drop(file);
            if std::str::from_utf8(&key).is_ok_and(&gone) {
                self.forget(&path, len);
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

    /// Les 4 premiers octets de tout PNG.
    const PNG_START: &[u8] = &[0x89, b'P', b'N', b'G'];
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
        for i in 0..10 {
            cache.put(
                format!("k{i}"),
                View::Thumb(ThumbView {
                    path: String::new(),
                    image: None,
                    real: true,
                    width: 1,
                    height: 1,
                    skipped: false,
                }),
                vec![0; CACHE_BYTES / 5],
            );
        }
        assert_eq!(cache.ids.len(), cache.map.len(), "identifiants tenus à jour");
        assert!(cache.png(&image_id("k9")).is_some());
        assert!(cache.png(&image_id("k0")).is_none());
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

    /// Jalon 17 : les dossiers ordinaires partagent une image (un seul travail),
    /// un dossier à icône personnalisée (lecture seule) garde la sienne, et une
    /// icône de repli est gardée sur le disque.
    #[test]
    fn dossiers_partages_et_icones_sur_le_disque() {
        use std::sync::atomic::AtomicUsize;
        let calls = Arc::new(AtomicUsize::new(0));
        let counted = calls.clone();
        let run: Runner = Arc::new(move |_: &Work| {
            counted.fetch_add(1, Ordering::SeqCst);
            Some(Image {
                real: false,
                ..image(40)
            })
        });
        let dir = scratch("dossiers");
        let cache = dir.join("cache");
        let (a, b, custom, file) = (
            dir.join("a"),
            dir.join("b"),
            dir.join("perso"),
            dir.join("f.pksz"),
        );
        for d in [&a, &b, &custom] {
            fs::create_dir_all(d).unwrap();
        }
        fs::write(&file, "x").unwrap();
        let mut perms = fs::metadata(&custom).unwrap().permissions();
        perms.set_readonly(true);
        fs::set_permissions(&custom, perms).unwrap();
        let paths: Vec<String> = [&a, &b, &custom, &file]
            .iter()
            .map(|p| p.display().to_string())
            .collect();

        let thumbs = Thumbnails::with_runner(Some(cache.clone()), run.clone());
        let views = thumbs.thumbnails(1, &paths, 64);
        // a et b : un seul travail ; perso et le fichier : un chacun.
        assert_eq!(calls.load(Ordering::SeqCst), 3);
        assert_eq!(views[0].image, views[1].image);
        assert_ne!(views[0].image, views[2].image);
        for (v, p) in views.iter().zip(&paths) {
            assert_eq!(&v.path, p);
            assert!(v.image.is_some() && !v.real);
        }
        // Un nouveau dossier ordinaire : déjà connu, sans travail.
        let c = dir.join("c");
        fs::create_dir_all(&c).unwrap();
        thumbs.thumbnails(1, &[c.display().to_string()], 64);
        assert_eq!(calls.load(Ordering::SeqCst), 3);
        // Un PDF qui n'a donné qu'une icône (échec passager) : en mémoire seulement.
        let pdf = dir.join("d.pdf");
        fs::write(&pdf, "x").unwrap();
        thumbs.thumbnails(1, &[pdf.display().to_string()], 64);
        assert_eq!(calls.load(Ordering::SeqCst), 4);
        drop(thumbs);

        // Relancé : tout vient du disque, icônes comprises, sauf celle du PDF,
        // réessayé.
        let thumbs = Thumbnails::with_runner(Some(cache), run);
        let again = thumbs.thumbnails(2, &paths, 64);
        assert_eq!(calls.load(Ordering::SeqCst), 4);
        assert!(again.iter().all(|v| v.image.is_some()));
        thumbs.thumbnails(2, &[pdf.display().to_string()], 64);
        assert_eq!(calls.load(Ordering::SeqCst), 5);

        let mut perms = fs::metadata(&custom).unwrap().permissions();
        #[allow(clippy::permissions_set_readonly_false)]
        perms.set_readonly(false);
        fs::set_permissions(&custom, perms).unwrap();
    }

    /// Jalon 16 : deux PDF ne sont jamais rendus en même temps (le moteur PDF de
    /// Windows prend plusieurs cœurs) ; un autre fichier passe pendant ce temps.
    #[test]
    fn un_seul_pdf_a_la_fois() {
        use std::sync::atomic::AtomicUsize;
        let running = Arc::new(AtomicUsize::new(0));
        let worst = Arc::new(AtomicUsize::new(0));
        let (r, w) = (running.clone(), worst.clone());
        let run: Runner = Arc::new(move |work: &Work| {
            if work.is_pdf() {
                let now = r.fetch_add(1, Ordering::SeqCst) + 1;
                w.fetch_max(now, Ordering::SeqCst);
                std::thread::sleep(Duration::from_millis(200));
                r.fetch_sub(1, Ordering::SeqCst);
            }
            Some(image(10))
        });
        let thumbs = Thumbnails::with_runner(None, run);
        let dir = scratch("pdf-seul");
        let mut paths: Vec<String> = (0..4)
            .map(|i| {
                let p = dir.join(format!("{i}.pdf"));
                fs::write(&p, "x").unwrap();
                p.display().to_string()
            })
            .collect();
        let photo = dir.join("photo.jpg");
        fs::write(&photo, "x").unwrap();
        paths.push(photo.display().to_string());
        let started = Instant::now();
        let views = thumbs.thumbnails(1, &paths, 64);
        assert!(views.iter().all(|v| v.image.is_some()));
        assert_eq!(worst.load(Ordering::SeqCst), 1, "jamais deux PDF à la fois");
        assert!(
            started.elapsed() >= Duration::from_millis(790),
            "4 PDF l'un après l'autre"
        );
    }

    /// Jalon 16 : un dossier mis à la Corbeille emporte les images de ses
    /// fichiers (en mémoire et sur le disque), pas celles d'un voisin au nom proche.
    #[test]
    fn corbeille_d_un_dossier() {
        let run: Runner = Arc::new(|_: &Work| Some(image(10)));
        let dir = scratch("corbeille");
        let cache = dir.join("cache");
        let thumbs = Thumbnails::with_runner(Some(cache.clone()), run);
        let inside = dir.join("TD").join("a.jpg");
        let neighbour = dir.join("TD2").join("b.jpg");
        for p in [&inside, &neighbour] {
            fs::create_dir_all(p.parent().unwrap()).unwrap();
            fs::write(p, "x").unwrap();
        }
        let paths = [inside.display().to_string(), neighbour.display().to_string()];
        let views = thumbs.thumbnails(1, &paths, 64);
        assert!(views.iter().all(|v| v.image.is_some()));
        assert_eq!(DiskCache::new(cache.clone()).usage().0, 2);
        thumbs.forget_files(&[dir.join("TD")]);
        assert_eq!(
            DiskCache::new(cache).usage().0,
            1,
            "seule l'image du voisin reste"
        );
        assert_eq!(thumbs.memory().map.len(), 1);
        assert!(thumbs.memory().map.keys().all(|k| k.ends_with("b.jpg")));
    }

    #[cfg(windows)]
    #[test]
    fn vignette_et_page_de_pdf() {
        let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures");
        let pdf = root.join("corpus/cours/signal.pdf").display().to_string();
        let cache = scratch("pdf");
        let thumbs = Thumbnails::new(Some(cache.clone()));
        let t = thumbs.thumbnails(1, std::slice::from_ref(&pdf), 128);
        let url = t[0].image.clone().unwrap();
        assert!(
            url.starts_with("http://ifimg.localhost/") && url.ends_with(".png"),
            "{url}"
        );
        let id = url.rsplit('/').next().unwrap();
        assert!(
            thumbs.image(id).unwrap().starts_with(PNG_START),
            "servie par le protocole"
        );
        assert!(thumbs.image("../../secret").is_none() && thumbs.image("zz").is_none());
        assert!(t[0].real, "un PDF a une vraie vignette (moteur PDF de Windows)");
        assert!(t[0].width.max(t[0].height) <= 128);
        let page = thumbs.pdf_page(&pdf, 0, 400);
        assert!(page.page_count >= 1 && page.image.is_some());
        assert!(thumbs.pdf_page(&pdf, 999, 400).image.is_none(), "page absente");
        // Sur le disque : la vignette et la page, relues par un autre service.
        assert_eq!(DiskCache::new(cache.clone()).usage().0, 2);
        let cache_dir = cache.clone();
        let again = Thumbnails::new(Some(cache));
        let t2 = again.thumbnails(1, std::slice::from_ref(&pdf), 128);
        assert_eq!(t2[0].image, t[0].image, "relue du disque");
        assert_eq!(again.pdf_page(&pdf, 0, 400).page_count, page.page_count);
        // Un service neuf sert l'image depuis le disque, sans la refaire.
        assert!(
            Thumbnails::new(Some(cache_dir.clone())).image(id).is_some(),
            "relue du disque par son identifiant"
        );
        // Mise à la Corbeille : ses images partent, en mémoire et sur le disque.
        again.forget_files(&[PathBuf::from(&pdf)]);
        assert_eq!(
            DiskCache::new(cache_dir).usage().0,
            0,
            "images du fichier retirées"
        );
        // Génération périmée : la demande est sautée, sans lire le fichier.
        thumbs.thumbnails(5, &[], 128);
        let other = root.join("ocr/tableau_rolle.png").display().to_string();
        assert!(thumbs.thumbnails(4, &[other], 128)[0].skipped);
    }
}
