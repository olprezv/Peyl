//! Jalon 6 : extraits surlignés, sur les fichiers versionnés de
//! `tests/fixtures/` et un index **sur disque** (celui qu'utilise l'interface).
//!
//! L'invariant vérifié partout : pour chaque résultat, le document relu donne
//! un extrait, dans la même unité (page, ligne…) que la localisation du
//! résultat, avec au moins un mot surligné qui correspond bien à la requête.

use std::fs;
use std::path::{Path, PathBuf};

use indexfiles_core::extract::ExtractOptions;
use indexfiles_core::extract::ocr::{self, Ocr};
use indexfiles_core::location::Location;
use indexfiles_core::snippet::{self, SnippetError};
use indexfiles_core::{BuildOptions, DiskIndex, Index, IndexRead, search, sync};

fn fixtures(dir: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../tests/fixtures")
        .join(dir)
}

fn scratch(name: &str) -> PathBuf {
    let dir = PathBuf::from(env!("CARGO_TARGET_TMPDIR"))
        .join("snippet-tests")
        .join(name);
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    dir
}

fn copy_dir(from: &Path, to: &Path) {
    fs::create_dir_all(to).unwrap();
    for entry in fs::read_dir(from).unwrap() {
        let entry = entry.unwrap();
        let target = to.join(entry.file_name());
        if entry.file_type().unwrap().is_dir() {
            copy_dir(&entry.path(), &target);
        } else {
            fs::copy(entry.path(), &target).unwrap();
        }
    }
}

/// Indexe `root` sur disque et rouvre l'index comme le ferait un lecteur.
fn disk_index(root: &Path, name: &str, options: &BuildOptions) -> DiskIndex {
    let dir = scratch(name).join("index");
    let index = Index::open(&dir, root, options.ocr.is_some()).unwrap();
    sync(&index, root, options).unwrap();
    drop(index);
    DiskIndex::open(&dir).unwrap()
}

/// Les extraits de tous les résultats : (nom du fichier, extrait).
fn all_snippets(
    index: &DiskIndex,
    query: &str,
    options: &ExtractOptions<'_>,
) -> Vec<(String, snippet::Snippet)> {
    let hits = search(index, query).unwrap().hits;
    assert!(!hits.is_empty(), "aucun résultat pour {query}");
    let docs: Vec<_> = hits.iter().map(|h| h.doc).collect();
    let snippets = snippet::snippets(index, query, &docs, options).unwrap();
    hits.iter()
        .zip(snippets)
        .map(|(hit, s)| {
            let name = index
                .doc(hit.doc)
                .path
                .file_name()
                .unwrap()
                .to_string_lossy()
                .into_owned();
            let s = s.unwrap_or_else(|e| panic!("{query} / {name} : {e}"));
            assert_eq!(
                s.location, hit.location,
                "{query} / {name} : même unité que le résultat"
            );
            assert!(!s.highlighted().is_empty(), "{query} / {name} : rien de surligné");
            (name, s)
        })
        .collect()
}

/// Le premier morceau surligné de l'extrait de `file`.
fn highlight_of(found: &[(String, snippet::Snippet)], file: &str) -> String {
    let (_, s) = found
        .iter()
        .find(|(name, _)| name == file)
        .unwrap_or_else(|| panic!("{file} absent des résultats"));
    s.highlighted()[0].to_string()
}

#[test]
fn corpus_texte_tous_encodages() {
    let index = disk_index(&fixtures("corpus"), "corpus", &BuildOptions::default());
    let options = ExtractOptions::default();
    for query in [
        "convolution",
        "nyquist",
        "échantillonnage",
        "derivee",
        "donnee OR riemann",
        "pythagore",
        "ELEVE",
        "fourrier",
        "\"théorème de pythagore\"",
        "moyenne",
    ] {
        all_snippets(&index, query, &options);
    }
    // Windows-1252 : accents décodés, phrase surlignée en entier.
    let found = all_snippets(&index, "\"théorème de pythagore\"", &options);
    let (_, s) = found.iter().find(|(n, _)| n == "ancien_windows1252.txt").unwrap();
    assert_eq!(s.highlighted(), vec!["Théorème de Pythagore"]);
    assert_eq!(s.plain(), "Théorème de Pythagore expliqué à un élève.");
    assert_eq!(s.location, Some(Location::Line(2)));
    // Sans accents dans la requête, accents dans l'extrait.
    let found = all_snippets(&index, "ELEVE", &options);
    assert_eq!(highlight_of(&found, "ancien_windows1252.txt"), "élève");
    // BOM et CRLF : ni BOM ni retour chariot dans l'extrait.
    let found = all_snippets(&index, "derivee", &options);
    let (_, s) = found.iter().find(|(n, _)| n == "revisions_bom_crlf.txt").unwrap();
    assert_eq!(s.highlighted(), vec!["dérivée"]);
    assert_eq!(s.plain(), "Calculer la dérivée de la fonction exponentielle.");
    assert!(!s.plain().contains(['\u{feff}', '\r']));
}

