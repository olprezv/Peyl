//! Réconciliation : mettre l'index en accord avec le disque (jalon 5).
//!
//! C'est le cœur de l'indexation incrémentale. On parcourt un dossier (tout
//! le dossier indexé, ou une partie seulement quand le watcher signale un
//! changement), et on compare chaque fichier à ce que l'index en sait :
//!
//! | sur le disque              | dans l'index           | action                        |
//! |----------------------------|------------------------|-------------------------------|
//! | même taille, même date     | indexé                 | rien (le fichier n'est pas lu) |
//! | taille ou date différente  | indexé                 | relu : nouvelle version       |
//! | présent                    | absent                 | lu : ajouté                   |
//! | absent                     | indexé                 | supprimé de l'index           |
//! | même taille, même date     | noté illisible         | rien (on ne réessaie pas)     |
//!
//! La taille et la date sont lues **avant** l'extraction : si le fichier
//! change pendant qu'on le lit, la date enregistrée est l'ancienne, et la
//! passe suivante le relira. L'inverse (date récente, contenu ancien) ferait
//! manquer la modification pour toujours.
//!
//! # Prudence avec les suppressions
//!
//! Un dossier qu'on n'a pas pu parcourir (accès refusé, disque débranché…)
//! n'est **pas** un dossier vide : les fichiers indexés qui s'y trouvent sont
//! gardés. Sans cette règle, une erreur passagère viderait l'index.
//!
//! # Mémoire bornée
//!
//! Les documents lus s'accumulent dans un index en mémoire. Dès qu'il
//! dépasse [`BuildOptions::memory_budget`], il est écrit en segment et
//! validé : la mémoire ne dépend pas de la taille du dossier, et une longue
//! première indexation interrompue (crash, arrêt) reprend là où elle en
//! était, puisque les fichiers déjà validés ont leur taille et leur date dans
//! l'index. Les petits segments ainsi créés sont ensuite fusionnés.
//!
//! En reconstruction complète ([`Index::rebuild`]), les segments sont écrits
//! au fil de l'eau mais validés **ensemble, à la fin** : jusque-là, les
//! recherches voient l'ancien index, entier.
//!
//! # Interruption
//!
//! [`BuildOptions::cancel`] arrête la passe entre deux fichiers. Ce qui n'a
//! pas été parcouru n'a pas été vu : rien n'est supprimé, et ce qui a été lu
//! est validé ([`SyncReport::interrupted`]). En reconstruction complète, rien
//! n'est validé : l'ancien index reste entier.
//!
//! Les fichiers déjà envoyés aux threads d'extraction mais pas encore commencés
//! ne sont pas lus (jalon 9 : la file en compte jusqu'à 64 par thread) : ils
//! reviennent « non lus », et leur version indexée, s'il y en a une, est gardée.
//! Seuls les fichiers en cours de lecture (un par thread) vont jusqu'au bout.

use std::collections::HashSet;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use crate::BuildOptions;
use crate::extract::{self, ExtractError, ExtractOptions, FileKind, ocr::Ocr, ocr::OcrStats};
use crate::index::{AnalyzedDoc, Analyzer, FileStamp, InMemoryIndex};
use crate::store::{Commit, Failure, Index, Staged, StoreError};
use crate::walk;

/// Bilan d'une réconciliation.
#[derive(Debug, Default, Clone)]
pub struct SyncReport {
    pub added: usize,
    pub modified: usize,
    pub removed: usize,
    /// Fichiers indexés et inchangés : ils n'ont pas été relus.
    pub unchanged: usize,
    /// Fichiers illisibles (dont ceux déjà notés, inchangés), avec la raison.
    pub failed: Vec<(PathBuf, String)>,
    /// Fichiers momentanément inaccessibles (ouverts par un autre programme,
    /// comme Word pendant un enregistrement) : leur version indexée est
    /// gardée, il faut réessayer plus tard.
    pub retry: Vec<PathBuf>,
    pub unsupported: usize,
    pub images_skipped: usize,
    pub pages_needing_ocr: usize,
    /// Nombre de validations (nouveaux manifestes).
    pub commits: usize,
    /// Génération de l'index après la passe.
    pub generation: u64,
    pub ocr: Option<OcrStats>,
    /// La passe a été interrompue ([`BuildOptions::cancel`]) avant la fin.
    pub interrupted: bool,
    /// Temps passé dans chaque phase (jalon 7 : mesure avant d'optimiser).
    pub timings: Timings,
}

