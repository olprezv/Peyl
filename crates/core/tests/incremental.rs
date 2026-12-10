//! Tests d'intégration du jalon 5 : indexation incrémentale, segments
//! multiples, suppressions, fusion, crashs, recherche concurrente, watcher.
//!
//! Le test central compare, après chaque série de modifications, l'index
//! tenu à jour pas à pas avec un index **reconstruit de zéro** sur le même
//! dossier : mêmes résultats, mêmes scores au bit près, mêmes localisations.
//! Le corpus versionné n'est jamais modifié : on travaille sur une copie.

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;
#[cfg(windows)]
use std::time::Instant;

use indexfiles_core::store::Commit;
use indexfiles_core::watch::{self, WatchOptions};
use indexfiles_core::{
    BuildOptions, DiskIndex, InMemoryIndex, Index, IndexRead, StoreError, build_index, search, search_top,
    sync, sync_all,
};

fn corpus_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures/corpus")
}

/// Un dossier de travail vide, propre à chaque test.
fn scratch(name: &str) -> PathBuf {
    let dir = PathBuf::from(env!("CARGO_TARGET_TMPDIR"))
        .join("incremental-tests")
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

/// Une copie du corpus et un dossier d'index, à côté.
fn workspace(name: &str) -> (PathBuf, PathBuf) {
    let base = scratch(name);
    let work = base.join("corpus");
    copy_dir(&corpus_dir(), &work);
    (work, base.join("index"))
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
    "-fourier",
    "compute eigenvalue",
    "le la les",
    "inexistantxyz",
    "fourier OR convolution OR tri",
    "\"transformée de fourier\"",
    "\"théorème de pythagore\" OR \"tri fusion\"",
    "signal -\"traitement du signal\"",
    "fourrier",
    "echantillonage",
    "convolutoin",
    "transformee~ tri~",
    "\"tri fussion\"",
    "zebulon",
    "zebulom",
    "moyenne",
    "lecture",
];

/// Résultats comparables d'un index à l'autre : chemin relatif, score au bit
/// près, localisation ; et les mots corrigés.
type Results = (Vec<(String, u64, Option<String>)>, Vec<(String, Vec<String>)>);

fn results(index: &impl IndexRead, root: &Path, query: &str) -> Results {
    let outcome = search(index, query).unwrap_or_else(|e| panic!("{query} : {e}"));
    let hits = outcome
        .hits
        .iter()
        .map(|h| {
            let path = index
                .doc(h.doc)
                .path
                .strip_prefix(root)
                .unwrap()
                .display()
                .to_string();
            (path, h.score.to_bits(), h.location.map(|l| l.to_string()))
        })
        .collect();
    let corrections = outcome
        .corrections
        .into_iter()
        .map(|c| (c.word, c.suggestions))
        .collect();
    (hits, corrections)
}

/// L'index tenu à jour doit donner exactement les résultats d'une
/// reconstruction complète du même dossier.
fn assert_same_as_fresh(index: &impl IndexRead, root: &Path, context: &str) {
    let fresh: InMemoryIndex = build_index(root, &BuildOptions::default()).index;
    assert_eq!(
        index.doc_count(),
        fresh.doc_count(),
        "{context} : nombre de documents"
    );
    assert_eq!(
        index.avg_doc_len().to_bits(),
        fresh.avg_doc_len().to_bits(),
        "{context} : longueur moyenne"
    );
    for query in QUERIES {
        assert_eq!(
            results(index, root, query),
            results(&fresh, root, query),
            "{context} : requête {query}"
        );
        // Jalon 7 : les k meilleurs (tri et localisation partiels, segments
        // multiples) sont exactement le début du classement complet.
        let all = search(index, query).unwrap();
        for k in 1..=3 {
            let top = search_top(index, query, k).unwrap();
            assert_eq!(top.total, all.hits.len(), "{context} : total de {query}");
            assert_eq!(
                top.hits,
                all.hits[..k.min(all.hits.len())],
                "{context} : {k} meilleurs de {query}"
            );
        }
    }
}

fn touch(path: &Path, content: &str) {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).unwrap();
    }
    fs::write(path, content).unwrap();
}

