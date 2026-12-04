//! Tests d'intégration de l'index sur disque : aller-retour, crashs simulés,
//! fichiers abîmés.

use std::fs;
use std::path::{Path, PathBuf};

use indexfiles_core::store::{self, crc32};
use indexfiles_core::{BuildOptions, DiskIndex, InMemoryIndex, IndexRead, StoreError, build_index, search};

fn corpus_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures/corpus")
}

/// Un dossier de travail vide, propre à chaque test.
fn scratch(name: &str) -> PathBuf {
    let dir = PathBuf::from(env!("CARGO_TARGET_TMPDIR"))
        .join("store-tests")
        .join(name);
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    dir
}

fn corpus_index() -> InMemoryIndex {
    build_index(&corpus_dir(), &BuildOptions::default()).index
}

const QUERIES: &[&str] = &[
    "convolution",
    "nyquist",
    "échantillonnage",
    "calculer",
    "derivee",
    "donnee OR riemann",
    "pythagore",
    "ELEVE",
    "fourier -cooley",
    "(fourier OR riemann) -cooley",
    "tri -fusion",
    "-convolution",
    "compute eigenvalue",
    "le la les",
    "inexistantxyz",
    // jalon 3 : classement, phrases, fautes de frappe
    "fourier OR convolution OR tri",
    "\"transformée de fourier\"",
    "\"théorème de pythagore\" OR \"tri fusion\"",
    "signal -\"traitement du signal\"",
    "fourrier",
    "echantillonage",
    "transformee~ tri~",
    "\"tri fussion\"",
];

/// Résultats (DocId, score, localisation) d'une requête, dans l'ordre du
/// classement, et mots corrigés. Les scores doivent être identiques au bit
/// près en mémoire et sur disque.
type Results = (Vec<(u32, u64, Option<String>)>, Vec<String>);

fn results(index: &impl IndexRead, query: &str) -> Results {
    let outcome = search(index, query).unwrap();
    let hits = outcome
        .hits
        .into_iter()
        .map(|h| (h.doc, h.score.to_bits(), h.location.map(|l| l.to_string())))
        .collect();
    let corrections = outcome
        .corrections
        .into_iter()
        .map(|c| format!("{} -> {}", c.word, c.suggestions.join(",")))
        .collect();
    (hits, corrections)
}

fn segment_file(dir: &Path) -> PathBuf {
    fs::read_dir(dir)
        .unwrap()
        .flatten()
        .map(|e| e.path())
        .find(|p| p.extension().is_some_and(|e| e == "ixf"))
        .expect("un segment")
}

#[test]
fn aller_retour_identique_a_la_memoire() {
    let dir = scratch("aller-retour");
    let memory = corpus_index();
    let saved = store::save(&memory, &corpus_dir(), &dir).unwrap();
    assert_eq!(saved.generation, 1);

    let disk = DiskIndex::open(&dir).unwrap();
    assert_eq!(disk.roots(), [corpus_dir()]);
    assert_eq!(disk.doc_count(), memory.doc_count());
    assert_eq!(disk.term_count().unwrap(), memory.term_count());
    assert_eq!(disk.unaccented_count().unwrap(), memory.unaccented_count());
    // Métadonnées des documents : chemins, langue, longueur, pages/lignes, date.
    assert_eq!(disk.docs().cloned().collect::<Vec<_>>(), memory.docs());
    // Les chemins sont stockés relativement à la racine : le nom du dossier
    // racine n'apparaît qu'une fois dans le fichier.
    let bytes = fs::read(segment_file(&dir)).unwrap();
    let needle = b"fixtures";
    let occurrences = bytes.windows(needle.len()).filter(|w| w == needle).count();
    assert_eq!(occurrences, 1);
    for query in QUERIES {
        assert_eq!(
            results(&disk, query),
            results(&memory, query),
            "requête « {query} »"
        );
    }
}

