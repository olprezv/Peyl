//! Banc d'essai d'IndexFiles (jalon 7).
//!
//! ```text
//! indexfiles-bench corpus <dossier> [--files N] [--seed S]
//! indexfiles-bench index  <corpus> --index-dir D [--touch N] [--normal-priority]
//! indexfiles-bench search --index-dir D --suite synth|rust [--runs N]
//! ```
//!
//! `index` et `search` sont des processus séparés : le pic de mémoire de
//! chacun ne mélange pas l'indexation et la recherche. Les résultats sont
//! écrits en Markdown, prêts à coller dans `docs/jalon7.md`.
//!
//! Aucun profileur externe : les phases sont chronométrées à la main, ce qui
//! suffit à savoir où va le temps (et ne demande rien d'installer).

#![deny(unsafe_code)]

mod corpus;
mod formats;
mod profile;
mod suite;

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use clap::{Parser, Subcommand};
use indexfiles_core::extract::{self, ExtractOptions};
use indexfiles_core::index::IndexRead;
use indexfiles_core::query::{self, boolean, plan, rank};
use indexfiles_core::sync::Timings;
use indexfiles_core::{BuildOptions, DiskIndex, Index, SyncReport, snippet, sync, watch};

#[derive(Parser)]
#[command(name = "indexfiles-bench", about = "Banc d'essai d'IndexFiles")]
struct Cli {
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    /// Génère un corpus synthétique déterministe.
    Corpus {
        out: PathBuf,
        #[arg(long, default_value_t = 20_000)]
        files: usize,
        #[arg(long, default_value_t = 7)]
        seed: u64,
    },
    /// Indexe un dossier (première indexation, passe sans changement,
    /// reconstruction à chaud) et mesure chaque phase.
    Index {
        corpus: PathBuf,
        #[arg(long)]
        index_dir: PathBuf,
        /// Modifie N fichiers texte du corpus généré, puis mesure la passe
        /// incrémentale.
        #[arg(long, default_value_t = 0)]
        touch: usize,
        /// Garde la priorité normale (par défaut : basse, comme le CLI).
        #[arg(long)]
        normal_priority: bool,
        /// Ne refait pas la reconstruction à chaud.
        #[arg(long)]
        no_rebuild: bool,
        /// Threads d'extraction (par défaut : celui du moteur).
        #[arg(long)]
        threads: Option<usize>,
    },
    /// Chronomètre l'extraction et l'analyse, par type de fichier, sans
    /// écrire d'index (profil de l'indexation).
    Extract {
        corpus: PathBuf,
        /// Ne traite qu'un fichier sur N (pour un gros corpus).
        #[arg(long, default_value_t = 1)]
        every: usize,
        /// Lit la taille et la date avant l'extraction, comme `sync`.
        #[arg(long)]
        stat_first: bool,
    },
    /// Chronomètre l'analyse étape par étape, sur des textes déjà extraits
    /// (jalon 9).
    Analyze {
        corpus: PathBuf,
        /// Ne garde qu'un fichier sur N (les textes restent en mémoire).
        #[arg(long, default_value_t = 8)]
        every: usize,
    },
    /// Fusionne tout l'index en un seul segment (jalon 8 : comparer deux
    /// index octet pour octet, quel que soit leur découpage en segments).
    Compact {
        #[arg(long)]
        index_dir: PathBuf,
    },
    /// Chronomètre le listing de dossiers pour l'explorateur (jalon 10) :
    /// lecture, tri par nom, tri par date, recherche par nom dans un index.
    Browse {
        dirs: Vec<PathBuf>,
        #[arg(long, default_value_t = 10)]
        runs: usize,
        /// Un index où mesurer la recherche par nom (`names::by_name`).
        #[arg(long)]
        index_dir: Option<PathBuf>,
        /// Les mots de la recherche par nom.
        #[arg(long, default_value = "cours")]
        name: String,
    },
    /// Catalogue des noms sur le disque (jalon 21) : parcours, écriture,
    /// taille du fichier, mémoire et vitesse du lecteur. `--open-only` : ouvre
    /// seulement le catalogue déjà écrit (mémoire d'un processus neuf).
    Names {
        dirs: Vec<PathBuf>,
        #[arg(long)]
        index_dir: PathBuf,
        #[arg(long, default_value_t = 10)]
        runs: usize,
        #[arg(long)]
        open_only: bool,
        /// Jalon 23 : mesure aussi la recherche limitée à ce dossier, et un
        /// changement (ce dossier relu comme si le watcher l'avait signalé),
        /// puis le rebasage.
        #[arg(long)]
        scope: Option<PathBuf>,
    },
    /// Jalon 23 : fichiers au contenu identique dans un dossier (lecture
    /// seule) : premier passage, puis passage suivant (tout en mémoire).
    Duplicates { dir: PathBuf },
    /// Mesure l'ouverture de l'index, les requêtes et les extraits.
    Search {
        #[arg(long)]
        index_dir: PathBuf,
        #[arg(long, default_value = "synth")]
        suite: String,
        #[arg(long, default_value_t = 20)]
        runs: usize,
    },
}