/// Temps passé dans chaque phase d'une réconciliation, et volume lu.
///
/// Les phases sont chronométrées fichier par fichier ; leur somme est un peu
/// inférieure à la durée totale (le reste : comparaisons, suppressions).
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct Timings {
    /// Parcours des dossiers (énumération des fichiers).
    pub walk: Duration,
    /// Lecture de la taille et de la date de chaque fichier.
    pub stat: Duration,
    /// Lecture des octets et extraction du texte (PDF, DOCX…, OCR compris).
    /// Avec plusieurs threads d'extraction, c'est la somme de leurs temps :
    /// elle peut dépasser la durée totale.
    pub extract: Duration,
    /// Analyse : tokenisation, racinisation, positions de chaque terme.
    /// Faite par les threads d'extraction (jalon 8) : comme `extract`, c'est
    /// la somme de leurs temps.
    pub analyze: Duration,
    /// Ajout des documents analysés au lot en mémoire (vocabulaire,
    /// postings), sur le thread appelant, dans l'ordre du parcours.
    pub insert: Duration,
    /// Encodage, écriture et validation des segments.
    pub write: Duration,
    /// Attente des threads d'extraction par le thread appelant (un résultat qui
    /// tarde, ou une file de tâches pleine) : le temps où l'extraction et
    /// l'analyse, et non l'ajout au lot ou l'écriture, étaient le facteur
    /// limitant.
    pub wait: Duration,
    /// Temps où les threads d'extraction attendaient un fichier à lire (somme
    /// sur les threads, jalon 9) : ils avaient fini, et le thread appelant ne
    /// leur en donnait pas de nouveau.
    pub idle: Duration,
    /// Octets des fichiers extraits.
    pub bytes: u64,
}

impl Timings {
    pub fn absorb(&mut self, other: &Timings) {
        self.walk += other.walk;
        self.stat += other.stat;
        self.extract += other.extract;
        self.analyze += other.analyze;
        self.insert += other.insert;
        self.write += other.write;
        self.wait += other.wait;
        self.idle += other.idle;
        self.bytes += other.bytes;
    }
}

impl SyncReport {
    /// La passe a-t-elle changé le contenu de l'index ?
    pub fn changed(&self) -> bool {
        self.added + self.modified + self.removed > 0
    }

    /// Ajoute le bilan d'une autre passe (plusieurs chemins réconciliés à la suite).
    pub fn absorb(&mut self, other: SyncReport) {
        self.added += other.added;
        self.modified += other.modified;
        self.removed += other.removed;
        self.unchanged += other.unchanged;
        self.failed.extend(other.failed);
        self.retry.extend(other.retry);
        self.unsupported += other.unsupported;
        self.images_skipped += other.images_skipped;
        self.pages_needing_ocr += other.pages_needing_ocr;
        self.commits += other.commits;
        self.generation = self.generation.max(other.generation);
        self.interrupted |= other.interrupted;
        self.timings.absorb(&other.timings);
        if other.ocr.is_some() {
            self.ocr = other.ocr;
        }
    }
}

/// Met l'index en accord avec le contenu de `scope` (le dossier indexé ou
/// un chemin à l'intérieur : dossier, fichier, ou chemin qui n'existe plus).
pub fn sync(index: &Index, scope: &Path, options: &BuildOptions) -> Result<SyncReport, StoreError> {
    sync_paths(index, &[scope.to_path_buf()], options)
}

/// Comme [`sync`], pour plusieurs chemins à la fois : **une seule passe et
/// une seule validation**. Le watcher s'en sert pour une rafale de
/// changements (décompresser une archive de 2 000 fichiers ne doit pas
/// produire 2 000 manifestes et 2 000 segments d'un document).
pub fn sync_paths(
    index: &Index,
    scopes: &[PathBuf],
    options: &BuildOptions,
) -> Result<SyncReport, StoreError> {
    sync_scopes(index, scopes, options, false)
}