#[test]
fn postings_identiques_terme_par_terme() {
    let dir = scratch("postings");
    let memory = corpus_index();
    store::save(&memory, &corpus_dir(), &dir).unwrap();
    let disk = DiskIndex::open(&dir).unwrap();
    for memory_id in 0..memory.term_count() as u32 {
        let term = memory.term(memory_id);
        let disk_id = disk.term_id(term).unwrap().expect("terme présent sur disque");
        let expected: Vec<u32> = memory.postings_by_id(memory_id).iter().map(|p| p.doc).collect();
        assert_eq!(disk.doc_ids(disk_id).unwrap(), expected, "{term}");
        for posting in memory.postings_by_id(memory_id) {
            assert_eq!(
                disk.first_position(disk_id, posting.doc).unwrap(),
                posting.positions.first().copied(),
                "{term} dans le doc {}",
                posting.doc
            );
        }
    }
    assert_eq!(disk.term_id("inexistantxyz").unwrap(), None);

    // En un seul passage, pour tous les documents à la fois : même résultat.
    // Idem pour les tf (BM25) et toutes les positions (phrases).
    let all: Vec<u32> = (0..memory.doc_count()).collect();
    let odd: Vec<u32> = all.iter().copied().filter(|d| d % 2 == 1).collect();
    for memory_id in 0..memory.term_count() as u32 {
        let disk_id = disk.term_id(memory.term(memory_id)).unwrap().unwrap();
        assert_eq!(
            disk.first_positions(disk_id, &all).unwrap(),
            memory.first_positions(memory_id, &all).unwrap()
        );
        for docs in [&all, &odd] {
            assert_eq!(
                disk.tfs(disk_id, docs).unwrap(),
                memory.tfs(memory_id, docs).unwrap()
            );
            assert_eq!(
                disk.positions_in(disk_id, docs).unwrap(),
                memory.positions_in(memory_id, docs).unwrap()
            );
        }
    }
    assert_eq!(disk.avg_doc_len().to_bits(), memory.avg_doc_len().to_bits());

    // Le vocabulaire est parcouru dans l'ordre alphabétique sur disque.
    let mut on_disk = Vec::new();
    disk.for_each_term(&mut |term, ids| on_disk.push((ids.to_vec(), term.to_string())))
        .unwrap();
    assert_eq!(on_disk.len(), memory.term_count());
    assert!(on_disk.windows(2).all(|w| w[0].1 < w[1].1));
    assert!(on_disk.iter().enumerate().all(|(i, (ids, _))| *ids == [i as u32]));
}

#[test]
fn reindexer_remplace_et_fait_le_menage() {
    let dir = scratch("generations");
    let memory = corpus_index();
    store::save(&memory, &corpus_dir(), &dir).unwrap();
    let first = segment_file(&dir);
    let second = store::save(&memory, &corpus_dir(), &dir).unwrap();
    assert_eq!(second.generation, 2);
    assert!(!first.exists(), "l'ancien segment est supprimé");
    let disk = DiskIndex::open(&dir).unwrap();
    assert_eq!(disk.generation(), 2);
    assert_eq!(results(&disk, "convolution").0.len(), 1);
}

#[test]
fn crash_pendant_l_ecriture() {
    let dir = scratch("crash");
    let memory = corpus_index();
    store::save(&memory, &corpus_dir(), &dir).unwrap();

    // Ce que laisserait un crash au milieu d'une indexation suivante :
    // un segment complet mais pas encore référencé, un segment temporaire à
    // moitié écrit, un manifeste temporaire à moitié écrit.
    fs::write(dir.join("seg_00000007.ixf"), b"segment orphelin").unwrap();
    fs::write(dir.join("seg_00000008.ixf.tmp"), b"moitie de segment").unwrap();
    fs::write(dir.join("MANIFEST.tmp"), b"moitie de manifeste").unwrap();

    // La lecture ignore tout cela : l'ancien index reste valable.
    let disk = DiskIndex::open(&dir).unwrap();
    assert_eq!(disk.generation(), 1);
    assert_eq!(results(&disk, "nyquist").0.len(), 1);
    drop(disk);

    // L'écriture suivante prend une génération jamais utilisée, puis fait le ménage.
    let saved = store::save(&memory, &corpus_dir(), &dir).unwrap();
    assert_eq!(saved.generation, 8);
    let mut names: Vec<String> = fs::read_dir(&dir)
        .unwrap()
        .flatten()
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .collect();
    names.sort();
    // LOCK : le verrou de l'écrivain (jalon 5), gardé d'une fois sur l'autre.
    assert_eq!(names, ["LOCK", "MANIFEST", "seg_00000008.ixf"]);
}

