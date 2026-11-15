//! Tests d'intÃ©gration du jalon 18 : les filtres `taille:` et `dans:` sur le
//! corpus versionnÃ© `tests/fixtures/corpus/`, par le contenu (index) et par le
//! nom (catalogue).
//!
//! Tailles du corpus (octets, fixes : les fixtures sont marquÃ©es `-text`) :
//! `signal.pdf` 40 282 ; `algorithmes.md` 152 ; `fourier_utf16.txt` 132 ;
//! `revisions_bom_crlf.txt` 118 ; `moyenne.py` 104 ; `lecture.md` 75 ;
//! `ancien_windows1252.txt` 53 ; `vide.txt` 0.
//!
//! Attention : le dÃ©pÃ´t est dans `D:\Code\â€¦` et le corpus a un dossier `code/` ;
//! `dans:code`, `dans:tests` ou `dans:fixtures` rÃ©pondent pour tout le corpus.
//! On ne cherche donc que des noms propres au corpus (`notes`, `english`â€¦).

use std::path::PathBuf;

use indexfiles_core::query::names::{Catalog, ScanLimits};
use indexfiles_core::{BuildOptions, BuildReport, IndexRead, SearchError, build_index, search};

fn corpus_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures/corpus")
}

fn build() -> BuildReport {
    build_index(&corpus_dir(), &BuildOptions::default())
}

/// Chemins relatifs (avec `/`) des rÃ©sultats, triÃ©s.
fn found(report: &BuildReport, query: &str) -> Vec<String> {
    let root = corpus_dir();
    let mut paths: Vec<String> = search(&report.index, query)
        .unwrap_or_else(|e| panic!("{query} : {e}"))
        .hits
        .into_iter()
        .map(|h| {
            let path = report.index.doc(h.doc).path.strip_prefix(&root).unwrap();
            path.to_string_lossy().replace('\\', "/")
        })
        .collect();
    paths.sort();
    paths
}

#[test]
fn filtre_taille_sur_le_corpus() {
    let r = build();
    assert_eq!(found(&r, "taille:>10ko"), ["cours/signal.pdf"]);
    assert_eq!(
        found(&r, "taille:39ko"),
        ["cours/signal.pdf"],
        "Ã  peu prÃ¨s 39 Ko"
    );
    assert_eq!(
        found(&r, "taille:<100"),
        [
            "english/lecture.md",
            "notes/ancien_windows1252.txt",
            "notes/vide.txt"
        ]
    );
    assert_eq!(found(&r, "-taille:>=100"), found(&r, "taille:<100"));
    assert_eq!(
        found(&r, "taille:100..150"),
        [
            "code/moyenne.py",
            "notes/fourier_utf16.txt",
            "notes/revisions_bom_crlf.txt"
        ]
    );
    assert_eq!(found(&r, "taille:0"), ["notes/vide.txt"]);
    assert_eq!(found(&r, "taille:<=152 taille:>=152"), ["notes/algorithmes.md"]);
    // Avec des mots.
    assert_eq!(
        found(&r, "pythagore taille:<100"),
        ["notes/ancien_windows1252.txt"]
    );
    assert!(found(&r, "pythagore taille:>1ko").is_empty());
    // Mal Ã©crit : une erreur, aucun rÃ©sultat faux.
    assert!(matches!(
        search(&r.index, "pythagore taille:10xo"),
        Err(SearchError::Filter(_))
    ));
}

#[test]
fn filtre_dans_sur_le_corpus() {
    let r = build();
    assert_eq!(
        found(&r, "dans:NOTES"),
        [
            "notes/algorithmes.md",
            "notes/ancien_windows1252.txt",
            "notes/fourier_utf16.txt",
            "notes/revisions_bom_crlf.txt",
            "notes/vide.txt"
        ]
    );
    assert_eq!(found(&r, "dans:engl"), ["english/lecture.md"]);
    assert_eq!(found(&r, "type:md -dans:notes"), ["english/lecture.md"]);
    assert_eq!(
        found(&r, "dans:notes taille:>100"),
        [
            "notes/algorithmes.md",
            "notes/fourier_utf16.txt",
            "notes/revisions_bom_crlf.txt"
        ]
    );
    // Plusieurs `dans:` : tous requis.
    assert!(found(&r, "dans:notes dans:english").is_empty());
    assert_eq!(
        found(&r, "pythagore dans:\"NOTES\""),
        ["notes/ancien_windows1252.txt"]
    );
    assert!(found(&r, "pythagore -dans:notes").is_empty());
    // Le nom du fichier ne compte pas : `signal.pdf` n'est pas dans Â« signal Â».
    assert!(found(&r, "dans:signal").is_empty());
    assert!(matches!(search(&r.index, "dans:"), Err(SearchError::Filter(_))));
}

#[test]
fn filtres_de_la_recherche_par_nom() {
    let catalog = Catalog::scan(&corpus_dir(), &[], ScanLimits::default());
    let names = |q: &str| -> Vec<String> {
        let root = corpus_dir();
        let mut v: Vec<String> = catalog
            .search(q, None, 50)
            .0
            .iter()
            .map(|n| {
                let rel = n
                    .path
                    .strip_prefix(&root)
                    .unwrap()
                    .to_string_lossy()
                    .replace('\\', "/");
                if n.is_dir { format!("{rel}/") } else { rel }
            })
            .collect();
        v.sort();
        v
    };
    // Le catalogue a aussi les fichiers que l'index ne lit pas (photo.png).
    assert_eq!(names("photo taille:<1ko"), ["divers/photo.png"]);
    assert_eq!(names("signal taille:>10ko"), ["cours/signal.pdf"]);
    assert!(names("signal taille:<10ko").is_empty());
    // Un dossier n'a pas de taille : `taille:` ne garde que des fichiers.
    assert_eq!(names("notes"), ["notes/"]);
    assert!(names("notes taille:<1ko").is_empty());
    // `dans:` : les dossiers parents seulement.
    assert_eq!(names("txt dans:divers"), ["divers/binaire.txt"]);
    assert_eq!(names("paquet dans:node"), ["node_modules/paquet/"]);
    assert!(names("notes dans:notes").is_empty(), "pas le dossier lui-mÃªme");
    assert_eq!(
        names("txt -dans:notes"),
        ["divers/binaire.txt"],
        "les .txt hors de notes/"
    );
}
