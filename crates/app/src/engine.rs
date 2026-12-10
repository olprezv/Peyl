//! Le moteur de l'application : l'index, la surveillance, la recherche et les
//! extraits. **Aucune dépendance à Tauri** : tout se teste avec `cargo test`,
//! et une autre interface (l'explorateur de fichiers prévu) pourra s'en
//! servir telle quelle.
//!
//! Trois modes :
//! - **écrivain** : l'application tient le verrou de l'index ; un thread en
//!   arrière-plan (`watch::run`) le tient à jour, la recherche lit les
//!   instantanés (`Index::snapshot`) sans jamais attendre ;
//! - **lecture seule** : un autre programme écrit déjà (un `indexfiles
//!   watch`, `StoreError::Locked`), ou l'écriture est impossible ; on
//!   cherche dans un `DiskIndex`, relu quand son `MANIFEST` change ;
//! - **sans dossier** : premier lancement, rien n'est encore choisi.

use std::collections::VecDeque;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, RwLock};
use std::thread::JoinHandle;
use std::time::{Duration, Instant, SystemTime};

use indexfiles_core::browse::Coverage;
use indexfiles_core::extract::ocr::{self, Ocr};
use indexfiles_core::extract::{ExtractError, ExtractOptions, Extracted};
use indexfiles_core::index::FileStamp;
use indexfiles_core::location::Location;
use indexfiles_core::query::names::{self, Catalog, Named, ScanLimits};
use indexfiles_core::snippet::{self, Fragment, SnippetError, Tokenized};
use indexfiles_core::store::Rebuild;
use indexfiles_core::watch::{self, WatchEvent, WatchOptions};
use indexfiles_core::{BuildOptions, DiskIndex, Index, IndexRead, StoreError, search_top_in};
use serde::Serialize;

use crate::settings::Settings;

/// Au plus ce nombre de résultats envoyés à l'interface.
pub const MAX_HITS: usize = 50;
/// Au plus ce nombre de documents trouvés par leur nom (explorateur).
pub const MAX_NAMES: usize = 30;
/// Jalon 17 : au plus ce nombre de noms dans la fenêtre de recherche, au-dessus
/// des passages (un mot court comme « td » ne doit pas les cacher).
pub const MAX_NAMES_SEARCH: usize = 6;
/// Un dossier affiché hors de l'index est parcouru pour la recherche par nom :
/// au plus ce nombre d'entrées, et ce temps.
const WALK_LIMITS: ScanLimits = ScanLimits {
    max_items: 100_000,
    budget: Some(Duration::from_millis(1500)),
};
/// Ce parcours est gardé ce temps (une frappe ne le refait pas).
const WALK_KEEP: Duration = Duration::from_secs(30);
/// Taille totale des documents relus gardés pour les extraits.
const CACHE_BYTES: usize = 32 << 20;
/// Au plus ce nombre de documents relus gardés.
const CACHE_DOCS: usize = 32;
/// Délai laissé au thread de surveillance pour s'arrêter.
const STOP_TIMEOUT: Duration = Duration::from_secs(5);
/// Jalon 21 : le catalogue des noms est réécrit sur le disque au plus une fois
/// par ce temps (les changements vus par le watcher sont regroupés).
const NAMES_SAVE_EVERY: Duration = Duration::from_secs(60);

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum Phase {
    /// Aucun dossier choisi.
    NoFolder,
    /// Première passe en cours (réconciliation de départ).
    Indexing,
    /// À jour, et surveillé.
    Watching,
    /// Recherche seule : un autre programme écrit l'index.
    ReadOnly,
    /// Quelque chose empêche de tenir l'index à jour.
    Error,
}

/// L'état affiché par l'interface.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Status {
    pub phase: Phase,
    /// Les dossiers indexés (jalon 18 : plusieurs).
    pub roots: Vec<String>,
    pub docs: u32,
    pub generation: u64,
    pub ocr: bool,
    /// Dernière activité, ou la raison d'une erreur.
    pub message: Option<String>,
}

