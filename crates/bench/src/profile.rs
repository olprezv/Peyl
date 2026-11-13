//! Profil de l'analyse, étape par étape (jalon 9).
//!
//! Les fichiers sont d'abord extraits et gardés en mémoire (un sur `every`,
//! pour borner la mémoire) ; chaque étape est ensuite chronométrée seule, sur
//! les mêmes textes, trois fois (on garde le meilleur temps : le profil
//! cherche le coût du calcul, pas le bruit de la machine).

use std::path::Path;
use std::time::{Duration, Instant};

use indexfiles_core::analysis::{self, tokenizer::tokenize};
use indexfiles_core::extract::{self, ExtractOptions, Extracted};
use indexfiles_core::hash::FxHashMap;
use indexfiles_core::index::Analyzer;
use indexfiles_core::{BuildOptions, FileStamp, InMemoryIndex};

const RUNS: usize = 3;

fn best(mut f: impl FnMut() -> u64) -> (Duration, u64) {
    let mut best = Duration::MAX;
    let mut out = 0;
    for _ in 0..RUNS {
        let start = Instant::now();
        out = std::hint::black_box(f());
        best = best.min(start.elapsed());
    }
    (best, out)
}

pub fn run_analyze(corpus_dir: &Path, every: usize) -> Result<(), String> {
    let options = ExtractOptions::default();
    let mut docs: Vec<Extracted> = Vec::new();
    let mut bytes = 0usize;
    let excludes = BuildOptions::default().excludes;
    let files = indexfiles_core::walk::files(corpus_dir, &excludes);
    for (i, entry) in files.enumerate() {
        let Ok(path) = entry else { continue };
        if i % every.max(1) != 0 || extract::file_kind(&path).is_none() {
            continue;
        }
        if let Ok(extracted) = extract::extract_file(&path, &options) {
            bytes += extracted.text.len();
            docs.push(extracted);
        }
    }
    let (_, tokens) = best(|| {
        let mut n = 0u64;
        for doc in &docs {
            for unit in doc.units() {
                n += tokenize(unit).count() as u64;
            }
        }
        n
    });
    println!(
        "## Profil de l'analyse (`{}`, un fichier sur {every})\n",
        corpus_dir.display()
    );
    println!(
        "- {} documents, {:.1} Mo de texte, {} tokens\n",
        docs.len(),
        bytes as f64 / 1e6,
        tokens
    );
    println!("| étape | temps | par token | débit |");
    println!("|---|---|---|---|");
    let row = |label: &str, d: Duration| {
        println!(
            "| {label} | {:.2} s | {:.0} ns | {:.1} Mo/s |",
            d.as_secs_f64(),
            d.as_nanos() as f64 / tokens.max(1) as f64,
            bytes as f64 / 1e6 / d.as_secs_f64()
        );
    };

    let (d, _) = best(|| {
        docs.iter()
            .map(|doc| analysis::detect_language(&doc.units()) as u64)
            .sum()
    });
    row("détection de la langue", d);

    let (d, _) = best(|| {
        let mut n = 0u64;
        for doc in &docs {
            for unit in doc.units() {
                n += tokenize(unit).count() as u64;
            }
        }
        n
    });
    row("découpage en tokens", d);
    let (new, old) = compare_tokenizers(&docs);
    row("découpage, version actuelle (alterné)", new);
    row("découpage, version du jalon 8 (alterné)", old);

    let mut cache: FxHashMap<Box<str>, u32> = FxHashMap::default();
    let (d, _) = best(|| {
        let mut n = 0u64;
        for doc in &docs {
            for unit in doc.units() {
                for token in tokenize(unit) {
                    let next = cache.len() as u32;
                    n += u64::from(match cache.get(token.text) {
                        Some(&id) => id,
                        None => *cache.entry(token.text.into()).or_insert(next),
                    });
                }
            }
        }
        n
    });
    row("découpage + recherche dans le cache (déjà rempli)", d);
    println!("|  | ({} formes écrites distinctes) | | |", cache.len());
    drop(cache);

    let before = crate::memory().map(|m| m.private);
    let mut warm = Analyzer::new();
    for doc in &docs {
        std::hint::black_box(warm.analyze(doc));
    }
    let after = crate::memory().map(|m| m.private);
    let (estimate, forms) = warm.cache_stats();
    if let (Some(b), Some(a)) = (before, after) {
        println!(
            "|  | cache d'un analyseur : {forms} formes, estimé {:.1} Mo, mesuré {:.1} Mo | | |",
            estimate as f64 / 1e6,
            (a as f64 - b as f64) / 1e6
        );
    }
    drop(warm);

    let mut analyzer = Analyzer::new();
    let (d, _) = best(|| {
        docs.iter()
            .map(|doc| analyzer.analyze(doc).term_count() as u64)
            .sum()
    });
    row("analyse complète (Analyzer, cache chaud)", d);

    let (d, _) = best(|| {
        let mut analyzer = Analyzer::new();
        let mut index = InMemoryIndex::new();
        for doc in &docs {
            let analyzed = analyzer.analyze(doc);
            index.add_analyzed("x".into(), FileStamp::default(), analyzed);
            if index.approx_bytes() > indexfiles_core::DEFAULT_MEMORY_BUDGET {
                index = InMemoryIndex::new();
            }
        }
        index.docs().len() as u64
    });
    row("analyse + ajout au lot (cache froid)", d);
    Ok(())
}

/// Le découpage du jalon 8 (caractère par caractère), gardé pour comparer
/// dans le même processus : sur une machine chargée, deux lancements
/// différents varient plus que l'écart cherché.
fn reference_count(text: &str) -> u64 {
    use indexfiles_core::analysis::tokenizer::is_token_char;
    let mut n = 0;
    let mut offset = 0;
    loop {
        let rest = &text[offset..];
        let Some(skip) = rest
            .char_indices()
            .find(|&(_, c)| c.is_alphanumeric())
            .map(|(i, _)| i)
        else {
            return n;
        };
        let start = offset + skip;
        let len = text[start..]
            .char_indices()
            .find(|&(_, c)| !is_token_char(c))
            .map(|(i, _)| i)
            .unwrap_or(text.len() - start);
        n += 1;
        offset = start + len;
    }
}

/// Découpage actuel contre celui du jalon 8, en alternance, 5 fois chacun.
pub fn compare_tokenizers(docs: &[Extracted]) -> (Duration, Duration) {
    let (mut new, mut old) = (Duration::MAX, Duration::MAX);
    for _ in 0..5 {
        let start = Instant::now();
        let a: u64 = docs
            .iter()
            .flat_map(|d| d.units())
            .map(|u| tokenize(u).count() as u64)
            .sum();
        new = new.min(start.elapsed());
        let start = Instant::now();
        let b: u64 = docs.iter().flat_map(|d| d.units()).map(reference_count).sum();
        old = old.min(start.elapsed());
        assert_eq!(a, b, "même nombre de tokens");
    }
    (new, old)
}