#[test]
fn incremental_identique_a_une_reconstruction() {
    let (work, dir) = workspace("identique");
    let options = BuildOptions::default();
    let index = Index::open(&dir, &work, false).unwrap();

    // 1. Première indexation.
    let first = sync(&index, &work, &options).unwrap();
    assert!(first.added > 5, "{first:?}");
    assert_eq!(first.modified + first.removed + first.unchanged, 0);
    assert_eq!(first.commits, 1);
    assert_same_as_fresh(&*index.snapshot(), &work, "première indexation");

    // 2. Rien n'a changé : aucun fichier relu, aucune validation. Les
    //    fichiers illisibles ne sont pas réessayés, mais toujours signalés.
    let generation = index.snapshot().generation();
    let again = sync(&index, &work, &options).unwrap();
    assert_eq!((again.added, again.modified, again.removed), (0, 0, 0));
    assert_eq!(again.unchanged, first.added);
    assert_eq!(again.failed.len(), first.failed.len());
    assert!(
        !again.failed.is_empty(),
        "le corpus contient des fichiers illisibles"
    );
    assert_eq!(again.commits, 0);
    assert_eq!(index.snapshot().generation(), generation);

    // 3. Ajout, modification, suppression, renommage, dossier supprimé.
    fs::remove_file(work.join("cours/signal.pdf")).unwrap();
    let algo = work.join("notes/algorithmes.md");
    let mut text = fs::read_to_string(&algo).unwrap();
    text.push_str("\n\nAjout : la transformée de Fourier rapide, et Zébulon.\n");
    fs::write(&algo, text).unwrap();
    touch(
        &work.join("notes/nouveau.txt"),
        "Convolution discrète et échantillonnage selon Nyquist.\nThéorème de Pythagore.",
    );
    fs::create_dir_all(work.join("code/sous")).unwrap();
    fs::rename(work.join("code/moyenne.py"), work.join("code/sous/moyenne_v2.py")).unwrap();
    fs::remove_dir_all(work.join("english")).unwrap();

    let changes = sync(&index, &work, &options).unwrap();
    assert_eq!(changes.added, 2, "{changes:?}"); // nouveau.txt, moyenne_v2.py
    assert_eq!(changes.modified, 1); // algorithmes.md
    assert_eq!(changes.removed, 3); // signal.pdf, moyenne.py, english/lecture.md
    let snapshot = index.snapshot();
    assert_eq!(snapshot.segments().len(), 2);
    assert!(snapshot.segments()[0].deleted > 0);
    assert_same_as_fresh(&*snapshot, &work, "après modifications");

    // 4. Le PDF revient, le fichier ajouté repart : « convolution » n'est
    //    plus vivant que dans le dernier segment.
    fs::copy(
        corpus_dir().join("cours/signal.pdf"),
        work.join("cours/signal.pdf"),
    )
    .unwrap();
    fs::remove_file(work.join("notes/nouveau.txt")).unwrap();
    let back = sync(&index, &work, &options).unwrap();
    assert_eq!((back.added, back.removed), (1, 1));
    assert_same_as_fresh(&*index.snapshot(), &work, "après retour du PDF");

    // 5. Relu depuis le disque par un autre lecteur : pareil.
    let disk = DiskIndex::open(&dir).unwrap();
    assert_eq!(disk.segments().len(), 3);
    assert_same_as_fresh(&disk, &work, "relu depuis le disque");

    // 6. Fusion complète : un seul segment, plus aucune suppression.
    let merged = index.compact().unwrap().expect("fusion");
    assert_eq!(merged.inputs, 3);
    assert!(merged.purged >= 4);
    let snapshot = index.snapshot();
    assert_eq!(snapshot.segments().len(), 1);
    assert_eq!(snapshot.segments()[0].deleted, 0);
    assert_same_as_fresh(&*snapshot, &work, "après fusion");
    assert_same_as_fresh(&DiskIndex::open(&dir).unwrap(), &work, "fusion relue");
    // Plus rien à fusionner ; les anciens segments ont disparu du disque.
    assert!(index.compact().unwrap().is_none());
    let segment_files = fs::read_dir(&dir)
        .unwrap()
        .flatten()
        .filter(|e| e.file_name().to_string_lossy().ends_with(".ixf"))
        .count();
    assert_eq!(segment_files, 1);
}

#[test]
fn budget_memoire_et_politique_de_fusion() {
    let (work, dir) = workspace("budget");
    // Budget minuscule : un segment validé par fichier.
    let options = BuildOptions {
        memory_budget: 1,
        ..BuildOptions::default()
    };
    let index = Index::open(&dir, &work, false).unwrap();
    let report = sync(&index, &work, &options).unwrap();
    // Une validation par fichier, plus la dernière, qui note les illisibles.
    assert_eq!(report.commits, report.added + 1);
    let before = index.snapshot().segments().len();
    assert_eq!(before, report.added);
    assert_same_as_fresh(&*index.snapshot(), &work, "un segment par fichier");

    // La politique fusionne par paquets de quatre petits segments.
    let mut merges = 0;
    while index.maybe_merge().unwrap().is_some() {
        merges += 1;
    }
    let after = index.snapshot().segments().len();
    assert!(merges > 0 && after < before && after < 4, "{before} → {after}");
    assert_same_as_fresh(&*index.snapshot(), &work, "après fusions");
}

#[test]
fn reconstruction_complete_validee_d_un_coup() {
    let (work, dir) = workspace("reconstruction");
    let index = Index::open(&dir, &work, false).unwrap();
    sync(&index, &work, &BuildOptions::default()).unwrap();
    let generation = index.snapshot().generation();

    index.rebuild();
    let options = BuildOptions {
        memory_budget: 1,
        ..BuildOptions::default()
    };
    let report = sync(&index, &work, &options).unwrap();
    // Plusieurs segments écrits, mais une seule validation, à la fin.
    assert_eq!(report.commits, 1);
    assert_eq!(report.unchanged, 0);
    let snapshot = index.snapshot();
    // La génération reprend le numéro du dernier segment écrit.
    assert_eq!(snapshot.generation(), generation + report.added as u64);
    assert_eq!(snapshot.segments().len(), report.added);
    assert!(snapshot.segments().iter().all(|s| s.deleted == 0));
    assert_same_as_fresh(&*snapshot, &work, "reconstruction");
}