/// Appelée à chaque changement d'état (depuis n'importe quel thread).
pub type Notify = Arc<dyn Fn(&Status) + Send + Sync>;

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct HitView {
    /// Identifiant du document dans l'instantané de cette recherche.
    pub doc: u32,
    pub path: String,
    pub name: String,
    /// Le dossier, relatif au dossier indexé.
    pub folder: String,
    /// `pdf`, `docx`, `pptx`, `md`, `txt`, `py`… (extension en minuscules).
    pub ext: String,
    /// « page 3 », « ligne 12 »…
    pub location: Option<String>,
    /// Jalon 11 : la page (PDF) ou la ligne (texte), pour ouvrir le document au
    /// bon endroit.
    pub page: Option<u32>,
    pub line: Option<u32>,
    pub score: f64,
    /// Jalon 17 : un dossier (trouvé par son nom).
    pub is_dir: bool,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CorrectionView {
    pub word: String,
    pub suggestions: Vec<String>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SearchResponse {
    /// Numéro de la requête, renvoyé tel quel : l'interface ignore les
    /// réponses arrivées après une requête plus récente.
    pub seq: u64,
    pub hits: Vec<HitView>,
    /// Nombre total de résultats (au-delà des `MAX_HITS` envoyés).
    pub total: usize,
    /// Fichiers et dossiers dont le nom contient les mots (jalon 10 pour
    /// l'explorateur, jalon 17 pour la fenêtre de recherche), indexés ou non.
    pub names: Vec<HitView>,
    pub names_total: usize,
    /// La liste des noms est incomplète : catalogue en cours de parcours, ou
    /// dossier trop grand pour être parcouru en entier.
    pub names_partial: bool,
    pub corrections: Vec<CorrectionView>,
    pub only_stopwords: bool,
    pub micros: u64,
    pub error: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct FragmentView {
    pub text: String,
    pub hl: bool,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SnippetView {
    pub doc: u32,
    pub fragments: Vec<FragmentView>,
    pub cut_before: bool,
    pub cut_after: bool,
    /// Pourquoi il n'y a pas d'extrait (fichier modifié, illisible…).
    pub note: Option<String>,
}

enum Backend {
    None,
    Writer {
        index: Arc<Index>,
        stop: Arc<AtomicBool>,
        thread: Option<JoinHandle<()>>,
    },
    ReadOnly {
        disk: Arc<DiskIndex>,
        /// Date du `MANIFEST` lu : s'il change, on relit.
        manifest: Option<SystemTime>,
        /// Un autre programme tient le verrou : on réessaiera de le prendre.
        locked: bool,
    },
}

/// L'état partagé avec le thread de surveillance.
struct Shared {
    phase: Mutex<(Phase, Option<String>)>,
    notify: Notify,
}

impl Shared {
    fn set(
        &self,
        phase: Phase,
        message: Option<String>,
        snapshot: Option<&DiskIndex>,
        ocr: bool,
        roots: &[PathBuf],
    ) {
        *lock(&self.phase) = (phase, message.clone());
        (self.notify)(&Status {
            phase,
            roots: roots.iter().map(|r| r.display().to_string()).collect(),
            docs: snapshot.map_or(0, IndexRead::doc_count),
            generation: snapshot.map_or(0, DiskIndex::generation),
            ocr,
            message,
        });
    }
}

/// La dernière recherche : ses identifiants de documents ne valent que dans
/// son instantané.
struct LastSearch {
    seq: u64,
    query: String,
    snapshot: Arc<DiskIndex>,
}

/// Recherches gardées par fenêtre pour leurs extraits.
const RECENT_SEARCHES: usize = 4;

/// Garde `search` parmi les recherches récentes d'une fenêtre, sans regarder
/// l'ordre des numéros : une fenêtre rouverte recommence à 1, et son nouveau
/// numéro remplace l'ancien du même numéro.
fn remember(recent: &mut Vec<LastSearch>, search: LastSearch) {
    recent.retain(|last| last.seq != search.seq);
    recent.push(search);
    if recent.len() > RECENT_SEARCHES {
        recent.remove(0);
    }
}

/// Documents relus récemment, pour ne pas relire un PDF à chaque frappe.
#[derive(Default)]
struct DocCache {
    entries: VecDeque<(PathBuf, FileStamp, Arc<Tokenized>)>,
    bytes: usize,
}

impl DocCache {
    fn get(&mut self, path: &Path, stamp: FileStamp) -> Option<Arc<Tokenized>> {
        let i = self
            .entries
            .iter()
            .position(|(p, s, _)| p == path && *s == stamp)?;
        let entry = self.entries.remove(i)?;
        let doc = entry.2.clone();
        self.entries.push_back(entry);
        Some(doc)
    }

    fn put(&mut self, path: PathBuf, stamp: FileStamp, doc: Arc<Tokenized>) {
        if doc.text_len() > CACHE_BYTES / 2 {
            return;
        }
        self.bytes += doc.text_len();
        self.entries.push_back((path, stamp, doc));
        while self.bytes > CACHE_BYTES || self.entries.len() > CACHE_DOCS {
            let Some((_, _, old)) = self.entries.pop_front() else {
                break;
            };
            self.bytes -= old.text_len();
        }
    }
}

pub struct Engine {
    /// Le dossier de l'index (jalon 18 : il peut être déplacé).
    index_dir: RwLock<PathBuf>,
    backend: Mutex<Backend>,
    shared: Arc<Shared>,
    /// Réglages de l'index ouvert.
    config: Mutex<Settings>,
    /// Langues de l'OCR qui a indexé (clé du cache OCR), si l'index a l'OCR.
    ocr_languages: Mutex<Option<String>>,
    /// La dernière recherche de chaque fenêtre (jalon 10) : une recherche dans
    /// l'explorateur ne doit pas rendre périmés les extraits de la fenêtre de
    /// recherche, et inversement.
    /// Les dernières plutôt que la dernière : les recherches tournent en
    /// parallèle, et celle qui finit en dernier n'est pas toujours la plus
    /// récente (celle que l'interface affiche).
    last: Mutex<[Vec<LastSearch>; 2]>,
    cache: Mutex<DocCache>,
    /// Jalon 17 : tous les fichiers et dossiers du dossier indexé, pour la
    /// recherche par nom (`None` pendant le premier parcours). Un nouvel
    /// emplacement à chaque ouverture : un ancien thread n'y écrit plus.
    names: Mutex<NameSlot>,
    /// Le dernier dossier hors de l'index parcouru pour la recherche par nom.
    walked: Mutex<Option<(PathBuf, Instant, Arc<Catalog>)>>,
}

type NameSlot = Arc<RwLock<Option<Catalog>>>;

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    // Un thread qui a paniqué ne doit pas tout bloquer : l'état reste lisible.
    m.lock().unwrap_or_else(|e| e.into_inner())
}

impl Engine {
    pub fn new(index_dir: PathBuf, notify: Notify) -> Engine {
        Engine {
            index_dir: RwLock::new(index_dir),
            backend: Mutex::new(Backend::None),
            shared: Arc::new(Shared {
                phase: Mutex::new((Phase::NoFolder, None)),
                notify,
            }),
            config: Mutex::new(Settings::default()),
            ocr_languages: Mutex::new(None),
            last: Mutex::new([Vec::new(), Vec::new()]),
            cache: Mutex::new(DocCache::default()),
            names: Mutex::new(Arc::new(RwLock::new(None))),
            walked: Mutex::new(None),
        }
    }

    /// Les dossiers et l'option OCR d'un index déjà présent : au premier
    /// lancement, l'application reprend l'index du CLI au lieu de le
    /// reconstruire.
    pub fn existing_index(index_dir: &Path) -> Option<(Vec<PathBuf>, bool)> {
        DiskIndex::open(index_dir)
            .ok()
            .map(|disk| (disk.roots().to_vec(), disk.ocr()))
            .filter(|(roots, _)| !roots.is_empty())
    }

    /// (Ré)ouvre l'index selon `settings`. Un changement d'option OCR
    /// reconstruit l'index (l'appelant ne le fait que sur demande explicite) ;
    /// un dossier ajouté est parcouru, un dossier retiré perd ses documents
    /// (jalon 18), sans reconstruction.
    pub fn configure(&self, settings: &Settings) {
        self.shutdown();
        *lock(&self.config) = settings.clone();
        *lock(&self.last) = [Vec::new(), Vec::new()];
        *lock(&self.names) = Arc::new(RwLock::new(None));
        *lock(&self.walked) = None;
        // Aucun dossier : aucun index ouvert en écriture (une passe sans
        // racine retirerait tous les documents).
        let backend = if settings.roots.is_empty() {
            self.shared.set(Phase::NoFolder, None, None, settings.ocr, &[]);
            Backend::None
        } else {
            self.open(&settings.roots, settings)
        };
        *lock(&self.backend) = backend;
    }

    fn open(&self, roots: &[PathBuf], settings: &Settings) -> Backend {
        let roots: Vec<PathBuf> = roots.iter().map(|r| normalize_root(r)).collect();
        if !roots.iter().any(|r| r.is_dir()) {
            let why = format!(
                "dossier introuvable : {}",
                roots
                    .iter()
                    .map(|r| r.display().to_string())
                    .collect::<Vec<_>>()
                    .join(", ")
            );
            return self.read_only_or_error(why, settings, false);
        }
        if let Err(why) = indexfiles_core::store::check_roots(&roots) {
            return self.read_only_or_error(why, settings, false);
        }
        // L'OCR est préparé avant d'ouvrir l'index : sans Tesseract, un index
        // avec OCR serait réconcilié sans lui (images retirées). On reste
        // alors en lecture seule.
        let engine = if settings.ocr {
            let found = ocr::locate(settings.tesseract.as_deref()).ok_or(ocr::OcrError::NotFound);
            match found.and_then(|exe| Ocr::new(exe, Some(self.index_dir().join("ocr-cache")))) {
                Ok(engine) => {
                    *lock(&self.ocr_languages) = Some(engine.languages().to_string());
                    Some(engine)
                }
                Err(e) => return self.read_only_or_error(format!("OCR indisponible : {e}"), settings, false),
            }
        } else {
            *lock(&self.ocr_languages) = None;
            None
        };
        let index = match Index::open_roots(&self.index_dir(), &roots, settings.ocr) {
            Ok(index) => Arc::new(index),
            Err(StoreError::Locked(_)) => {
                return self.read_only_or_error(
                    "un autre indexeur (« indexfiles watch » ?) tient l'index : recherche seule".into(),
                    settings,
                    true,
                );
            }
            Err(e) => return self.read_only_or_error(e.to_string(), settings, false),
        };
        let message = match index.rebuild_reason() {
            Some(Rebuild::OcrChanged) => Some("option OCR changée : reconstruction".into()),
            Some(Rebuild::ExtractionChanged { .. }) => {
                Some("lecture des fichiers améliorée : reconstruction de l'index".into())
            }
            Some(Rebuild::Unreadable(why)) => Some(format!("index illisible ({why}) : reconstruction")),
            Some(Rebuild::Obsolete(why)) => {
                Some(format!("index d'une version précédente ({why}) : reconstruction"))
            }
            Some(Rebuild::Requested) | None => None,
        };
        let stop = Arc::new(AtomicBool::new(false));
        let mut options = BuildOptions::default();
        options.excludes.extend(settings.excludes.iter().cloned());
        options.ocr = engine;
        options.cancel = Some(stop.clone());
        // Le thread d'indexation est en arrière-plan : ses threads d'extraction
        // aussi (jalon 7).
        options.background = true;
        let names = lock(&self.names).clone();
        let thread = spawn_watch(
            index.clone(),
            options,
            stop.clone(),
            self.shared.clone(),
            names,
            message,
        );
        Backend::Writer { index, stop, thread }
    }

    /// Repli : chercher dans l'index existant, s'il y en a un.
    fn read_only_or_error(&self, why: String, settings: &Settings, locked: bool) -> Backend {
        match DiskIndex::open(&self.index_dir()) {
            Ok(disk) => {
                if disk.ocr() && lock(&self.ocr_languages).is_none() {
                    // Pour relire le cache OCR des extraits : les langues font
                    // partie de la clé. Sans Tesseract, « fra+eng » (le cas
                    // habituel) ; une autre valeur donnera des extraits absents.
                    let languages = ocr::locate(settings.tesseract.as_deref())
                        .and_then(|exe| Ocr::new(exe, None).ok())
                        .map_or_else(|| "fra+eng".to_string(), |o| o.languages().to_string());
                    *lock(&self.ocr_languages) = Some(languages);
                }
                let disk = Arc::new(disk);
                // Le catalogue des noms, parcouru une fois (pas de watcher ici).
                spawn_scan(lock(&self.names).clone(), disk.roots().to_vec(), self.excludes());
                self.shared
                    .set(Phase::ReadOnly, Some(why), Some(&disk), disk.ocr(), disk.roots());
                Backend::ReadOnly {
                    manifest: manifest_time(&self.index_dir()),
                    locked,
                    disk,
                }
            }
            Err(e) => {
                let why = match e {
                    StoreError::NotFound(_) => why,
                    e => format!("{why} ; index illisible : {e}"),
                };
                self.shared
                    .set(Phase::Error, Some(why), None, settings.ocr, &settings.roots);
                Backend::None
            }
        }
    }

    /// Arrête la surveillance et libère le verrou de l'index. Une longue
    /// passe est interrompue entre deux fichiers ; au-delà de quelques
    /// secondes (un gros PDF, une image passée à l'OCR), on n'attend plus :
    /// le thread finira seul, et l'index reste cohérent quoi qu'il arrive.
    pub fn shutdown(&self) {
        let backend = std::mem::replace(&mut *lock(&self.backend), Backend::None);
        if let Backend::Writer { stop, thread, index } = backend {
            stop.store(true, Ordering::SeqCst);
            drop(index);
            if let Some(thread) = thread {
                let deadline = Instant::now() + STOP_TIMEOUT;
                while !thread.is_finished() && Instant::now() < deadline {
                    std::thread::sleep(Duration::from_millis(20));
                }
                if thread.is_finished() {
                    let _ = thread.join();
                }
            }
        }
    }

    /// L'instantané courant ; en lecture seule, relu si le `MANIFEST` a changé.
    fn snapshot(&self) -> Option<Arc<DiskIndex>> {
        let mut backend = lock(&self.backend);
        match &mut *backend {
            Backend::None => None,
            Backend::Writer { index, .. } => Some(index.snapshot()),
            Backend::ReadOnly { disk, manifest, .. } => {
                let now = manifest_time(&self.index_dir());
                if now != *manifest
                    && let Ok(fresh) = DiskIndex::open(&self.index_dir())
                {
                    *disk = Arc::new(fresh);
                    *manifest = now;
                }
                Some(disk.clone())
            }
        }
    }

    /// En lecture seule parce qu'un autre programme écrivait : réessaie de
    /// prendre la main (appelé quand la fenêtre s'ouvre).
    pub fn retry_writer(&self) {
        let locked = matches!(*lock(&self.backend), Backend::ReadOnly { locked: true, .. });
        if locked {
            let settings = lock(&self.config).clone();
            self.configure(&settings);
        }
    }

    pub fn status(&self) -> Status {
        let (phase, message) = lock(&self.shared.phase).clone();
        let snapshot = self.snapshot();
        let roots = self.roots();
        let config = lock(&self.config);
        Status {
            phase,
            roots: roots.iter().map(|r| r.display().to_string()).collect(),
            docs: snapshot.as_ref().map_or(0, |s| s.doc_count()),
            generation: snapshot.as_ref().map_or(0, |s| s.generation()),
            ocr: snapshot.as_ref().map_or(config.ocr, |s| s.ocr()),
            message,
        }
    }

    /// Recherche de la fenêtre de recherche, dans tout l'index.
    pub fn search(&self, seq: u64, query: &str) -> SearchResponse {
        self.search_in(Slot::Search, seq, query, None, None)
    }

    /// Recherche de la fenêtre `slot`, limitée au dossier `scope` (et ses
    /// sous-dossiers) s'il est donné. `scope` a la casse du disque (voir
    /// [`disk_path`]). Les deux fenêtres reçoivent aussi les fichiers et
    /// dossiers dont le **nom** contient les mots (jalon 10 pour l'explorateur,
    /// jalon 17 pour la fenêtre de recherche), qu'ils soient indexés ou non.
    ///
    /// `shown` : le dossier affiché par l'explorateur quand il est **hors** de
    /// l'index (`scope` vaut alors `None`) ; ses noms sont cherchés par un
    /// parcours borné du disque.
    pub fn search_in(
        &self,
        slot: Slot,
        seq: u64,
        query: &str,
        scope: Option<&Path>,
        shown: Option<&Path>,
    ) -> SearchResponse {
        let mut response = SearchResponse {
            seq,
            hits: Vec::new(),
            total: 0,
            names: Vec::new(),
            names_total: 0,
            names_partial: false,
            corrections: Vec::new(),
            only_stopwords: false,
            micros: 0,
            error: None,
        };
        let query = query.trim();
        if query.is_empty() {
            return response;
        }
        let Some(snapshot) = self.snapshot() else {
            response.error = Some("aucun index : choisis d'abord un dossier".into());
            return response;
        };
        let start = Instant::now();
        // Les racines de l'indexeur : celles du dernier instantané restent les
        // anciennes jusqu'à la première validation après un changement.
        let roots = self.roots();
        let limit = match slot {
            Slot::Explorer => MAX_NAMES,
            Slot::Search => MAX_NAMES_SEARCH,
        };
        let shown = shown.filter(|_| scope.is_none());
        let slot_names = lock(&self.names).clone();
        if let Some(dir) = shown {
            // Un dossier hors de l'index : ses noms, par un parcours borné.
            let walked = self.walked(dir);
            let (found, total) = walked.search(query, None, limit);
            response.names_total = total;
            response.names_partial = !walked.is_complete();
            response.names = found.iter().map(|n| named_view(n, dir)).collect();
        } else if let Some(catalog) = &*read(&slot_names) {
            let (found, total) = catalog.search(query, scope, limit);
            response.names_total = total;
            response.names_partial = !catalog.is_complete();
            response.names = found
                .iter()
                .map(|n| named_view(n, owning(&roots, &n.path)))
                .collect();
        } else {
            // Catalogue pas encore prêt : les noms des documents de l'index.
            let (docs, total) = names::by_name(&*snapshot, query, scope, limit);
            response.names_total = total;
            response.names_partial = true;
            response.names = docs
                .into_iter()
                .map(|doc| HitView {
                    doc: u32::MAX,
                    ..hit_view(&snapshot, &roots, doc, 0.0, None)
                })
                .collect();
        }
        match search_top_in(&*snapshot, query, MAX_HITS, scope) {
            Ok(outcome) => {
                response.total = outcome.total;
                response.only_stopwords = outcome.only_stopwords;
                response.corrections = outcome
                    .corrections
                    .into_iter()
                    .map(|c| CorrectionView {
                        word: c.word,
                        suggestions: c.suggestions,
                    })
                    .collect();
                response.hits = outcome
                    .hits
                    .iter()
                    .map(|hit| hit_view(&snapshot, &roots, hit.doc, hit.score, hit.location))
                    .collect();
            }
            Err(e) => response.error = Some(e.to_string()),
        }
        response.micros = u64::try_from(start.elapsed().as_micros()).unwrap_or(u64::MAX);
        remember(
            &mut lock(&self.last)[slot as usize],
            LastSearch {
                seq,
                query: query.to_string(),
                snapshot,
            },
        );
        response
    }

    /// Les extraits des documents `docs` de la recherche `seq`. Vide si elle
    /// n'est plus parmi les [`RECENT_SEARCHES`] dernières terminées
    /// (l'interface ne les afficherait plus).
    pub fn snippets(&self, seq: u64, docs: &[u32]) -> Vec<SnippetView> {
        self.snippets_in(Slot::Search, seq, docs)
    }

    /// Comme [`Engine::snippets`], pour la dernière recherche de la fenêtre `slot`.
    pub fn snippets_in(&self, slot: Slot, seq: u64, docs: &[u32]) -> Vec<SnippetView> {
        let (query, snapshot) = match lock(&self.last)[slot as usize]
            .iter()
            .find(|last| last.seq == seq)
        {
            Some(last) => (last.query.clone(), last.snapshot.clone()),
            None => return Vec::new(),
        };
        let docs: Vec<u32> = docs
            .iter()
            .copied()
            .filter(|&d| d < snapshot.doc_count())
            .collect();
        let ranges = match snippet::sorted_highlights(&*snapshot, &query, &docs) {
            Ok(ranges) => ranges,
            Err(_) => return Vec::new(),
        };
        let reader = lock(&self.ocr_languages)
            .clone()
            .filter(|_| snapshot.ocr())
            .map(|languages| Ocr::cache_reader(self.index_dir().join("ocr-cache"), languages));
        let options = ExtractOptions {
            ocr: reader.as_ref(),
            ..ExtractOptions::default()
        };
        docs.iter()
            .zip(ranges)
            .map(|(&doc, ranges)| {
                let result = if ranges.is_empty() {
                    Err(SnippetError::NoMatch)
                } else {
                    self.load(&snapshot, doc, &options)
                        .and_then(|t| t.snippet(&ranges).ok_or(SnippetError::NoMatch))
                };
                match result {
                    Ok(s) => SnippetView {
                        doc,
                        fragments: s.fragments.into_iter().map(fragment_view).collect(),
                        cut_before: s.cut_before,
                        cut_after: s.cut_after,
                        note: None,
                    },
                    Err(e) => SnippetView {
                        doc,
                        fragments: Vec::new(),
                        cut_before: false,
                        cut_after: false,
                        note: match e {
                            SnippetError::NoMatch => None,
                            e => Some(e.to_string()),
                        },
                    },
                }
            })
            .collect()
    }

    fn load(
        &self,
        snapshot: &DiskIndex,
        doc: u32,
        options: &ExtractOptions<'_>,
    ) -> Result<Arc<Tokenized>, SnippetError> {
        let meta = snapshot.doc(doc);
        let cached = lock(&self.cache).get(&meta.path, meta.stamp);
        if let Some(cached) = cached {
            // Le fichier a pu changer depuis (le watcher n'est pas encore passé).
            let current = std::fs::metadata(&meta.path).map(|m| FileStamp::from_metadata(&m));
            if current.ok() == Some(meta.stamp) {
                return Ok(cached);
            }
            return Err(SnippetError::Changed);
        }
        let loaded = Arc::new(snippet::load(meta, options)?);
        lock(&self.cache).put(meta.path.clone(), meta.stamp, loaded.clone());
        Ok(loaded)
    }

    /// Vrai si `path` est un document de l'index courant.
    pub fn is_indexed(&self, path: &Path) -> bool {
        self.snapshot().is_some_and(|s| s.docs().any(|d| d.path == path))
    }

    /// Vrai si la fenêtre de recherche peut ouvrir `path` : un document de
    /// l'index, ou (jalon 17) un fichier ou dossier du catalogue des noms,
    /// donc sous le dossier indexé. On n'ouvre rien d'autre depuis elle.
    pub fn is_known(&self, path: &Path) -> bool {
        let slot = lock(&self.names).clone();
        let in_catalog = read(&slot).as_ref().is_some_and(|c| c.contains(path));
        in_catalog || self.is_indexed(path)
    }

    /// Le parcours (borné) de `dir`, dossier hors de l'index, gardé
    /// [`WALK_KEEP`] : la frappe suivante ne relit pas le disque.
    fn walked(&self, dir: &Path) -> Arc<Catalog> {
        let mut walked = lock(&self.walked);
        if let Some((path, at, catalog)) = &*walked
            && path == dir
            && at.elapsed() < WALK_KEEP
        {
            return catalog.clone();
        }
        let catalog = Arc::new(Catalog::scan(dir, &self.excludes(), WALK_LIMITS));
        *walked = Some((dir.to_path_buf(), Instant::now(), catalog.clone()));
        catalog
    }

    /// Ce que l'index sait des fichiers du dossier `dir` (casse du disque),
    /// pour l'explorateur.
    pub fn coverage(&self, dir: &Path) -> Coverage {
        let snapshot = self.snapshot();
        Coverage::new(snapshot.as_deref(), dir, &self.excludes())
    }

    /// Les motifs d'exclusion de l'indexation : ceux par défaut, plus ceux
    /// des réglages.
    pub fn excludes(&self) -> Vec<String> {
        let mut excludes = BuildOptions::default().excludes;
        excludes.extend(lock(&self.config).excludes.iter().cloned());
        excludes
    }

    /// Les dossiers indexés (jalon 18) : ceux de l'indexeur ouvert (ses
    /// réglages, même avant la première validation), sinon ceux de l'index
    /// relu, sinon ceux des réglages.
    pub fn roots(&self) -> Vec<PathBuf> {
        let from_backend = match &*lock(&self.backend) {
            Backend::Writer { index, .. } => Some(index.roots().to_vec()),
            Backend::ReadOnly { disk, .. } => Some(disk.roots().to_vec()),
            Backend::None => None,
        };
        from_backend.unwrap_or_else(|| lock(&self.config).roots.clone())
    }

    /// Le dossier de l'index.
    pub fn index_dir(&self) -> PathBuf {
        read(&self.index_dir).clone()
    }

    /// Déplace l'index vers `to` (jalon 18) : l'indexation est arrêtée, l'index
    /// copié, vérifié, puis retiré de l'ancien emplacement
    /// ([`indexfiles_core::store::location::move_index`]) ; enfin l'index est
    /// rouvert, à son nouvel emplacement si tout s'est bien passé, sinon à
    /// l'ancien.
    pub fn move_index(
        &self,
        data: &Path,
        to: &Path,
    ) -> Result<indexfiles_core::store::location::Moved, String> {
        self.shutdown();
        let from = self.index_dir();
        let result = indexfiles_core::store::location::move_index(data, &from, to).map_err(|e| e.to_string());
        if let Ok(moved) = &result {
            *write(&self.index_dir) = moved.to.clone();
        }
        let settings = lock(&self.config).clone();
        self.configure(&settings);
        result
    }

    /// Le dossier indexé qui contient `path`, s'il y en a un.
    pub fn root_of(&self, path: &Path) -> Option<PathBuf> {
        indexfiles_core::store::root_of(&self.roots(), path).map(Path::to_path_buf)
    }

    /// Le texte de `path` pour l'aperçu de l'explorateur : extraction
    /// ordinaire, sans lancer l'OCR (seul son cache est relu, si l'index l'a).
    pub fn extract_for_preview(&self, path: &Path, max_bytes: u64) -> Result<Extracted, ExtractError> {
        let ocr = self.snapshot().is_some_and(|s| s.ocr());
        let reader = lock(&self.ocr_languages)
            .clone()
            .filter(|_| ocr)
            .map(|languages| Ocr::cache_reader(self.index_dir().join("ocr-cache"), languages));
        let options = ExtractOptions {
            ocr: reader.as_ref(),
            max_bytes,
        };
        indexfiles_core::extract::extract_file(path, &options)
    }
}

/// La fenêtre qui cherche : chacune garde sa dernière recherche (et ses
/// extraits).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Slot {
    Search = 0,
    Explorer = 1,
}

/// Le chemin absolu avec la casse réelle du disque, comme les chemins de
/// l'index (`c:\cours` → `C:\Cours`). Les noms introuvables restent tels
/// quels.
pub fn disk_path(path: &Path) -> PathBuf {
    let Ok(path) = std::path::absolute(path) else {
        return path.to_path_buf();
    };
    let drive = path.ancestors().last().unwrap_or(&path).to_path_buf();
    indexfiles_core::walk::disk_case(&drive, &path)
}

impl Drop for Engine {
    fn drop(&mut self) {
        self.shutdown();
    }
}

fn fragment_view(f: Fragment) -> FragmentView {
    FragmentView {
        text: f.text,
        hl: f.highlight,
    }
}

/// Lecture d'un verrou, même après la panique d'un écrivain.
fn read<T>(l: &RwLock<T>) -> std::sync::RwLockReadGuard<'_, T> {
    l.read().unwrap_or_else(|e| e.into_inner())
}

fn write<T>(l: &RwLock<T>) -> std::sync::RwLockWriteGuard<'_, T> {
    l.write().unwrap_or_else(|e| e.into_inner())
}

