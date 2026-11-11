//! IndexFiles : cœur du moteur de recherche personnel.
//!
//! Tout ce qui touche à l'indexation (analyse du texte, index inversé, requêtes)
//! est écrit dans cette crate, sans moteur de recherche externe. Les seules
//! dépendances servent à lire des formats de fichiers et à parcourir le disque.

pub mod analysis;
pub mod extract;
pub mod index;
pub mod location;
pub mod query;
pub mod store;
pub mod walk;

use std::path::{Path, PathBuf};

pub use index::{DocId, FileStamp, InMemoryIndex, IndexRead};
pub use query::{Hit, ParseError, SearchError, SearchOutcome, search};
pub use store::{DiskIndex, StoreError};

/// Options de construction de l'index.
#[derive(Debug, Clone)]
pub struct BuildOptions {
    /// Motifs d'exclusion (voir [`walk::is_excluded`]).
    pub excludes: Vec<String>,
    pub max_file_bytes: u64,
}

impl Default for BuildOptions {
    fn default() -> Self {
        BuildOptions {
            excludes: walk::DEFAULT_EXCLUDES.iter().map(|s| s.to_string()).collect(),
            max_file_bytes: extract::DEFAULT_MAX_FILE_BYTES,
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
        if extract::file_kind(&path).is_none() {
            report.unsupported += 1;
            continue;
        }
        match extract::extract_file(&path, options.max_file_bytes) {
            Ok(extracted) => {
                let stamp = std::fs::metadata(&path)
                    .map(|m| FileStamp::from_metadata(&m))
                    .unwrap_or_default();
                report.index.add_document(path, stamp, &extracted);
            }
            Err(e) => report.failed.push((path, e.to_string())),
        }
    }
    report
}
