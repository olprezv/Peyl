//! Surveillance d'un dossier et indexation au fil de l'eau (jalon 5).
//!
//! ```text
//!  Windows ──► thread du watcher ──► canal ──► Debouncer ──► sync(chemins) ──► Index
//!  (ReadDirectoryChangesW)          Change     (regroupe,     (réconciliation  │
//!                                              attend le      incrémentale)    ▼
//!                                              calme)                     fusion en tâche
//!                                                                         de fond (thread)
//! ```
//!
//! Le watcher n'est qu'un **déclencheur** : il dit *où* quelque chose a
//! changé, et la réconciliation ([`crate::sync`]) compare ce chemin avec
//! l'index. Le même code sert donc au démarrage, à la commande `index`, et
//! quand Windows a perdu le fil (trop de changements d'un coup : on
//! reparcourt tout). Un renommage de dossier, qui n'annonce pas ses fichiers
//! un par un, est traité comme « ancien chemin disparu » + « nouveau chemin
//! à parcourir ».
//!
//! **Résistance aux crashs.** Au démarrage, une réconciliation complète
//! rattrape tout ce qui a changé pendant que le programme était arrêté (ou
//! planté) : rien n'est perdu, puisque le disque est la référence.

#[cfg(windows)]
pub(crate) mod win32;

use std::collections::{BTreeSet, HashMap};
use std::io;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError};
use std::sync::{Arc, mpsc::Sender};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use crate::BuildOptions;
use crate::store::{Index, MergeReport, StoreError};
use crate::sync::{SyncReport, sync_all, sync_paths};

/// Au-delà de ce nombre de chemins dans un lot, on reparcourt tout le dossier.
pub const MAX_PATHS: usize = 256;
use crate::walk;

/// Ce que signale le watcher.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Change {
    /// Quelque chose a changé à ce chemin (fichier ou dossier, créé,
    /// modifié, supprimé ou renommé).
    Path(PathBuf),
    /// Trop de changements d'un coup : il faut tout reparcourir.
    Rescan,
    /// La surveillance s'est arrêtée (dossier supprimé ?).
    Failed(String),
}

/// Surveille un ou plusieurs dossiers (et leurs sous-dossiers), un thread
/// par dossier, tous dans le même canal.
pub struct Watcher {
    rx: Receiver<Change>,
    stop: Arc<AtomicBool>,
    threads: Vec<JoinHandle<()>>,
}

impl Watcher {
    /// Commence à surveiller `root`. Sous Windows, avec
    /// `ReadDirectoryChangesW` ; ailleurs, en reparcourant le dossier toutes
    /// les 30 secondes.
    pub fn new(root: &Path) -> io::Result<Watcher> {
        Self::start(std::slice::from_ref(&root.to_path_buf()), true)
    }

    /// Surveille plusieurs dossiers indexés (jalon 18). Un dossier qui ne peut
    /// pas être surveillé (introuvable : disque débranché) est laissé de côté ;
    /// erreur seulement si aucun ne peut l'être.
    pub fn many(roots: &[PathBuf]) -> io::Result<Watcher> {
        Self::start(roots, true)
    }

    /// Surveille `dir` seul, sans ses sous-dossiers : le dossier affiché par
    /// l'explorateur (jalon 10). Surveiller `C:` en entier signalerait chaque
    /// écriture du système.
    pub fn shallow(dir: &Path) -> io::Result<Watcher> {
        Self::start(std::slice::from_ref(&dir.to_path_buf()), false)
    }

    fn start(roots: &[PathBuf], subtree: bool) -> io::Result<Watcher> {
        let (tx, rx) = mpsc::channel();
        let stop = Arc::new(AtomicBool::new(false));
        let mut threads = Vec::with_capacity(roots.len());
        let mut last_error = None;
        for root in roots {
            match spawn_watch_thread(root, subtree, tx.clone(), stop.clone()) {
                Ok(thread) => threads.push(thread),
                Err(e) => last_error = Some(e),
            }
        }
        if threads.is_empty() {
            return Err(last_error.unwrap_or_else(|| io::Error::other("aucun dossier à surveiller")));
        }
        Ok(Watcher { rx, stop, threads })
    }