#[test]
fn le_menage_ne_touche_que_nos_fichiers() {
    // --index-dir peut désigner un dossier qui contient d'autres fichiers.
    let dir = scratch("menage");
    let foreign = [
        "notes.tmp",
        "seg_brouillon.ixf",
        "rapport.ixf",
        "MANIFEST.bak",
        "seg_1.txt",
    ];
    for name in foreign {
        fs::write(dir.join(name), b"a moi").unwrap();
    }
    fs::create_dir(dir.join("seg_00000009.ixf.tmp")).unwrap(); // un dossier, pas un fichier
    let memory = corpus_index();
    store::save(&memory, &corpus_dir(), &dir).unwrap();
    store::save(&memory, &corpus_dir(), &dir).unwrap();
    for name in foreign {
        assert_eq!(fs::read(dir.join(name)).unwrap(), b"a moi", "{name} supprimé");
    }
    assert!(dir.join("seg_00000009.ixf.tmp").is_dir());
}

#[test]
fn erreurs_claires() {
    // Dossier sans index
    let empty = scratch("vide");
    assert!(matches!(DiskIndex::open(&empty), Err(StoreError::NotFound(_))));

    // Manifeste qui désigne un segment disparu
    let dir = scratch("segment-absent");
    store::save(&corpus_index(), &corpus_dir(), &dir).unwrap();
    fs::remove_file(segment_file(&dir)).unwrap();
    assert!(matches!(DiskIndex::open(&dir), Err(StoreError::Corrupt(_))));

    // Manifeste abîmé
    let dir = scratch("manifeste-abime");
    store::save(&corpus_index(), &corpus_dir(), &dir).unwrap();
    let mut manifest = fs::read(dir.join("MANIFEST")).unwrap();
    manifest[12] ^= 0x40;
    fs::write(dir.join("MANIFEST"), manifest).unwrap();
    assert!(matches!(DiskIndex::open(&dir), Err(StoreError::Corrupt(_))));
}

#[test]
fn chaque_octet_abime_est_detecte() {
    let dir = scratch("octets");
    store::save(&corpus_index(), &corpus_dir(), &dir).unwrap();
    let path = segment_file(&dir);
    let good = fs::read(&path).unwrap();
    for i in 0..good.len() {
        let mut bad = good.clone();
        bad[i] ^= 0x01;
        assert!(
            DiskIndex::from_segment_bytes(bad).is_err(),
            "octet {i} modifié mais accepté"
        );
    }
    for len in 0..good.len() {
        let truncated = good[..len].to_vec();
        assert!(
            DiskIndex::from_segment_bytes(truncated).is_err(),
            "tronqué à {len} octets mais accepté"
        );
    }
    // Et par le chemin normal (fichier sur disque) :
    let mut bad = good.clone();
    bad[good.len() / 2] ^= 0x01;
    fs::write(&path, &bad).unwrap();
    assert!(matches!(DiskIndex::open(&dir), Err(StoreError::Corrupt(_))));
    fs::write(&path, &good).unwrap();
    assert!(DiskIndex::open(&dir).is_ok());
}

/// Recalcule les CRC des sections et du pied, pour faire passer une
/// corruption « intelligente » au-delà de la vérification d'intégrité.
fn fix_checksums(bytes: &mut [u8]) {
    let footer = bytes.len() - 92;
    for s in 0..4 {
        let entry = footer + s * 20;
        let start = u64::from_le_bytes(bytes[entry..entry + 8].try_into().unwrap()) as usize;
        let len = u64::from_le_bytes(bytes[entry + 8..entry + 16].try_into().unwrap()) as usize;
        let crc = crc32(&bytes[start..start + len]);
        bytes[entry + 16..entry + 20].copy_from_slice(&crc.to_le_bytes());
    }
    let crc = crc32(&bytes[footer..footer + 80]);
    bytes[footer + 80..footer + 84].copy_from_slice(&crc.to_le_bytes());
}

