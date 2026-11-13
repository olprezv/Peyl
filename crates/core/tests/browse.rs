//! Tests d'intégration du jalon 10 : ce que l'index sait d'un dossier
//! affiché par l'explorateur, et la surveillance d'un seul dossier.

use std::fs;
use std::path::PathBuf;
use std::time::{Duration, Instant};

use indexfiles_core::browse::{self, Coverage, IndexState, SortKey};
use indexfiles_core::query::names;
use indexfiles_core::watch::{Change, Watcher};
use indexfiles_core::{BuildOptions, Index, search_top_in, sync};

fn scratch(name: &str) -> PathBuf {
    let dir = PathBuf::from(env!("CARGO_TARGET_TMPDIR"))
        .join("browse-tests")
        .join(name);
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    dir
}

#[test]
fn etat_de_chaque_entree() {
    let base = scratch("etat");
    let work = base.join("cours");
    let dir = work.join("maths");
    fs::create_dir_all(dir.join("node_modules")).unwrap();
    fs::create_dir_all(dir.join("TD")).unwrap();
    fs::write(dir.join("fourier.txt"), "La transformée de Fourier").unwrap();
    fs::write(dir.join("photo.png"), b"\x89PNG pas vraiment").unwrap();
    fs::write(dir.join("donnees.bin"), [0u8; 16]).unwrap();
    fs::write(dir.join("abime.pdf"), b"%PDF-1.4 tronque").unwrap();
    fs::write(dir.join("node_modules").join("x.txt"), "fourier").unwrap();

    let index = Index::open(&base.join("index"), &work, false).unwrap();
    let options = BuildOptions::default();
    sync(&index, &work, &options).unwrap();
    // Arrivé après l'indexation : pas encore dans l'index.
    fs::write(dir.join("nouveau.md"), "Laplace").unwrap();

    let snapshot = index.snapshot();
    let coverage = Coverage::new(Some(&snapshot), &dir, &options.excludes);
    assert!(coverage.searchable());
    let mut entries = browse::list_dir(&dir).unwrap().entries;
    browse::sort_entries(&mut entries, SortKey::Name, false);
    let states: Vec<(String, IndexState)> = entries
        .iter()
        .map(|e| (e.name.clone(), coverage.state(e)))
        .collect();
    let state = |name: &str| states.iter().find(|(n, _)| n == name).unwrap().1.clone();
    assert_eq!(state("fourier.txt"), IndexState::Indexed);
    assert_eq!(state("nouveau.md"), IndexState::Pending);
    assert_eq!(state("photo.png"), IndexState::Unsupported, "image sans OCR");
    assert_eq!(state("donnees.bin"), IndexState::Unsupported);
    assert!(matches!(state("abime.pdf"), IndexState::Failed(_)));
    assert_eq!(state("node_modules"), IndexState::Excluded);
    assert_eq!(state("TD"), IndexState::Inside);

    // Dans un dossier exclu, tout est exclu.
    let excluded = Coverage::new(Some(&snapshot), &dir.join("node_modules"), &options.excludes);
    assert!(!excluded.searchable());
    let inner = browse::entry(&dir.join("node_modules").join("x.txt")).unwrap();
    assert_eq!(excluded.state(&inner), IndexState::Excluded);

    // Hors du dossier indexé.
    let outside = Coverage::new(Some(&snapshot), &base, &options.excludes);
    assert!(!outside.searchable());
    let entry = browse::entry(&base.join("cours")).unwrap();
    assert_eq!(outside.state(&entry), IndexState::Outside);
    // Sans index du tout.
    assert_eq!(
        Coverage::new(None, &dir, &options.excludes).state(&entry),
        IndexState::Outside
    );

    // Recherche limitée au dossier, par contenu et par nom.
    let sub = search_top_in(&*snapshot, "fourier", 10, Some(&dir)).unwrap();
    assert_eq!(sub.total, 1, "node_modules n'est pas indexé");
    assert_eq!(
        search_top_in(&*snapshot, "fourier", 10, Some(&dir.join("TD")))
            .unwrap()
            .total,
        0
    );
    let (docs, total) = names::by_name(&*snapshot, "FOUR", Some(&work), 10);
    assert_eq!((docs.len(), total), (1, 1));
}

/// Attend un changement qui concerne `name`, en ignorant les autres.
fn wait_for(watcher: &Watcher, name: &str) -> bool {
    let deadline = Instant::now() + Duration::from_secs(10);
    while Instant::now() < deadline {
        if let Some(Change::Path(p)) = watcher.recv_timeout(Duration::from_millis(100))
            && p.file_name().is_some_and(|n| n == name)
        {
            return true;
        }
    }
    false
}

#[test]
fn surveillance_d_un_seul_dossier() {
    let dir = scratch("surveillance");
    fs::create_dir_all(dir.join("sous")).unwrap();
    let watcher = Watcher::shallow(&dir).unwrap();
    // Windows ne note les changements qu'à partir du premier appel à
    // `ReadDirectoryChangesW`, fait par le thread du watcher juste après son
    // démarrage : on lui en laisse le temps.
    std::thread::sleep(Duration::from_millis(300));
    fs::write(dir.join("ici.txt"), "a").unwrap();
    assert!(wait_for(&watcher, "ici.txt"), "un fichier du dossier est signalé");
    // Un fichier d'un sous-dossier n'est pas signalé (le dossier lui-même
    // peut l'être : sa date change). On vérifie par un dernier fichier à la
    // racine que les notifications sont bien passées.
    fs::write(dir.join("sous").join("loin.txt"), "b").unwrap();
    fs::write(dir.join("fin.txt"), "c").unwrap();
    let deadline = Instant::now() + Duration::from_secs(10);
    let mut seen = Vec::new();
    while Instant::now() < deadline && !seen.iter().any(|p: &PathBuf| p.ends_with("fin.txt")) {
        if let Some(Change::Path(p)) = watcher.recv_timeout(Duration::from_millis(100)) {
            seen.push(p);
        }
    }
    assert!(seen.iter().any(|p| p.ends_with("fin.txt")));
    assert!(
        !seen.iter().any(|p| p.ends_with("loin.txt")),
        "sous-dossier non surveillé : {seen:?}"
    );
}