/// Un fichier ou dossier trouvé par son nom ; `folder` relatif à `base` (le
/// dossier indexé, ou le dossier affiché). Pas de document : `doc` vaut
/// `u32::MAX` (pas d'extrait).
fn named_view(named: &Named, base: &Path) -> HitView {
    let path = &named.path;
    HitView {
        doc: u32::MAX,
        path: path.display().to_string(),
        name: path
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default(),
        folder: path
            .parent()
            .and_then(|p| p.strip_prefix(base).ok())
            .map(|p| p.display().to_string())
            .unwrap_or_default(),
        ext: if named.is_dir {
            String::new()
        } else {
            path.extension()
                .map(|e| e.to_string_lossy().to_lowercase())
                .unwrap_or_default()
        },
        location: None,
        page: None,
        line: None,
        score: 0.0,
        is_dir: named.is_dir,
    }
}

/// Parcourt les dossiers indexés dans un thread en arrière-plan, puis remplit
/// `slot` (lecture seule : pas de watcher pour le tenir à jour).
fn spawn_scan(slot: NameSlot, roots: Vec<PathBuf>, excludes: Vec<String>) {
    let _ = std::thread::Builder::new()
        .name("indexfiles-names".into())
        .spawn(move || {
            let _ = watch::background_thread();
            let catalog = Catalog::scan_roots(&roots, &excludes, ScanLimits::default());
            *write(&slot) = Some(catalog);
        });
}