fn main() {
    let cli = Cli::parse();
    let result = match cli.command {
        Command::Corpus { out, files, seed } => run_corpus(&out, files, seed),
        Command::Index {
            corpus,
            index_dir,
            touch,
            normal_priority,
            no_rebuild,
            threads,
        } => run_index(&corpus, &index_dir, touch, normal_priority, no_rebuild, threads),
        Command::Search {
            index_dir,
            suite,
            runs,
        } => run_search(&index_dir, &suite, runs),
        Command::Extract {
            corpus,
            every,
            stat_first,
        } => run_extract(&corpus, every, stat_first),
        Command::Compact { index_dir } => run_compact(&index_dir),
        Command::Analyze { corpus, every } => profile::run_analyze(&corpus, every),
        Command::Browse {
            dirs,
            runs,
            index_dir,
            name,
        } => run_browse(&dirs, runs, index_dir.as_deref(), &name),
        Command::Names {
            dirs,
            index_dir,
            runs,
            open_only,
            scope,
        } => run_names(&dirs, &index_dir, runs, open_only, scope.as_deref()),
        Command::Duplicates { dir } => run_duplicates(&dir),
    };
    if let Err(e) = result {
        eprintln!("erreur : {e}");
        std::process::exit(1);
    }
}

fn run_duplicates(dir: &Path) -> Result<(), String> {
    use indexfiles_core::duplicates::{Finder, Limits, candidates_in};
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_nanos() as u64);
    let start = Instant::now();
    let candidates = candidates_in(dir, now).map_err(|e| e.to_string())?;
    println!(
        "{} fichiers candidats, listés en {:?}",
        candidates.len(),
        start.elapsed()
    );
    let mut finder = Finder::new();
    for pass in 1..=3 {
        let start = Instant::now();
        let found = finder.find(&candidates, Limits::default());
        let copies: usize = found.groups.iter().map(|g| g.copies.len()).sum();
        let bytes: u64 = found.groups.iter().map(|g| g.size * g.copies.len() as u64).sum();
        println!(
            "passage {pass} : {} groupes, {copies} copies en trop ({:.1} Mo){} en {:?}",
            found.groups.len(),
            bytes as f64 / 1e6,
            if found.partial { ", lecture à finir" } else { "" },
            start.elapsed()
        );
    }
    Ok(())
}

fn run_compact(index_dir: &Path) -> Result<(), String> {
    let snapshot = DiskIndex::open(index_dir).map_err(|e| e.to_string())?;
    let index = Index::open_roots(index_dir, snapshot.roots(), snapshot.ocr()).map_err(|e| e.to_string())?;
    drop(snapshot);
    let start = Instant::now();
    match index.compact().map_err(|e| e.to_string())? {
        Some(report) => println!(
            "{} segment(s) fusionnés : {} documents, {}, en {:.1?}",
            report.inputs,
            report.docs,
            mb(report.bytes),
            start.elapsed()
        ),
        None => println!("déjà compact"),
    }
    Ok(())
}

fn run_corpus(out: &Path, files: usize, seed: u64) -> Result<(), String> {
    let start = Instant::now();
    let s = corpus::generate(out, files, seed).map_err(|e| e.to_string())?;
    println!(
        "corpus : {} fichiers, {}, {} chemin(s) de plus de 260 caractères, en {:.1?}",
        s.files,
        mb(s.bytes),
        s.long_paths,
        start.elapsed()
    );
    for (kind, n) in &s.by_kind {
        println!("  {kind:<20} {n}");
    }
    Ok(())
}

// ─── Indexation ───────────────────────────────────────────────────────────

/// Fichier déposé dans un dossier d'index créé par le banc d'essai : seul un
/// tel dossier peut être vidé.
const INDEX_MARKER: &str = ".indexfiles-bench-index";

fn fresh_index_dir(dir: &Path) -> Result<(), String> {
    if dir.exists() {
        let empty = std::fs::read_dir(dir)
            .map_err(|e| e.to_string())?
            .next()
            .is_none();
        if !empty && !dir.join(INDEX_MARKER).exists() {
            return Err(format!(
                "{} n'est pas vide et n'a pas été créé par le banc d'essai : refusé",
                dir.display()
            ));
        }
        std::fs::remove_dir_all(dir).map_err(|e| e.to_string())?;
    }
    std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    std::fs::write(dir.join(INDEX_MARKER), "").map_err(|e| e.to_string())
}

struct PassResult {
    label: &'static str,
    total: Duration,
    merge: Duration,
    report: SyncReport,
}