    /// Le prochain changement, ou `None` après `timeout`.
    pub fn recv_timeout(&self, timeout: Duration) -> Option<Change> {
        match self.rx.recv_timeout(timeout) {
            Ok(change) => Some(change),
            Err(RecvTimeoutError::Timeout) => None,
            Err(RecvTimeoutError::Disconnected) => Some(Change::Failed("surveillance interrompue".into())),
        }
    }

    /// Un changement déjà arrivé, sans attendre.
    pub fn try_recv(&self) -> Option<Change> {
        self.rx.try_recv().ok()
    }
}

impl Drop for Watcher {
    /// Arrête le thread : il est peut-être bloqué dans l'attente d'un
    /// changement, qu'on annule (plusieurs fois au besoin : il peut être
    /// entre deux attentes au moment de la première annulation).
    fn drop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
        let deadline = Instant::now() + Duration::from_secs(5);
        for thread in std::mem::take(&mut self.threads) {
            while !thread.is_finished() && Instant::now() < deadline {
                #[cfg(windows)]
                {
                    use std::os::windows::io::AsRawHandle;
                    win32::cancel_blocking_io(thread.as_raw_handle());
                }
                std::thread::sleep(Duration::from_millis(10));
            }
            if thread.is_finished() {
                let _ = thread.join();
            }
        }
    }
}

#[cfg(windows)]
fn spawn_watch_thread(
    root: &Path,
    subtree: bool,
    tx: Sender<Change>,
    stop: Arc<AtomicBool>,
) -> io::Result<JoinHandle<()>> {
    use std::os::windows::ffi::OsStringExt;

    let dir = win32::Directory::open(root)?;
    let root = root.to_path_buf();
    std::thread::Builder::new()
        .name("indexfiles-watch".into())
        .spawn(move || {
            // 64 Ko : la taille maximale acceptée pour un dossier réseau.
            let mut buffer = vec![0u32; 16 * 1024];
            while !stop.load(Ordering::SeqCst) {
                let changes = match dir.read_changes(&mut buffer, subtree) {
                    Ok(0) => vec![Change::Rescan],
                    Ok(n) => {
                        let bytes: Vec<u8> = buffer[..n.div_ceil(4)]
                            .iter()
                            .flat_map(|w| w.to_le_bytes())
                            .take(n)
                            .collect();
                        parse_notifications(&bytes)
                            .into_iter()
                            .map(|(_, name)| Change::Path(root.join(std::ffi::OsString::from_wide(&name))))
                            .collect()
                    }
                    Err(_) if stop.load(Ordering::SeqCst) => return,
                    Err(e) if e.raw_os_error() == Some(win32::ERROR_NOTIFY_ENUM_DIR) => vec![Change::Rescan],
                    Err(e) if e.raw_os_error() == Some(win32::ERROR_OPERATION_ABORTED) => continue,
                    Err(e) => vec![Change::Failed(e.to_string())],
                };
                let failed = changes.iter().any(|c| matches!(c, Change::Failed(_)));
                for change in changes {
                    if tx.send(change).is_err() {
                        return;
                    }
                }
                if failed {
                    return;
                }
            }
        })
}

/// Hors Windows : pas d'API branchée, on demande simplement de tout
/// reparcourir à intervalles réguliers (la réconciliation ne relit que ce
/// qui a changé).
#[cfg(not(windows))]
fn spawn_watch_thread(
    root: &Path,
    _subtree: bool,
    tx: Sender<Change>,
    stop: Arc<AtomicBool>,
) -> io::Result<JoinHandle<()>> {
    if !root.is_dir() {
        return Err(io::Error::new(io::ErrorKind::NotFound, "dossier introuvable"));
    }
    std::thread::Builder::new()
        .name("indexfiles-watch".into())
        .spawn(move || {
            let mut waited = 0;
            while !stop.load(Ordering::SeqCst) {
                std::thread::sleep(Duration::from_millis(100));
                waited += 1;
                if waited == 300 {
                    waited = 0;
                    if tx.send(Change::Rescan).is_err() {
                        return;
                    }
                }
            }
        })
}