/// Réconcilie **tous** les dossiers indexés (jalon 18) : démarrage du
/// watcher, commande `index`, « tout reparcourir ». C'est aussi la seule passe
/// qui retire les documents et les échecs **hors de toutes les racines** (un
/// dossier retiré des réglages) : un lot du watcher ne voit que ses chemins.
///
/// Un dossier indexé introuvable (disque débranché) est sauté, noté dans
/// [`SyncReport::failed`], et ses documents sont gardés ; si **tous** le
/// sont, la passe échoue, comme avant le jalon 18.
pub fn sync_all(index: &Index, options: &BuildOptions) -> Result<SyncReport, StoreError> {
    sync_scopes(index, index.roots(), options, true)
}

fn sync_scopes(
    index: &Index,
    scopes: &[PathBuf],
    options: &BuildOptions,
    prune: bool,
) -> Result<SyncReport, StoreError> {
    let roots = index.roots();
    let mut report = SyncReport {
        generation: index.snapshot().generation(),
        ..SyncReport::default()
    };
    // Un dossier indexé introuvable n'est pas un dossier vide : on n'y touche
    // pas. Tous introuvables : une erreur (rien ne peut être réconcilié).
    let missing: Vec<&PathBuf> = roots.iter().filter(|r| !r.is_dir()).collect();
    if !roots.is_empty() && missing.len() == roots.len() {
        let list: Vec<String> = missing.iter().map(|r| r.display().to_string()).collect();
        return Err(StoreError::Io(std::io::Error::new(
            std::io::ErrorKind::NotFound,
            format!("dossier indexé introuvable : {}", list.join(", ")),
        )));
    }
    let index_dir = std::path::absolute(index.dir()).unwrap_or_else(|_| index.dir().to_path_buf());
    // Les chemins utiles : dans un dossier indexé présent, hors du dossier
    // d'index, avec la casse réelle du disque, et sans ceux qu'un autre couvre
    // déjà.
    let mut wanted: Vec<(PathBuf, PathBuf)> = Vec::new();
    for scope in scopes {
        let Some(root) = crate::store::root_of(roots, scope) else {
            continue;
        };
        if crate::walk::starts_with_fs(scope, &index_dir) {
            continue;
        }
        if missing.iter().any(|m| m.as_path() == root) {
            let entry = (root.to_path_buf(), "dossier indexé introuvable".to_string());
            if !report.failed.contains(&entry) {
                report.failed.push(entry);
            }
            continue;
        }
        wanted.push((walk::disk_case(root, scope), root.to_path_buf()));
    }
    wanted.sort();
    let mut scopes: Vec<(PathBuf, PathBuf)> = Vec::with_capacity(wanted.len());
    for (scope, root) in wanted {
        if !scopes.last().is_some_and(|(parent, _)| scope.starts_with(parent)) {
            scopes.push((scope, root));
        }
    }
    if scopes.is_empty() && !prune {
        return Ok(report);
    }
    let paths: Vec<PathBuf> = scopes.iter().map(|(scope, _)| scope.clone()).collect();

    let mut pass = Pass {
        index,
        options,
        known: index.known(&paths),
        rebuilding: index.is_rebuilding(),
        seen: HashSet::new(),
        incomplete: Vec::new(),
        batch: InMemoryIndex::new(),
        analyzer: Analyzer::new(),
        staged: Vec::new(),
        commit: Commit::default(),
        report: &mut report,
    };
    if prune && !pass.rebuilding {
        // Hors de toutes les racines : un dossier retiré des réglages.
        let (docs, failures) = index.outside_roots();
        pass.report.removed += docs.len();
        pass.commit.removed.extend(docs);
        pass.commit.forget_failures.extend(failures);
    }
    let cancelled = || {
        options
            .cancel
            .as_ref()
            .is_some_and(|c| c.load(std::sync::atomic::Ordering::Relaxed))
    };
    std::thread::scope(|threads| -> Result<(), StoreError> {
        let mut pipeline = Pipeline::new(threads, options);
        'scopes: for (scope, root) in &scopes {
            // Un chemin exclu (`.git`, `node_modules`…) n'est pas parcouru : ce
            // que l'index y aurait est retiré.
            if scope_excluded(root, scope, &options.excludes) {
                continue;
            }
            match fs::symlink_metadata(scope) {
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
                Err(e) => {
                    pass.incomplete.push(scope.clone());
                    pass.report.failed.push((scope.clone(), e.to_string()));
                }
                Ok(_) => {
                    // La date de la liste du dossier ne sert qu'aux parcours de
                    // tout le dossier indexé (démarrage, `index`) : un lot du
                    // watcher vise des fichiers qui viennent de changer, peut-être
                    // encore ouverts, dont l'entrée de dossier peut être en retard.
                    let trust_listing = scope == root;
                    let mut entries = walk::listed(scope, &options.excludes);
                    loop {
                        let start = Instant::now();
                        let next = entries.next();
                        pass.report.timings.walk += start.elapsed();
                        let Some(entry) = next else { break };
                        if cancelled() {
                            pass.report.interrupted = true;
                            break 'scopes;
                        }
                        match entry {
                            Ok((path, _)) if crate::walk::starts_with_fs(&path, &index_dir) => {}
                            Ok((path, listed)) => {
                                if let Some(job) = pass.file(path, listed.filter(|_| trust_listing))? {
                                    pipeline.submit(job, &mut pass)?;
                                }
                            }
                            Err(e) => {
                                let path = e.path().map_or_else(|| scope.clone(), Path::to_path_buf);
                                pass.report.failed.push((path.clone(), e.to_string()));
                                pass.incomplete.push(path);
                            }
                        }
                    }
                }
            }
        }
        // Les fichiers déjà envoyés reviennent tous : lus s'ils l'étaient déjà,
        // sinon rendus « non lus » après une interruption (jalon 9).
        pipeline.finish(&mut pass)
    })?;
    if pass.report.interrupted {
        if pass.rebuilding {
            // Une reconstruction ne se valide qu'en entier : on abandonne, l'ancien
            // index reste tel quel (les segments écrits deviennent des orphelins,
            // supprimés à la prochaine ouverture).
            drop(pass);
            report.ocr = options.ocr.as_ref().map(Ocr::stats);
            return Ok(report);
        }
        // Ce qui n'a pas été parcouru n'a pas été vu : on ne supprime rien, on
        // valide ce qui a été lu.
        pass.incomplete.extend(paths.iter().cloned());
    }
    pass.finish()?;
    report.ocr = options.ocr.as_ref().map(Ocr::stats);
    Ok(report)
}