fn pass(
    label: &'static str,
    index: &Index,
    root: &Path,
    options: &BuildOptions,
) -> Result<PassResult, String> {
    let start = Instant::now();
    let report = sync(index, root, options).map_err(|e| e.to_string())?;
    let merge_start = Instant::now();
    while index.maybe_merge().map_err(|e| e.to_string())?.is_some() {}
    let merge = merge_start.elapsed();
    Ok(PassResult {
        label,
        total: start.elapsed(),
        merge,
        report,
    })
}

fn run_index(
    corpus_dir: &Path,
    index_dir: &Path,
    touch: usize,
    normal_priority: bool,
    no_rebuild: bool,
    threads: Option<usize>,
) -> Result<(), String> {
    if !normal_priority {
        let _ = watch::lower_priority();
    }
    let root = std::path::absolute(corpus_dir).map_err(|e| e.to_string())?;
    let drive = root.ancestors().last().unwrap_or(&root).to_path_buf();
    let root = indexfiles_core::walk::disk_case(&drive, &root);
    fresh_index_dir(index_dir)?;
    let mut options = BuildOptions::default();
    if let Some(n) = threads {
        options.threads = n;
    }
    let index = Index::open(index_dir, &root, false).map_err(|e| e.to_string())?;

    let mut passes = Vec::new();
    passes.push(pass("première indexation", &index, &root, &options)?);
    let after_first = memory();
    passes.push(pass("passe sans changement", &index, &root, &options)?);
    if touch > 0 {
        let touched = touch_files(&root, touch)?;
        passes.push(pass("après modification", &index, &root, &options)?);
        eprintln!("{touched} fichier(s) modifié(s)");
    }
    if !no_rebuild {
        index.rebuild();
        passes.push(pass("reconstruction (à chaud)", &index, &root, &options)?);
    }

    let snapshot = index.snapshot();
    println!("## Indexation de `{}`\n", root.display());
    println!(
        "- documents : {} ; segments : {} ({}) ; termes : {}",
        snapshot.doc_count(),
        snapshot.segments().len(),
        mb(snapshot.segment_bytes()),
        snapshot.term_count().unwrap_or(0)
    );
    println!(
        "- priorité : {} ; threads d'extraction : {}",
        if normal_priority { "normale" } else { "basse" },
        options.threads
    );
    if let Some(m) = after_first {
        println!(
            "- mémoire après la première indexation : pic {} (working set), privée {}",
            mb(m.peak_working_set as u64),
            mb(m.private as u64)
        );
    }
    if let Some(m) = memory() {
        println!(
            "- pic de mémoire du processus : {}",
            mb(m.peak_working_set as u64)
        );
    }
    println!();
    println!(
        "| passe | total | parcours | taille/date | lecture+extraction | analyse | ajout au lot | attente | inactivité des threads | écriture | fusions | lus | débit | ajoutés | inchangés | illisibles |"
    );
    println!("|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|");
    for p in &passes {
        let t: &Timings = &p.report.timings;
        let rate = if p.total.as_secs_f64() > 0.0 {
            format!("{:.1} Mo/s", t.bytes as f64 / 1e6 / p.total.as_secs_f64())
        } else {
            "-".into()
        };
        println!(
            "| {} | {} | {} | {} | {} | {} | {} | {} | {} | {} | {} | {} | {} | {} | {} | {} |",
            p.label,
            secs(p.total),
            secs(t.walk),
            secs(t.stat),
            secs(t.extract),
            secs(t.analyze),
            secs(t.insert),
            secs(t.wait),
            secs(t.idle),
            secs(t.write),
            secs(p.merge),
            mb(t.bytes),
            rate,
            p.report.added + p.report.modified,
            p.report.unchanged,
            p.report.failed.len()
        );
    }
    let failed = &passes[0].report.failed;
    if !failed.is_empty() {
        eprintln!("{} fichier(s) illisible(s), par exemple :", failed.len());
        for (path, why) in failed.iter().take(5) {
            eprintln!("  {} : {why}", path.display());
        }
    }
    Ok(())
}

/// Ajoute une ligne à `n` fichiers `.txt` du corpus généré.
fn touch_files(root: &Path, n: usize) -> Result<usize, String> {
    if !root.join(corpus::MARKER).exists() {
        return Err("--touch ne modifie qu'un corpus généré par `corpus`".into());
    }
    let mut done = 0;
    for entry in indexfiles_core::walk::files(root, &[]) {
        let Ok(path) = entry else { continue };
        if done >= n {
            break;
        }
        if path.extension().is_some_and(|e| e == "txt") {
            use std::io::Write;
            let mut f = std::fs::OpenOptions::new()
                .append(true)
                .open(&path)
                .map_err(|e| e.to_string())?;
            writeln!(f, "\nligne ajoutée par le banc d'essai").map_err(|e| e.to_string())?;
            done += 1;
        }
    }
    Ok(done)
}

