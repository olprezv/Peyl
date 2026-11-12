//! `indexfiles` : interface en ligne de commande du moteur.
//!
//! Depuis le jalon 2, l'index est persistant :
//! - `indexfiles index <dossier>` construit l'index et l'enregistre ;
//! - `indexfiles search "<requête>"` le recharge depuis le disque et cherche ;
//! - `indexfiles stats` décrit l'index enregistré.

use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::time::Instant;

use clap::{Args, Parser, Subcommand};
use indexfiles_core::analysis::Language;
use indexfiles_core::extract::ocr;
use indexfiles_core::store::{self, default_index_dir};
use indexfiles_core::{BuildOptions, DiskIndex, IndexRead, StoreError, build_index, search};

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
    /// Indexe un dossier et enregistre l'index sur le disque.
    ///
    /// L'index précédent est remplacé d'un seul coup : une recherche lancée
    /// pendant l'indexation voit l'ancien index, jamais un index à moitié écrit.
    Index {
        /// Dossier à indexer.
        dir: PathBuf,
        /// Exclut un nom de fichier ou de dossier (`build`, `*.log`…). Répétable.
        /// S'ajoute aux exclusions par défaut (.git, node_modules, target…).
        #[arg(long = "exclude", value_name = "MOTIF")]
        excludes: Vec<String>,
        /// Liste les fichiers qui n'ont pas pu être lus.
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
        #[command(flatten)]
        store: StoreArgs,
    },
    /// Cherche dans l'index enregistré. Résultats classés par pertinence (BM25).
    ///
    /// Syntaxe : `a b` (ET implicite), `a AND b`, `a OR b`, `NOT a` ou `-a`,
    /// parenthèses, `"phrase exacte"`, `mot~` (recherche approchée forcée).
    /// Opérateurs en MAJUSCULES. Un mot absent de l'index est cherché de façon
    /// approchée automatiquement.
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
        Command::Index {
            dir,
            excludes,
            verbose,
            ocr,
            tesseract,
            store,
        } => {
            let ocr = ocr.then_some(tesseract);
            run_index(&dir, excludes, verbose, ocr, &store.dir())
        }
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

fn relative(path: &Path, root: &Path) -> String {
    path.strip_prefix(root).unwrap_or(path).display().to_string()
}

fn human_bytes(bytes: u64) -> String {
    match bytes {
        b if b >= 1 << 20 => format!("{:.1} Mo", b as f64 / (1 << 20) as f64),
        b if b >= 1 << 10 => format!("{:.1} Ko", b as f64 / 1024.0),
        b => format!("{b} o"),
    }
}

fn open(index_dir: &Path) -> Result<(DiskIndex, std::time::Duration), String> {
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

/// `ocr` : `None` si l'OCR est désactivé, sinon le chemin éventuel de Tesseract.
fn run_index(
    dir: &Path,
    excludes: Vec<String>,
    verbose: bool,
    ocr: Option<Option<PathBuf>>,
    index_dir: &Path,
) -> Result<(), String> {
    if !dir.is_dir() {
        return Err(format!("« {} » n'est pas un dossier", dir.display()));
    }
    // Chemins absolus : l'index doit rester valable quel que soit le dossier
    // depuis lequel on lance la recherche.
    let root = std::path::absolute(dir).map_err(|e| e.to_string())?;
    let mut options = BuildOptions::default();
    options.excludes.extend(excludes);
    if let Some(explicit) = ocr {
        let exe = ocr::locate(explicit.as_deref()).ok_or_else(|| ocr::OcrError::NotFound.to_string())?;
        let engine =
            ocr::Ocr::new(exe.clone(), Some(index_dir.join("ocr-cache"))).map_err(|e| e.to_string())?;
        eprintln!("OCR : {} ({})", exe.display(), engine.languages());
        options.ocr = Some(engine);
    }

    let start = Instant::now();
    let report = build_index(&root, &options);
    let build_time = start.elapsed();

    // Un dossier d'index ne contient qu'un dossier indexé à la fois (plusieurs
    // dossiers : plus tard). On prévient avant d'écraser celui d'un autre.
    if let Ok(previous) = DiskIndex::open(index_dir)
        && previous.root() != root
    {
        eprintln!(
            "attention : l'index de « {} » est remplacé par celui de « {} » (utilise --index-dir pour garder les deux)",
            previous.root().display(),
            root.display()
        );
    }

    let start = Instant::now();
    let saved = store::save(&report.index, &root, index_dir).map_err(|e| e.to_string())?;
    let save_time = start.elapsed();

    let index = &report.index;
    println!("dossier indexé      : {}", root.display());
    println!("documents           : {}", index.doc_count());
    println!("termes distincts    : {}", index.term_count());
    println!("occurrences         : {}", index.position_count());
    println!("indexation          : {build_time:.0?}");
    println!(
        "enregistrement      : {save_time:.0?} ({}, génération {})",
        human_bytes(saved.segment_bytes),
        saved.generation
    );
    println!("fichier             : {}", saved.segment_path.display());
    if let Some(stats) = report.ocr {
        println!(
            "OCR                 : {} reconnue(s), {} depuis le cache, {} échec(s), {} page(s) scannée(s) non prise(s) en charge",
            stats.recognized, stats.cached, stats.failures, stats.unsupported_pages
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
    if !report.failed.is_empty() {
        if verbose {
            eprintln!("{} fichier(s) illisible(s) :", report.failed.len());
            for (path, reason) in &report.failed {
                eprintln!("  {} : {reason}", relative(path, &root));
            }
        } else {
            eprintln!(
                "{} fichier(s) illisible(s) ignoré(s) (détails avec --verbose)",
                report.failed.len()
            );
        }
    }
    Ok(())
}

fn run_search(query: &str, limit: usize, show_scores: bool, index_dir: &Path) -> Result<(), String> {
    let (index, load_time) = open(index_dir)?;
    let start = Instant::now();
    let outcome = search(&index, query).map_err(|e| e.to_string())?;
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
    let root = index.root();
    for hit in outcome.hits.iter().take(limit) {
        let path = relative(&index.doc(hit.doc).path, root);
        let location = hit.location.map(|l| format!("  ({l})")).unwrap_or_default();
        if show_scores {
            println!("{:>7.3}  {path}{location}", hit.score);
        } else {
            println!("{path}{location}");
        }
    }
    let total = outcome.hits.len();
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
    let french = index
        .docs()
        .iter()
        .filter(|d| d.language == Language::French)
        .count();
    let unaccented = index.unaccented_count().map_err(|e| e.to_string())?;
    println!("dossier indexé      : {}", index.root().display());
    println!("documents           : {}", index.doc_count());
    println!("  dont français     : {french}");
    println!("  dont anglais      : {}", index.doc_count() as usize - french);
    println!("termes distincts    : {}", index.term_count());
    println!("clés sans accents   : {unaccented}");
    println!(
        "fichier             : {} ({})",
        index.segment_path().display(),
        human_bytes(index.segment_bytes() as u64)
    );
    println!("génération          : {}", index.generation());
    println!("chargement          : {load_time:.0?}");
    Ok(())
}