/// Décode les notifications écrites par `ReadDirectoryChangesW` : une suite
/// de structures `FILE_NOTIFY_INFORMATION` chaînées.
///
/// ```text
/// u32 décalage vers la suivante (0 : dernière) · u32 action
/// u32 longueur du nom en octets · nom en UTF-16, relatif au dossier surveillé
/// ```
///
/// Code sûr, sans `unsafe` : on lit des octets, avec des bornes vérifiées.
/// Une structure tronquée ou incohérente arrête simplement le décodage.
/// Actions : 1 créé, 2 supprimé, 3 modifié, 4 ancien nom, 5 nouveau nom.
pub fn parse_notifications(bytes: &[u8]) -> Vec<(u32, Vec<u16>)> {
    let read_u32 = |at: usize| -> Option<u32> {
        bytes
            .get(at..at.checked_add(4)?)
            .map(|b| u32::from_le_bytes(b.try_into().unwrap()))
    };
    let mut out = Vec::new();
    let mut offset = 0usize;
    while let (Some(next), Some(action), Some(len)) =
        (read_u32(offset), read_u32(offset + 4), read_u32(offset + 8))
    {
        let start = offset + 12;
        let Some(name) = start
            .checked_add(len as usize)
            .and_then(|end| bytes.get(start..end))
        else {
            break;
        };
        let name: Vec<u16> = name
            .as_chunks::<2>()
            .0
            .iter()
            .map(|&pair| u16::from_le_bytes(pair))
            .collect();
        if !name.is_empty() {
            out.push((action, name));
        }
        if next == 0 {
            break;
        }
        // Les structures sont alignées sur 4 octets et se suivent.
        match offset.checked_add(next as usize) {
            Some(n) if n > offset && next % 4 == 0 => offset = n,
            _ => break,
        }
    }
    out
}

/// Ce que le [`Debouncer`] rend : les chemins à réconcilier.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Pending {
    /// Tout reparcourir (les chemins sont alors inutiles).
    pub rescan: bool,
    /// Chemins à réconcilier, sans doublon : un chemin dont un dossier
    /// parent est déjà dans la liste est retiré.
    pub paths: Vec<PathBuf>,
}

/// Regroupe les changements en rafale.
///
/// Un enregistrement dans Word produit une dizaine d'événements sur
/// quelques centaines de millisecondes (fichier temporaire, renommages,
/// écritures). On attend que le dossier soit **calme** depuis `quiet` avant
/// de réconcilier, et au plus `max_wait` après le premier changement (pour
/// qu'une copie de plusieurs minutes ne retarde pas tout).
#[derive(Debug)]
pub struct Debouncer {
    quiet: Duration,
    max_wait: Duration,
    paths: BTreeSet<PathBuf>,
    rescan: bool,
    first: Option<Instant>,
    last: Option<Instant>,
}

impl Debouncer {
    pub fn new(quiet: Duration, max_wait: Duration) -> Self {
        Debouncer {
            quiet,
            max_wait,
            paths: BTreeSet::new(),
            rescan: false,
            first: None,
            last: None,
        }
    }

    pub fn push(&mut self, change: Change, now: Instant) {
        match change {
            Change::Path(path) => {
                self.paths.insert(path);
            }
            Change::Rescan => self.rescan = true,
            Change::Failed(_) => return,
        }
        self.first.get_or_insert(now);
        self.last = Some(now);
    }

    pub fn is_empty(&self) -> bool {
        self.first.is_none()
    }