/// Ce à quoi le dossier d'un résultat est relatif (jalon 18) : le dossier
/// indexé qui le contient ; avec plusieurs dossiers, son parent, pour que le
/// nom du dossier indexé reste visible (« Cours\Maths », « Projets\x »).
fn owning<'r>(roots: &'r [PathBuf], path: &Path) -> &'r Path {
    match indexfiles_core::store::root_of(roots, path) {
        Some(root) if roots.len() > 1 => root.parent().unwrap_or(root),
        Some(root) => root,
        None => Path::new(""),
    }
}

fn hit_view(
    snapshot: &DiskIndex,
    roots: &[PathBuf],
    doc: u32,
    score: f64,
    location: Option<Location>,
) -> HitView {
    let path = &snapshot.doc(doc).path;
    let folder = path
        .parent()
        .and_then(|p| p.strip_prefix(owning(roots, path)).ok())
        .map(|p| p.display().to_string())
        .unwrap_or_default();
    HitView {
        doc,
        path: path.display().to_string(),
        name: path
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default(),
        folder,
        ext: path
            .extension()
            .map(|e| e.to_string_lossy().to_lowercase())
            .unwrap_or_default(),
        location: location.map(|l| l.to_string()),
        page: match location {
            Some(Location::Page(n)) => Some(n),
            _ => None,
        },
        line: match location {
            Some(Location::Line(n)) => Some(n),
            _ => None,
        },
        score,
        is_dir: false,
    }
}