// ─── Profil de l'extraction ───────────────────────────────────────────────

#[derive(Default)]
struct KindStats {
    files: usize,
    bytes: u64,
    extract: Duration,
    analyze: Duration,
    slowest: (Duration, String),
}

fn run_extract(corpus_dir: &Path, every: usize, stat_first: bool) -> Result<(), String> {
    let mut by_ext: std::collections::BTreeMap<String, KindStats> = Default::default();
    let options = ExtractOptions::default();
    let mut index = indexfiles_core::InMemoryIndex::new();
    let total = Instant::now();
    for (i, entry) in indexfiles_core::walk::files(corpus_dir, &BuildOptions::default().excludes).enumerate()
    {
        let Ok(path) = entry else { continue };
        if i % every.max(1) != 0 || extract::file_kind(&path).is_none() {
            continue;
        }
        let ext = path
            .extension()
            .map_or_else(String::new, |e| e.to_string_lossy().to_ascii_lowercase());
        let stats = by_ext.entry(ext).or_default();
        if stat_first {
            let _ = std::fs::metadata(&path);
        }
        let start = Instant::now();
        let extracted = extract::extract_file(&path, &options);
        let took = start.elapsed();
        stats.extract += took;
        if took > stats.slowest.0 {
            stats.slowest = (took, short_name(&path));
        }
        if let Ok(extracted) = extracted {
            let size = std::fs::metadata(&path).map_or(0, |m| m.len());
            stats.files += 1;
            stats.bytes += size;
            let start = Instant::now();
            index.add_document(path, Default::default(), &extracted);
            stats.analyze += start.elapsed();
            // Garde la mémoire bornée : l'index n'est qu'un banc d'essai.
            if index.approx_bytes() > 256 << 20 {
                index = indexfiles_core::InMemoryIndex::new();
            }
        }
    }
    println!(
        "## Profil de l'extraction (`{}`, 1 fichier sur {every})\n",
        corpus_dir.display()
    );
    println!("total : {}\n", secs(total.elapsed()));
    println!("| type | fichiers | taille | extraction | débit | analyse | débit | le plus lent |");
    println!("|---|---|---|---|---|---|---|---|");
    let rate = |bytes: u64, d: Duration| {
        if d.is_zero() {
            "-".to_string()
        } else {
            format!("{:.1} Mo/s", bytes as f64 / 1e6 / d.as_secs_f64())
        }
    };
    for (ext, s) in &by_ext {
        println!(
            "| {ext} | {} | {} | {} | {} | {} | {} | {} ({}) |",
            s.files,
            mb(s.bytes),
            secs(s.extract),
            rate(s.bytes, s.extract),
            secs(s.analyze),
            rate(s.bytes, s.analyze),
            secs(s.slowest.0),
            s.slowest.1
        );
    }
    Ok(())
}

// ─── Recherche ────────────────────────────────────────────────────────────

/// Durées d'une requête, phase par phase.
#[derive(Default, Clone, Copy)]
struct Phases {
    parse: Duration,
    plan: Duration,
    eval: Duration,
    score: Duration,
    locate: Duration,
    sort: Duration,
}

/// Résultats demandés par recherche, comme la fenêtre de l'application.
const TOP: usize = 50;

/// La recherche de [`indexfiles_core::search_top`] (les `TOP` meilleurs),
/// refaite pas à pas avec un chronomètre.
fn profiled(index: &DiskIndex, input: &str) -> (Phases, usize) {
    let mut p = Phases::default();
    let t = Instant::now();
    let parsed = query::parse(input).expect("requête valide");
    p.parse = t.elapsed();
    let t = Instant::now();
    let plan = plan::build(index, &parsed).expect("index lisible");
    p.plan = t.elapsed();
    let t = Instant::now();
    let docs = match boolean::evaluate(index, &plan.root, &plan.leaves) {
        boolean::Eval::Unconstrained => Vec::new(),
        boolean::Eval::Docs(docs) => docs,
    };
    p.eval = t.elapsed();
    let total = docs.len();
    let t = Instant::now();
    let scores = rank::scores(index, &plan, &docs).expect("index lisible");
    p.score = t.elapsed();
    let t = Instant::now();
    let ranked = query::best(index, docs.into_iter().zip(scores).collect(), TOP);
    p.sort = t.elapsed();
    let t = Instant::now();
    let mut kept: Vec<u32> = ranked.iter().map(|r| r.0).collect();
    kept.sort_unstable();
    let _ = rank::first_positions(index, &plan, &kept).expect("index lisible");
    p.locate = t.elapsed();
    (p, total)
}