/// Un des dossiers entre la racine et `scope` est-il exclu ?
fn scope_excluded(root: &Path, scope: &Path, excludes: &[String]) -> bool {
    scope
        .strip_prefix(root)
        .map(|rel| {
            rel.components()
                .any(|c| walk::is_excluded(&c.as_os_str().to_string_lossy(), excludes))
        })
        .unwrap_or(false)
}

/// Une erreur passagère : le fichier est ouvert par un autre programme.
fn is_transient(e: &ExtractError) -> bool {
    const ERROR_SHARING_VIOLATION: i32 = 32;
    const ERROR_LOCK_VIOLATION: i32 = 33;
    matches!(e, ExtractError::Io(io) if matches!(io.raw_os_error(), Some(ERROR_SHARING_VIOLATION | ERROR_LOCK_VIOLATION)))
}

/// Un fichier à lire.
struct Job {
    /// Rang dans l'ordre du parcours.
    seq: u64,
    path: PathBuf,
    /// Taille et date lues **avant** l'extraction.
    stamp: FileStamp,
    was_indexed: bool,
    had_failed: bool,
}

/// Un fichier lu et analysé.
struct Done {
    job: Job,
    result: Result<Read, ExtractError>,
    /// Durées de l'extraction et de l'analyse (dans le thread qui les a faites).
    took: Duration,
    analyzed_in: Duration,
    /// Temps passé par le thread à attendre ce fichier.
    idle: Duration,
    /// Pas lu : la passe a été interrompue avant que le thread le commence.
    skipped: bool,
}

/// Ce qu'un fichier lisible a donné.
struct Read {
    doc: AnalyzedDoc,
    pages_needing_ocr: u32,
}