#[test]
fn crash_avant_la_validation() {
    let (work, dir) = workspace("crash");
    {
        let index = Index::open(&dir, &work, false).unwrap();
        sync(&index, &work, &BuildOptions::default()).unwrap();
    }
    let docs = DiskIndex::open(&dir).unwrap().doc_count();
    {
        // Un segment écrit mais jamais validé (le processus « meurt » ici),
        // et un manifeste temporaire à moitié écrit.
        let index = Index::open(&dir, &work, false).unwrap();
        let mut batch = InMemoryIndex::new();
        let extracted = indexfiles_core::extract::text::from_string("orphelin".into());
        batch.add_document(work.join("fantome.txt"), Default::default(), &extracted);
        let staged = index.stage(&batch).unwrap();
        assert!(dir.join(staged.name()).exists());
        fs::write(dir.join("MANIFEST.tmp"), b"moitie").unwrap();
        std::mem::forget(staged);
    }
    // Les lecteurs voient l'index validé, sans le document fantôme.
    let disk = DiskIndex::open(&dir).unwrap();
    assert_eq!(disk.doc_count(), docs);
    assert!(search(&disk, "orphelin").unwrap().hits.is_empty());
    // L'écrivain suivant fait le ménage dès l'ouverture.
    let _index = Index::open(&dir, &work, false).unwrap();
    let mut names: Vec<String> = fs::read_dir(&dir)
        .unwrap()
        .flatten()
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .collect();
    names.sort();
    assert_eq!(names.len(), 3, "{names:?}"); // LOCK, MANIFEST, un segment
}

#[test]
fn un_seul_ecrivain_a_la_fois() {
    let (work, dir) = workspace("verrou");
    let first = Index::open(&dir, &work, false).unwrap();
    assert!(matches!(
        Index::open(&dir, &work, false),
        Err(StoreError::Locked(_))
    ));
    drop(first);
    assert!(Index::open(&dir, &work, false).is_ok());
}

#[test]
fn autre_dossier_ou_autre_ocr_reconstruit() {
    let (work, dir) = workspace("options");
    let index = Index::open(&dir, &work, false).unwrap();
    sync(&index, &work, &BuildOptions::default()).unwrap();
    drop(index);
    let index = Index::open(&dir, &work, true).unwrap();
    assert_eq!(
        index.rebuild_reason(),
        Some(&indexfiles_core::store::Rebuild::OcrChanged)
    );
    // En attendant la reconstruction, l'ancien index reste lisible.
    assert!(index.snapshot().doc_count() > 0);
    drop(index);
    // Jalon 18 : un autre dossier ne reconstruit plus rien. Les documents
    // hors du nouveau dossier sont retirés par la passe complète ; ceux qui
    // y sont déjà (`notes` était dans l'ancien) ne sont pas relus.
    let index = Index::open(&dir, &work, false).unwrap();
    sync(&index, &work, &BuildOptions::default()).unwrap();
    drop(index);
    let other = work.join("notes");
    let index = Index::open(&dir, &other, false).unwrap();
    assert_eq!(index.rebuild_reason(), None);
    let report = sync_all(&index, &BuildOptions::default()).unwrap();
    assert_eq!(report.added + report.modified, 0, "rien n'est relu");
    assert!(report.removed > 0);
    assert_eq!(index.snapshot().roots(), std::slice::from_ref(&other));
    assert_same_as_fresh(&*index.snapshot(), &other, "autre dossier");
}

/// Jalon 19 : un index construit par une extraction plus ancienne (manifeste
/// version 3, ou version d'extraction différente) est reconstruit d'un seul
/// coup ; en attendant, il reste lisible.
#[test]
fn extraction_plus_ancienne_reconstruit() {
    use indexfiles_core::store::manifest::Manifest;
    let (work, dir) = workspace("extraction");
    let index = Index::open(&dir, &work, false).unwrap();
    sync(&index, &work, &BuildOptions::default()).unwrap();
    drop(index);
    let path = dir.join("MANIFEST");
    let mut manifest = Manifest::decode(&fs::read(&path).unwrap()).unwrap();
    assert_eq!(manifest.extraction, indexfiles_core::extract::VERSION);
    manifest.extraction = 0;
    fs::write(&path, manifest.encode()).unwrap();

    let index = Index::open(&dir, &work, false).unwrap();
    assert_eq!(
        index.rebuild_reason(),
        Some(&indexfiles_core::store::Rebuild::ExtractionChanged { found: 0 })
    );
    let before = index.snapshot().doc_count();
    assert!(before > 0, "l'ancien index reste lisible");
    sync_all(&index, &BuildOptions::default()).unwrap();
    assert_same_as_fresh(&*index.snapshot(), &work, "après reconstruction");
    drop(index);
    let index = Index::open(&dir, &work, false).unwrap();
    assert_eq!(index.rebuild_reason(), None, "noté à jour");
    assert_eq!(index.snapshot().extraction(), indexfiles_core::extract::VERSION);
}

