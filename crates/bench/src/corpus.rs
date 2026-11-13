//! Corpus synthétique, déterministe, qui ressemble aux fichiers d'un
//! étudiant ingénieur : notes en français et en anglais, code, cours en PDF,
//! DOCX et PPTX, quelques gros fichiers, des fichiers non pris en charge et
//! quelques chemins de plus de 260 caractères.
//!
//! Les mots viennent des listes de référence Snowball du dépôt
//! (`tests/fixtures/stem/*/voc.txt`), tirés selon une loi de Zipf : quelques
//! mots très fréquents, une longue traîne de mots rares, comme dans un vrai
//! texte. Des mots « marqueurs » sont semés à des fréquences connues, pour que
//! les requêtes du banc d'essai aient un nombre de résultats prévisible.
//!
//! Même graine, même corpus : les mesures avant et après une optimisation
//! portent sur exactement les mêmes fichiers.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use crate::formats;

/// Fichier déposé à la racine d'un corpus généré (il autorise `--touch`).
pub const MARKER: &str = ".indexfiles-bench-corpus";

/// Générateur pseudo-aléatoire xorshift64* : rapide, déterministe, sans
/// dépendance.
pub struct Rng(u64);

impl Rng {
    pub fn new(seed: u64) -> Self {
        Rng(seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1)
    }

    pub fn next_u64(&mut self) -> u64 {
        self.0 ^= self.0 >> 12;
        self.0 ^= self.0 << 25;
        self.0 ^= self.0 >> 27;
        self.0.wrapping_mul(0x2545_F491_4F6C_DD1D)
    }

    /// Un entier dans `lo..=hi`.
    pub fn range(&mut self, lo: usize, hi: usize) -> usize {
        lo + (self.next_u64() % (hi - lo + 1) as u64) as usize
    }

    /// Vrai avec la probabilité `p`.
    pub fn chance(&mut self, p: f64) -> bool {
        ((self.next_u64() >> 11) as f64 / (1u64 << 53) as f64) < p
    }

    pub fn pick<'a, T>(&mut self, items: &'a [T]) -> &'a T {
        &items[self.range(0, items.len() - 1)]
    }
}

/// Un vocabulaire tiré selon une loi de Zipf (exposant 1,07).
struct Zipf {
    words: Vec<String>,
    cumulative: Vec<f64>,
}

impl Zipf {
    fn load(path: &Path, rng: &mut Rng) -> io::Result<Zipf> {
        let text = fs::read_to_string(path)?;
        let mut words: Vec<String> = text
            .lines()
            .map(str::trim)
            .filter(|w| w.chars().count() >= 3)
            .map(str::to_string)
            .collect();
        // Mélange (Fisher-Yates) : sans lui, les mots fréquents seraient ceux
        // du début de l'alphabet.
        for i in (1..words.len()).rev() {
            let j = rng.range(0, i);
            words.swap(i, j);
        }
        let mut total = 0.0;
        let cumulative = (1..=words.len())
            .map(|rank| {
                total += 1.0 / (rank as f64).powf(1.07);
                total
            })
            .collect();
        Ok(Zipf { words, cumulative })
    }

    fn word(&self, rng: &mut Rng) -> &str {
        let total = *self.cumulative.last().unwrap();
        let x = (rng.next_u64() >> 11) as f64 / (1u64 << 53) as f64 * total;
        let i = self
            .cumulative
            .partition_point(|&c| c < x)
            .min(self.words.len() - 1);
        &self.words[i]
    }
}

const STOP_FR: &[&str] = &[
    "le", "la", "les", "de", "des", "du", "et", "un", "une", "en", "dans", "pour", "que", "qui", "est",
    "sur", "au", "par", "il", "on", "ne", "pas", "se", "ce", "avec", "à",
];
const STOP_EN: &[&str] = &[
    "the", "of", "and", "to", "a", "in", "is", "that", "for", "it", "as", "with", "on", "be", "by", "this",
    "are", "or",
];

#[derive(Clone, Copy, PartialEq, Eq)]
enum Lang {
    Fr,
    En,
}

struct Writer {
    fr: Zipf,
    en: Zipf,
    rng: Rng,
}

impl Writer {
    fn sentence(&mut self, lang: Lang) -> String {
        let n = self.rng.range(6, 18);
        let mut words: Vec<String> = Vec::with_capacity(n + 4);
        for _ in 0..n {
            let w = if self.rng.chance(0.4) {
                let list = if lang == Lang::Fr { STOP_FR } else { STOP_EN };
                self.rng.pick(list).to_string()
            } else {
                let z = if lang == Lang::Fr { &self.fr } else { &self.en };
                z.word(&mut self.rng).to_string()
            };
            words.push(w);
        }
        self.sow(lang, &mut words);
        let mut s = words.join(" ");
        if let Some(first) = s.get(..1) {
            let upper = first.to_uppercase();
            s.replace_range(..1, &upper);
        }
        s.push('.');
        s
    }