/// Extrait puis analyse le fichier d'un `Job` (jalon 8 : l'analyse se fait
/// dans le thread d'extraction, avec son propre `analyzer`).
///
/// Une panique dans un extracteur (bibliothèque de lecture d'un format,
/// fichier piégé) ou dans l'analyse devient un échec ordinaire : le fichier
/// est noté illisible puis ignoré. Sans cela, dans un thread d'extraction, la
/// panique tuerait le thread sans rendre de résultat, et la passe attendrait
/// ce résultat pour toujours.
fn extract_job(job: Job, extract_options: &ExtractOptions<'_>, analyzer: &mut Analyzer) -> Done {
    let start = Instant::now();
    let extracted = without_panic(|| extract::extract_file(&job.path, extract_options));
    let took = start.elapsed();
    let start = Instant::now();
    let result = extracted.and_then(|extracted| {
        let read = without_panic(|| {
            Ok(Read {
                doc: analyzer.analyze(&extracted),
                pages_needing_ocr: extracted.pages_needing_ocr,
            })
        });
        if read.is_err() {
            // Interrompu au milieu d'un document : le cache n'est plus sûr.
            *analyzer = Analyzer::new();
        }
        read
    });
    Done {
        job,
        result,
        took,
        analyzed_in: start.elapsed(),
        idle: Duration::ZERO,
        skipped: false,
    }
}

/// Un fichier envoyé mais pas lu : la passe a été interrompue (jalon 9).
fn skipped_job(job: Job) -> Done {
    Done {
        job,
        result: Err(ExtractError::Unsupported),
        took: Duration::ZERO,
        analyzed_in: Duration::ZERO,
        idle: Duration::ZERO,
        skipped: true,
    }
}

fn without_panic<T>(work: impl FnOnce() -> Result<T, ExtractError>) -> Result<T, ExtractError> {
    std::panic::catch_unwind(std::panic::AssertUnwindSafe(work)).unwrap_or_else(|_| {
        Err(ExtractError::Io(std::io::Error::other(
            "erreur interne pendant la lecture du fichier",
        )))
    })
}

/// Fichiers en cours (lus, pas encore ajoutés au lot) par thread d'extraction.
/// Les résultats sont traités dans l'ordre : un gros fichier en tête de file
// retient tous ceux qui le suivent, et les autres threads, une fois ces places
/// remplies, attendent sans rien faire. 2 par thread au jalon 7, 8 au jalon 8 ;
/// 64 depuis le jalon 9 (inactivité des threads divisée par deux, passe 17 %
/// plus courte). La mémoire reste bornée par la taille cumulée (`max_bytes`),
/// et une interruption ne lit pas les fichiers encore en file (voir `skipped`).
const IN_FLIGHT_PER_THREAD: usize = 64;

/// L'extraction et l'analyse des fichiers, sur le thread appelant ou en
/// parallèle (jalon 7 pour l'extraction, jalon 8 pour l'analyse).
///
/// ```text
///  thread appelant                        threads d'extraction (N)
///  parcours ─► taille/date ─► Job ──────► lecture + extraction + analyse
///                                              │
///  ajout au lot ◄─ remis dans l'ordre ◄─ Done ┘
/// ```
///
/// Chaque thread lit, extrait (PDF/DOCX/PPTX) et analyse (tokens, racines,
/// positions) ses fichiers avec son propre [`Analyzer`] ; le thread appelant
/// ne fait plus qu'ajouter les documents analysés au lot en mémoire, qui n'a
/// qu'un propriétaire. Les résultats sont remis **dans l'ordre du parcours** :
/// les identifiants de documents, donc les segments écrits, sont exactement
/// ceux d'une passe sur un seul thread.
///
/// La mémoire reste bornée : au plus `IN_FLIGHT_PER_THREAD × N` fichiers sont en cours (lus,
/// pas encore ajoutés au lot), et leur taille cumulée ne dépasse pas la moitié du
/// budget mémoire (sauf s'il n'y en a qu'un, pour qu'un gros fichier passe).
enum Pipeline<'scope> {
    Inline,
    Pool(Pool<'scope>),
}

struct Pool<'scope> {
    jobs: Option<std::sync::mpsc::SyncSender<Job>>,
    done: std::sync::mpsc::Receiver<Done>,
    /// Résultats arrivés en avance, en attente de leur tour.
    pending: std::collections::BTreeMap<u64, Done>,
    submitted: u64,
    next: u64,
    /// Fichiers envoyés et pas encore traités dans l'ordre, et leur taille.
    in_flight: usize,
    in_flight_bytes: u64,
    sizes: std::collections::BTreeMap<u64, u64>,
    max_in_flight: usize,
    max_bytes: u64,
    _workers: Vec<std::thread::ScopedJoinHandle<'scope, ()>>,
}

