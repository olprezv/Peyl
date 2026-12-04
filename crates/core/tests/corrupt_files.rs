//! Jalon 23 : documents **abîmés**, tirés au hasard à partir des fixtures.
//!
//! Un fichier à moitié téléchargé, une clé USB arrachée, un disque fatigué :
//! IndexFiles lit tôt ou tard un PDF ou un DOCX abîmé. La règle du projet est
//! qu'un fichier illisible est noté puis ignoré, **jamais** une panique. Ce
//! test prend les vrais fichiers de `tests/fixtures`, les abîme de plusieurs
//! façons (octets changés, troncature, morceau effacé, morceau recopié
//! ailleurs), et les passe à l'extraction de l'index (`extract_file`) et à
//! celle de l'aperçu (`document::read`).
//!
//! Rien n'est ajouté aux fixtures (fichiers binaires, marqués `-text`) : les
//! copies abîmées sont écrites dans un dossier temporaire. Graine fixe ;
//! `INDEXFILES_GRAINE=<n>` pour d'autres tirages.

use std::fs;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::{Path, PathBuf};

use indexfiles_core::extract::{self, ExtractOptions, document};

/// splitmix64, comme `store::roundtrip` (les tests d'intégration ne voient
/// pas le code de test de la bibliothèque).
struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }

    fn below(&mut self, n: usize) -> usize {
        (self.next() % n.max(1) as u64) as usize
    }
}

fn seed(default: u64) -> u64 {
    std::env::var("INDEXFILES_GRAINE")
        .ok()
        .and_then(|s| s.parse().ok())
        .unwrap_or(default)
}

fn fixture(rel: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../tests/fixtures")
        .join(rel)
}

fn scratch(name: &str) -> PathBuf {
    let dir = PathBuf::from(env!("CARGO_TARGET_TMPDIR"))
        .join("corrupt-files")
        .join(name);
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    dir
}

/// Une copie abîmée de `good`, de l'une de six façons.
fn damage(rng: &mut Rng, good: &[u8]) -> Vec<u8> {
    let mut bad = good.to_vec();
    let len = bad.len();
    match rng.below(6) {
        // Quelques bits changés.
        0 => {
            for _ in 0..1 + rng.below(4) {
                let at = rng.below(len);
                bad[at] ^= 1 << rng.below(8);
            }
        }
        // Fichier tronqué (téléchargement interrompu).
        1 => bad.truncate(rng.below(len)),
        // Un morceau remis à zéro (secteur perdu).
        2 => {
            let at = rng.below(len);
            let n = (1 + rng.below(4096)).min(len - at);
            bad[at..at + n].fill(0);
        }
        // Des octets quelconques par-dessus.
        3 => {
            let at = rng.below(len);
            let n = (1 + rng.below(64)).min(len - at);
            for b in &mut bad[at..at + n] {
                *b = rng.next() as u8;
            }
        }
        // Un morceau recopié ailleurs (structures en double, longueurs fausses).
        4 => {
            let from = rng.below(len);
            let to = rng.below(len);
            let n = (1 + rng.below(512)).min(len - from).min(len - to);
            let chunk = bad[from..from + n].to_vec();
            bad[to..to + n].copy_from_slice(&chunk);
        }
        // Des nombres grossis : `0`–`9` → `9` (longueurs et décalages d'un PDF).
        _ => {
            for _ in 0..1 + rng.below(8) {
                let at = rng.below(len);
                if bad[at].is_ascii_digit() {
                    bad[at] = b'9';
                }
            }
        }
    }
    bad
}

/// Abîme `rel` `rounds` fois ; chaque copie passe par l'extraction (et
/// l'aperçu s'il s'agit d'un document Office). Une panique fait échouer le
/// test en donnant la graine et le tour, pour le reproduire.
fn never_panics(rel: &str, rounds: usize, default_seed: u64) {
    let source = fixture(rel);
    let good = fs::read(&source).unwrap();
    let ext = source.extension().unwrap().to_str().unwrap().to_owned();
    let dir = scratch(&rel.replace(['/', '\\', '.'], "_"));
    let seed = seed(default_seed);
    let mut rng = Rng(seed);
    let options = ExtractOptions::default();
    let preview = document::kind_of(&ext);
    let mut readable = 0;
    let mut slowest = (std::time::Duration::ZERO, 0);
    for round in 0..rounds {
        let bad = damage(&mut rng, &good);
        let path = dir.join(format!("abime.{ext}"));
        fs::write(&path, &bad).unwrap();
        let start = std::time::Instant::now();
        let outcome = catch_unwind(AssertUnwindSafe(|| {
            let read = extract::extract_file(&path, &options).is_ok();
            if let Some(kind) = preview {
                let _ = document::read(kind, &bad);
            }
            read
        }));
        slowest = slowest.max((start.elapsed(), round));
        match outcome {
            Ok(true) => readable += 1,
            Ok(false) => {}
            Err(_) => panic!("{rel} : panique au tour {round} (INDEXFILES_GRAINE={seed})"),
        }
    }
    // Pas une exigence : le nombre de copies encore lisibles, pour le journal.
    eprintln!(
        "{rel} : {readable}/{rounds} copies abîmées encore lisibles ; la plus lente : {:?} (tour {})",
        slowest.0, slowest.1
    );
    assert!(Path::new(&dir).exists());
}

#[test]
fn pdf_texte_abime() {
    never_panics("corpus/cours/signal.pdf", 150, 0x23_0001);
}

#[test]
fn pdf_scanne_abime() {
    never_panics("ocr/scan_rolle.pdf", 120, 0x23_0002);
}

#[test]
fn pdf_ccitt_abime() {
    never_panics("ocr_rendu/scan_ccitt.pdf", 80, 0x23_0003);
}

#[test]
fn docx_abime() {
    never_panics("office/cours_integrales.docx", 600, 0x23_0004);
}

#[test]
fn pptx_abime() {
    never_panics("office/td_series.pptx", 120, 0x23_0005);
}
