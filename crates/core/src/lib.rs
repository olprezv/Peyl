//! IndexFiles : cœur du moteur de recherche personnel.
//!
//! Tout ce qui touche à l'indexation (analyse du texte, index inversé, requêtes)
//! est écrit dans cette crate, sans moteur de recherche externe. Les seules
//! dépendances servent à lire des formats de fichiers et à parcourir le disque.

#![deny(unsafe_code)]

pub mod analysis;
pub mod browse;
pub mod clipboard;
pub mod duplicates;
pub mod extract;
pub mod hash;
pub mod icons;
pub mod index;
pub mod launch;
pub mod location;
pub mod png;
pub mod query;
pub mod recycle;
pub mod snippet;
pub mod store;
pub mod sync;
pub mod transfer;
pub mod walk;
pub mod watch;
pub mod web;

use std::path::{Path, PathBuf};

use extract::{ExtractError, ExtractOptions, FileKind, ocr::Ocr, ocr::OcrStats};
pub use index::{DocId, FileStamp, InMemoryIndex, IndexRead};
pub use query::{Hit, ParseError, SearchError, SearchOutcome, search, search_top, search_top_in};
pub use store::{DiskIndex, Index, StoreError};
pub use sync::{SyncReport, sync, sync_all, sync_paths};

/// Options d'indexation (construction complète ou réconciliation).
pub struct BuildOptions {
    /// Motifs d'exclusion (voir [`walk::is_excluded`]).
    pub excludes: Vec<String>,
    pub max_file_bytes: u64,
    /// OCR des images et des PDF scannés. Désactivé par défaut : l'OCR coûte
    /// une à plusieurs secondes par image.
    pub ocr: Option<Ocr>,
    /// Au-delà de cette estimation de la mémoire occupée par les documents
    /// lus, la réconciliation écrit un segment (voir [`sync`]).
    pub memory_budget: usize,
    /// Passé à vrai par un autre thread, interrompt la réconciliation entre
    /// deux fichiers (voir [`sync`]). Sert à arrêter vite une longue
    /// première indexation (fermeture de l'interface, changement de dossier).
    pub cancel: Option<std::sync::Arc<std::sync::atomic::AtomicBool>>,
    /// Nombre de threads qui lisent, extraient et analysent les fichiers en
    /// parallèle (jalons 7 et 8). L'ajout au lot et l'écriture restent sur le
    /// thread appelant, dans l'ordre du parcours. 1 : tout sur le thread appelant. Ignoré
    /// (1) quand l'OCR est activé : Tesseract occupe déjà tout un cœur.
    pub threads: usize,
    /// Passe les threads d'extraction en mode arrière-plan (CPU, disque et
    /// mémoire en priorité basse). À activer quand le thread appelant l'est
    /// lui-même (l'application) : un thread ne transmet pas sa priorité.
    pub background: bool,
}

/// Nombre de threads d'extraction par défaut : un quart des cœurs logiques,
/// entre 1 et 4. L'outil doit rester discret sur un portable modeste : sur 4
/// cœurs, un seul ; sur 12, trois.
pub fn default_threads() -> usize {
    std::thread::available_parallelism()
        .map_or(1, |n| n.get() / 4)
        .clamp(1, 4)
}

/// Budget mémoire par défaut des documents en attente d'écriture : 64 Mo.
pub const DEFAULT_MEMORY_BUDGET: usize = 64 << 20;

impl Default for BuildOptions {
    fn default() -> Self {
        BuildOptions {
            excludes: walk::DEFAULT_EXCLUDES.iter().map(|s| s.to_string()).collect(),
            max_file_bytes: extract::DEFAULT_MAX_FILE_BYTES,
            ocr: None,
            memory_budget: DEFAULT_MEMORY_BUDGET,
            cancel: None,
            threads: default_threads(),
            background: false,
        }
    }
}

/// Bilan d'une construction d'index.
#[derive(Debug, Default)]
pub struct BuildReport {
    pub index: InMemoryIndex,
    /// Fichiers d'un format reconnu mais illisibles, avec la raison.
    pub failed: Vec<(PathBuf, String)>,
    /// Fichiers d'un format non pris en charge (ignorés sans bruit).
    pub unsupported: usize,
    /// Images ignorées parce que l'OCR est désactivé.
    pub images_skipped: usize,
    /// Pages de PDF qui semblent scannées et restent sans texte, parce que
    /// l'OCR est désactivé.
    pub pages_needing_ocr: usize,
    /// Bilan de l'OCR, s'il est activé.
    pub ocr: Option<OcrStats>,
}

/// Parcourt `root` et indexe tous les fichiers reconnus.
///
/// Un fichier illisible n'interrompt jamais la construction : il est noté
/// dans [`BuildReport::failed`] et ignoré.
pub fn build_index(root: &Path, options: &BuildOptions) -> BuildReport {
    let mut report = BuildReport::default();
    for entry in walk::files(root, &options.excludes) {
        let path = match entry {
            Ok(path) => path,
            Err(e) => {
                let path = e
                    .path()
                    .map(Path::to_path_buf)
                    .unwrap_or_else(|| root.to_path_buf());
                report.failed.push((path, e.to_string()));
                continue;
            }
        };
        match extract::file_kind(&path) {
            None => {
                report.unsupported += 1;
                continue;
            }
            Some(FileKind::Image) if options.ocr.is_none() => {
                report.images_skipped += 1;
                continue;
            }
            Some(_) => {}
        }
        let extract_options = ExtractOptions {
            max_bytes: options.max_file_bytes,
            ocr: options.ocr.as_ref(),
        };
        // Taille et date lues avant l'extraction (voir `sync`).
        let stamp = std::fs::metadata(&path)
            .map(|m| FileStamp::from_metadata(&m))
            .unwrap_or_default();
        match extract::extract_file(&path, &extract_options) {
            Ok(extracted) => {
                report.pages_needing_ocr += extracted.pages_needing_ocr as usize;
                report.index.add_document(path, stamp, &extracted);
            }
            Err(ExtractError::Unsupported) => report.unsupported += 1,
            Err(e) => report.failed.push((path, e.to_string())),
        }
    }
    report.ocr = options.ocr.as_ref().map(Ocr::stats);
    report
}