fn run_search(index_dir: &Path, suite_name: &str, runs: usize) -> Result<(), String> {
    let suite = suite::by_name(suite_name).ok_or_else(|| format!("suite inconnue : {suite_name}"))?;
    let before = memory();
    let start = Instant::now();
    let index = DiskIndex::open(index_dir).map_err(|e| e.to_string())?;
    let first_open = start.elapsed();
    let after = memory();
    let mut opens = Vec::new();
    for _ in 0..5 {
        let start = Instant::now();
        drop(DiskIndex::open(index_dir).map_err(|e| e.to_string())?);
        opens.push(start.elapsed());
    }

    println!("## Recherche (`{}`, suite `{suite_name}`)\n", index_dir.display());
    println!(
        "- documents : {} ; segments : {} ({})",
        index.doc_count(),
        index.segments().len(),
        mb(index.segment_bytes())
    );
    println!(
        "- ouverture : {} la première fois, médiane {} ensuite",
        ms(first_open),
        ms(median(&mut opens))
    );
    if let (Some(b), Some(a)) = (before, after) {
        println!(
            "- mémoire : {} avant l'ouverture, {} après (working set), privée {}",
            mb(b.working_set as u64),
            mb(a.working_set as u64),
            mb(a.private as u64)
        );
    }
    // Le rang des chemins (jalon 8) : calculé à la première recherche à plus de
    // 1 000 résultats ; on le chronomètre à part.
    let start = Instant::now();
    let ranked = index.path_ranks().is_some();
    if ranked {
        println!("- rang des chemins : {} la première fois", ms(start.elapsed()));
    }
    // Coût du simple parcours du vocabulaire (ce que fait la recherche approchée).
    // Le premier construit le vocabulaire à plat ; les suivants le parcourent.
    let mut terms = 0usize;
    let start = Instant::now();
    index
        .for_each_term(&mut |_, _| terms += 1)
        .map_err(|e| e.to_string())?;
    println!(
        "- vocabulaire mis à plat : {} la première fois, {} en mémoire",
        ms(start.elapsed()),
        mb(index.vocabulary_bytes() as u64)
    );
    let mut scans = Vec::new();
    for _ in 0..5 {
        let start = Instant::now();
        terms = 0;
        index
            .for_each_term(&mut |_, _| terms += 1)
            .map_err(|e| e.to_string())?;
        scans.push(start.elapsed());
    }
    println!(
        "- parcours du vocabulaire ({terms} termes) : {} (médiane de 5)",
        ms(median(&mut scans))
    );
    println!();
    println!(
        "| type | requête | résultats | médiane (50 premiers) | p95 | tout trier (médiane) | analyse+plan | booléen | score | sélection+tri | localisation |"
    );
    println!("|---|---|---|---|---|---|---|---|---|---|---|");
    let mut snippet_rows = Vec::new();
    for q in suite {
        // Deux passages pour chauffer les caches, puis les mesures.
        for _ in 0..2 {
            let _ = indexfiles_core::search_top(&index, q.text, TOP);
        }
        let mut totals = Vec::with_capacity(runs);
        let mut hits = 0;
        let mut top = Vec::new();
        for _ in 0..runs {
            let start = Instant::now();
            let outcome = indexfiles_core::search_top(&index, q.text, TOP).map_err(|e| e.to_string())?;
            totals.push(start.elapsed());
            hits = outcome.total;
            top = outcome.hits.iter().take(8).map(|h| h.doc).collect::<Vec<_>>();
        }
        let mut full: Vec<Duration> = (0..runs.min(10))
            .map(|_| {
                let start = Instant::now();
                let _ = indexfiles_core::search(&index, q.text);
                start.elapsed()
            })
            .collect();
        let mut phases: Vec<Phases> = (0..runs.min(10)).map(|_| profiled(&index, q.text).0).collect();
        let med = |f: fn(&Phases) -> Duration, phases: &mut Vec<Phases>| {
            let mut v: Vec<Duration> = phases.iter().map(f).collect();
            median(&mut v)
        };
        println!(
            "| {} | `{}` | {} | {} | {} | {} | {} | {} | {} | {} | {} |",
            q.kind,
            q.text.replace('|', "\\|"),
            hits,
            ms(median(&mut totals)),
            ms(percentile(&mut totals, 0.95)),
            ms(median(&mut full)),
            ms(med(|p| p.parse + p.plan, &mut phases)),
            ms(med(|p| p.eval, &mut phases)),
            ms(med(|p| p.score, &mut phases)),
            ms(med(|p| p.sort, &mut phases)),
            ms(med(|p| p.locate, &mut phases)),
        );
        if !top.is_empty() {
            snippet_rows.push((q.text, top));
        }
    }

    // Extraits : les 8 premiers résultats, comme la fenêtre de l'application.
    println!("\n### Extraits (8 premiers résultats, relus depuis le disque)\n");
    println!(
        "| requête | extraits | total (un appel, comme l'application) | relecture la plus lente | fichier |"
    );
    println!("|---|---|---|---|---|");
    let options = ExtractOptions::default();
    for (text, top) in &snippet_rows {
        // Un seul appel pour les 8 documents : la requête n'est résolue qu'une fois.
        let start = Instant::now();
        let result = snippet::snippets(&index, text, top, &options).map_err(|e| e.to_string())?;
        let total = start.elapsed();
        let ok = result.iter().filter(|r| r.is_ok()).count();
        // Relecture seule de chaque document (extraction + découpage).
        let mut slowest = (Duration::ZERO, String::new());
        for &doc in top {
            let t = Instant::now();
            let _ = snippet::load(index.doc(doc), &options);
            if t.elapsed() > slowest.0 {
                slowest = (t.elapsed(), short_name(&index.doc(doc).path));
            }
        }
        println!(
            "| `{}` | {ok}/{} | {} | {} | {} |",
            text.replace('|', "\\|"),
            top.len(),
            ms(total),
            ms(slowest.0),
            slowest.1
        );
    }
    largest_pdf_snippet(&index, &options)?;
    if let Some(m) = memory() {
        println!(
            "\n- pic de mémoire du processus : {}",
            mb(m.peak_working_set as u64)
        );
    }
    Ok(())
}

