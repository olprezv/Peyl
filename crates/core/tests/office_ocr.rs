//! Jalon 4 : DOCX, PPTX et OCR sur les fichiers de `tests/fixtures/office/`
//! et `tests/fixtures/ocr/`.
//!
//! Les tests OCR lancent le vrai Tesseract. S'il n'est pas installé, ils
//! l'annoncent et passent sans rien vérifier, pour que la suite reste verte
//! sur une machine sans OCR.

use std::path::{Path, PathBuf};

use indexfiles_core::extract::ocr::{self, Ocr};
use indexfiles_core::extract::{self, ExtractOptions};
use indexfiles_core::location::Location;
use indexfiles_core::{BuildOptions, BuildReport, IndexRead, build_index, search};

fn fixtures(dir: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../tests/fixtures")
        .join(dir)
}

fn scratch(name: &str) -> PathBuf {
    let dir = PathBuf::from(env!("CARGO_TARGET_TMPDIR"))
        .join("office-ocr")
        .join(name);
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

/// (nom du fichier, localisation) des résultats, triés par nom.
fn find(report: &BuildReport, query: &str) -> Vec<(String, Option<Location>)> {
    let mut hits: Vec<_> = search(&report.index, query)
        .unwrap()
        .hits
        .into_iter()
        .map(|h| {
            let name = report
                .index
                .doc(h.doc)
                .path
                .file_name()
                .unwrap()
                .to_string_lossy()
                .into_owned();
            (name, h.location)
        })
        .collect();
    hits.sort_by(|a, b| a.0.cmp(&b.0));
    hits
}

fn one(name: &str, location: Location) -> Vec<(String, Option<Location>)> {
    vec![(name.to_string(), Some(location))]
}

#[test]
fn docx_paragraphes_notes_et_pieges() {
    let r = build_index(&fixtures("office"), &BuildOptions::default());
    assert!(r.failed.is_empty(), "{:?}", r.failed);
    let docx = "cours_integrales.docx";
    // Titre = paragraphe 1 ; le paragraphe vide qui suit n'est pas compté.
    assert_eq!(find(&r, "généralisées"), one(docx, Location::Paragraph(1)));
    assert_eq!(
        find(&r, "\"critère de Riemann\""),
        one(docx, Location::Paragraph(2))
    );
    // Cellules du tableau : un paragraphe chacune.
    assert_eq!(find(&r, "exponentielle"), one(docx, Location::Paragraph(6)));
    // Entités XML décodées, lien hypertexte lu.
    assert_eq!(find(&r, "annexe"), one(docx, Location::Paragraph(8)));
    // Note de bas de page, après le corps du document.
    assert_eq!(find(&r, "bertrand"), one(docx, Location::Paragraph(11)));
    // Texte supprimé en mode révision : absent ; texte inséré : présent.
    assert!(find(&r, "supprimé").is_empty());
    assert_eq!(
        find(&r, "\"sommation par parties\""),
        one(docx, Location::Paragraph(10))
    );
}

#[test]
fn docx_zone_de_texte_comptee_une_fois() {
    // Word écrit une zone de texte deux fois (mc:Choice et mc:Fallback).
    let x = extract::extract_file(
        &fixtures("office").join("cours_integrales.docx"),
        &ExtractOptions::default(),
    )
    .unwrap();
    assert_eq!(x.text.matches("Cantor").count(), 1, "{}", x.text);
}

#[test]
fn pptx_ordre_d_affichage_et_notes() {
    let r = build_index(&fixtures("office"), &BuildOptions::default());
    let pptx = "td_series.pptx";
    // « Plan » a été créée en 3e puis déplacée en tête : c'est la diapo 1,
    // même si son fichier s'appelle slide3.xml.
    assert_eq!(find(&r, "sommaire"), one(pptx, Location::Slide(1)));
    assert_eq!(find(&r, "\"convergence absolue\""), one(pptx, Location::Slide(2)));
    assert_eq!(find(&r, "alembert"), one(pptx, Location::Slide(3)));
    // Notes de l'orateur : rattachées à leur diapo.
    assert_eq!(find(&r, "\"cas limite\""), one(pptx, Location::Slide(3)));
}

#[test]
fn images_ignorees_sans_ocr() {
    let r = build_index(&fixtures("ocr"), &BuildOptions::default());
    assert_eq!(r.images_skipped, 2);
    assert!(r.ocr.is_none());
    // Le PDF scanné est indexé, mais sans OCR il n'a pas de texte : sa page
    // est signalée.
    assert_eq!(r.index.doc_count(), 1);
    assert!(find(&r, "rolle").is_empty());
    assert_eq!(r.pages_needing_ocr, 1);
}

/// Tesseract, s'il est installé **avec** le modèle français (les tests
/// vérifient des accents).
fn tesseract() -> Option<PathBuf> {
    let Some(exe) = ocr::locate(None) else {
        eprintln!("Tesseract introuvable : test OCR ignoré");
        return None;
    };
    match Ocr::new(exe.clone(), None) {
        Ok(engine) if engine.languages().split('+').any(|l| l == "fra") => Some(exe),
        _ => {
            eprintln!("Tesseract sans le modèle « fra » : test OCR ignoré");
            None
        }
    }
}

fn build_with_ocr(exe: &Path, cache: &Path) -> BuildReport {
    let options = BuildOptions {
        ocr: Some(Ocr::new(exe.to_path_buf(), Some(cache.to_path_buf())).unwrap()),
        ..BuildOptions::default()
    };
    build_index(&fixtures("ocr"), &options)
}

#[test]
fn ocr_images_et_pdf_scanne_puis_cache() {
    let Some(exe) = tesseract() else { return };
    let cache = scratch("cache");

    let r = build_with_ocr(&exe, &cache);
    assert!(r.failed.is_empty(), "{:?}", r.failed);
    let stats = r.ocr.unwrap();
    assert_eq!((stats.recognized, stats.cached, stats.failures), (3, 0, 0));
    // Accents compris : le modèle français est utilisé.
    assert_eq!(
        find(&r, "\"théorème de Rolle\""),
        vec![
            ("scan_rolle.pdf".to_string(), Some(Location::Page(1))),
            ("tableau_rolle.jpg".to_string(), Some(Location::Line(1))),
            ("tableau_rolle.png".to_string(), Some(Location::Line(1))),
        ]
    );
    assert_eq!(find(&r, "\"dérivée nulle\"").len(), 3);

    // Deuxième indexation : tout vient du cache, même résultat.
    let again = build_with_ocr(&exe, &cache);
    let stats = again.ocr.unwrap();
    assert_eq!((stats.recognized, stats.cached), (0, 3));
    assert_eq!(find(&again, "intervalle"), find(&r, "intervalle"));
}

/// Jalon 19 : une image à l'envers (la même que `tableau_rolle.png`, retournée)
/// est détectée par le modèle `osd`, retournée et relue.
#[test]
fn ocr_image_a_l_envers_retournee() {
    let Some(exe) = tesseract() else { return };
    let engine = Ocr::new(exe, None).unwrap();
    let path = fixtures("ocr_envers").join("tableau_rolle_envers.png");
    let options = ExtractOptions {
        ocr: Some(&engine),
        ..ExtractOptions::default()
    };
    let text = extract::extract_file(&path, &options).unwrap().text;
    assert!(text.contains("théorème de Rolle"), "{text}");
    assert_eq!(engine.stats().rotated, 1);
    // Le même tableau dans un PDF « scanné » à l'envers : image décodée et
    // retournée par IndexFiles (PNM), sans GDI+.
    let pdf = fixtures("ocr_envers").join("scan_rolle_envers.pdf");
    let text = extract::extract_file(&pdf, &options).unwrap().text;
    assert!(text.contains("théorème de Rolle"), "{text}");
    assert_eq!(engine.stats().rotated, 2);
    assert_eq!(engine.stats().unsupported_pages, 0, "[/ICCBased] lu");
    // Une image à l'endroit n'est jamais retournée.
    let upright = fixtures("ocr").join("tableau_rolle.png");
    extract::extract_file(&upright, &options).unwrap();
    assert_eq!(engine.stats().rotated, 2);
}

#[test]
fn ocr_image_illisible_notee_sans_plantage() {
    let Some(exe) = tesseract() else { return };
    let dir = scratch("illisible");
    std::fs::write(dir.join("faux.png"), b"\x89PNG pas une image").unwrap();
    let options = BuildOptions {
        ocr: Some(Ocr::new(exe, None).unwrap()),
        ..BuildOptions::default()
    };
    let r = build_index(&dir, &options);
    assert_eq!(r.failed.len(), 1);
    assert_eq!(r.ocr.unwrap().failures, 1);
}

/// Un DOCX ou un PPTX abîmé (octet modifié, fichier tronqué) donne une erreur
/// ou un texte partiel, jamais une panique.
#[test]
fn office_abime_ne_panique_jamais() {
    use indexfiles_core::extract::office::{extract_docx, extract_pptx};
    for (name, stride) in [("cours_integrales.docx", 1), ("td_series.pptx", 29)] {
        let good = std::fs::read(fixtures("office").join(name)).unwrap();
        let extract = |bytes: &[u8]| {
            let _ = if name.ends_with(".docx") {
                extract_docx(bytes)
            } else {
                extract_pptx(bytes)
            };
        };
        for i in (0..good.len()).step_by(stride) {
            let mut bad = good.clone();
            bad[i] ^= 0x5A;
            extract(&bad);
        }
        for len in (0..good.len()).step_by(stride * 13) {
            extract(&good[..len]);
        }
    }
}

/// Jalon 20 : une page dont l'image est en CCITT G4 (fax, scanners noir et
/// blanc) n'est pas décodable par IndexFiles :
/// elle est rendue par le moteur PDF de Windows, puis lue. Le rendu n'est
/// fait qu'une fois : la seconde lecture vient du cache.
#[test]
#[cfg(windows)]
fn ocr_pages_rendues_par_windows() {
    let Some(exe) = tesseract() else { return };
    let dir = scratch("rendu");
    let engine = Ocr::new(exe, Some(dir.join("cache"))).unwrap();
    let options = ExtractOptions {
        ocr: Some(&engine),
        ..ExtractOptions::default()
    };
    let name = "scan_ccitt.pdf";
    let pdf = fixtures("ocr_rendu").join(name);
    // Sans OCR : aucun texte (la couche de texte de Tesseract a été retirée).
    let plain = extract::extract_file(&pdf, &ExtractOptions::default()).unwrap();
    assert!(plain.text.trim().is_empty(), "{name} : {}", plain.text);
    let text = extract::extract_file(&pdf, &options).unwrap().text;
    assert!(text.contains("Rolle"), "{name} : {text}");
    assert_eq!(engine.stats().rendered_pages, 1);
    assert_eq!(engine.stats().unsupported_pages, 0);
    // Relu : depuis le cache, sans nouveau rendu.
    let again = extract::extract_file(&pdf, &options).unwrap().text;
    assert!(again.contains("Rolle"));
    assert_eq!(engine.stats().rendered_pages, 1);
    assert_eq!(engine.stats().cached, 1);
}