/// Jalon 18 : deux dossiers indexés dans le même index.
#[test]
fn plusieurs_dossiers_indexes() {
    let (work, dir) = workspace("plusieurs");
    let second = work.with_file_name("second");
    touch(&second.join("projet.md"), "Le zygomorphe du projet\n");
    let roots = vec![work.clone(), second.clone()];
    let index = Index::open_roots(&dir, &roots, false).unwrap();
    let first = sync_all(&index, &BuildOptions::default()).unwrap();
    let alone = build_index(&work, &BuildOptions::default()).index.doc_count();
    assert_eq!(first.added, alone as usize + 1);
    let snapshot = index.snapshot();
    assert_eq!(snapshot.roots(), roots.as_slice());
    assert_eq!(search(&*snapshot, "zygomorphe").unwrap().hits.len(), 1);
    assert!(!search(&*snapshot, "convolution").unwrap().hits.is_empty());
    assert_eq!(
        snapshot.root_of(&second.join("projet.md")),
        Some(second.as_path())
    );
    drop(snapshot);

    // Un lot du watcher dans le second dossier.
    touch(&second.join("autre.txt"), "zygomorphe encore\n");
    let batch =
        indexfiles_core::sync_paths(&index, &[second.join("autre.txt")], &BuildOptions::default()).unwrap();
    assert_eq!(batch.added, 1);
    assert_eq!(search(&*index.snapshot(), "zygomorphe").unwrap().hits.len(), 2);

    // Relu tel quel : rien ne change, et l'ordre des racines est gardé.
    drop(index);
    let index = Index::open_roots(&dir, &roots, false).unwrap();
    assert!(!sync_all(&index, &BuildOptions::default()).unwrap().changed());

    // Le second dossier débranché : sauté, ses documents gardés.
    let away = second.with_file_name("second-ailleurs");
    fs::rename(&second, &away).unwrap();
    let report = sync_all(&index, &BuildOptions::default()).unwrap();
    assert!(!report.changed());
    assert!(report.failed.iter().any(|(p, _)| *p == second));
    assert_eq!(search(&*index.snapshot(), "zygomorphe").unwrap().hits.len(), 2);
    fs::rename(&away, &second).unwrap();

    // Le second dossier retiré des réglages : ses documents partent, sans
    // reconstruction ; le premier n'est pas relu.
    drop(index);
    let index = Index::open_roots(&dir, std::slice::from_ref(&work), false).unwrap();
    assert_eq!(index.rebuild_reason(), None);
    let report = sync_all(&index, &BuildOptions::default()).unwrap();
    assert_eq!((report.added, report.modified, report.removed), (0, 0, 2));
    assert_eq!(index.snapshot().roots(), std::slice::from_ref(&work));
    assert_same_as_fresh(&*index.snapshot(), &work, "second dossier retiré");

    // Deux dossiers imbriqués : refusés.
    drop(index);
    let nested = Index::open_roots(&dir, &[work.clone(), work.join("notes")], false);
    assert!(nested.is_err());
}

// Windows seulement : la casse des chemins n'y compte pas (NTFS), ailleurs
// `INDEX` et `Index` sont deux dossiers différents.
#[cfg(windows)]
#[test]
fn index_dans_le_dossier_indexe_casse_differente() {
    let (work, _) = workspace("index-casse");
    // Le dossier d'index existe sur le disque en « Index », mais il est donné
    // en « INDEX » (tapé ainsi dans les réglages).
    fs::create_dir_all(work.join("Index")).unwrap();
    let typed = work.join("INDEX");
    let index = Index::open(&typed, &work, false).unwrap();
    touch(&work.join("Index").join("piege.txt"), "xylophonique\n");
    sync(&index, &work, &BuildOptions::default()).unwrap();
    assert!(
        search(&*index.snapshot(), "xylophonique")
            .unwrap()
            .hits
            .is_empty(),
        "le dossier d'index ne doit pas être indexé, quelle que soit sa casse"
    );
}

#[test]
fn dossier_disparu_ne_vide_pas_l_index() {
    let (work, dir) = workspace("disparu");
    let index = Index::open(&dir, &work, false).unwrap();
    sync(&index, &work, &BuildOptions::default()).unwrap();
    let docs = index.snapshot().doc_count();
    // Disque débranché, dossier renommé : la passe échoue, sans rien supprimer.
    let moved = work.with_file_name("ailleurs");
    fs::rename(&work, &moved).unwrap();
    assert!(sync(&index, &work, &BuildOptions::default()).is_err());
    assert_eq!(index.snapshot().doc_count(), docs);
    fs::rename(&moved, &work).unwrap();
    let report = sync(&index, &work, &BuildOptions::default()).unwrap();
    assert!(!report.changed());
}

#[test]
fn recherches_pendant_les_validations() {
    // Un thread modifie un fichier et valide en boucle ; quatre threads
    // cherchent pendant ce temps. Chaque recherche voit un instantané
    // complet : jamais deux versions du fichier, jamais aucune.
    let (work, dir) = workspace("concurrence");
    let index = Arc::new(Index::open(&dir, &work, false).unwrap());
    let options = BuildOptions::default();
    let target = work.join("notes/bascule.txt");
    touch(&target, "version paire : alpha");
    sync(&index, &work, &options).unwrap();
    let docs = index.snapshot().doc_count();

    let done = Arc::new(AtomicBool::new(false));
    let readers: Vec<_> = (0..4)
        .map(|_| {
            let index = index.clone();
            let done = done.clone();
            std::thread::spawn(move || {
                let mut searches = 0;
                while !done.load(Ordering::SeqCst) {
                    let snapshot = index.snapshot();
                    assert_eq!(snapshot.doc_count(), docs);
                    let alpha = search(&*snapshot, "alpha").unwrap().hits.len();
                    let omega = search(&*snapshot, "omega").unwrap().hits.len();
                    assert_eq!(alpha + omega, 1, "une et une seule version visible");
                    assert_eq!(
                        search(&*snapshot, "-alpha -omega").unwrap().hits.len(),
                        docs as usize - 1
                    );
                    searches += 1;
                }
                searches
            })
        })
        .collect();
    for i in 0..30 {
        let word = if i % 2 == 0 { "omega" } else { "alpha" };
        // Taille différente à chaque fois : la modification est toujours vue.
        touch(&target, &format!("version {i} : {word} {}", "x".repeat(i)));
        let report = sync(&index, &target, &options).unwrap();
        assert_eq!(report.modified, 1);
        if i % 7 == 6 {
            index.compact().unwrap();
        }
    }
    done.store(true, Ordering::SeqCst);
    let searches: usize = readers.into_iter().map(|r| r.join().unwrap()).sum();
    assert!(searches > 0);
}