#[test]
fn windows_1252_et_utf16_relus_a_l_identique() {
    let index = disk_index(&fixtures("corpus"), "encodages", &BuildOptions::default());
    let options = ExtractOptions::default();
    // Tous les documents du corpus se relisent avec le même découpage.
    for doc in 0..index.doc_count() {
        let meta = index.doc(doc);
        let tokenized =
            snippet::load(meta, &options).unwrap_or_else(|e| panic!("{} : {e}", meta.path.display()));
        assert!(tokenized.matches(meta));
    }
    let found = all_snippets(&index, "fourier", &options);
    assert!(found.iter().any(|(n, _)| n == "fourier_utf16.txt"));
}

#[test]
fn pdf_docx_pptx_dans_la_bonne_unite() {
    let index = disk_index(&fixtures("office"), "office", &BuildOptions::default());
    let options = ExtractOptions::default();
    let found = all_snippets(&index, "exponentielle", &options);
    assert_eq!(found[0].1.location, Some(Location::Paragraph(6)));
    let found = all_snippets(&index, "\"convergence absolue\"", &options);
    assert_eq!(found[0].1.location, Some(Location::Slide(2)));
    assert_eq!(found[0].1.highlighted()[0].to_lowercase(), "convergence absolue");

    let index = disk_index(&fixtures("corpus").join("cours"), "pdf", &BuildOptions::default());
    let found = all_snippets(&index, "nyquist", &options);
    assert!(matches!(found[0].1.location, Some(Location::Page(_))));
    assert_eq!(found[0].1.highlighted()[0].to_lowercase(), "nyquist");
}

#[test]
fn fichier_modifie_depuis_l_indexation() {
    let work = scratch("modifie").join("corpus");
    copy_dir(&fixtures("corpus").join("notes"), &work);
    let index = disk_index(&work, "modifie-index", &BuildOptions::default());
    let hits = search(&index, "pythagore").unwrap().hits;
    let doc = hits[0].doc;
    let path = index.doc(doc).path.clone();
    let mut bytes = fs::read(&path).unwrap();
    bytes.splice(0..0, b"Nouvelle ligne en tete\r\n".iter().copied());
    fs::write(&path, bytes).unwrap();
    let result = snippet::snippets(&index, "pythagore", &[doc], &ExtractOptions::default()).unwrap();
    assert!(matches!(result[0], Err(SnippetError::Changed)), "{:?}", result[0]);

    fs::remove_file(&path).unwrap();
    let result = snippet::snippets(&index, "pythagore", &[doc], &ExtractOptions::default()).unwrap();
    assert!(
        matches!(result[0], Err(SnippetError::Extract(_))),
        "{:?}",
        result[0]
    );
}

#[test]
fn requete_sans_mot_positif() {
    let index = disk_index(&fixtures("office"), "negatif", &BuildOptions::default());
    let hits = search(&index, "-exponentielle").unwrap().hits;
    let docs: Vec<_> = hits.iter().map(|h| h.doc).collect();
    for s in snippet::snippets(&index, "-exponentielle", &docs, &ExtractOptions::default()).unwrap() {
        assert!(matches!(s, Err(SnippetError::NoMatch)));
    }
}

#[test]
fn ocr_lu_depuis_le_cache_seulement() {
    let Some(exe) = ocr::locate(None) else {
        eprintln!("Tesseract introuvable : test OCR ignoré");
        return;
    };
    let Ok(engine) = Ocr::new(exe, Some(scratch("ocr-cache").join("cache"))) else {
        eprintln!("Tesseract inutilisable : test OCR ignoré");
        return;
    };
    if !engine.languages().split('+').any(|l| l == "fra") {
        eprintln!("Tesseract sans le modèle « fra » : test OCR ignoré");
        return;
    }
    let languages = engine.languages().to_string();
    let options = BuildOptions {
        ocr: Some(engine),
        ..BuildOptions::default()
    };
    let index = disk_index(&fixtures("ocr"), "ocr", &options);

    // Le cache de l'indexation : extraits sans relancer Tesseract.
    let reader = Ocr::cache_reader(scratch("ocr-cache-copy").join("vide"), languages.clone());
    let cached = Ocr::cache_reader(
        PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("snippet-tests/ocr-cache/cache"),
        languages,
    );
    let found = all_snippets(
        &index,
        "\"théorème de Rolle\"",
        &ExtractOptions {
            ocr: Some(&cached),
            ..ExtractOptions::default()
        },
    );
    assert_eq!(found.len(), 3);
    assert_eq!(cached.stats().recognized, 0, "aucun appel à Tesseract");

    // Cache vide : pas d'extrait (et toujours pas de Tesseract), sans panique.
    let hits = search(&index, "\"théorème de Rolle\"").unwrap().hits;
    let docs: Vec<_> = hits.iter().map(|h| h.doc).collect();
    let empty = ExtractOptions {
        ocr: Some(&reader),
        ..ExtractOptions::default()
    };
    for s in snippet::snippets(&index, "\"théorème de Rolle\"", &docs, &empty).unwrap() {
        assert!(s.is_err());
    }
    assert_eq!(reader.stats().recognized, 0);
}