/// Chemin absolu, avec la casse réelle du disque (comme le CLI : `c:\cours`
/// et `C:\Cours` désignent le même index). Un dossier introuvable (disque
/// débranché, jalon 18) reste tel quel : la passe le saute, sans toucher à
/// ses documents.
fn normalize_root(root: &Path) -> PathBuf {
    disk_path(root)
}

fn manifest_time(index_dir: &Path) -> Option<SystemTime> {
    std::fs::metadata(index_dir.join("MANIFEST"))
        .and_then(|m| m.modified())
        .ok()
}

/// Le thread de surveillance, en arrière-plan (priorité CPU et disque basses
/// pour lui seul : l'interface garde la priorité normale).
fn spawn_watch(
    index: Arc<Index>,
    options: BuildOptions,
    stop: Arc<AtomicBool>,
    shared: Arc<Shared>,
    names: NameSlot,
    first_message: Option<String>,
) -> Option<JoinHandle<()>> {
    std::thread::Builder::new()
        .name("indexfiles-watch".into())
        .spawn(move || {
            let _ = watch::background_thread();
            let ocr = options.ocr.is_some();
            let roots = index.roots().to_vec();
            // Jalon 17 : le catalogue des noms, avant la première passe (quelques
            // secondes au plus ; la passe relira les mêmes dossiers, déjà en cache
            // chez Windows). Ensuite, le watcher le tient à jour (`Synced`).
            let excludes = options.excludes.clone();
            *write(&names) = Some(Catalog::scan_roots(&roots, &excludes, ScanLimits::default()));
            // Jalon 21 : écrit sur le disque tout de suite, puis regroupé.
            let saver = NameSaver::start(names.clone(), index.dir().to_path_buf());
            saver.changed();
            let message = first_message.or_else(|| Some("indexation en cours…".into()));
            shared.set(Phase::Indexing, message, Some(&index.snapshot()), ocr, &roots);
            let mut on_event = |event: WatchEvent| {
                if let WatchEvent::Synced { rescan, paths, .. } = &event {
                    // Le disque est lu hors du verrou ; la recherche n'attend que
                    // l'application des changements (quelques millisecondes).
                    if *rescan {
                        let fresh = Catalog::scan_roots(&roots, &excludes, ScanLimits::default());
                        *write(&names) = Some(fresh);
                        saver.changed();
                    } else if !paths.is_empty() {
                        let patch = Catalog::collect(&roots, &excludes, paths);
                        if let Some(catalog) = &mut *write(&names) {
                            catalog.apply(patch);
                        }
                        saver.changed();
                    }
                }
                let message = describe(&event).or_else(|| lock(&shared.phase).1.clone());
                let phase = match event {
                    WatchEvent::Started(report) if report.interrupted => return,
                    WatchEvent::Error(_) => lock(&shared.phase).0,
                    _ => Phase::Watching,
                };
                let snapshot = index.snapshot();
                shared.set(phase, message, Some(&snapshot), ocr, &roots);
                // Jalon 9 : le rang des chemins (classement des égalités de score) est
                // calculé ici, en arrière-plan, plutôt qu'à la première recherche à
                // plus de 1 000 résultats. Une fois par instantané (31 ms pour 65 000
                // documents) ; les appels suivants ne coûtent rien.
                let _ = snapshot.path_ranks();
            };
            let result = watch::run(
                index.clone(),
                &options,
                &WatchOptions::default(),
                &stop,
                &mut on_event,
            );
            // Dernière écriture (si quelque chose a changé depuis la précédente),
            // dans le délai d'arrêt laissé à ce thread.
            saver.finish();
            if let Err(e) = result
                && !stop.load(Ordering::SeqCst)
            {
                shared.set(
                    Phase::Error,
                    Some(format!("l'index n'est plus tenu à jour : {e}")),
                    Some(&index.snapshot()),
                    ocr,
                    &roots,
                );
            }
        })
        .ok()
}