/// Extrait du plus gros PDF de l'index, sur un mot de sa dernière page (le
/// pire cas : tout le document est relu avant de trouver l'occurrence).
fn largest_pdf_snippet(index: &DiskIndex, options: &ExtractOptions<'_>) -> Result<(), String> {
    let Some(doc) = (0..index.doc_count())
        .filter(|&d| {
            index
                .doc(d)
                .path
                .extension()
                .is_some_and(|e| e.eq_ignore_ascii_case("pdf"))
        })
        .max_by_key(|&d| index.doc(d).token_count)
    else {
        return Ok(());
    };
    let meta = index.doc(doc);
    let extracted = extract::extract_file(&meta.path, options).map_err(|e| e.to_string())?;
    let pages = extracted.units();
    let Some(word) = pages.last().and_then(|p| {
        p.split_whitespace()
            .filter(|w| w.chars().all(char::is_alphabetic))
            .max_by_key(|w| w.len())
    }) else {
        return Ok(());
    };
    let mut times = Vec::new();
    for _ in 0..3 {
        let start = Instant::now();
        let r = snippet::snippets(index, word, &[doc], options).map_err(|e| e.to_string())?;
        times.push(start.elapsed());
        if let Some(Err(e)) = r.first() {
            return Err(format!("extrait du gros PDF : {e}"));
        }
    }
    println!(
        "\n- plus gros PDF : {} ({} pages, {} tokens, {}) : extrait de « {word} » en {} (médiane de 3)",
        short_name(&meta.path),
        pages.len(),
        meta.token_count,
        mb(meta.stamp.size),
        ms(median(&mut times))
    );
    Ok(())
}

fn private() -> u64 {
    memory().map_or(0, |m| m.private as u64)
}

fn run_names(
    dirs: &[PathBuf],
    index_dir: &Path,
    runs: usize,
    open_only: bool,
    scope: Option<&Path>,
) -> Result<(), String> {
    use indexfiles_core::query::names::{Catalog, ScanLimits};
    use indexfiles_core::store::catalog::{self, CatalogFile};
    let queries = [
        "td3",
        "cours",
        "a",
        "pdf type:pdf",
        "rapport dans:documents",
        "zzzz",
    ];
    let catalog = if open_only {
        None
    } else {
        let excludes: Vec<String> = indexfiles_core::walk::DEFAULT_EXCLUDES
            .iter()
            .map(|s| s.to_string())
            .collect();
        let before = private();
        let start = Instant::now();
        let catalog = Catalog::scan_roots(dirs, &excludes, ScanLimits::default());
        println!(
            "parcours : {} entrées en {} (complet : {}), catalogue en mémoire : +{} (tampons {}, {:.1} octets par entrée)",
            catalog.len(),
            ms(start.elapsed()),
            catalog.is_complete(),
            mb(private().saturating_sub(before)),
            mb(catalog.memory_bytes() as u64),
            catalog.memory_bytes() as f64 / catalog.len().max(1) as f64
        );
        let start = Instant::now();
        let image = catalog.image().map_err(|e| e.to_string())?;
        let encoded = start.elapsed();
        let saved = image.save(index_dir).map_err(|e| e.to_string())?;
        println!(
            "écriture : {} octets ({:.1} par entrée), encodage {} (sous le verrou), en tout {}",
            saved.bytes,
            saved.bytes as f64 / saved.entries.max(1) as f64,
            ms(encoded),
            ms(start.elapsed())
        );
        Some(catalog)
    };
    let before = private();
    let start = Instant::now();
    let file = CatalogFile::open(index_dir).map_err(|e| e.to_string())?;
    let opened = start.elapsed();
    println!(
        "lecteur : ouvert en {}, {} entrées, tampons {} ({:.1} octets par entrée, dont {:.1} de noms : {:.1} hors noms), mémoire privée +{}, génération {}",
        ms(opened),
        file.len(),
        mb(file.memory_bytes() as u64),
        file.memory_bytes() as f64 / file.len().max(1) as f64,
        file.name_bytes() as f64 / file.len().max(1) as f64,
        (file.memory_bytes() - file.name_bytes()) as f64 / file.len().max(1) as f64,
        mb(private().saturating_sub(before)),
        catalog::read_generation(index_dir).map_err(|e| e.to_string())?
    );
    for query in queries {
        let mut times = Vec::new();
        let mut found = (Vec::new(), 0);
        for _ in 0..runs.max(1) {
            let start = Instant::now();
            found = file.search(query, None, 50);
            times.push(start.elapsed());
        }
        let mut line = format!(
            "  {query:<26} {:>8} résultats, lecteur {}",
            found.1,
            ms(median(&mut times))
        );
        if let Some(catalog) = &catalog {
            let mut times = Vec::new();
            let mut expected = (Vec::new(), 0);
            for _ in 0..runs.max(1) {
                let start = Instant::now();
                expected = catalog.search(query, None, 50);
                times.push(start.elapsed());
            }
            line += &format!(
                ", en mémoire {}{}",
                ms(median(&mut times)),
                if expected == found {
                    ""
                } else {
                    "  ** DIFFÉRENT **"
                }
            );
        }
        println!("{line}");
    }
    if let (Some(scope), Some(catalog)) = (scope, catalog) {
        names_scoped(catalog, &file, scope, &queries, runs, dirs)?;
    }
    Ok(())
}

