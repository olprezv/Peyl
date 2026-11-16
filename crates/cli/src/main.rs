//! `indexfiles` : interface en ligne de commande du moteur.
//!
//! - `indexfiles index <dossier>...` met l'index à jour : seuls les fichiers
//!   ajoutés, modifiés ou supprimés depuis la fois précédente sont traités
//!   (jalon 5) ; plusieurs dossiers depuis le jalon 18 ;
//! - `indexfiles watch <dossier>...` fait de même, puis surveille les dossiers et
//!   tient l'index à jour au fil de l'eau (jalon 5) ;
//! - `indexfiles search "<requête>"` recharge l'index depuis le disque et
//!   cherche ;
//! - `indexfiles stats` décrit l'index enregistré.

use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::sync::Arc;
use std::sync::atomic::AtomicBool;
use std::time::{Duration, Instant};

use clap::{Args, Parser, Subcommand};
use indexfiles_core::analysis::Language;
use indexfiles_core::extract::ocr;
use indexfiles_core::store::{Rebuild, default_index_dir};
use indexfiles_core::watch::{self, WatchEvent, WatchOptions};
use indexfiles_core::{
    BuildOptions, DiskIndex, Index, IndexRead, StoreError, SyncReport, search_top, sync_all,
};

#[derive(Parser)]
#[command(
    name = "indexfiles",
    version,
    about = "Moteur de recherche personnel, 100 % local"
)]
struct Cli {
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    /// Met à jour l'index d'un dossier : seuls les fichiers ajoutés, modifiés
    /// ou supprimés depuis la dernière fois sont traités.
    ///
    /// Les changements deviennent visibles d'un seul coup : une recherche
    /// lancée pendant l'indexation voit l'index d'avant ou celui d'après,
    /// jamais un index à moitié écrit.
    Index {
        #[command(flatten)]
        source: SourceArgs,
        /// Reconstruit tout l'index, au lieu de ne traiter que les changements.
        #[arg(long)]
        full: bool,
    },
    /// Met à jour l'index, puis surveille le dossier et indexe chaque
    /// changement au fil de l'eau. Ctrl+C pour arrêter (sans risque : l'index
    /// reste toujours cohérent, et la fois suivante rattrape ce qui a manqué).
    Watch {
        #[command(flatten)]
        source: SourceArgs,
    },
    /// Cherche dans l'index enregistré. Résultats classés par pertinence (BM25).
    ///
    /// Syntaxe : `a b` (ET implicite), `a AND b`, `a OR b`, `NOT a` ou `-a`,
    /// parenthèses, `"phrase exacte"`, `mot~` (recherche approchée forcée).
    /// Opérateurs en MAJUSCULES. Un mot absent de l'index est cherché de façon
    /// approchée automatiquement.
    ///
    /// Filtres : `type:pdf`, `-type:md`, `modifié:2025-09`, `modifié:7j`,
    /// `taille:>10mo`, `taille:<500ko`, `taille:2mo..20mo` (`taille:10mo` seul :
    /// à peu près), `dans:Maths` (un dossier parent dont le nom contient
    /// « maths »), `dans:"Web Prog"`, `-dans:Archives`.
    Search {
        /// La requête. Peut commencer par un tiret (`"-brouillon"`). Plusieurs
        /// arguments sont recollés avec un espace : `search tri fusion` équivaut à
        /// `search "tri fusion"`. Sous Windows PowerShell 5.1, écrire une phrase
        /// `'\"tri fusion\"'` (PowerShell retire sinon les guillemets intérieurs).
        #[arg(allow_hyphen_values = true)]
        query: String,
        /// Suite de la requête, si elle a été coupée en plusieurs arguments.
        #[arg(hide = true)]
        more: Vec<String>,
        /// Nombre maximal de résultats affichés.
        #[arg(long, default_value_t = 50)]
        limit: usize,
        /// Affiche le score BM25 de chaque résultat.
        #[arg(long)]
        scores: bool,
        #[command(flatten)]
        store: StoreArgs,
    },
    /// Décrit l'index enregistré.
    Stats {
        #[command(flatten)]
        store: StoreArgs,
    },
}