    /// Les changements à traiter, si le moment est venu.
    pub fn ready(&mut self, now: Instant) -> Option<Pending> {
        let (first, last) = (self.first?, self.last?);
        if now.duration_since(last) < self.quiet && now.duration_since(first) < self.max_wait {
            return None;
        }
        self.first = None;
        self.last = None;
        let rescan = std::mem::take(&mut self.rescan);
        let paths = std::mem::take(&mut self.paths);
        Some(Pending {
            rescan,
            paths: if rescan { Vec::new() } else { collapse(paths) },
        })
    }
}

/// Retire les chemins déjà couverts par un dossier parent de la liste. Dans
/// un `BTreeSet`, les chemins sont triés composant par composant : un
/// dossier vient juste avant tout son contenu.
fn collapse(paths: BTreeSet<PathBuf>) -> Vec<PathBuf> {
    let mut out: Vec<PathBuf> = Vec::new();
    for path in paths {
        if out.last().is_some_and(|parent| path.starts_with(parent)) {
            continue;
        }
        out.push(path);
    }
    out
}

/// Réglages de la surveillance.
#[derive(Debug, Clone)]
pub struct WatchOptions {
    /// Calme attendu avant de réconcilier.
    pub quiet: Duration,
    /// Attente maximale après le premier changement.
    pub max_wait: Duration,
    /// Délai avant de réessayer un fichier ouvert par un autre programme.
    pub retry_delay: Duration,
    /// Nombre d'essais pour un tel fichier.
    pub max_retries: u32,
}

impl Default for WatchOptions {
    fn default() -> Self {
        WatchOptions {
            quiet: Duration::from_millis(1500),
            max_wait: Duration::from_secs(10),
            retry_delay: Duration::from_secs(3),
            max_retries: 5,
        }
    }
}

/// Ce qui se passe pendant la surveillance, pour l'afficher.
#[derive(Debug)]
pub enum WatchEvent {
    /// La réconciliation de départ est faite : la surveillance commence.
    Started(SyncReport),
    /// Des changements ont été réconciliés.
    Synced {
        rescan: bool,
        paths: Vec<PathBuf>,
        report: SyncReport,
    },
    /// Une fusion de segments, faite en tâche de fond.
    Merged(MergeReport),
    /// Entrées du cache OCR supprimées (fichiers disparus ou modifiés).
    OcrPurged(usize),
    /// Une erreur qui n'arrête pas la surveillance.
    Error(String),
}

/// Passe le processus en priorité basse (sans effet hors Windows).
pub fn lower_priority() -> io::Result<()> {
    #[cfg(windows)]
    {
        win32::lower_priority()
    }
    #[cfg(not(windows))]
    {
        Ok(())
    }
}

#[cfg(windows)]
pub use win32::ProcessMemory;

/// Mémoire du processus courant (Windows seulement ; `None` ailleurs ou en
/// cas d'échec). Sert au banc d'essai (jalon 7).
#[cfg(windows)]
pub fn process_memory() -> Option<ProcessMemory> {
    win32::process_memory().ok()
}

/// Passe le **thread courant** en arrière-plan : priorité CPU et disque
/// abaissées pour lui seul (sans effet hors Windows). À appeler au début d'un
/// thread d'indexation, quand le reste du processus (une interface) doit
/// garder la priorité normale.
pub fn background_thread() -> io::Result<()> {
    #[cfg(windows)]
    {
        win32::background_thread()
    }
    #[cfg(not(windows))]
    {
        Ok(())
    }
}

