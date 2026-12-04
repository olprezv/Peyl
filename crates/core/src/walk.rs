//! Parcours récursif des dossiers, avec exclusions.

use std::path::{Path, PathBuf};

use walkdir::WalkDir;

use crate::index::FileStamp;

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

/// `path` est-il `prefix` ou à l'intérieur ? Sous Windows, sans tenir compte
/// de la casse, comme le système de fichiers (NTFS) ; ailleurs, à l'identique.
pub fn starts_with_fs(path: &Path, prefix: &Path) -> bool {
    if cfg!(windows) {
        let mut path = path.components();
        prefix.components().all(|p| {
            path.next().is_some_and(|c| {
                c == p
                    || c.as_os_str().to_string_lossy().to_lowercase()
                        == p.as_os_str().to_string_lossy().to_lowercase()
            })
        })
    } else {
        path.starts_with(prefix)
    }
}

/// Le chemin avec la casse **réelle** de chaque nom sur le disque, à partir
/// de `root` (gardé tel quel) : `C:\Cours\NOTES.txt` → `C:\Cours\notes.txt`.
///
/// Sous Windows, `NOTES.txt` et `notes.txt` ouvrent le même fichier, mais
/// l'index les compare à l'identique. Un watcher qui signale l'ancien nom
/// après un renommage de casse donnerait sinon deux documents. Les noms
/// introuvables (chemin supprimé) sont gardés tels quels.
pub fn disk_case(root: &Path, path: &Path) -> PathBuf {
    let Ok(relative) = path.strip_prefix(root) else {
        return path.to_path_buf();
    };
    let mut out = root.to_path_buf();
    let mut found = true;
    for component in relative.components() {
        let name = component.as_os_str();
        let actual = found
            .then(|| std::fs::read_dir(&out).ok())
            .flatten()
            .and_then(|entries| {
                let lower = name.to_string_lossy().to_lowercase();
                let mut candidate = None;
                for entry in entries.flatten() {
                    let entry_name = entry.file_name();
                    if entry_name == name {
                        return Some(entry_name);
                    }
                    if entry_name.to_string_lossy().to_lowercase() == lower {
                        candidate = Some(entry_name);
                    }
                }
                candidate
            });
        found = actual.is_some();
        out.push(actual.as_deref().unwrap_or(name));
    }
    out
}

/// Les fichiers sous `root`, en ordre alphabétique (donc reproductible).
/// Les dossiers exclus ne sont pas parcourus du tout. Les liens symboliques ne
/// sont pas suivis, ce qui évite les boucles.
///
/// Une erreur de lecture (accès refusé…) est renvoyée telle quelle sans
/// interrompre le parcours.
pub fn files(root: &Path, patterns: &[String]) -> impl Iterator<Item = Result<PathBuf, walkdir::Error>> {
    listed(root, patterns).map(|entry| entry.map(|(path, _)| path))
}

/// Comme [`files`], avec la taille et la date **telles que les donne la
/// liste du dossier** (jalon 7).
///
/// Sous Windows, l'énumération d'un dossier (`FindNextFileW`) renvoie déjà la
/// taille et la date de chaque fichier : les relire fichier par fichier
/// (`fs::metadata`) coûtait les trois quarts d'une passe sans changement.
/// Ailleurs, la valeur est `None`.
///
/// Attention : NTFS ne met à jour l'entrée du dossier qu'à la fermeture du
/// fichier. Pour un fichier en cours d'écriture, elle peut être en retard.
/// L'appelant ne s'en sert donc que pour conclure « inchangé » lors d'un
/// parcours complet, jamais pour enregistrer une date.
pub fn listed(
    root: &Path,
    patterns: &[String],
) -> impl Iterator<Item = Result<(PathBuf, Option<FileStamp>), walkdir::Error>> {
    let patterns = patterns.to_vec();
    WalkDir::new(root)
        .sort_by_file_name()
        .into_iter()
        .filter_entry(move |e| e.depth() == 0 || !is_excluded(&e.file_name().to_string_lossy(), &patterns))
        .filter_map(|entry| match entry {
            Ok(e) if e.file_type().is_file() => {
                // Sous Windows, `metadata()` rend la valeur gardée par le parcours,
                // sans appel système ; ailleurs, on ne l'appelle pas.
                let stamp = if cfg!(windows) {
                    e.metadata().ok().map(|m| FileStamp::from_metadata(&m))
                } else {
                    None
                };
                Some(Ok((e.into_path(), stamp)))
            }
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

    // Chemins Windows (lecteur, barres obliques inverses).
    #[cfg(windows)]
    #[test]
    fn prefixe_de_chemin() {
        let p = Path::new(r"C:\Cours\Notes\a.txt");
        assert!(starts_with_fs(p, Path::new(r"C:\Cours")));
        assert!(starts_with_fs(p, p));
        assert!(!starts_with_fs(p, Path::new(r"C:\Cour")));
        assert!(!starts_with_fs(Path::new(r"C:\Cours"), p));
        // Sans casse sous Windows seulement.
        assert_eq!(starts_with_fs(p, Path::new(r"C:\cours\NOTES")), cfg!(windows));
    }

    #[test]
    fn casse_reelle() {
        let root = std::env::temp_dir().join(format!("indexfiles-casse-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(root.join("Cours")).unwrap();
        std::fs::write(root.join("Cours").join("Notes.txt"), "x").unwrap();
        let exact = root.join("Cours").join("Notes.txt");
        assert_eq!(disk_case(&root, &exact), exact);
        // Un chemin disparu reste tel quel ; hors de la racine aussi.
        let gone = root.join("Cours").join("absent").join("x.txt");
        assert_eq!(disk_case(&root, &gone), gone);
        assert_eq!(disk_case(&root, Path::new("ailleurs")), Path::new("ailleurs"));
        if cfg!(windows) {
            assert_eq!(disk_case(&root, &root.join("COURS").join("notes.TXT")), exact);
        }
        let _ = std::fs::remove_dir_all(&root);
    }
}