/// Ce qu'il faut indexer, et comment (commun à `index` et `watch`).
#[derive(Args)]
struct SourceArgs {
    /// Dossiers à indexer (jalon 18 : plusieurs, jamais l'un dans l'autre).
    /// Ils remplacent ceux de l'index existant : les documents d'un dossier
    /// qui n'est plus donné sont retirés.
    #[arg(required = true, num_args = 1.., value_name = "DOSSIER")]
    dirs: Vec<PathBuf>,
    /// Exclut un nom de fichier ou de dossier (`build`, `*.log`, `brouillon*`).
    /// Répétable. S'ajoute aux exclusions par défaut (.git, node_modules, target…).
    #[arg(long = "exclude", value_name = "MOTIF")]
    excludes: Vec<String>,
    /// Liste les fichiers qui n'ont pas pu être lus (et, pour `watch`, chaque
    /// passe, même sans changement).
    #[arg(short, long)]
    verbose: bool,
    /// Lit aussi les images et les PDF scannés avec Tesseract (OCR). Lent la
    /// première fois (une à plusieurs secondes par image) ; le texte reconnu
    /// est ensuite gardé en cache dans le dossier d'index.
    #[arg(long)]
    ocr: bool,
    /// Chemin de tesseract.exe (sinon : INDEXFILES_TESSERACT, le PATH, puis
    /// D:\Programs\Tesseract-OCR et C:\Program Files\Tesseract-OCR).
    #[arg(long, value_name = "EXE", requires = "ocr")]
    tesseract: Option<PathBuf>,
    /// Threads qui lisent les fichiers en parallèle (par défaut : un quart des
    /// cœurs, entre 1 et 4 ; 1 avec --ocr).
    #[arg(long, value_name = "N", value_parser = clap::value_parser!(u16).range(1..=64))]
    threads: Option<u16>,
    #[command(flatten)]
    store: StoreArgs,
}

#[derive(Args)]
struct StoreArgs {
    /// Dossier de l'index (par défaut : %LOCALAPPDATA%\IndexFiles\index).
    #[arg(long = "index-dir", value_name = "DOSSIER")]
    index_dir: Option<PathBuf>,
}

impl StoreArgs {
    fn dir(&self) -> PathBuf {
        self.index_dir.clone().unwrap_or_else(default_index_dir)
    }
}

fn main() -> ExitCode {
    let cli = Cli::parse();
    let result = match cli.command {
        Command::Index { source, full } => run_index(&source, full),
        Command::Watch { source } => run_watch(&source),
        Command::Search {
            query,
            more,
            limit,
            scores,
            store,
        } => {
            let query = std::iter::once(query).chain(more).collect::<Vec<_>>().join(" ");
            run_search(&query, limit, scores, &store.dir())
        }
        Command::Stats { store } => run_stats(&store.dir()),
    };
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(message) => {
            eprintln!("erreur : {message}");
            ExitCode::from(2)
        }
    }
}

/// Le chemin relatif à son dossier indexé, s'il n'y en a qu'un ; sinon le
/// chemin complet (jalon 18 : avec plusieurs dossiers, le relatif serait
/// ambigu).
fn relative(path: &Path, roots: &[PathBuf]) -> String {
    match roots {
        [root] => path.strip_prefix(root).unwrap_or(path).display().to_string(),
        _ => path.display().to_string(),
    }
}

fn list_roots(roots: &[PathBuf]) -> String {
    let names: Vec<String> = roots.iter().map(|r| r.display().to_string()).collect();
    names.join(", ")
}

fn human_bytes(bytes: u64) -> String {
    match bytes {
        b if b >= 1 << 20 => format!("{:.1} Mo", b as f64 / (1 << 20) as f64),
        b if b >= 1 << 10 => format!("{:.1} Ko", b as f64 / 1024.0),
        b => format!("{b} o"),
    }
}

fn open(index_dir: &Path) -> Result<(DiskIndex, Duration), String> {
    let start = Instant::now();
    match DiskIndex::open(index_dir) {
        Ok(index) => Ok((index, start.elapsed())),
        Err(StoreError::NotFound(_)) => Err(format!(
            "aucun index dans « {} ». Lance d'abord : indexfiles index <dossier>",
            index_dir.display()
        )),
        Err(e) => Err(e.to_string()),
    }
}