/// Surveille le dossier de `index` et le tient à jour, jusqu'à ce que `stop`
/// passe à vrai.
///
/// 1. Le watcher démarre **avant** la réconciliation de départ : un
///    changement survenu pendant celle-ci n'est pas perdu.
/// 2. Chaque lot de changements est réconcilié chemin par chemin.
/// 3. Après une validation, la politique de fusion est appliquée dans un
///    thread à part : les changements suivants n'attendent pas la fusion,
///    et les recherches non plus (instantanés).
pub fn run(
    index: Arc<Index>,
    options: &BuildOptions,
    watch: &WatchOptions,
    stop: &AtomicBool,
    on_event: &mut dyn FnMut(WatchEvent),
) -> Result<(), StoreError> {
    let roots = index.roots();
    let index_dir = std::path::absolute(index.dir()).unwrap_or_else(|_| index.dir().to_path_buf());
    let ocr_cache = options.ocr.as_ref().map(|_| index.dir().join("ocr-cache"));
    let watcher = Watcher::many(roots)?;
    let mut merger = Merger::default();
    let purge = |cache: &Path| -> usize {
        roots
            .iter()
            .map(|root| crate::extract::ocr::purge_cache(cache, root))
            .sum()
    };

    let report = sync_all(&index, options)?;
    let mut retries = Retries::default();
    retries.schedule(&report.retry, Instant::now(), watch);
    let changed = report.changed();
    on_event(WatchEvent::Started(report));
    if changed {
        merger.start(&index);
    }
    if let Some(cache) = &ocr_cache {
        on_event(WatchEvent::OcrPurged(purge(cache)));
    }

    let relevant = |path: &Path| {
        let Some(root) = roots.iter().find(|r| path.starts_with(r)) else {
            return false;
        };
        !walk::starts_with_fs(path, &index_dir)
            && path.strip_prefix(root).is_ok_and(|rel| {
                !rel.components()
                    .any(|c| walk::is_excluded(&c.as_os_str().to_string_lossy(), &options.excludes))
            })
    };
    let mut debouncer = Debouncer::new(watch.quiet, watch.max_wait);
    while !stop.load(Ordering::SeqCst) {
        let mut next = watcher.recv_timeout(Duration::from_millis(100));
        while let Some(change) = next {
            match change {
                Change::Failed(why) => {
                    return Err(StoreError::Io(io::Error::other(format!(
                        "surveillance arrêtée : {why}"
                    ))));
                }
                Change::Path(path) if !relevant(&path) => {}
                change => debouncer.push(change, Instant::now()),
            }
            next = watcher.try_recv();
        }
        let now = Instant::now();
        for path in retries.due(now) {
            debouncer.push(Change::Path(path), now);
        }

        if let Some(pending) = debouncer.ready(now) {
            // Une seule passe (une seule validation) pour tout le lot ; au-delà
            // de MAX_PATHS chemins, reparcourir la racine coûte moins cher.
            let rescan = pending.rescan || pending.paths.len() > MAX_PATHS;
            let synced = if rescan {
                sync_all(&index, options)
            } else {
                sync_paths(&index, &pending.paths, options)
            };
            let total = match synced {
                Ok(report) => report,
                Err(e) => {
                    on_event(WatchEvent::Error(e.to_string()));
                    SyncReport::default()
                }
            };
            retries.schedule(&total.retry, Instant::now(), watch);
            let changed = total.changed();
            let removed = total.removed > 0 || total.modified > 0;
            on_event(WatchEvent::Synced {
                rescan,
                paths: pending.paths,
                report: total,
            });
            if changed {
                merger.start(&index);
            }
            if let Some(cache) = &ocr_cache
                && (rescan || removed)
            {
                let purged = purge(cache);
                if purged > 0 {
                    on_event(WatchEvent::OcrPurged(purged));
                }
            }
        }
        merger.drain(&index, on_event);
    }
    merger.finish(on_event);
    Ok(())
}

/// Les fichiers à réessayer (ouverts par un autre programme).
#[derive(Default)]
struct Retries {
    attempts: HashMap<PathBuf, u32>,
    due: Vec<(Instant, PathBuf)>,
}