impl<'scope> Pipeline<'scope> {
    fn new<'env>(scope: &'scope std::thread::Scope<'scope, 'env>, options: &'env BuildOptions) -> Self {
        let threads = if options.ocr.is_some() {
            1
        } else {
            options.threads.max(1)
        };
        if threads == 1 {
            return Pipeline::Inline;
        }
        let (jobs_tx, jobs_rx) = std::sync::mpsc::sync_channel::<Job>(threads);
        let (done_tx, done_rx) = std::sync::mpsc::channel::<Done>();
        let jobs_rx = std::sync::Arc::new(std::sync::Mutex::new(jobs_rx));
        let workers = (0..threads)
            .map(|_| {
                let jobs = jobs_rx.clone();
                let (max_bytes, background) = (options.max_file_bytes, options.background);
                let cancel = options.cancel.clone();
                let done = done_tx.clone();
                scope.spawn(move || {
                    if background {
                        let _ = crate::watch::background_thread();
                    }
                    let mut analyzer = Analyzer::new();
                    loop {
                        // Le verrou n'est tenu que le temps de prendre un fichier.
                        let waiting = Instant::now();
                        let job = match jobs.lock() {
                            Ok(rx) => rx.recv(),
                            Err(_) => return,
                        };
                        let Ok(job) = job else { return };
                        let idle = waiting.elapsed();
                        let cancelled = cancel
                            .as_ref()
                            .is_some_and(|c| c.load(std::sync::atomic::Ordering::Relaxed));
                        let mut result = if cancelled {
                            skipped_job(job)
                        } else {
                            let options = ExtractOptions { max_bytes, ocr: None };
                            extract_job(job, &options, &mut analyzer)
                        };
                        result.idle = idle;
                        if done.send(result).is_err() {
                            return;
                        }
                    }
                })
            })
            .collect();
        Pipeline::Pool(Pool {
            jobs: Some(jobs_tx),
            done: done_rx,
            pending: Default::default(),
            submitted: 0,
            next: 0,
            in_flight: 0,
            in_flight_bytes: 0,
            sizes: Default::default(),
            max_in_flight: IN_FLIGHT_PER_THREAD * threads,
            max_bytes: (options.memory_budget / 2) as u64,
            _workers: workers,
        })
    }

    /// Fait lire un fichier ; traite au passage les résultats déjà prêts.
    fn submit(&mut self, mut job: Job, pass: &mut Pass<'_>) -> Result<(), StoreError> {
        let pool = match self {
            Pipeline::Inline => {
                let options = ExtractOptions {
                    max_bytes: pass.options.max_file_bytes,
                    ocr: pass.options.ocr.as_ref(),
                };
                let done = extract_job(job, &options, &mut pass.analyzer);
                return pass.complete(done);
            }
            Pipeline::Pool(pool) => pool,
        };
        while pool.in_flight >= pool.max_in_flight
            || (pool.in_flight > 0 && pool.in_flight_bytes + job.stamp.size > pool.max_bytes)
        {
            pool.receive(pass)?;
        }
        job.seq = pool.submitted;
        pool.submitted += 1;
        pool.in_flight += 1;
        pool.in_flight_bytes += job.stamp.size;
        pool.sizes.insert(job.seq, job.stamp.size);
        let sender = pool.jobs.as_ref().expect("pipeline encore ouvert");
        // La file des tâches est courte : l'envoi attend qu'un thread se libère.
        // C'est aussi de l'attente des threads (jalon 9 : comptée).
        let start = Instant::now();
        let sent = sender.send(job);
        pass.report.timings.wait += start.elapsed();
        if sent.is_err() {
            return Err(StoreError::Io(std::io::Error::other(
                "threads d'extraction arrêtés",
            )));
        }
        Ok(())
    }

    /// Attend et traite tous les fichiers en cours, puis arrête les threads.
    fn finish(&mut self, pass: &mut Pass<'_>) -> Result<(), StoreError> {
        if let Pipeline::Pool(pool) = self {
            while pool.in_flight > 0 {
                pool.receive(pass)?;
            }
            pool.jobs = None;
        }
        Ok(())
    }
}