/// Jalon 23 : recherche limitée à `scope`, puis `scope` relu comme un
/// changement du watcher (changements gardés à part), recherche, rebasage.
fn names_scoped(
    mut catalog: indexfiles_core::query::names::Catalog,
    file: &indexfiles_core::store::catalog::CatalogFile,
    scope: &Path,
    queries: &[&str],
    runs: usize,
    dirs: &[PathBuf],
) -> Result<(), String> {
    use indexfiles_core::query::names::Catalog;
    let timed = |catalog: &Catalog, query: &str| {
        let mut times = Vec::new();
        let mut found = (Vec::new(), 0);
        for _ in 0..runs.max(1) {
            let start = Instant::now();
            found = catalog.search(query, Some(scope), 50);
            times.push(start.elapsed());
        }
        (found, median(&mut times))
    };
    println!("dans {} :", scope.display());
    for query in queries {
        let (found, time) = timed(&catalog, query);
        let same = found == file.search(query, Some(scope), 50);
        println!(
            "  {query:<26} {:>8} résultats, en mémoire {}{}",
            found.1,
            ms(time),
            if same { "" } else { "  ** DIFFÉRENT **" }
        );
    }
    let excludes: Vec<String> = indexfiles_core::walk::DEFAULT_EXCLUDES
        .iter()
        .map(|s| s.to_string())
        .collect();
    let start = Instant::now();
    let patch = Catalog::collect(dirs, &excludes, &[scope.to_path_buf()]);
    let collected = start.elapsed();
    let start = Instant::now();
    let before = catalog.len();
    catalog.apply(patch);
    println!(
        "changement : {} relu en {}, appliqué en {} ({} → {} entrées)",
        scope.display(),
        ms(collected),
        ms(start.elapsed()),
        before,
        catalog.len()
    );
    for query in queries {
        let (found, time) = timed(&catalog, query);
        let (all, all_time) = {
            let mut times = Vec::new();
            let mut found = (Vec::new(), 0);
            for _ in 0..runs.max(1) {
                let start = Instant::now();
                found = catalog.search(query, None, 50);
                times.push(start.elapsed());
            }
            (found, median(&mut times))
        };
        let same = found == file.search(query, Some(scope), 50) && all == file.search(query, None, 50);
        println!(
            "  {query:<26} dans le dossier {}, partout {}{}",
            ms(time),
            ms(all_time),
            if same { "" } else { "  ** DIFFÉRENT **" }
        );
    }
    let start = Instant::now();
    let image = catalog.image().map_err(|e| e.to_string())?;
    let imaged = start.elapsed();
    let start = Instant::now();
    let rebased = catalog.rebase(&image);
    println!(
        "rebasage : image {} (sous le verrou en lecture), remplacement {} (sous le verrou en écriture), fait : {rebased}",
        ms(imaged),
        ms(start.elapsed())
    );
    Ok(())
}

// ─── Outils ───────────────────────────────────────────────────────────────

#[cfg(windows)]
fn memory() -> Option<watch::ProcessMemory> {
    watch::process_memory()
}

#[cfg(not(windows))]
fn memory() -> Option<Memory> {
    None
}

#[cfg(not(windows))]
struct Memory {
    working_set: usize,
    peak_working_set: usize,
    private: usize,
}

