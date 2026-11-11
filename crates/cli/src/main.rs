//! `indexfiles` : interface en ligne de commande du moteur.
//!
//! Au jalon 1, l'index vit en mémoire : il est reconstruit à chaque commande.

use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::time::{Duration, Instant};

use clap::{Args, Parser, Subcommand};
use indexfiles_core::{BuildOptions, BuildReport, build_index, search};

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
    /// Indexe un dossier puis exécute une requête booléenne.
    ///
    /// Syntaxe : `a b` (ET implicite), `a AND b`, `a OR b`, `NOT a` ou `-a`,
    /// parenthèses. Opérateurs en MAJUSCULES.
    Search {
        /// Dossier à indexer.
        dir: PathBuf,
        /// La requête, entre guillemets.
        query: String,
        /// Nombre maximal de résultats affichés.
        #[arg(long, default_value_t = 50)]
        limit: usize,
        #[command(flatten)]
        common: CommonArgs,
    },
    /// Indexe un dossier et affiche des statistiques.
    Stats {
        /// Dossier à indexer.
        dir: PathBuf,
        #[command(flatten)]
        common: CommonArgs,
    },
}

#[derive(Args)]
struct CommonArgs {
    /// Exclut un nom de fichier ou de dossier (`build`, `*.log`…). Répétable.
    /// S'ajoute aux exclusions par défaut (.git, node_modules, target…).
    #[arg(long = "exclude", value_name = "MOTIF")]
    excludes: Vec<String>,
    /// Liste les fichiers qui n'ont pas pu être lus.
    #[arg(short, long)]
    verbose: bool,
}

fn main() -> ExitCode {
    let cli = Cli::parse();
    match cli.command {
        Command::Search {
            dir,
            query,
            limit,
            common,
        } => run_search(&dir, &query, limit, &common),
        Command::Stats { dir, common } => run_stats(&dir, &common),
    }
}

fn build(dir: &Path, common: &CommonArgs) -> Option<(BuildReport, Duration)> {
    if !dir.is_dir() {
        eprintln!("erreur : « {} » n'est pas un dossier", dir.display());
        return None;
    }
    let mut options = BuildOptions::default();
    options.excludes.extend(common.excludes.iter().cloned());
    let start = Instant::now();
    let report = build_index(dir, &options);
    Some((report, start.elapsed()))
}

fn print_failures(report: &BuildReport, dir: &Path, verbose: bool) {
    if report.failed.is_empty() {
        return;
    }
    if verbose {
        eprintln!("{} fichier(s) illisible(s) :", report.failed.len());
        for (path, reason) in &report.failed {
            eprintln!("  {} : {reason}", relative(path, dir));
        }
    } else {
        eprintln!(
            "{} fichier(s) illisible(s) ignoré(s) (détails avec --verbose)",
            report.failed.len()
        );
    }
}

fn relative(path: &Path, root: &Path) -> String {
    path.strip_prefix(root).unwrap_or(path).display().to_string()
}

fn run_search(dir: &Path, query: &str, limit: usize, common: &CommonArgs) -> ExitCode {
    let Some((report, build_time)) = build(dir, common) else {
        return ExitCode::from(2);
    };
    let index = &report.index;
    let start = Instant::now();
    let outcome = match search(index, query) {
        Ok(outcome) => outcome,
        Err(e) => {
            eprintln!("erreur de requête : {e}");
            return ExitCode::from(2);
        }
    };
    let search_time = start.elapsed();

    if outcome.only_stopwords {
        eprintln!("la requête ne contient que des mots vides (le, de, the…) : rien à chercher");
    }
    let mut hits: Vec<_> = outcome
        .hits
        .iter()
        .map(|h| (relative(&index.doc(h.doc).path, dir), h.location))
        .collect();
    hits.sort_by(|a, b| a.0.cmp(&b.0));
    for (path, location) in hits.iter().take(limit) {
        match location {
            Some(loc) => println!("{path}  ({loc})"),
            None => println!("{path}"),
        }
    }
    if hits.len() > limit {
        println!("… et {} autre(s) (--limit pour en voir plus)", hits.len() - limit);
    }
    eprintln!(
        "{} résultat(s) — {} document(s) indexé(s) en {:.0?}, recherche en {:.0?}",
        hits.len(),
        index.doc_count(),
        build_time,
        search_time
    );
    print_failures(&report, dir, common.verbose);
    ExitCode::SUCCESS
}

fn run_stats(dir: &Path, common: &CommonArgs) -> ExitCode {
    let Some((report, build_time)) = build(dir, common) else {
        return ExitCode::from(2);
    };
    let index = &report.index;
    let french = index
        .docs()
        .iter()
        .filter(|d| d.language == indexfiles_core::analysis::Language::French)
        .count();
    println!("documents indexés   : {}", index.doc_count());
    println!("  dont français     : {french}");
    println!("  dont anglais      : {}", index.doc_count() as usize - french);
    println!("formats ignorés     : {}", report.unsupported);
    println!("fichiers illisibles : {}", report.failed.len());
    println!("termes distincts    : {}", index.term_count());
    println!("postings            : {}", index.posting_count());
    println!("occurrences         : {}", index.position_count());
    println!("temps d'indexation  : {build_time:.0?}");
    print_failures(&report, dir, common.verbose);
    ExitCode::SUCCESS
}