#[test]
fn lecteur_d_un_autre_processus_pendant_les_validations() {
    // Le lecteur rouvre l'index depuis le disque (comme `indexfiles search`)
    // pendant que l'écrivain valide et fusionne : les segments disparaissent
    // sous ses pieds, il doit relire le manifeste et réussir quand même.
    let (work, dir) = workspace("autre-processus");
    let target = work.join("notes/bascule.txt");
    touch(&target, "debut");
    {
        let index = Index::open(&dir, &work, false).unwrap();
        sync(&index, &work, &BuildOptions::default()).unwrap();
    }
    let docs = DiskIndex::open(&dir).unwrap().doc_count();
    let writer_work = work.clone();
    let writer_dir = dir.clone();
    let writer = std::thread::spawn(move || {
        let index = Index::open(&writer_dir, &writer_work, false).unwrap();
        for i in 0..25 {
            touch(&target, &format!("version {i} {}", "y".repeat(i)));
            sync(&index, &target, &BuildOptions::default()).unwrap();
            if i % 3 == 2 {
                index.compact().unwrap();
            }
        }
    });
    let mut opens = 0;
    while !writer.is_finished() {
        let disk = DiskIndex::open(&dir).unwrap_or_else(|e| panic!("ouverture n° {opens} : {e}"));
        assert_eq!(disk.doc_count(), docs);
        opens += 1;
    }
    writer.join().unwrap();
    assert!(opens > 0);
}

#[test]
fn segment_vraiment_absent_signale_abime() {
    // Sans écrivain, la génération ne bouge pas : on ne réessaie pas en
    // boucle, l'index est déclaré abîmé dès le deuxième essai.
    let (work, dir) = workspace("segment-absent");
    {
        let index = Index::open(&dir, &work, false).unwrap();
        sync(&index, &work, &BuildOptions::default()).unwrap();
    }
    let segment = fs::read_dir(&dir)
        .unwrap()
        .map(|e| e.unwrap().path())
        .find(|p| p.extension().is_some_and(|x| x == "ixf"))
        .unwrap();
    fs::remove_file(segment).unwrap();
    match DiskIndex::open(&dir) {
        Err(StoreError::Corrupt(why)) => assert!(why.contains("absent"), "{why}"),
        other => panic!("attendu Corrupt, obtenu {:?}", other.map(|d| d.doc_count())),
    }
}

#[cfg(windows)]
#[test]
fn fichier_ouvert_par_un_autre_programme() {
    use std::os::windows::fs::OpenOptionsExt;

    let (work, dir) = workspace("verrouille");
    let target = work.join("notes/rapport.txt");
    touch(&target, "premier jet");
    let index = Index::open(&dir, &work, false).unwrap();
    sync(&index, &work, &BuildOptions::default()).unwrap();

    touch(&target, "version finale relue");
    // Un programme garde le fichier ouvert sans partage (comme Word).
    let held = fs::OpenOptions::new()
        .read(true)
        .share_mode(0)
        .open(&target)
        .unwrap();
    let report = sync(&index, &target, &BuildOptions::default()).unwrap();
    assert_eq!(report.retry, vec![target.clone()]);
    assert_eq!(report.modified, 0);
    // L'ancienne version reste cherchable.
    assert_eq!(search(&*index.snapshot(), "premier").unwrap().hits.len(), 1);
    drop(held);
    let report = sync(&index, &target, &BuildOptions::default()).unwrap();
    assert_eq!(report.modified, 1);
    assert_eq!(search(&*index.snapshot(), "finale").unwrap().hits.len(), 1);
    assert!(search(&*index.snapshot(), "premier").unwrap().hits.is_empty());
}

/// Attend qu'une condition soit vraie (le watcher travaille en arrière-plan).
#[cfg(windows)]
fn wait_for(what: &str, mut condition: impl FnMut() -> bool) {
    let deadline = Instant::now() + Duration::from_secs(30);
    while !condition() {
        assert!(Instant::now() < deadline, "délai dépassé : {what}");
        std::thread::sleep(Duration::from_millis(50));
    }
}