#[test]
fn corruption_masquee_ne_fait_jamais_paniquer() {
    let dir = scratch("fuzz");
    store::save(&corpus_index(), &corpus_dir(), &dir).unwrap();
    let good = fs::read(segment_file(&dir)).unwrap();
    let body = 16..good.len() - 92; // les sections
    let mut accepted = 0;
    for i in body {
        for flip in [0x01u8, 0x80] {
            let mut bad = good.clone();
            bad[i] ^= flip;
            fix_checksums(&mut bad);
            // Erreur ou résultats faux : acceptable. Panique : non.
            if let Ok(index) = DiskIndex::from_segment_bytes(bad) {
                accepted += 1;
                // Une requête par opérateur suffit à parcourir tout le code de lecture.
                for query in [
                    "convolution",
                    "donnee OR riemann",
                    "fourier -cooley",
                    "-convolution",
                    "\"transformée de fourier\"",
                    "fourrier",
                ] {
                    let _ = search(&index, query);
                }
            }
        }
    }
    assert!(accepted > 0, "le test doit aussi exercer les requêtes");
}

#[test]
fn index_vide() {
    let dir = scratch("index-vide");
    store::save(&InMemoryIndex::new(), Path::new("C:\\rien"), &dir).unwrap();
    let disk = DiskIndex::open(&dir).unwrap();
    assert_eq!(disk.doc_count(), 0);
    assert_eq!(disk.term_count().unwrap(), 0);
    assert!(search(&disk, "fourier").unwrap().hits.is_empty());
    assert!(search(&disk, "-fourier").unwrap().hits.is_empty());
}

#[cfg(windows)]
#[test]
fn chemin_windows_non_utf8() {
    use indexfiles_core::FileStamp;
    use std::ffi::OsString;
    use std::os::windows::ffi::OsStringExt;

    // Un nom de fichier Windows peut contenir une moitié de paire UTF-16 :
    // il n'a pas d'équivalent UTF-8, mais doit survivre à l'aller-retour.
    let root = Path::new("C:\\racine");
    let name = OsString::from_wide(&[0x0063, 0xD800, 0x002E, 0x0074, 0x0078, 0x0074]);
    let weird = root.join(&name);
    assert!(weird.to_str().is_none());
    // Un document hors de la racine (cas qui ne se produit pas en pratique)
    // est stocké en absolu et doit lui aussi revenir intact.
    let outside = PathBuf::from("D:\\ailleurs\\note.txt");
    let mut memory = InMemoryIndex::new();
    let text = indexfiles_core::extract::text::from_string("bonjour".into());
    memory.add_document(weird.clone(), FileStamp::default(), &text);
    memory.add_document(outside.clone(), FileStamp::default(), &text);

    let dir = scratch("chemin-utf16");
    store::save(&memory, root, &dir).unwrap();
    let disk = DiskIndex::open(&dir).unwrap();
    assert_eq!(disk.doc(0).path, weird);
    assert_eq!(disk.doc(1).path, outside);
}

#[test]
fn recherche_pendant_une_reindexation() {
    // Un thread réindexe en boucle pendant que l'autre ouvre l'index et
    // cherche : chaque ouverture doit réussir et voir un index complet.
    let dir = scratch("concurrence");
    let memory = corpus_index();
    store::save(&memory, &corpus_dir(), &dir).unwrap();

    let writer_dir = dir.clone();
    let writer = std::thread::spawn(move || {
        let memory = corpus_index();
        for _ in 0..40 {
            store::save(&memory, &corpus_dir(), &writer_dir).unwrap();
        }
    });
    let mut opens = 0;
    while !writer.is_finished() {
        let disk = DiskIndex::open(&dir).unwrap_or_else(|e| panic!("ouverture n° {opens} : {e}"));
        assert_eq!(results(&disk, "convolution").0.len(), 1);
        opens += 1;
    }
    writer.join().unwrap();
    assert!(opens > 0);
    assert_eq!(DiskIndex::open(&dir).unwrap().generation(), 41);
}