impl Retries {
    /// Programme un nouvel essai pour les fichiers `paths`, encore
    /// inaccessibles après la dernière passe. Un fichier qui n'y figure plus
    /// (et n'attend pas son tour) a été lu : son compteur repart de zéro.
    fn schedule(&mut self, paths: &[PathBuf], now: Instant, options: &WatchOptions) {
        let due = &self.due;
        self.attempts
            .retain(|p, _| paths.contains(p) || due.iter().any(|(_, d)| d == p));
        for path in paths {
            let attempts = self.attempts.entry(path.clone()).or_default();
            *attempts += 1;
            if *attempts <= options.max_retries {
                self.due.push((now + options.retry_delay, path.clone()));
            } else {
                self.attempts.remove(path);
            }
        }
    }

    fn due(&mut self, now: Instant) -> Vec<PathBuf> {
        let (ready, later): (Vec<_>, Vec<_>) = self.due.drain(..).partition(|(at, _)| *at <= now);
        self.due = later;
        ready.into_iter().map(|(_, p)| p).collect()
    }
}

/// La fusion en tâche de fond : un thread à la fois, qui applique la
/// politique de fusion jusqu'à ce qu'il n'y ait plus rien à faire.
#[derive(Default)]
struct Merger {
    thread: Option<JoinHandle<()>>,
    events: Option<Receiver<Result<MergeReport, String>>>,
    /// Une validation est arrivée pendant la fusion : on relancera.
    again: bool,
}

impl Merger {
    fn start(&mut self, index: &Arc<Index>) {
        if self.thread.as_ref().is_some_and(|t| !t.is_finished()) {
            self.again = true;
            return;
        }
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
        self.again = false;
        let (tx, rx) = mpsc::channel();
        let index = index.clone();
        self.events = Some(rx);
        self.thread = std::thread::Builder::new()
            .name("indexfiles-merge".into())
            .spawn(move || {
                // Une fusion n'est jamais urgente : elle laisse la main.
                let _ = background_thread();
                loop {
                    match index.maybe_merge() {
                        Ok(Some(report)) => {
                            if tx.send(Ok(report)).is_err() {
                                return;
                            }
                        }
                        Ok(None) => return,
                        Err(e) => {
                            let _ = tx.send(Err(e.to_string()));
                            return;
                        }
                    }
                }
            })
            .ok();
    }

    /// Transmet les bilans de fusion ; relance une fusion si une validation
    /// est arrivée pendant la précédente.
    fn drain(&mut self, index: &Arc<Index>, on_event: &mut dyn FnMut(WatchEvent)) {
        self.report(on_event);
        if self.again && self.thread.as_ref().is_none_or(JoinHandle::is_finished) {
            self.start(index);
        }
    }

    fn report(&mut self, on_event: &mut dyn FnMut(WatchEvent)) {
        if let Some(rx) = &self.events {
            while let Ok(result) = rx.try_recv() {
                on_event(match result {
                    Ok(report) => WatchEvent::Merged(report),
                    Err(e) => WatchEvent::Error(format!("fusion : {e}")),
                });
            }
        }
    }