/// Sous Windows seulement : ailleurs, le watcher se contente de reparcourir
/// le dossier toutes les 30 secondes.
#[cfg(windows)]
#[test]
fn le_watcher_suit_les_changements() {
    let (work, dir) = workspace("watcher");
    let index = Arc::new(Index::open(&dir, &work, false).unwrap());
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
            watch::run(index, &BuildOptions::default(), &options, &stop, &mut |e| {
                events.push(format!("{e:?}"))
            })
            .unwrap();
            events
        })
    };
    let count = |q: &str| search(&*index.snapshot(), q).unwrap().hits.len();
    wait_for("indexation de départ", || count("pythagore") > 0);

    // Fichier créé, modifié, supprimé.
    touch(&work.join("notes/vu.txt"), "zébulon apparaît");
    wait_for("création", || count("zebulon") == 1);
    touch(&work.join("notes/vu.txt"), "zébulon a changé : quasimodo");
    wait_for("modification", || count("quasimodo") == 1);
    fs::remove_file(work.join("notes/vu.txt")).unwrap();
    wait_for("suppression", || count("zebulon") == 0);

    // Dossier renommé : Windows n'annonce que le dossier, pas ses fichiers.
    let before = index.snapshot().doc_count();
    fs::rename(work.join("notes"), work.join("notes_renommees")).unwrap();
    wait_for("renommage de dossier", || {
        let snapshot = index.snapshot();
        snapshot.doc_count() == before
            && snapshot
                .docs()
                .any(|d| d.path.starts_with(work.join("notes_renommees")))
            && !snapshot.docs().any(|d| d.path.starts_with(work.join("notes")))
    });
    // Renommage qui ne change que la casse : toujours un seul document.
    fs::rename(work.join("code/moyenne.py"), work.join("code/Moyenne.py")).unwrap();
    wait_for("renommage de casse", || {
        let snapshot = index.snapshot();
        let names: Vec<_> = snapshot
            .docs()
            .filter_map(|d| d.path.file_name())
            .filter(|n| n.eq_ignore_ascii_case("moyenne.py"))
            .collect();
        names == ["Moyenne.py"] && snapshot.doc_count() == before
    });
    // Un dossier exclu est ignoré.
    touch(&work.join("node_modules/x/zebulon.js"), "zébulon caché");
    std::thread::sleep(Duration::from_millis(600));
    assert_eq!(count("zebulon"), 0);

    stop.store(true, Ordering::SeqCst);
    let events = thread.join().unwrap();
    assert!(events[0].starts_with("Started"), "{events:?}");
    assert_same_as_fresh(&*index.snapshot(), &work, "après la surveillance");
}

#[cfg(windows)]
#[test]
fn renommage_de_casse() {
    // Le watcher peut ne signaler que l'ancien nom, ou que le nouveau : dans
    // les deux cas, un seul document, sous le nouveau nom.
    for report_old_name in [true, false] {
        let (work, dir) = workspace(&format!("casse-{report_old_name}"));
        let index = Index::open(&dir, &work, false).unwrap();
        sync(&index, &work, &BuildOptions::default()).unwrap();
        let old = work.join("code/moyenne.py");
        let new = work.join("code/MOYENNE.py");
        fs::rename(&old, &new).unwrap();
        let scope = if report_old_name { &old } else { &new };
        let report = sync(&index, scope, &BuildOptions::default()).unwrap();
        assert_eq!((report.added, report.removed), (1, 1), "{report:?}");
        // L'autre nom, signalé ensuite, ne change plus rien.
        let other = if report_old_name { &new } else { &old };
        assert!(!sync(&index, other, &BuildOptions::default()).unwrap().changed());
        assert_same_as_fresh(&*index.snapshot(), &work, "renommage de casse");
    }
}

#[test]
fn un_lot_de_chemins_une_seule_validation() {
    let (work, dir) = workspace("lot");
    let index = Index::open(&dir, &work, false).unwrap();
    sync(&index, &work, &BuildOptions::default()).unwrap();
    let mut paths = Vec::new();
    for i in 0..20 {
        let path = work.join(format!("archive/f{i}.txt"));
        touch(&path, &format!("fichier numéro {i} de l'archive"));
        paths.push(path);
    }
    paths.push(work.join("archive")); // le dossier couvre déjà ses fichiers
    let report = indexfiles_core::sync_paths(&index, &paths, &BuildOptions::default()).unwrap();
    assert_eq!(report.added, 20);
    assert_eq!(report.commits, 1);
    assert_eq!(index.snapshot().segments().len(), 2);
    assert_same_as_fresh(&*index.snapshot(), &work, "lot");
}

#[test]
fn fusion_pendant_les_modifications() {
    // Un thread fusionne sans arrêt pendant qu'un autre modifie, supprime et
    // ajoute : les suppressions validées pendant une fusion doivent être
    // reportées sur le segment fusionné.
    let (work, dir) = workspace("fusion-concurrente");
    let index = Arc::new(Index::open(&dir, &work, false).unwrap());
    let options = BuildOptions::default();
    sync(&index, &work, &options).unwrap();
    let done = Arc::new(AtomicBool::new(false));
    let merger = {
        let index = index.clone();
        let done = done.clone();
        std::thread::spawn(move || {
            let mut merges = 0;
            while !done.load(Ordering::SeqCst) {
                if index.compact().unwrap().is_some() {
                    merges += 1;
                }
            }
            merges
        })
    };
    for i in 0..40 {
        let path = work.join(format!("notes/tour{}.txt", i % 5));
        if i % 3 == 2 {
            let _ = fs::remove_file(&path);
        } else {
            touch(&path, &format!("tour {i} : alpha {}", "z".repeat(i)));
        }
        sync(&index, &path, &options).unwrap();
        assert_same_as_fresh(&*index.snapshot(), &work, &format!("tour {i}"));
    }
    done.store(true, Ordering::SeqCst);
    assert!(merger.join().unwrap() > 0);
    index.compact().unwrap();
    assert_same_as_fresh(&*index.snapshot(), &work, "fin");
    assert_same_as_fresh(&DiskIndex::open(&dir).unwrap(), &work, "fin, relu");
}

