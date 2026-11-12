//! Parcours récursif des dossiers, avec exclusions.

use std::path::{Path, PathBuf};

use walkdir::WalkDir;

/// Dossiers ignorés par défaut : dépôts, dépendances, artefacts de compilation.
pub const DEFAULT_EXCLUDES: &[&str] = &[
    ".git",
    ".hg",
    ".svn",
    "node_modules",
    "target",
    ".venv",
    "venv",
    "__pycache__",
    ".idea",
    ".vscode",
    ".gradle",
    ".index",
    // Fichiers de verrou d'Office (`~$cours.docx`), créés pendant l'édition.
    "~$*",
];

/// Un motif d'exclusion porte sur le **nom** d'un fichier ou dossier, sans
/// tenir compte de la casse (comme Windows) :
/// - `node_modules` : nom exact ;
/// - `*.log` : nom qui se termine par `.log` ;
/// - `~$*` : nom qui commence par `~$` (jalon 5).
pub fn is_excluded(name: &str, patterns: &[String]) -> bool {
    let name = name.to_lowercase();
    patterns.iter().any(|p| {
        let p = p.to_lowercase();
        if let Some(suffix) = p.strip_prefix('*') {
            name.ends_with(suffix)
        } else if let Some(prefix) = p.strip_suffix('*') {
            name.starts_with(prefix)
        } else {
            name == p
        }
    })
}

/// Les fichiers sous `root`, en ordre alphabétique (donc reproductible).
/// Les dossiers exclus ne sont pas parcourus du tout. Les liens symboliques ne
/// sont pas suivis, ce qui évite les boucles.
///
/// Une erreur de lecture (accès refusé…) est renvoyée telle quelle sans
/// interrompre le parcours.
pub fn files(root: &Path, patterns: &[String]) -> impl Iterator<Item = Result<PathBuf, walkdir::Error>> {
    let patterns = patterns.to_vec();
    WalkDir::new(root)
        .sort_by_file_name()
        .into_iter()
        .filter_entry(move |e| e.depth() == 0 || !is_excluded(&e.file_name().to_string_lossy(), &patterns))
        .filter_map(|entry| match entry {
            Ok(e) if e.file_type().is_file() => Some(Ok(e.into_path())),
            Ok(_) => None,
            Err(e) => Some(Err(e)),
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pats(p: &[&str]) -> Vec<String> {
        p.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn motifs() {
        let p = pats(&["node_modules", "*.log"]);
        assert!(is_excluded("node_modules", &p));
        assert!(is_excluded("Node_Modules", &p));
        assert!(is_excluded("build.LOG", &p));
        assert!(!is_excluded("modules", &p));
        assert!(!is_excluded("log", &p));
        let office = pats(&["~$*"]);
        assert!(is_excluded("~$cours.docx", &office));
        assert!(!is_excluded("cours~$.docx", &office));
    }
}