/// Ouvre l'index en écriture et prépare les options d'indexation.
fn prepare(source: &SourceArgs) -> Result<(Index, BuildOptions, Vec<PathBuf>), String> {
    let mut roots = Vec::with_capacity(source.dirs.len());
    for dir in &source.dirs {
        if !dir.is_dir() {
            return Err(format!("« {} » n'est pas un dossier", dir.display()));
        }
        // Chemins absolus : l'index doit rester valable quel que soit le dossier
        // depuis lequel on lance la recherche. Casse réelle du disque :
        // `index c:\cours` et `index C:\Cours` désignent le même index.
        let root = std::path::absolute(dir).map_err(|e| e.to_string())?;
        let drive = root.ancestors().last().unwrap_or(&root).to_path_buf();
        roots.push(indexfiles_core::walk::disk_case(&drive, &root));
    }
    indexfiles_core::store::check_roots(&roots)?;
    // Priorité basse : l'indexation laisse la main aux autres programmes.
    let _ = watch::lower_priority();
    let index_dir = source.store.dir();
    let mut options = BuildOptions::default();
    options.excludes.extend(source.excludes.iter().cloned());
    if let Some(n) = source.threads {
        options.threads = usize::from(n);
    }
    if source.ocr {
        let exe =
            ocr::locate(source.tesseract.as_deref()).ok_or_else(|| ocr::OcrError::NotFound.to_string())?;
        let engine =
            ocr::Ocr::new(exe.clone(), Some(index_dir.join("ocr-cache"))).map_err(|e| e.to_string())?;
        eprintln!("OCR : {} ({})", exe.display(), engine.languages());
        options.ocr = Some(engine);
    }
    let index = Index::open_roots(&index_dir, &roots, source.ocr).map_err(|e| e.to_string())?;
    // Jalon 18 : les dossiers de l'index existant qui ne sont plus donnés
    // (par exemple ceux ajoutés dans l'application) perdent leurs documents.
    let dropped: Vec<String> = index
        .snapshot()
        .roots()
        .iter()
        .filter(|old| {
            !roots.iter().any(|r| {
                indexfiles_core::walk::starts_with_fs(old, r) && indexfiles_core::walk::starts_with_fs(r, old)
            })
        })
        .map(|old| format!("« {} »", old.display()))
        .collect();
    if !dropped.is_empty() {
        eprintln!(
            "attention : {} n'est plus indexé, ses documents sont retirés (donne tous les dossiers à garder, ou --index-dir pour un autre index)",
            dropped.join(", ")
        );
    }
    match index.rebuild_reason() {
        Some(Rebuild::OcrChanged) => eprintln!(
            "OCR {} depuis la dernière indexation : reconstruction complète",
            if source.ocr { "activé" } else { "désactivé" }
        ),
        Some(Rebuild::ExtractionChanged { found }) => eprintln!(
            "index construit par une lecture des fichiers plus ancienne (version {found}, actuelle {}) : reconstruction complète",
            indexfiles_core::extract::VERSION
        ),
        Some(Rebuild::Unreadable(why)) => {
            eprintln!("index existant illisible ({why}) : reconstruction complète")
        }
        Some(Rebuild::Obsolete(why)) => eprintln!(
            "index existant inutilisable ({why}) : il est reconstruit ; une interruption reprendra où elle en était"
        ),
        Some(Rebuild::Requested) | None => {}
    }
    Ok((index, options, roots))
}

fn run_index(source: &SourceArgs, full: bool) -> Result<(), String> {
    let (index, options, roots) = prepare(source)?;
    if full {
        index.rebuild();
    }

    let start = Instant::now();
    let report = sync_all(&index, &options).map_err(|e| e.to_string())?;
    let sync_time = start.elapsed();

    let start = Instant::now();
    let mut merges = Vec::new();
    while let Some(merge) = index.maybe_merge().map_err(|e| e.to_string())? {
        merges.push(merge);
    }
    let merge_time = start.elapsed();
    let purged = options.ocr.as_ref().map(|_| {
        roots
            .iter()
            .map(|r| ocr::purge_cache(&index.dir().join("ocr-cache"), r))
            .sum::<usize>()
    });

    let snapshot = index.snapshot();
    println!("dossier(s) indexé(s) : {}", list_roots(&roots));
    println!("documents           : {}", snapshot.doc_count());
    println!(
        "changements         : {} ajouté(s), {} modifié(s), {} supprimé(s), {} inchangé(s)",
        report.added, report.modified, report.removed, report.unchanged
    );
    println!("indexation          : {sync_time:.0?}");
    let segments = snapshot.segments();
    println!(
        "segments            : {} ({}, génération {})",
        segments.len(),
        human_bytes(snapshot.segment_bytes()),
        snapshot.generation()
    );
    if !merges.is_empty() {
        println!("fusions             : {} en {merge_time:.0?}", merges.len());
    }
    print_sync_details(&report, &roots, source.verbose);
    if let Some(purged) = purged.filter(|&n| n > 0) {
        println!("cache OCR           : {purged} entrée(s) périmée(s) supprimée(s)");
    }
    Ok(())
}