/// Un index des jalons précédents : MANIFEST version 1, segment au format
/// `segment_version`.
fn old_index(dir: &Path, root: &Path, segment_version: u32) {
    use indexfiles_core::store::{crc32, segment, varint};
    fs::create_dir_all(dir).unwrap();
    let memory = build_index(root, &BuildOptions::default()).index;
    let mut bytes = segment::encode(&memory, root);
    bytes[8..12].copy_from_slice(&segment_version.to_le_bytes());
    fs::write(dir.join("seg_00000004.ixf"), &bytes).unwrap();
    let mut manifest = Vec::new();
    manifest.extend_from_slice(b"IXFMAN\r\n");
    manifest.extend_from_slice(&1u32.to_le_bytes());
    manifest.extend_from_slice(&4u64.to_le_bytes());
    varint::put(&mut manifest, 16);
    manifest.extend_from_slice(b"seg_00000004.ixf");
    let crc = crc32(&manifest);
    manifest.extend_from_slice(&crc.to_le_bytes());
    fs::write(dir.join("MANIFEST"), manifest).unwrap();
}

#[test]
fn ancien_format_reconstruit_au_fil_de_l_eau() {
    // Le cas de l'index réel de l'auteur : segment au format 1 (jalon 3).
    let (work, dir) = workspace("ancien-format");
    old_index(&dir, &work, 1);
    assert!(matches!(
        DiskIndex::open(&dir),
        Err(StoreError::UnsupportedVersion { found: 1, .. })
    ));
    let options = BuildOptions {
        memory_budget: 1,
        ..BuildOptions::default()
    };
    let index = Index::open(&dir, &work, false).unwrap();
    assert!(matches!(
        index.rebuild_reason(),
        Some(indexfiles_core::store::Rebuild::Obsolete(_))
    ));
    // Rien à protéger : pas de reconstruction « d'un seul coup ».
    assert!(!index.is_rebuilding());
    assert!(
        !dir.join("seg_00000004.ixf").exists(),
        "segment obsolète supprimé"
    );
    // Une première passe interrompue (ici : seulement `notes`)…
    let partial = sync(&index, &work.join("notes"), &options).unwrap();
    assert!(partial.commits >= partial.added && partial.added > 0);
    drop(index);
    // … reprend où elle en était.
    let index = Index::open(&dir, &work, false).unwrap();
    assert_eq!(index.rebuild_reason(), None);
    let rest = sync(&index, &work, &options).unwrap();
    assert_eq!(rest.unchanged, partial.added);
    assert!(index.snapshot().generation() > 4);
    assert_same_as_fresh(&*index.snapshot(), &work, "ancien format");
}

#[test]
fn index_plus_recent_jamais_touche() {
    // Une ancienne version du programme lancée sur un index plus récent.
    let (work, dir) = workspace("plus-recent");
    old_index(&dir, &work, 9);
    assert!(matches!(
        Index::open(&dir, &work, false),
        Err(StoreError::UnsupportedVersion { found: 9, .. })
    ));
    assert!(dir.join("seg_00000004.ixf").exists());
}

#[test]
fn validation_vide_sans_effet() {
    let (work, dir) = workspace("vide");
    let index = Index::open(&dir, &work, false).unwrap();
    sync(&index, &work, &BuildOptions::default()).unwrap();
    let generation = index.snapshot().generation();
    let report = index.commit(Commit::default()).unwrap();
    assert!(!report.changed);
    assert_eq!(index.snapshot().generation(), generation);
}

/// Options dont l'interruption est déjà demandée.
fn cancelled_options() -> BuildOptions {
    BuildOptions {
        cancel: Some(Arc::new(AtomicBool::new(true))),
        ..BuildOptions::default()
    }
}

#[test]
fn interruption_ne_supprime_rien() {
    let (work, dir) = workspace("interruption");
    let index = Index::open(&dir, &work, false).unwrap();
    sync(&index, &work, &BuildOptions::default()).unwrap();
    let before = index.snapshot().doc_count();
    let generation = index.snapshot().generation();
    // Des fichiers ont disparu, mais la passe est interrompue avant de les
    // avoir constatés : rien n'est supprimé, rien n'est validé pour rien.
    fs::remove_dir_all(work.join("notes")).unwrap();
    let report = sync(&index, &work, &cancelled_options()).unwrap();
    assert!(report.interrupted);
    assert_eq!((report.added, report.removed), (0, 0));
    assert_eq!(index.snapshot().doc_count(), before);
    assert_eq!(index.snapshot().generation(), generation);
    // La passe suivante, complète, fait le travail.
    let report = sync(&index, &work, &BuildOptions::default()).unwrap();
    assert!(!report.interrupted && report.removed > 0);
    assert_same_as_fresh(&*index.snapshot(), &work, "après interruption");
}

#[test]
fn interruption_pendant_une_reconstruction_garde_l_ancien_index() {
    let (work, dir) = workspace("interruption-reconstruction");
    let index = Index::open(&dir, &work, false).unwrap();
    sync(&index, &work, &BuildOptions::default()).unwrap();
    let before = index.snapshot().doc_count();
    index.rebuild();
    let report = sync(&index, &work, &cancelled_options()).unwrap();
    assert!(report.interrupted);
    assert_eq!(index.snapshot().doc_count(), before, "ancien index entier");
    drop(index);
    assert_eq!(DiskIndex::open(&dir).unwrap().doc_count(), before);
}

