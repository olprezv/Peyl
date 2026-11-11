//! Validation des raciniseurs contre les listes de référence Snowball
//! (`tests/fixtures/stem/<langue>/voc.txt` → `output.txt`).

use std::path::PathBuf;

use indexfiles_core::analysis::stem::{english, french};

fn fixture(rel: &str) -> String {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../tests/fixtures/stem")
        .join(rel);
    std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("{}: {e}", path.display()))
}

fn check(lang: &str, stem: fn(&str) -> String) {
    let voc = fixture(&format!("{lang}/voc.txt"));
    let out = fixture(&format!("{lang}/output.txt"));
    let pairs: Vec<(&str, &str)> = voc.lines().zip(out.lines()).collect();
    assert_eq!(
        voc.lines().count(),
        out.lines().count(),
        "listes de tailles différentes"
    );
    let failures: Vec<String> = pairs
        .iter()
        .filter_map(|&(word, expected)| {
            let got = stem(word);
            (got != expected).then(|| format!("{word} → {got} (attendu {expected})"))
        })
        .collect();
    assert!(
        failures.is_empty(),
        "{lang} : {} échec(s) sur {} mots, dont :\n{}",
        failures.len(),
        pairs.len(),
        failures.iter().take(40).cloned().collect::<Vec<_>>().join("\n")
    );
}

#[test]
fn francais_conforme_a_snowball() {
    check("french", french::stem);
}

#[test]
fn anglais_conforme_a_snowball() {
    check("english", english::stem);
}

/// Générateur pseudo-aléatoire minimal (xorshift64), déterministe : un échec
/// est toujours reproductible.
struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }
}

/// Mots aléatoires construits à partir de lettres, de suffixes connus et de
/// caractères piégeux (marqueurs internes U/I/Y/H, apostrophes, multioctets).
#[test]
fn aucun_plantage_sur_entrees_aleatoires() {
    const PIECES: &[&str] = &[
        "a", "e", "i", "o", "u", "y", "é", "è", "ë", "ï", "ç", "q", "u", "s", "t", "l", "n", "'", "H", "U",
        "I", "Y", "ement", "ment", "ions", "ing", "ed", "eed", "ies", "aux", "issement", "iqU", "ièr", "ll",
        "ss", "past", "inter", "œ", "ß", "日", "🦀", "-", "0",
    ];
    let mut rng = Rng(0x9E37_79B9_7F4A_7C15);
    for _ in 0..50_000 {
        let len = (rng.next() % 8) as usize;
        let word: String = (0..len)
            .map(|_| PIECES[(rng.next() as usize) % PIECES.len()])
            .collect();
        let _ = french::stem(&word);
        let _ = english::stem(&word);
    }
}
