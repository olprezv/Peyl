//! Aucune entrée, même absurde, ne doit faire planter l'analyse, l'index ou
//! les requêtes.

use std::path::PathBuf;

use indexfiles_core::extract::text;
use indexfiles_core::{FileStamp, InMemoryIndex, IndexRead, search};

struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }
}

#[test]
fn octets_et_requetes_aleatoires() {
    const PIECES: &[&str] = &[
        "a", "é", "e\u{301}", "\u{301}", "'", "’", "-", "(", ")", "\"", " ", "\r\n", "\n", "\t", "AND", "OR",
        "NOT", "le", "calcul", "ement", "œ", "ß", "İ", "日本", "🦀", "\u{0}", "\u{FEFF}", "x86_64", "3.14",
        "~", "fourier~", "\"\"",
    ];
    let mut rng = Rng(0xDEAD_BEEF_CAFE_F00D);
    let mut index = InMemoryIndex::new();
    for i in 0..300 {
        // octets bruts : UTF-8 valide ou non, BOM ou non
        let len = (rng.next() % 300) as usize;
        let bytes: Vec<u8> = (0..len).map(|_| rng.next() as u8).collect();
        if let Ok(extracted) = text::extract(&bytes) {
            index.add_document(
                PathBuf::from(format!("bruit{i}.txt")),
                FileStamp::default(),
                &extracted,
            );
        }
        // texte composé de morceaux piégeux
        let n = (rng.next() % 40) as usize;
        let s: String = (0..n)
            .map(|_| PIECES[(rng.next() as usize) % PIECES.len()])
            .collect();
        index.add_document(
            PathBuf::from(format!("texte{i}.txt")),
            FileStamp::default(),
            &text::from_string(s.clone()),
        );
        let _ = search(&index, &s);
    }
    assert!(index.doc_count() >= 300);
}