/// Le numéro du dernier [`NameSaver`] lancé, par dossier d'index : un ancien (index rouvert avec
/// d'autres dossiers, thread arrêté en retard) n'écrit plus par-dessus le
/// catalogue du nouveau.
static NAME_SAVERS: Mutex<Vec<(PathBuf, u64)>> = Mutex::new(Vec::new());

/// Le numéro du [`NameSaver`] courant pour `index_dir` ; `next` en lance un nouveau.
fn name_saver_epoch(index_dir: &Path, next: bool) -> u64 {
    let mut savers = lock(&NAME_SAVERS);
    let at = match savers.iter().position(|(dir, _)| dir == index_dir) {
        Some(at) => at,
        None => {
            savers.push((index_dir.to_path_buf(), 0));
            savers.len() - 1
        }
    };
    savers[at].1 += u64::from(next);
    savers[at].1
}

/// Jalon 21 : écrit le catalogue des noms sur le disque (`noms.ixn`, dans le
/// dossier d'index), pour que Norl-Launc le lise. Un thread à priorité basse ;
/// les changements sont regroupés (au plus une écriture par
/// [`NAMES_SAVE_EVERY`], plus une à l'arrêt). Le catalogue est encodé sous le
/// verrou en lecture (les recherches continuent), puis écrit hors du verrou.
struct NameSaver {
    shared: Arc<SaverState>,
    thread: Option<JoinHandle<()>>,
}

struct SaverState {
    /// (changé depuis la dernière écriture, arrêt demandé)
    flags: Mutex<(bool, bool)>,
    wake: Condvar,
}

impl NameSaver {
    fn start(slot: NameSlot, index_dir: PathBuf) -> NameSaver {
        let epoch = name_saver_epoch(&index_dir, true);
        let shared = Arc::new(SaverState {
            flags: Mutex::new((false, false)),
            wake: Condvar::new(),
        });
        let state = shared.clone();
        let thread = std::thread::Builder::new()
            .name("indexfiles-noms".into())
            .spawn(move || {
                let _ = watch::background_thread();
                let mut last: Option<Instant> = None;
                loop {
                    let mut flags = lock(&state.flags);
                    while !flags.0 && !flags.1 {
                        flags = state.wake.wait(flags).unwrap_or_else(|e| e.into_inner());
                    }
                    if !flags.0 {
                        break;
                    }
                    // Regroupement : pas plus d'une écriture par minute, sauf à l'arrêt.
                    if let Some(due) = last.map(|t| t + NAMES_SAVE_EVERY) {
                        while !flags.1 && Instant::now() < due {
                            let wait = due.saturating_duration_since(Instant::now());
                            flags = state
                                .wake
                                .wait_timeout(flags, wait)
                                .unwrap_or_else(|e| e.into_inner())
                                .0;
                        }
                    }
                    flags.0 = false;
                    drop(flags);
                    if name_saver_epoch(&index_dir, false) != epoch {
                        break;
                    }
                    save_names(&slot, &index_dir);
                    last = Some(Instant::now());
                }
            })
            .ok();
        NameSaver { shared, thread }
    }