/// Bilan d'OCR, fichiers ignorés, illisibles, à réessayer.
fn print_sync_details(report: &SyncReport, roots: &[PathBuf], verbose: bool) {
    if let Some(stats) = &report.ocr {
        println!(
            "OCR                 : {} reconnue(s), {} depuis le cache, {} échec(s), {} page(s) rendue(s) par Windows, {} page(s) scannée(s) non prise(s) en charge, {} retournée(s)",
            stats.recognized,
            stats.cached,
            stats.failures,
            stats.rendered_pages,
            stats.unsupported_pages,
            stats.rotated
        );
    }
    if report.images_skipped > 0 {
        eprintln!(
            "{} image(s) ignorée(s) : OCR désactivé (ajoute --ocr pour les lire)",
            report.images_skipped
        );
    }
    if report.pages_needing_ocr > 0 {
        eprintln!(
            "{} page(s) de PDF sans texte, probablement scannée(s) : ajoute --ocr pour les lire",
            report.pages_needing_ocr
        );
    }
    if !report.retry.is_empty() {
        eprintln!(
            "{} fichier(s) ouvert(s) par un autre programme, non relu(s) pour l'instant :",
            report.retry.len()
        );
        for path in &report.retry {
            eprintln!("  {}", relative(path, roots));
        }
    }
    if !report.failed.is_empty() {
        if verbose {
            eprintln!("{} fichier(s) illisible(s) :", report.failed.len());
            for (path, reason) in &report.failed {
                eprintln!("  {} : {reason}", relative(path, roots));
            }
        } else {
            eprintln!(
                "{} fichier(s) illisible(s) ignoré(s) (détails avec --verbose)",
                report.failed.len()
            );
        }
    }
}

fn run_watch(source: &SourceArgs) -> Result<(), String> {
    let (index, options, roots) = prepare(source)?;
    let index = Arc::new(index);
    let start = Instant::now();
    let clock = || {
        let s = start.elapsed().as_secs();
        format!("[{:02}:{:02}:{:02}]", s / 3600, s / 60 % 60, s % 60)
    };
    eprintln!(
        "{} surveillance de « {} » (Ctrl+C pour arrêter)",
        clock(),
        list_roots(&roots)
    );
    // Ctrl+C termine le processus : l'index reste cohérent (chaque
    // validation est atomique) et le prochain lancement rattrape le reste.
    static STOP: AtomicBool = AtomicBool::new(false);
    let verbose = source.verbose;
    let summary = |r: &SyncReport| {
        format!(
            "+{} ajouté(s), ~{} modifié(s), -{} supprimé(s)",
            r.added, r.modified, r.removed
        )
    };
    let snapshot_line = |index: &Index| {
        let s = index.snapshot();
        format!(
            "{} document(s), {} segment(s), génération {}",
            s.doc_count(),
            s.segments().len(),
            s.generation()
        )
    };
    let index_for_events = index.clone();
    watch::run(
        index,
        &options,
        &WatchOptions::default(),
        &STOP,
        &mut |event| match event {
            WatchEvent::Started(report) => {
                println!(
                    "{} index à jour : {} ; {} inchangé(s) ; {}",
                    clock(),
                    summary(&report),
                    report.unchanged,
                    snapshot_line(&index_for_events)
                );
                print_sync_details(&report, &roots, verbose);
            }
            WatchEvent::Synced {
                rescan,
                paths,
                report,
            } => {
                if !report.changed() && report.failed.is_empty() && report.retry.is_empty() && !verbose {
                    return;
                }
                let what = if rescan {
                    "tout le dossier".to_string()
                } else {
                    let mut names: Vec<String> = paths.iter().take(3).map(|p| relative(p, &roots)).collect();
                    if paths.len() > 3 {
                        names.push(format!("… ({} chemins)", paths.len()));
                    }
                    names.join(", ")
                };
                println!(
                    "{} {} : {} ; {}",
                    clock(),
                    what,
                    summary(&report),
                    snapshot_line(&index_for_events)
                );
                for (path, reason) in &report.failed {
                    eprintln!("  illisible : {} : {reason}", relative(path, &roots));
                }
                for path in &report.retry {
                    eprintln!(
                        "  ouvert ailleurs, nouvel essai bientôt : {}",
                        relative(path, &roots)
                    );
                }
            }
            WatchEvent::Merged(m) => println!(
                "{} fusion : {} segments → 1 ({} documents, {} suppression(s) effacée(s), {})",
                clock(),
                m.inputs,
                m.docs,
                m.purged,
                human_bytes(m.bytes)
            ),
            WatchEvent::OcrPurged(n) => {
                if n > 0 || verbose {
                    println!("{} cache OCR : {n} entrée(s) périmée(s) supprimée(s)", clock());
                }
            }
            WatchEvent::Error(e) => eprintln!("{} erreur : {e}", clock()),
        },
    )
    .map_err(|e| e.to_string())
}