impl Pool<'_> {
    /// Attend un résultat, puis traite, dans l'ordre, tous ceux dont c'est le tour.
    fn receive(&mut self, pass: &mut Pass<'_>) -> Result<(), StoreError> {
        let start = Instant::now();
        let done = self
            .done
            .recv()
            .map_err(|_| StoreError::Io(std::io::Error::other("un thread d'extraction s'est arrêté")))?;
        pass.report.timings.wait += start.elapsed();
        self.pending.insert(done.job.seq, done);
        while let Some(done) = self.pending.remove(&self.next) {
            let size = self.sizes.remove(&self.next).unwrap_or(0);
            self.next += 1;
            self.in_flight -= 1;
            self.in_flight_bytes -= size;
            pass.complete(done)?;
        }
        Ok(())
    }
}

struct Pass<'a> {
    index: &'a Index,
    options: &'a BuildOptions,
    known: crate::store::Known,
    rebuilding: bool,
    /// Fichiers vus sur le disque (indexables).
    seen: HashSet<PathBuf>,
    /// Chemins qu'on n'a pas pu parcourir : on n'y supprime rien.
    incomplete: Vec<PathBuf>,
    batch: InMemoryIndex,
    /// L'analyseur de l'extraction sur le thread appelant (un seul thread).
    analyzer: Analyzer,
    /// Segments écrits, pas encore validés (reconstruction complète).
    staged: Vec<Staged>,
    /// Ce que la validation finale changera.
    commit: Commit,
    report: &'a mut SyncReport,
}

