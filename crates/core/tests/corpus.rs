//! Tests d'intégration sur le jeu de fichiers versionné `tests/fixtures/corpus/`.

use std::path::PathBuf;

use indexfiles_core::location::Location;
use indexfiles_core::{BuildOptions, BuildReport, IndexRead, build_index, search};

fn corpus_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures/corpus")
}

fn build(options: &BuildOptions) -> BuildReport {
    build_index(&corpus_dir(), options)
}

/// Résultats sous la forme (chemin relatif avec `/`, localisation), triés.
fn find(report: &BuildReport, query: &str) -> Vec<(String, Option<Location>)> {
    let root = corpus_dir();
    let mut hits: Vec<_> = search(&report.index, query)
        .expect("requête valide")
        .hits
        .into_iter()
        .map(|h| {
            let path = report
                .index
                .doc(h.doc)
                .path
                .strip_prefix(&root)
                .unwrap()
                .to_owned();
            (path.to_string_lossy().replace('\\', "/"), h.location)
        })
        .collect();
    hits.sort_by(|a, b| a.0.cmp(&b.0));
    hits
}

fn one(path: &str, location: Location) -> Vec<(String, Option<Location>)> {
    vec![(path.to_string(), Some(location))]
}

/// Chemins des résultats, dans l'ordre du classement.
fn ranked(report: &BuildReport, query: &str) -> Vec<String> {
    let root = corpus_dir();
    search(&report.index, query)
        .expect("requête valide")
        .hits
        .into_iter()
        .map(|h| {
            let path = report
                .index
                .doc(h.doc)
                .path
                .strip_prefix(&root)
                .unwrap()
                .to_owned();
            path.to_string_lossy().replace('\\', "/")
        })
        .collect()
}

#[test]
fn jalon3_phrase_classement_fautes() {
    let r = build(&BuildOptions::default());
    // Phrase exacte, localisée à la ligne de la phrase.
    assert_eq!(
        find(&r, "\"transformée de Fourier\""),
        one("notes/fourier_utf16.txt", Location::Line(1))
    );
    assert_eq!(
        find(&r, "\"théorème de Pythagore\""),
        one("notes/ancien_windows1252.txt", Location::Line(2))
    );
    // Les mots présents mais pas dans cet ordre ne forment pas la phrase.
    assert!(find(&r, "\"fusion tri\"").is_empty());
    // Fautes de frappe : mot absent du vocabulaire, cherché de façon approchée.
    assert_eq!(
        find(&r, "echantillonage"),
        one("cours/signal.pdf", Location::Page(3))
    );
    assert_eq!(
        find(&r, "fourrier"),
        one("notes/fourier_utf16.txt", Location::Line(1))
    );
    // Classement : « tri » apparaît surtout dans les notes d'algorithmes.
    assert_eq!(ranked(&r, "tri OR fourier")[0], "notes/algorithmes.md");
}

#[test]
fn pdf_localise_la_bonne_page() {
    let r = build(&BuildOptions::default());
    assert_eq!(find(&r, "traitement"), one("cours/signal.pdf", Location::Page(1)));
    assert_eq!(
        find(&r, "convolution"),
        one("cours/signal.pdf", Location::Page(2))
    );
    assert_eq!(find(&r, "nyquist"), one("cours/signal.pdf", Location::Page(3)));
    assert_eq!(
        find(&r, "échantillonnage"),
        one("cours/signal.pdf", Location::Page(3))
    );
}

#[test]
fn encodages_des_fichiers_texte() {
    let r = build(&BuildOptions::default());
    // Windows-1252
    assert_eq!(
        find(&r, "pythagore"),
        one("notes/ancien_windows1252.txt", Location::Line(2))
    );
    // UTF-16 LE
    assert_eq!(
        find(&r, "cooley"),
        one("notes/fourier_utf16.txt", Location::Line(2))
    );
    // UTF-8 avec BOM et CRLF, après une ligne vide
    assert_eq!(
        find(&r, "riemann"),
        one("notes/revisions_bom_crlf.txt", Location::Line(4))
    );
}

#[test]
fn racinisation_et_requetes_sans_accents() {
    let r = build(&BuildOptions::default());
    // « calculer » trouve le code (calculer_moyenne) et « Calculer » en ligne 3
    assert_eq!(
        find(&r, "calculer"),
        vec![
            ("code/moyenne.py".to_string(), Some(Location::Line(1))),
            (
                "notes/revisions_bom_crlf.txt".to_string(),
                Some(Location::Line(3))
            ),
        ]
    );
    assert_eq!(
        find(&r, "derivee"),
        one("notes/revisions_bom_crlf.txt", Location::Line(3))
    );
    assert_eq!(find(&r, "ELEVE").len(), 2); // signal.pdf et ancien_windows1252.txt
    // anglais : computing / eigenvalues
    assert_eq!(
        find(&r, "compute eigenvalue"),
        one("english/lecture.md", Location::Line(3))
    );
}

#[test]
fn operateurs_booleens() {
    let r = build(&BuildOptions::default());
    assert_eq!(
        find(&r, "tri pivot"),
        one("notes/algorithmes.md", Location::Line(1))
    );
    assert!(find(&r, "tri -fusion").is_empty());
    assert_eq!(find(&r, "convolution OR quicksort").len(), 2);
    assert_eq!(
        find(&r, "(fourier OR riemann) -cooley"),
        one("notes/revisions_bom_crlf.txt", Location::Line(4))
    );
}

#[test]
fn exclusions() {
    let defaults = build(&BuildOptions::default());
    assert!(
        find(&defaults, "zxexclu").is_empty(),
        "node_modules exclu par défaut"
    );

    let none = build(&BuildOptions {
        excludes: vec![],
        ..BuildOptions::default()
    });
    assert_eq!(find(&none, "zxexclu").len(), 1);

    let mut no_pdf = BuildOptions::default();
    no_pdf.excludes.push("*.PDF".into()); // insensible à la casse
    assert!(find(&build(&no_pdf), "convolution").is_empty());
}

#[test]
fn fichiers_illisibles_notes_sans_plantage() {
    let r = build(&BuildOptions::default());
    let mut failed: Vec<String> = r
        .failed
        .iter()
        .map(|(p, _)| p.file_name().unwrap().to_string_lossy().into_owned())
        .collect();
    failed.sort();
    assert_eq!(failed, ["binaire.txt", "corrompu.pdf"]);
    // photo.png : une image, ignorée tant que l'OCR est désactivé.
    assert_eq!(r.unsupported, 0);
    assert_eq!(r.images_skipped, 1);
    // 8 documents : 1 PDF + 7 fichiers texte (dont le fichier vide)
    assert_eq!(r.index.doc_count(), 8);
}

#[test]
fn taille_maximale() {
    let r = build(&BuildOptions {
        max_file_bytes: 1024,
        ..BuildOptions::default()
    });
    // le PDF (≈ 40 Ko) dépasse 1 Ko : refusé, les petits fichiers restent indexés
    assert!(
        r.failed
            .iter()
            .any(|(p, why)| p.ends_with("signal.pdf") && why.contains("trop gros"))
    );
    assert_eq!(find(&r, "pythagore").len(), 1);
}