fn run_search(query: &str, limit: usize, show_scores: bool, index_dir: &Path) -> Result<(), String> {
    let (index, load_time) = open(index_dir)?;
    let start = Instant::now();
    let outcome = search_top(&index, query, limit).map_err(|e| e.to_string())?;
    let search_time = start.elapsed();

    if outcome.only_stopwords {
        eprintln!("la requête ne contient que des mots vides (le, de, the…) : rien à chercher");
    }
    for correction in &outcome.corrections {
        if correction.suggestions.is_empty() {
            if correction.forced {
                eprintln!("« {} » : aucun autre terme proche dans l'index", correction.word);
            } else {
                eprintln!(
                    "« {} » : absent de l'index, et aucun terme proche",
                    correction.word
                );
            }
        } else {
            eprintln!(
                "« {} » : recherche approchée (racines proches : {})",
                correction.word,
                correction.suggestions.join(", ")
            );
        }
    }
    // Les résultats arrivent déjà classés, du plus pertinent au moins pertinent.
    let roots = index.roots();
    for hit in outcome.hits.iter().take(limit) {
        let path = relative(&index.doc(hit.doc).path, roots);
        let location = hit.location.map(|l| format!("  ({l})")).unwrap_or_default();
        if show_scores {
            println!("{:>7.3}  {path}{location}", hit.score);
        } else {
            println!("{path}{location}");
        }
    }
    let total = outcome.total;
    if total > limit {
        println!("… et {} autre(s) (--limit pour en voir plus)", total - limit);
    }
    eprintln!(
        "{total} résultat(s) — index de {} document(s) chargé en {load_time:.0?}, recherche en {search_time:.0?}",
        index.doc_count(),
    );
    Ok(())
}

fn run_stats(index_dir: &Path) -> Result<(), String> {
    let (index, load_time) = open(index_dir)?;
    let french = index.docs().filter(|d| d.language == Language::French).count();
    let terms = index.term_count().map_err(|e| e.to_string())?;
    let unaccented = index.unaccented_count().map_err(|e| e.to_string())?;
    println!("dossier(s) indexé(s) : {}", list_roots(index.roots()));
    println!("documents           : {}", index.doc_count());
    println!("  dont français     : {french}");
    println!("  dont anglais      : {}", index.doc_count() as usize - french);
    println!("termes distincts    : {terms}");
    println!("clés sans accents   : {unaccented}");
    println!(
        "OCR                 : {}",
        if index.ocr() { "activé" } else { "désactivé" }
    );
    println!("fichiers illisibles : {}", index.failures().len());
    let segments = index.segments();
    println!(
        "segments            : {} ({})",
        segments.len(),
        human_bytes(index.segment_bytes())
    );
    for s in &segments {
        println!(
            "  {}  {} document(s), {} supprimé(s), {}",
            s.name,
            s.docs,
            s.deleted,
            human_bytes(s.bytes)
        );
    }
    println!("génération          : {}", index.generation());
    println!("chargement          : {load_time:.0?}");
    Ok(())
}