#[test]
fn watcher_arrete_pendant_la_premiere_indexation() {
    // `watch::run` reçoit le même drapeau que `cancel` : il rend la main
    // sans attendre la fin de la première passe.
    let (work, dir) = workspace("arret-watch");
    let index = Arc::new(Index::open(&dir, &work, false).unwrap());
    let stop = Arc::new(AtomicBool::new(true));
    let options = BuildOptions {
        cancel: Some(stop.clone()),
        ..BuildOptions::default()
    };
    let mut started = None;
    watch::run(
        index.clone(),
        &options,
        &WatchOptions::default(),
        &stop,
        &mut |event| {
            if let watch::WatchEvent::Started(report) = event {
                started = Some(report.interrupted);
            }
        },
    )
    .unwrap();
    assert_eq!(started, Some(true));
    assert_eq!(index.snapshot().doc_count(), 0);
}

/// Jalon 7 : l'extraction en parallèle remet les documents dans l'ordre du
/// parcours. Les segments écrits sont donc identiques, octet pour octet, à
/// ceux d'une extraction séquentielle, y compris avec un budget mémoire qui
/// force l'écriture de plusieurs segments en cours de route.
#[test]
fn extraction_parallele_identique_a_la_sequentielle() {
    let (work, _) = workspace("parallele");
    let segments = |threads: usize, budget: usize| -> Vec<Vec<u8>> {
        let dir = work.parent().unwrap().join(format!("index-{threads}-{budget}"));
        let _ = fs::remove_dir_all(&dir);
        let options = BuildOptions {
            threads,
            memory_budget: budget,
            ..BuildOptions::default()
        };
        let index = Index::open(&dir, &work, false).unwrap();
        let report = sync(&index, &work, &options).unwrap();
        assert!(report.added >= 5, "{report:?}");
        let mut names: Vec<_> = index.snapshot().segments().into_iter().map(|s| s.name).collect();
        names.sort();
        names.iter().map(|n| fs::read(dir.join(n)).unwrap()).collect()
    };
    for budget in [BuildOptions::default().memory_budget, 1, 20_000] {
        let sequential = segments(1, budget);
        assert_eq!(segments(4, budget), sequential, "budget {budget}");
        assert_eq!(segments(2, budget), sequential, "budget {budget}");
    }
}

/// Jalon 7 : un instantané garde ses segments **ouverts** (les postings sont
/// lus à la demande). L'écrivain doit pouvoir supprimer un segment remplacé
/// pendant ce temps, et l'ancien instantané continuer à chercher.
#[test]
fn ancien_instantane_apres_suppression_de_ses_segments() {
    let (work, dir) = workspace("ancien-instantane");
    let index = Index::open(&dir, &work, false).unwrap();
    sync(&index, &work, &BuildOptions::default()).unwrap();
    touch(&work.join("notes/ajout.txt"), "zébulon apparaît");
    sync(&index, &work, &BuildOptions::default()).unwrap();
    let old = index.snapshot();
    let old_names: Vec<String> = old.segments().into_iter().map(|s| s.name).collect();
    assert!(old_names.len() >= 2, "{old_names:?}");
    let before = results(&*old, &work, "pythagore");

    // Modification, puis fusion de tout : les anciens segments sont supprimés.
    touch(&work.join("notes/ajout.txt"), "quasimodo remplace zébulon");
    sync(&index, &work, &BuildOptions::default()).unwrap();
    index.compact().unwrap();
    for name in &old_names {
        assert!(!dir.join(name).exists(), "{name} devait être supprimé");
    }
    // L'ancien instantané lit toujours ses postings, et voit l'ancien contenu.
    assert_eq!(results(&*old, &work, "pythagore"), before);
    assert_eq!(search(&*old, "zebulon").unwrap().hits.len(), 1);
    assert_eq!(search(&*old, "quasimodo").unwrap().hits.len(), 0);
    let new = index.snapshot();
    assert_eq!(search(&*new, "quasimodo").unwrap().hits.len(), 1);
    assert_same_as_fresh(&*new, &work, "après la fusion");
}

/// Interruption **pendant** une passe à plusieurs threads (jalon 9) : les
/// fichiers déjà envoyés aux threads mais pas commencés reviennent « non
/// lus ». Quel que soit le moment exact de l'interruption : la passe se dit
/// interrompue, rien n'est supprimé, ce qui est indexé correspond au disque, et
/// la passe suivante termine le travail.
#[test]
fn interruption_pendant_une_passe_a_plusieurs_threads() {
    let (work, dir) = workspace("interruption-threads");
    let many = work.join("beaucoup");
    fs::create_dir_all(&many).unwrap();
    for i in 0..600 {
        let text = format!("note {i} : transformée de Fourier, série {i}\n").repeat(40);
        fs::write(many.join(format!("note{i:04}.txt")), text).unwrap();
    }
    let index = Index::open(&dir, &work, false).unwrap();
    let cancel = Arc::new(AtomicBool::new(false));
    let options = BuildOptions {
        cancel: Some(cancel.clone()),
        threads: 3,
        ..BuildOptions::default()
    };
    let flag = cancel.clone();
    let stopper = std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(30));
        flag.store(true, Ordering::Relaxed);
    });
    let report = sync(&index, &work, &options).unwrap();
    stopper.join().unwrap();
    assert_eq!(report.removed, 0);
    if report.interrupted {
        // Ce qui est indexé existe, avec le bon contenu.
        let snapshot = index.snapshot();
        for doc in snapshot.docs() {
            assert!(doc.path.is_file(), "{}", doc.path.display());
        }
        assert!(snapshot.doc_count() as usize <= 600 + 20);
    }
    let report = sync(&index, &work, &BuildOptions::default()).unwrap();
    assert!(!report.interrupted);
    assert_same_as_fresh(
        &*index.snapshot(),
        &work,
        "après interruption à plusieurs threads",
    );
}