fn median(v: &mut [Duration]) -> Duration {
    percentile(v, 0.5)
}

fn percentile(v: &mut [Duration], p: f64) -> Duration {
    if v.is_empty() {
        return Duration::ZERO;
    }
    v.sort_unstable();
    let i = ((v.len() as f64 * p).ceil() as usize).clamp(1, v.len()) - 1;
    v[i]
}

fn ms(d: Duration) -> String {
    let ms = d.as_secs_f64() * 1e3;
    if ms < 1.0 {
        format!("{:.0} µs", ms * 1e3)
    } else if ms < 100.0 {
        format!("{ms:.1} ms")
    } else {
        format!("{ms:.0} ms")
    }
}

fn secs(d: Duration) -> String {
    if d.as_secs_f64() < 1.0 {
        ms(d)
    } else {
        format!("{:.1} s", d.as_secs_f64())
    }
}

fn mb(bytes: u64) -> String {
    format!("{:.1} Mo", bytes as f64 / (1024.0 * 1024.0))
}

fn short_name(path: &Path) -> String {
    path.file_name()
        .map_or_else(String::new, |n| n.to_string_lossy().into_owned())
}

/// Jalon 10 : le coût d'un listing pour l'explorateur. Médiane de `runs`
/// passages (le premier, qui remplit le cache du système, est mesuré à part).
fn run_browse(dirs: &[PathBuf], runs: usize, index_dir: Option<&Path>, name: &str) -> Result<(), String> {
    use indexfiles_core::browse::{self, SortKey};
    let median = |mut v: Vec<Duration>| {
        v.sort();
        v[v.len() / 2]
    };
    println!("| Dossier | Entrées | 1re lecture | Lecture | Tri par nom | Tri par date |");
    println!("|---|---:|---:|---:|---:|---:|");
    for dir in dirs {
        let start = Instant::now();
        let first = browse::list_dir(dir).map_err(|e| format!("{} : {e}", dir.display()))?;
        let cold = start.elapsed();
        let (mut read, mut by_name, mut by_date) = (Vec::new(), Vec::new(), Vec::new());
        for _ in 0..runs.max(1) {
            let start = Instant::now();
            let listing = browse::list_dir(dir).map_err(|e| e.to_string())?;
            read.push(start.elapsed());
            let mut entries = listing.entries.clone();
            let start = Instant::now();
            browse::sort_entries(&mut entries, SortKey::Name, false);
            by_name.push(start.elapsed());
            let mut entries = listing.entries;
            let start = Instant::now();
            browse::sort_entries(&mut entries, SortKey::Modified, true);
            by_date.push(start.elapsed());
        }
        println!(
            "| `{}` | {} | {} | {} | {} | {} |",
            dir.display(),
            first.entries.len(),
            ms(cold),
            ms(median(read)),
            ms(median(by_name)),
            ms(median(by_date)),
        );
    }
    // Jalon 17 : le catalogue des noms (tous les fichiers et dossiers), fait
    // d'un parcours, puis cherché.
    for dir in dirs {
        use indexfiles_core::query::names::{Catalog, ScanLimits};
        let excludes: Vec<String> = indexfiles_core::BuildOptions::default().excludes;
        #[cfg(windows)]
        let before = indexfiles_core::watch::process_memory().map(|m| m.private);
        let start = Instant::now();
        let catalog = Catalog::scan(dir, &excludes, ScanLimits::default());
        let scan = start.elapsed();
        #[cfg(windows)]
        let grown = indexfiles_core::watch::process_memory()
            .zip(before)
            .map(|(m, b)| m.private.saturating_sub(b) as u64);
        #[cfg(not(windows))]
        let grown: Option<u64> = None;
        let mut times = Vec::new();
        let mut found = 0;
        for _ in 0..runs.max(1) {
            let start = Instant::now();
            found = catalog.search(name, None, 30).1;
            times.push(start.elapsed());
        }
        println!(
            "\nCatalogue de `{}` : {} entrées en {}, mémoire +{} ; « {name} » : {} trouvés, {} (médiane)",
            dir.display(),
            catalog.len(),
            ms(scan),
            grown.map_or_else(|| "?".into(), |b| format!("{:.1} Mo", b as f64 / 1e6)),
            found,
            ms(median(times)),
        );
    }
    if let Some(index_dir) = index_dir {
        let index = DiskIndex::open(index_dir).map_err(|e| e.to_string())?;
        let mut times = Vec::new();
        let mut found = 0;
        for _ in 0..runs.max(1) {
            let start = Instant::now();
            found = query::names::by_name(&index, name, None, 30).1;
            times.push(start.elapsed());
        }
        println!(
            "\nRecherche par nom « {name} » sur {} documents : {} trouvés, {} (médiane)",
            index.doc_count(),
            found,
            ms(median(times))
        );
    }
    Ok(())
}
