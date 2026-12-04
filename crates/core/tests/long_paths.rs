//! Chemins de plus de 260 caractères (jalon 7).
//!
//! L'ancienne limite `MAX_PATH` de Windows (260 caractères) ne s'applique
//! plus aux programmes qui passent par la bibliothèque standard de Rust : elle
//! ajoute d'elle-même le préfixe `\\?\` aux chemins longs. Ces tests vérifient
//! toute la chaîne : parcours, extraction, recherche, extraits, passe
//! incrémentale et watcher, y compris quand le **dossier indexé** lui-même a
//! un chemin long (le watcher l'ouvre par un appel direct à `CreateFileW`).

use std::fs;
use std::path::{Path, PathBuf};
#[cfg(windows)]
use std::sync::Arc;
#[cfg(windows)]
use std::sync::atomic::{AtomicBool, Ordering};
#[cfg(windows)]
use std::time::{Duration, Instant};

use indexfiles_core::extract::ExtractOptions;
#[cfg(windows)]
use indexfiles_core::watch::{self, WatchOptions};
use indexfiles_core::{BuildOptions, Index, IndexRead, search, snippet, sync};

fn scratch(name: &str) -> PathBuf {
    let dir = PathBuf::from(env!("CARGO_TARGET_TMPDIR"))
        .join("long-paths-tests")
        .join(name);
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    dir
}

/// Un dossier sous `base` dont le chemin dépasse `min` caractères.
fn long_dir(base: &Path, min: usize) -> PathBuf {
    let mut dir = base.to_path_buf();
    let mut i = 0;
    while dir.as_os_str().len() <= min {
        dir = dir.join(format!(
            "un dossier au nom vraiment très long numéro {i} pour dépasser MAX_PATH"
        ));
        i += 1;
    }
    fs::create_dir_all(&dir).unwrap();
    dir
}

fn office_fixture() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures/office/cours_integrales.docx")
}

fn count(index: &Index, q: &str) -> usize {
    search(&*index.snapshot(), q).unwrap().hits.len()
}

#[test]
fn indexation_recherche_extraits_et_mises_a_jour() {
    let root = scratch("fichiers");
    let deep = long_dir(&root.join("corpus"), 300);
    let note = deep.join("notes de cours sur le zygomorphe.txt");
    fs::write(&note, "Première ligne.\nLe pétale zygomorphe est rare.\n").unwrap();
    fs::copy(office_fixture(), deep.join("cours.docx")).unwrap();
    assert!(note.as_os_str().len() > 260);

    let index = Index::open(&root.join("index"), &root.join("corpus"), false).unwrap();
    let report = sync(&index, &root.join("corpus"), &BuildOptions::default()).unwrap();
    assert!(report.failed.is_empty(), "{:?}", report.failed);
    assert_eq!(report.added, 2);
    assert_eq!(count(&index, "zygomorphe"), 1);
    assert_eq!(count(&index, "intégrale"), 1);

    // Le chemin rechargé depuis le disque est le chemin long, entier.
    let snapshot = index.snapshot();
    let hit = search(&*snapshot, "zygomorphe").unwrap().hits[0].clone();
    assert_eq!(snapshot.doc(hit.doc).path, note);
    let snippets =
        snippet::snippets(&*snapshot, "zygomorphe", &[hit.doc], &ExtractOptions::default()).unwrap();
    let s = snippets[0].as_ref().expect("extrait d'un chemin long");
    assert!(s.plain().contains("zygomorphe"));

    // Modification, puis suppression.
    fs::write(&note, "Le texte a changé : quasimodo.\n").unwrap();
    let report = sync(&index, &root.join("corpus"), &BuildOptions::default()).unwrap();
    assert_eq!((report.modified, report.unchanged), (1, 1));
    assert_eq!(count(&index, "zygomorphe"), 0);
    assert_eq!(count(&index, "quasimodo"), 1);
    fs::remove_file(&note).unwrap();
    let report = sync(&index, &root.join("corpus"), &BuildOptions::default()).unwrap();
    assert_eq!(report.removed, 1);
    assert_eq!(count(&index, "quasimodo"), 0);
}

#[cfg(windows)]
fn wait_for(what: &str, mut condition: impl FnMut() -> bool) {
    let deadline = Instant::now() + Duration::from_secs(30);
    while !condition() {
        assert!(Instant::now() < deadline, "délai dépassé : {what}");
        std::thread::sleep(Duration::from_millis(50));
    }
}

/// Le dossier indexé a lui-même un chemin de plus de 260 caractères.
#[cfg(windows)]
#[test]
fn watcher_sur_un_dossier_au_chemin_long() {
    let base = scratch("watcher");
    let root = long_dir(&base.join("corpus"), 270);
    fs::write(root.join("depart.txt"), "pythagore").unwrap();
    let index = Arc::new(Index::open(&base.join("index"), &root, false).unwrap());
    let stop = Arc::new(AtomicBool::new(false));
    let thread = {
        let index = index.clone();
        let stop = stop.clone();
        std::thread::spawn(move || {
            let options = WatchOptions {
                quiet: Duration::from_millis(200),
                max_wait: Duration::from_secs(2),
                retry_delay: Duration::from_millis(200),
                max_retries: 5,
            };
            let mut events = Vec::new();
            let result = watch::run(index, &BuildOptions::default(), &options, &stop, &mut |e| {
                events.push(format!("{e:?}"))
            });
            (result.map_err(|e| e.to_string()), events)
        })
    };
    wait_for("indexation de départ", || count(&index, "pythagore") == 1);
    let sub = root.join("sous-dossier");
    fs::create_dir_all(&sub).unwrap();
    fs::write(sub.join("vu.txt"), "zébulon apparaît").unwrap();
    wait_for("création sous un chemin long", || count(&index, "zebulon") == 1);
    stop.store(true, Ordering::SeqCst);
    let (result, events) = thread.join().unwrap();
    result.unwrap();
    assert!(
        !events.iter().any(|e| e.starts_with("Error")),
        "erreurs du watcher : {events:?}"
    );
}