    /// Le catalogue a changé : à écrire.
    fn changed(&self) {
        lock(&self.shared.flags).0 = true;
        self.shared.wake.notify_one();
    }

    /// Écrit ce qui reste à écrire, puis arrête le thread.
    fn finish(mut self) {
        lock(&self.shared.flags).1 = true;
        self.shared.wake.notify_one();
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

fn save_names(slot: &NameSlot, index_dir: &Path) {
    let started = Instant::now();
    let image = match &*read(slot) {
        Some(catalog) => catalog.image(),
        None => return,
    };
    let encoded = started.elapsed();
    match image.and_then(|image| image.save(index_dir).map(|saved| (image, saved))) {
        Ok((image, saved)) => {
            // Jalon 23 : l'image écrite devient la base du catalogue en
            // mémoire (forme compacte) ; les changements arrivés pendant
            // l'écriture sont rejoués par-dessus.
            let rebased = write(slot).as_mut().is_some_and(|catalog| catalog.rebase(&image));
            crate::trace(format_args!(
                "catalogue des noms écrit : {} entrées, {} octets, génération {}, {:?} sous le verrou, {:?} en tout{}",
                saved.entries,
                saved.bytes,
                saved.generation,
                encoded,
                started.elapsed(),
                if rebased { ", base remplacée" } else { "" }
            ))
        }
        // Rien de visible : la recherche de l'application n'en dépend pas, et
        // la prochaine écriture réessaiera.
        Err(e) => crate::trace(format_args!("catalogue des noms non écrit : {e}")),
    }
}

/// Une phrase pour la barre d'état.
fn describe(event: &WatchEvent) -> Option<String> {
    match event {
        WatchEvent::Started(report) => Some(format!(
            "à jour : {} ajouté(s), {} modifié(s), {} supprimé(s)",
            report.added, report.modified, report.removed
        )),
        WatchEvent::Synced { report, .. } if report.changed() => Some(format!(
            "mis à jour : +{} ~{} -{}",
            report.added, report.modified, report.removed
        )),
        WatchEvent::Synced { .. } | WatchEvent::OcrPurged(_) => None,
        WatchEvent::Merged(report) => Some(format!("{} segments fusionnés", report.inputs)),
        WatchEvent::Error(why) => Some(why.clone()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn corpus() -> PathBuf {
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures/corpus")
    }

    /// Une copie de `corpus/notes` et un dossier d'index, à part.
    fn workspace(name: &str) -> (PathBuf, PathBuf) {
        let base = std::env::temp_dir()
            .join("indexfiles-app-tests")
            .join("engine")
            .join(name);
        let _ = std::fs::remove_dir_all(&base);
        let work = base.join("notes");
        std::fs::create_dir_all(&work).unwrap();
        for entry in std::fs::read_dir(corpus().join("notes")).unwrap() {
            let entry = entry.unwrap();
            std::fs::copy(entry.path(), work.join(entry.file_name())).unwrap();
        }
        (work, base.join("index"))
    }

    fn engine(index_dir: &Path) -> (Engine, Arc<Mutex<Vec<Phase>>>) {
        let phases = Arc::new(Mutex::new(Vec::new()));
        let seen = phases.clone();
        let notify: Notify = Arc::new(move |s: &Status| lock(&seen).push(s.phase));
        (Engine::new(index_dir.to_path_buf(), notify), phases)
    }

    fn settings(root: &Path) -> Settings {
        Settings {
            roots: vec![root.to_path_buf()],
            ..Settings::default()
        }
    }

    fn wait_for(what: &str, mut condition: impl FnMut() -> bool) {
        let deadline = Instant::now() + Duration::from_secs(30);
        while !condition() {
            assert!(Instant::now() < deadline, "délai dépassé : {what}");
            std::thread::sleep(Duration::from_millis(50));
        }
    }

    #[test]
    fn sans_dossier() {
        let (_, dir) = workspace("sans-dossier");
        let (engine, phases) = engine(&dir);
        engine.configure(&Settings::default());
        assert_eq!(engine.status().phase, Phase::NoFolder);
        assert_eq!(lock(&phases).last(), Some(&Phase::NoFolder));
        let r = engine.search(1, "pythagore");
        assert!(r.hits.is_empty() && r.error.is_some());
        assert!(
            engine.search(2, "   ").error.is_none(),
            "requête vide : pas d'erreur"
        );
    }

    #[test]
    fn recherche_extraits_et_ouverture() {
        let (work, dir) = workspace("recherche");
        let (engine, phases) = engine(&dir);
        engine.configure(&settings(&work));
        wait_for("indexation", || engine.status().phase == Phase::Watching);
        assert_eq!(lock(&phases).first(), Some(&Phase::Indexing));

        let r = engine.search(7, "pythagore");
        assert_eq!(r.seq, 7);
        assert_eq!(r.total, 1);
        let hit = &r.hits[0];
        assert_eq!(
            (hit.name.as_str(), hit.ext.as_str()),
            ("ancien_windows1252.txt", "txt")
        );
        assert_eq!(hit.location.as_deref(), Some("ligne 2"));
        assert_eq!(hit.folder, "");

        let s = engine.snippets(7, &[hit.doc]);
        assert_eq!(s.len(), 1);
        let marked: Vec<&str> = s[0]
            .fragments
            .iter()
            .filter(|f| f.hl)
            .map(|f| f.text.as_str())
            .collect();
        assert_eq!(marked, vec!["Pythagore"]);
        assert!(s[0].note.is_none());
        // Deuxième fois : depuis le cache, même résultat.
        assert_eq!(
            engine.snippets(7, &[hit.doc])[0].fragments.len(),
            s[0].fragments.len()
        );
        // Les recherches tournent en parallèle : la plus récente (9) peut finir
        // avant une plus ancienne (8). Ses extraits restent disponibles.
        let newest = engine.search(9, "pythagore");
        engine.search(8, "riemann");
        assert_eq!(engine.snippets(9, &[newest.hits[0].doc]).len(), 1);
        // Seules les dernières sont gardées : la 7 finit par être oubliée.
        for seq in 10..10 + RECENT_SEARCHES as u64 {
            engine.search(seq, "riemann");
        }
        assert!(engine.snippets(7, &[hit.doc]).is_empty());
        // Une fenêtre rouverte recommence à 1 : son numéro remplace l'ancien.
        engine.search(1, "pythagore");
        assert_eq!(engine.snippets(1, &[hit.doc]).len(), 1);
        // Identifiant hors de l'instantané : ignoré, pas de panique.
        assert!(engine.snippets(8, &[9999]).is_empty());

        assert!(engine.is_indexed(Path::new(&hit.path)));
        assert!(!engine.is_indexed(&work.join("inconnu.txt")));
        assert!(!engine.is_indexed(Path::new(r"C:\Windows\notepad.exe")));
        engine.shutdown();
    }

    #[test]
    fn mise_a_jour_en_direct() {
        let (work, dir) = workspace("direct");
        let (engine, _) = engine(&dir);
        engine.configure(&settings(&work));
        wait_for("indexation", || engine.status().phase == Phase::Watching);
        std::fs::write(work.join("nouveau.txt"), "Le zébulon apparaît").unwrap();
        wait_for("nouveau fichier trouvé", || {
            engine.search(1, "zebulon").total == 1
        });
        std::fs::remove_file(work.join("nouveau.txt")).unwrap();
        wait_for("fichier supprimé retiré", || {
            engine.search(2, "zebulon").total == 0
        });
    }

    /// Jalon 21 : le catalogue des noms est écrit après le parcours, puis à
    /// l'arrêt (les changements entre les deux sont regroupés).
    #[test]
    fn catalogue_des_noms_sur_le_disque() {
        use indexfiles_core::store::catalog::{self, CatalogFile};
        let (work, dir) = workspace("noms-disque");
        let (engine, _) = engine(&dir);
        engine.configure(&settings(&work));
        wait_for("catalogue écrit", || CatalogFile::open(&dir).is_ok());
        let file = CatalogFile::open(&dir).unwrap();
        assert!(file.is_complete());
        assert_eq!(file.roots(), std::slice::from_ref(&work));
        let (hits, _) = file.search("ancien_windows", None, 5);
        assert_eq!(hits[0].path, work.join("ancien_windows1252.txt"));
        let first = file.generation();

        // Un fichier que l'index ne lit pas : seulement dans le catalogue.
        std::fs::write(work.join("zz-photo.jpg"), b"x").unwrap();
        wait_for("catalogue en mémoire à jour", || {
            !engine.search(3, "zz-photo").names.is_empty()
        });
        engine.shutdown();
        assert!(catalog::read_generation(&dir).unwrap() > first);
        let file = CatalogFile::open(&dir).unwrap();
        assert_eq!(file.search("zz-photo", None, 5).1, 1);
    }

    #[test]
    fn lecture_seule_puis_reprise_de_la_main() {
        let (work, dir) = workspace("verrou");
        let (first, _) = engine(&dir);
        first.configure(&settings(&work));
        wait_for("indexation", || first.status().phase == Phase::Watching);

        // Un deuxième écrivain (comme l'application pendant un `indexfiles
        // watch`) : recherche seule, mais recherche quand même.
        let (second, _) = engine(&dir);
        second.configure(&settings(&work));
        let status = second.status();
        assert_eq!(status.phase, Phase::ReadOnly);
        assert!(status.message.unwrap().contains("autre indexeur"));
        assert_eq!(second.search(1, "pythagore").total, 1);

        // Le premier écrit : le second relit le MANIFEST quand il change.
        std::fs::write(work.join("ajout.txt"), "Le théorème de Thalès").unwrap();
        wait_for("ajout vu par l'écrivain", || {
            first.search(1, "thales").total == 1
        });
        wait_for("ajout vu en lecture seule", || {
            second.search(2, "thales").total == 1
        });

        // Le premier s'arrête : le second reprend la main à l'ouverture de la
        // fenêtre.
        first.shutdown();
        second.retry_writer();
        wait_for("écrivain", || second.status().phase == Phase::Watching);
        assert_eq!(second.search(3, "thales").total, 1);
    }

    #[test]
    fn dossier_disparu_garde_l_index_cherchable() {
        let (work, dir) = workspace("disparu");
        let (engine, _) = engine(&dir);
        engine.configure(&settings(&work));
        wait_for("indexation", || engine.status().phase == Phase::Watching);
        engine.shutdown();
        let moved = work.with_file_name("ailleurs");
        std::fs::rename(&work, &moved).unwrap();
        engine.configure(&settings(&work));
        let status = engine.status();
        assert_eq!(status.phase, Phase::ReadOnly);
        assert!(status.message.unwrap().contains("introuvable"));
        assert_eq!(engine.search(1, "pythagore").total, 1);
    }

    /// Jalon 18 : deux dossiers dans le même index ; en retirer un ne
    /// reconstruit rien.
    #[test]
    fn deux_dossiers_indexes() {
        let (work, dir) = workspace("deux-dossiers");
        let second = work.with_file_name("projets");
        std::fs::create_dir_all(second.join("robot")).unwrap();
        std::fs::write(second.join("robot").join("plan.md"), "Le zygomorphe du robot\n").unwrap();
        let (engine, _) = engine(&dir);
        let both = Settings {
            roots: vec![work.clone(), second.clone()],
            ..Settings::default()
        };
        engine.configure(&both);
        wait_for("indexation", || engine.status().phase == Phase::Watching);
        assert_eq!(engine.status().roots.len(), 2);
        let r = engine.search(1, "zygomorphe");
        assert_eq!(r.total, 1);
        // Le dossier montre le nom du dossier indexé.
        assert_eq!(
            r.hits[0].folder,
            format!("projets{}robot", std::path::MAIN_SEPARATOR)
        );
        assert_eq!(engine.search(2, "pythagore").total, 1);
        assert_eq!(
            engine.root_of(&second.join("robot")),
            Some(normalize_root(&second))
        );
        // Le catalogue des noms couvre les deux dossiers.
        wait_for("catalogue", || !engine.search(3, "plan").names.is_empty());

        engine.configure(&settings(&work));
        wait_for("second dossier retiré", || {
            engine.status().phase == Phase::Watching && engine.search(4, "zygomorphe").total == 0
        });
        assert_eq!(engine.search(5, "pythagore").total, 1);
        assert_eq!(
            engine.status().roots,
            vec![normalize_root(&work).display().to_string()]
        );
    }

    /// Jalon 18 : l'index déplacé pendant que l'indexation tourne ; elle
    /// s'arrête, puis reprend au nouvel emplacement.
    #[test]
    fn deplacer_l_index() {
        let (work, dir) = workspace("deplacer");
        let data = dir.parent().unwrap().join("donnees");
        let from = indexfiles_core::store::location::index_dir_in(&data);
        let (engine, _) = engine(&from);
        engine.configure(&settings(&work));
        wait_for("indexation", || engine.status().phase == Phase::Watching);
        let to = dir.parent().unwrap().join("autre disque").join("index");
        let moved = engine.move_index(&data, &to).unwrap();
        assert_eq!(moved.leftover, None);
        assert_eq!(engine.index_dir(), to);
        assert_eq!(indexfiles_core::store::location::index_dir_in(&data), to);
        wait_for("reprise", || engine.status().phase == Phase::Watching);
        assert_eq!(engine.search(1, "pythagore").total, 1);
        assert!(!from.join("MANIFEST").exists());
        // Vers un dossier non vide : refusé, l'index reste où il est.
        assert!(engine.move_index(&data, &work).is_err());
        wait_for("reprise après refus", || {
            engine.status().phase == Phase::Watching
        });
        assert_eq!(engine.index_dir(), to);
    }

    #[test]
    fn premier_lancement_reprend_l_index_existant() {
        let (work, dir) = workspace("existant");
        assert_eq!(Engine::existing_index(&dir), None);
        let (engine, _) = engine(&dir);
        engine.configure(&settings(&work));
        wait_for("indexation", || engine.status().phase == Phase::Watching);
        engine.shutdown();
        let (roots, ocr) = Engine::existing_index(&dir).unwrap();
        assert_eq!(roots, vec![normalize_root(&work)]);
        assert!(!ocr);
    }
}