    fn finish(&mut self, on_event: &mut dyn FnMut(WatchEvent)) {
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
        self.report(on_event);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn notification(next: u32, action: u32, name: &str) -> Vec<u8> {
        let wide: Vec<u16> = name.encode_utf16().collect();
        let mut out = Vec::new();
        out.extend_from_slice(&next.to_le_bytes());
        out.extend_from_slice(&action.to_le_bytes());
        out.extend_from_slice(&((wide.len() * 2) as u32).to_le_bytes());
        for unit in wide {
            out.extend_from_slice(&unit.to_le_bytes());
        }
        while out.len() % 4 != 0 {
            out.push(0);
        }
        out
    }

    #[test]
    fn decodage_des_notifications() {
        // Un renommage : ancien nom, puis nouveau nom, chaînés.
        let length = notification(0, 4, "ancien").len() as u32;
        let mut bytes = notification(length, 4, "ancien");
        bytes.extend(notification(0, 5, "cours\\é.txt"));
        let parsed = parse_notifications(&bytes);
        assert_eq!(parsed.len(), 2);
        assert_eq!(parsed[0].0, 4);
        assert_eq!(String::from_utf16(&parsed[0].1).unwrap(), "ancien");
        assert_eq!(parsed[1].0, 5);
        assert_eq!(String::from_utf16(&parsed[1].1).unwrap(), "cours\\é.txt");
    }

    #[test]
    fn notifications_abimees_sans_panique() {
        let mut bytes = notification(0, 1, "a.txt");
        bytes.extend(notification(0, 1, "b.txt"));
        // Décalage qui boucle sur lui-même, ou qui sort du tampon.
        let mut looping = bytes.clone();
        looping[..4].copy_from_slice(&0u32.to_le_bytes());
        assert_eq!(parse_notifications(&looping).len(), 1);
        let mut outside = bytes.clone();
        outside[..4].copy_from_slice(&4000u32.to_le_bytes());
        assert_eq!(parse_notifications(&outside).len(), 1);
        for len in 0..bytes.len() {
            let _ = parse_notifications(&bytes[..len]);
        }
        for i in 0..bytes.len() {
            let mut bad = bytes.clone();
            bad[i] ^= 0xFF;
            let _ = parse_notifications(&bad);
        }
    }

    // Chemins Windows (lecteur, barres obliques inverses).
    #[cfg(windows)]
    #[test]
    fn regroupement() {
        let t0 = Instant::now();
        let ms = Duration::from_millis;
        let mut d = Debouncer::new(ms(100), ms(1000));
        assert!(d.ready(t0).is_none());
        d.push(Change::Path(PathBuf::from(r"C:\r\cours\a.txt")), t0);
        d.push(Change::Path(PathBuf::from(r"C:\r\cours")), t0 + ms(50));
        d.push(Change::Path(PathBuf::from(r"C:\r\cours b\x.txt")), t0 + ms(60));
        d.push(Change::Path(PathBuf::from(r"C:\r\cours\a.txt")), t0 + ms(70));
        // Pas encore calme.
        assert!(d.ready(t0 + ms(120)).is_none());
        let pending = d.ready(t0 + ms(170)).unwrap();
        assert!(!pending.rescan);
        assert_eq!(
            pending.paths,
            vec![PathBuf::from(r"C:\r\cours"), PathBuf::from(r"C:\r\cours b\x.txt")]
        );
        assert!(d.is_empty());
    }

    #[test]
    fn attente_maximale_et_rescan() {
        let t0 = Instant::now();
        let ms = Duration::from_millis;
        let mut d = Debouncer::new(ms(100), ms(300));
        // Des changements toutes les 50 ms : jamais calme, mais l'attente
        // maximale déclenche quand même.
        for i in 0..10 {
            d.push(Change::Path(PathBuf::from(format!("f{i}"))), t0 + ms(50 * i));
            if i < 6 {
                assert!(d.ready(t0 + ms(50 * i)).is_none(), "{i}");
            }
        }
        assert!(d.ready(t0 + ms(450)).is_some());
        d.push(Change::Path(PathBuf::from("x")), t0);
        d.push(Change::Rescan, t0);
        let pending = d.ready(t0 + ms(200)).unwrap();
        assert!(pending.rescan && pending.paths.is_empty());
    }

    #[test]
    fn nouvel_essai_borne() {
        let options = WatchOptions {
            retry_delay: Duration::from_millis(10),
            max_retries: 2,
            ..WatchOptions::default()
        };
        let t0 = Instant::now();
        let mut r = Retries::default();
        let p = vec![PathBuf::from("verrou.docx")];
        r.schedule(&p, t0, &options);
        assert!(r.due(t0).is_empty());
        assert_eq!(r.due(t0 + Duration::from_millis(10)), p);
        r.schedule(&p, t0, &options);
        assert_eq!(r.due(t0 + Duration::from_secs(1)).len(), 1);
        r.schedule(&p, t0, &options); // troisième échec : on abandonne
        assert!(r.due(t0 + Duration::from_secs(1)).is_empty());
    }
}