impl Pass<'_> {
    /// Décide quoi faire d'un fichier vu par le parcours : rien (inchangé,
    /// non pris en charge, échec déjà noté), ou le lire (`Some(job)`).
    ///
    /// `listed` : la taille et la date données par la liste du dossier, si on
    /// peut s'y fier pour conclure « inchangé » (voir [`walk::listed`]).
    fn file(&mut self, path: PathBuf, listed: Option<FileStamp>) -> Result<Option<Job>, StoreError> {
        match extract::file_kind(&path) {
            None => {
                self.report.unsupported += 1;
                return Ok(None);
            }
            Some(FileKind::Image) if self.options.ocr.is_none() => {
                self.report.images_skipped += 1;
                return Ok(None);
            }
            Some(_) => {}
        }
        // Inchangé d'après la liste du dossier : pas besoin de relire la date.
        // Sinon (nouveau, modifié, ou liste en retard), on la relit pour de bon,
        // et c'est elle qui sera enregistrée.
        if let Some(listed) = listed
            && self.known.files.get(&path) == Some(&listed)
        {
            self.seen.insert(path);
            self.report.unchanged += 1;
            return Ok(None);
        }
        let start = Instant::now();
        let meta = fs::metadata(&path);
        self.report.timings.stat += start.elapsed();
        let meta = match meta {
            Ok(meta) => meta,
            // Disparu depuis le parcours : il sera traité comme supprimé.
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
            Err(_) => {
                self.seen.insert(path.clone());
                self.report.retry.push(path);
                return Ok(None);
            }
        };
        self.seen.insert(path.clone());
        let stamp = FileStamp::from_metadata(&meta);
        if self.known.files.get(&path) == Some(&stamp) {
            self.report.unchanged += 1;
            return Ok(None);
        }
        if let Some(failure) = self.known.failures.get(&path)
            && failure.stamp == stamp
        {
            self.report.failed.push((path, failure.reason.clone()));
            return Ok(None);
        }

        Ok(Some(Job {
            seq: 0,
            was_indexed: self.known.files.contains_key(&path),
            had_failed: self.known.failures.contains_key(&path),
            path,
            stamp,
        }))
    }

    /// Le résultat de l'extraction d'un fichier, traité dans l'ordre du
    /// parcours : ajout au lot, échec noté, ou suppression.
    fn complete(&mut self, done: Done) -> Result<(), StoreError> {
        let Done {
            job,
            result,
            took,
            analyzed_in,
            idle,
            skipped,
        } = done;
        if skipped {
            // Pas lu : comme un fichier que l'on n'aurait pas encore atteint, mais
            // déjà vu (rien n'est supprimé, l'ancienne version reste).
            self.report.interrupted = true;
            return Ok(());
        }
        let Job {
            path,
            stamp,
            was_indexed,
            had_failed,
            ..
        } = job;
        self.report.timings.extract += took;
        self.report.timings.analyze += analyzed_in;
        self.report.timings.idle += idle;
        match result {
            Ok(read) => {
                self.report.pages_needing_ocr += read.pages_needing_ocr as usize;
                self.report.timings.bytes += stamp.size;
                if had_failed {
                    self.commit.forget_failures.push(path.clone());
                }
                let start = Instant::now();
                self.batch.add_analyzed(path, stamp, read.doc);
                self.report.timings.insert += start.elapsed();
                if was_indexed {
                    self.report.modified += 1;
                } else {
                    self.report.added += 1;
                }
            }
            Err(e) if is_transient(&e) => self.report.retry.push(path),
            Err(ExtractError::Unsupported) => {
                self.report.unsupported += 1;
                if had_failed {
                    self.commit.forget_failures.push(path.clone());
                }
                self.remove(path, was_indexed);
            }
            Err(e) => {
                let reason = e.to_string();
                self.report.failed.push((path.clone(), reason.clone()));
                self.commit.failures.push(Failure {
                    path: path.clone(),
                    stamp,
                    reason,
                });
                // L'ancienne version ne correspond plus au fichier.
                self.remove(path, was_indexed);
            }
        }
        if self.batch.approx_bytes() >= self.options.memory_budget {
            self.flush()?;
        }
        Ok(())
    }

    fn remove(&mut self, path: PathBuf, was_indexed: bool) {
        if was_indexed {
            self.commit.removed.push(path);
            self.report.removed += 1;
        }
    }

    /// Écrit le lot courant en segment ; le valide tout de suite, sauf en
    /// reconstruction complète.
    fn flush(&mut self) -> Result<(), StoreError> {
        if self.batch.docs().is_empty() {
            return Ok(());
        }
        let start = Instant::now();
        let result = self.flush_batch();
        self.report.timings.write += start.elapsed();
        result
    }

    fn flush_batch(&mut self) -> Result<(), StoreError> {
        let staged = self.index.stage(&std::mem::take(&mut self.batch))?;
        if self.rebuilding {
            self.staged.push(staged);
        } else {
            let report = self.index.commit(Commit {
                staged: vec![staged],
                ..Commit::default()
            })?;
            self.report.commits += 1;
            self.report.generation = report.generation;
        }
        Ok(())
    }

    fn finish(mut self) -> Result<(), StoreError> {
        let under_incomplete =
            |path: &Path, incomplete: &[PathBuf]| incomplete.iter().any(|p| walk::starts_with_fs(path, p));
        let mut gone: Vec<PathBuf> = self
            .known
            .files
            .keys()
            .filter(|p| !self.seen.contains(*p) && !under_incomplete(p, &self.incomplete))
            .cloned()
            .collect();
        gone.sort();
        self.report.removed += gone.len();
        self.commit.removed.extend(gone);
        for path in self.known.failures.keys() {
            if !self.seen.contains(path) && !under_incomplete(path, &self.incomplete) {
                self.commit.forget_failures.push(path.clone());
            }
        }

        let start = Instant::now();
        let mut staged = std::mem::take(&mut self.staged);
        if !self.batch.docs().is_empty() {
            staged.push(self.index.stage(&std::mem::take(&mut self.batch))?);
        }
        self.commit.staged = staged;
        let report = self.index.commit(self.commit)?;
        self.report.timings.write += start.elapsed();
        if report.changed {
            self.report.commits += 1;
            self.report.generation = report.generation;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Une panique dans un extracteur devient un échec ordinaire (fichier
    /// noté illisible), au lieu de tuer un thread d'extraction et de bloquer
    /// la passe qui attend son résultat.
    #[test]
    fn panique_d_un_extracteur_devient_un_echec() {
        let result: Result<(), _> = without_panic(|| panic!("extracteur piégé"));
        assert!(matches!(result, Err(ExtractError::Io(_))));
        let ok = without_panic(|| Ok(extract::text::from_string("ok".into())));
        assert!(ok.is_ok());
    }
}