    /// Sème les marqueurs, à des fréquences par phrase choisies pour donner
    /// des fréquences par document connues (voir [`crate::suite`]).
    fn sow(&mut self, lang: Lang, words: &mut Vec<String>) {
        let at = |rng: &mut Rng, words: &Vec<String>| rng.range(0, words.len());
        let markers: &[(f64, &str)] = match lang {
            Lang::Fr => &[
                (0.0003, "transformée de Fourier"),
                (0.0002, "transformée de Laplace"),
                (0.00002, "théorème de Pythagore"),
                (0.01, "cours"),
                (0.005, "chapitre"),
                (0.003, "exercice"),
                (0.0005, "matrice"),
                (0.0003, "diagonalisée"),
            ],
            Lang::En => &[
                (0.0003, "binary search tree"),
                (0.0002, "eigenvalue"),
                (0.005, "lecture"),
                (0.0005, "matrix"),
            ],
        };
        for &(p, marker) in markers {
            if self.rng.chance(p) {
                let i = at(&mut self.rng, words);
                words.insert(i, marker.to_string());
            }
        }
    }

    fn lines(&mut self, lang: Lang, n: usize) -> Vec<String> {
        (0..n).map(|_| self.sentence(lang)).collect()
    }

    fn identifier(&mut self) -> String {
        let a = self.en.word(&mut self.rng).to_lowercase();
        let b = self.en.word(&mut self.rng).to_lowercase();
        format!("{a}_{b}")
    }

    fn code(&mut self, ext: &str, lines: usize) -> String {
        let mut out = String::new();
        let comment = if ext == "py" { "#" } else { "//" };
        while out.lines().count() < lines {
            let f = self.identifier();
            let x = self.identifier();
            let doc = self.sentence(Lang::En);
            match ext {
                "py" => out.push_str(&format!(
                    "{comment} {doc}\ndef {f}({x}, n=10):\n    for i in range(n):\n        {x} = {x} + i\n    return {x}\n\n"
                )),
                "rs" => out.push_str(&format!(
                    "{comment} {doc}\npub fn {f}({x}: &mut Vec<u32>) -> usize {{\n    {x}.push(42);\n    {x}.len()\n}}\n\n"
                )),
                _ => out.push_str(&format!(
                    "{comment} {doc}\nint {f}(int *{x}, int n) {{\n    for (int i = 0; i < n; i++) {x}[i] += i;\n    return n;\n}}\n\n"
                )),
            }
        }
        out
    }
}

/// Ce que contient un corpus généré.
#[derive(Debug, Default)]
pub struct Summary {
    pub files: usize,
    pub bytes: u64,
    pub by_kind: Vec<(&'static str, usize)>,
    pub long_paths: usize,
}

/// Génère `count` fichiers dans `out` (qui doit être vide ou absent).
pub fn generate(out: &Path, count: usize, seed: u64) -> io::Result<Summary> {
    if out.exists() && fs::read_dir(out)?.next().is_some() && !out.join(MARKER).exists() {
        return Err(io::Error::other(format!(
            "{} n'est pas vide et n'est pas un corpus généré",
            out.display()
        )));
    }
    if out.join(MARKER).exists() {
        fs::remove_dir_all(out)?;
    }
    fs::create_dir_all(out)?;
    fs::write(out.join(MARKER), format!("graine {seed}, {count} fichiers\n"))?;

    let fixtures = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures/stem");
    let mut rng = Rng::new(seed);
    let fr = Zipf::load(&fixtures.join("french/voc.txt"), &mut rng)?;
    let en = Zipf::load(&fixtures.join("english/voc.txt"), &mut rng)?;
    let mut w = Writer { fr, en, rng };

    // Dossiers : semestre / matière / chapitre.
    let subjects: Vec<String> = (0..40)
        .map(|_| {
            let a = w.fr.word(&mut w.rng).to_string();
            let b = w.fr.word(&mut w.rng).to_string();
            format!("{a} {b}")
        })
        .collect();
    let mut summary = Summary::default();
    let mut kinds: std::collections::BTreeMap<&'static str, usize> = Default::default();

    // Une vingtaine de fichiers sous des chemins de plus de 260 caractères.
    let long_dir = {
        let mut d = out.join("S9").join("archives");
        while d.as_os_str().len() < 300 {
            d = d.join(format!(
                "dossier au nom très long pour dépasser la limite historique de Windows {}",
                w.rng.range(100, 999)
            ));
        }
        d
    };
    let long_count = 20.min(count / 100);

    for i in 0..count {
        let dir = if i < long_count {
            long_dir.clone()
        } else {
            let semester = format!("S{}", w.rng.range(1, 8));
            let subject = w.rng.pick(&subjects).clone();
            let chapter = format!("chapitre {}", w.rng.range(1, 12));
            out.join(semester).join(subject).join(chapter)
        };
        fs::create_dir_all(&dir)?;
        let roll = w.rng.range(0, 999);
        let (kind, name, bytes): (&'static str, String, Vec<u8>) = match roll {
            // Notes en français (texte, Markdown).
            0..=399 => {
                let n = w.rng.range(10, 250);
                let ext = if w.rng.chance(0.5) { "md" } else { "txt" };
                let lines = w.lines(Lang::Fr, n);
                (ext, format!("notes {i}.{ext}"), lines.join("\r\n").into_bytes())
            }
            // Notes en anglais.
            400..=549 => {
                let n = w.rng.range(10, 250);
                (
                    "txt",
                    format!("lecture {i}.txt"),
                    w.lines(Lang::En, n).join("\n").into_bytes(),
                )
            }
            // Code.
            550..=749 => {
                let ext = *w.rng.pick(&["py", "rs", "c"]);
                let n = w.rng.range(20, 600);
                (ext, format!("prog_{i}.{ext}"), w.code(ext, n).into_bytes())
            }
            // Cours en PDF.
            750..=849 => {
                let pages = w.rng.range(1, 30);
                let pages: Vec<Vec<String>> = (0..pages).map(|_| w.lines(Lang::Fr, 40)).collect();
                ("pdf", format!("cours {i}.pdf"), formats::pdf(&pages))
            }
            // DOCX.
            850..=909 => {
                let n = w.rng.range(20, 300);
                (
                    "docx",
                    format!("rapport {i}.docx"),
                    formats::docx(&w.lines(Lang::Fr, n)),
                )
            }
            // PPTX.
            910..=949 => {
                let slides = w.rng.range(5, 40);
                let slides: Vec<Vec<String>> = (0..slides).map(|_| w.lines(Lang::Fr, 6)).collect();
                ("pptx", format!("slides {i}.pptx"), formats::pptx(&slides))
            }
            // Gros fichiers : PDF de 150 à 400 pages, texte de 1 à 3 Mo.
            950..=954 => {
                let pages = w.rng.range(150, 400);
                let pages: Vec<Vec<String>> = (0..pages).map(|_| w.lines(Lang::Fr, 45)).collect();
                ("pdf (gros)", format!("polycopié {i}.pdf"), formats::pdf(&pages))
            }
            955..=959 => {
                let n = w.rng.range(10_000, 30_000);
                (
                    "txt (gros)",
                    format!("journal {i}.log"),
                    w.lines(Lang::En, n).join("\n").into_bytes(),
                )
            }
            // Fichiers non pris en charge : binaires, archives, images.
            _ => {
                let ext = *w.rng.pick(&["exe", "zip", "bin", "dat"]);
                let n = w.rng.range(1_000, 200_000);
                let data: Vec<u8> = (0..n).map(|_| w.rng.next_u64() as u8).collect();
                ("non pris en charge", format!("fichier {i}.{ext}"), data)
            }
        };
        let path: PathBuf = dir.join(name);
        fs::write(&path, &bytes)?;
        summary.files += 1;
        summary.bytes += bytes.len() as u64;
        if path.as_os_str().len() > 260 {
            summary.long_paths += 1;
        }
        *kinds.entry(kind).or_default() += 1;
    }
    // Un mot rare, dans exactement trois fichiers.
    for k in 0..3 {
        let dir = out.join(format!("S{}", k + 1)).join("divers");
        fs::create_dir_all(&dir)?;
        let mut lines = w.lines(Lang::Fr, 30);
        lines.insert(15, "Le pétale zygomorphe de cette fleur est rare.".to_string());
        let bytes = lines.join("\n").into_bytes();
        fs::write(dir.join(format!("botanique {k}.txt")), &bytes)?;
        summary.files += 1;
        summary.bytes += bytes.len() as u64;
        *kinds.entry("txt").or_default() += 1;
    }
    summary.by_kind = kinds.into_iter().collect();
    Ok(summary)
}
