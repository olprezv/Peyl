//! Index persistant sur disque (jalons 2 et 5).
//!
//! # Fichiers d'un dossier d'index
//!
//! ```text
//! <dossier d'index>/
//! ├── MANIFEST              les segments de l'index courant et leurs suppressions
//! ├── LOCK                  verrouillé par l'écrivain (un seul à la fois)
//! ├── seg_00000003.ixf      un segment : un index complet, immuable (voir `segment`)
//! ├── seg_00000007.ixf      un autre segment (fichiers ajoutés ou modifiés depuis)
//! ├── noms.ixn              le catalogue des noms, pour les autres programmes (jalon 21,
//! │                      voir `catalog` ; réécrit par l'application, hors `MANIFEST`)
//! └── ocr-cache/            texte reconnu par l'OCR (voir `extract::ocr`)
//! ```
//!
//! Le dossier d'index est `<données>\index`, ou celui écrit dans
//! `<données>\emplacement-index.txt` s'il a été déplacé (jalon 18, voir
//! [`location`]).
//!
//! # Écriture sûre, même en cas de crash
//!
//! 1. un nouveau segment est écrit sous un nom temporaire, forcé sur le
//!    disque (`fsync`), puis renommé ;
//! 2. le nouveau `MANIFEST` est écrit à côté (`MANIFEST.tmp`), forcé sur le
//!    disque, puis **renommé par-dessus l'ancien**. Le renommage remplace le
//!    fichier d'un seul coup : après un crash, on trouve soit l'ancien
//!    manifeste, soit le nouveau, jamais un mélange ;
//! 3. seulement ensuite, les segments qui ne servent plus et les fichiers
//!    temporaires sont supprimés.
//!
//! Un crash entre 1 et 2 laisse un segment orphelin, que personne ne lit et
//! que l'écrivain suivant supprime. La lecture, elle, ne supprime jamais
//! rien. Le détail des écritures incrémentales est dans [`writer`].
//!
//! # Lecture
//!
//! À l'ouverture d'un segment, tout est vérifié (CRC compris), mais seuls le
//! vocabulaire, les clés sans accents et la table des documents (décodée)
//! restent en mémoire. Les postings sont lus terme par terme dans le fichier,
//! à la demande (jalon 7 ; jusqu'au jalon 6, le segment était lu en entier).
//! Le fichier reste ouvert, en partage avec suppression : le ménage peut
//! supprimer un segment fusionné pendant qu'une recherche le lit encore. On
//! n'utilise pas `mmap` : sous Windows, un fichier projeté en mémoire ne peut
//! être ni supprimé ni remplacé.

pub mod catalog;
pub(crate) mod crc32;
pub mod location;
pub mod manifest;
pub mod merge;
pub mod reader;
#[cfg(test)]
pub(crate) mod roundtrip;
pub mod segment;
pub mod strtable;
pub mod varint;
pub mod writer;

use std::collections::HashSet;
use std::fmt;
use std::fs::{self, File};
use std::io::Write;
use std::path::{Path, PathBuf};

use crate::index::InMemoryIndex;

pub use crc32::crc32;
pub use manifest::Failure;
pub use reader::{DiskIndex, SegmentInfo};
pub use writer::{Commit, CommitReport, Index, Known, MergeReport, Rebuild, Staged};

const MANIFEST: &str = "MANIFEST";
const MANIFEST_TMP: &str = "MANIFEST.tmp";

#[derive(Debug)]
pub enum StoreError {
    Io(std::io::Error),
    /// Aucun index dans ce dossier (pas de `MANIFEST`).
    NotFound(PathBuf),
    /// Fichier abîmé ou incohérent.
    Corrupt(String),
    /// Fichier écrit par une autre version du programme (plus ancienne ou
    /// plus récente).
    UnsupportedVersion {
        /// « segment » ou « manifeste ».
        what: &'static str,
        found: u32,
        expected: u32,
    },
    /// Un autre écrivain (un `indexfiles watch` ?) tient le verrou du dossier.
    Locked(PathBuf),
    /// L'index a changé pendant chacune de ces lectures (un écrivain valide
    /// sans arrêt) : rien n'est abîmé, il suffit de réessayer plus tard.
    Busy(usize),
}

impl fmt::Display for StoreError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            StoreError::Io(e) => write!(f, "{e}"),
            StoreError::NotFound(dir) => write!(f, "aucun index dans « {} »", dir.display()),
            StoreError::Corrupt(why) => write!(f, "index abîmé : {why}"),
            StoreError::UnsupportedVersion {
                what: what @ "catalogue des noms",
                found,
                expected,
            } => write!(
                f,
                "{what} au format {found}, attendu {expected} : IndexFiles et ce programme ne sont pas de la même version"
            ),
            StoreError::UnsupportedVersion {
                what,
                found,
                expected,
            } if found < expected => write!(
                f,
                "index créé par une version précédente ({what} au format {found}, attendu {expected}) : relance « indexfiles index <dossier> »"
            ),
            StoreError::UnsupportedVersion { what, found, .. } => {
                write!(f, "format d'index inconnu ({what} en version {found})")
            }
            StoreError::Locked(dir) => write!(
                f,
                "un autre indexeur écrit déjà dans « {} » (un « indexfiles watch » est-il lancé ?)",
                dir.display()
            ),
            StoreError::Busy(attempts) => write!(
                f,
                "l'index a changé pendant chacune des {attempts} lectures (indexation en cours) : réessaie dans un instant"
            ),
        }
    }
}

impl std::error::Error for StoreError {}

impl From<std::io::Error> for StoreError {
    fn from(e: std::io::Error) -> Self {
        StoreError::Io(e)
    }
}

pub(crate) fn corrupt(why: &str) -> StoreError {
    StoreError::Corrupt(why.to_string())
}

/// Vérifie une liste de dossiers indexés (jalon 18) : aucune racine ne doit
/// être dans une autre (ni la même deux fois). Deux racines imbriquées
/// donneraient deux propriétaires au même fichier : laquelle parcourir,
/// laquelle appliquer aux exclusions, quoi retirer quand l'une disparaît ?
/// La comparaison ignore la casse sous Windows, comme le système de fichiers.
pub fn check_roots(roots: &[PathBuf]) -> Result<(), String> {
    for (i, a) in roots.iter().enumerate() {
        if a.as_os_str().is_empty() {
            return Err("dossier indexé vide".into());
        }
        for b in &roots[i + 1..] {
            if crate::walk::starts_with_fs(a, b) && crate::walk::starts_with_fs(b, a) {
                return Err(format!("« {} » est indexé deux fois", a.display()));
            }
            for (inner, outer) in [(a, b), (b, a)] {
                if crate::walk::starts_with_fs(inner, outer) {
                    return Err(format!(
                        "« {} » est déjà dans « {} », qui est indexé : un dossier indexé ne peut pas en contenir un autre",
                        inner.display(),
                        outer.display()
                    ));
                }
            }
        }
    }
    Ok(())
}

/// La racine de `roots` qui contient `path` (casse ignorée sous Windows).
pub fn root_of<'r>(roots: &'r [PathBuf], path: &Path) -> Option<&'r Path> {
    roots
        .iter()
        .find(|root| crate::walk::starts_with_fs(path, root))
        .map(PathBuf::as_path)
}

/// Le dossier d'index par défaut : `%LOCALAPPDATA%\IndexFiles\index` sous
/// Windows (dans le profil de l'utilisateur, jamais dans les dossiers
/// indexés), ou l'emplacement où il a été déplacé (jalon 18, voir
/// [`location`]).
pub fn default_index_dir() -> PathBuf {
    location::index_dir_in(&location::default_data_dir())
}

fn segment_name(generation: u64) -> String {
    format!("seg_{generation:08}.ixf")
}

/// La génération d'un nom de segment (`seg_00000003.ixf` → 3). Strict : que
/// des chiffres ASCII entre `seg_` et `.ixf`.
fn segment_generation(name: &str) -> Option<u64> {
    let digits = name.strip_prefix("seg_")?.strip_suffix(".ixf")?;
    if digits.is_empty() || !digits.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    digits.parse().ok()
}

/// Réessaie une opération de fichier qui échoue avec « accès refusé ».
///
/// Sous Windows, un fichier qu'un autre processus est en train de remplacer
/// (renommage par-dessus) ou de supprimer alors qu'il est encore ouvert est
/// brièvement inaccessible : l'ouvrir renvoie `ERROR_ACCESS_DENIED` au lieu
/// de l'ancienne ou de la nouvelle version. Cet état dure quelques
/// millisecondes ; on attend un peu et on recommence (au plus ~1 s).
fn with_retry<T>(mut op: impl FnMut() -> std::io::Result<T>) -> std::io::Result<T> {
    const ATTEMPTS: u64 = 40;
    let mut attempt = 1;
    loop {
        match op() {
            Err(e) if e.kind() == std::io::ErrorKind::PermissionDenied && attempt < ATTEMPTS => {
                std::thread::sleep(std::time::Duration::from_millis(attempt.min(50)));
                attempt += 1;
            }
            result => return result,
        }
    }
}

/// Écrit un fichier et attend qu'il soit réellement sur le disque.
fn write_durably(path: &Path, bytes: &[u8]) -> Result<(), StoreError> {
    let mut file = File::create(path)?;
    file.write_all(bytes)?;
    file.sync_all()?;
    Ok(())
}

/// Bilan d'un enregistrement.
#[derive(Debug, Clone)]
pub struct SaveReport {
    pub generation: u64,
    /// Le segment écrit (le dossier d'index si l'index est vide).
    pub segment_path: PathBuf,
    pub segment_bytes: u64,
}

/// Enregistre `index` (construit à partir de `root`) dans `dir`, en
/// **remplaçant** l'index précédent de façon atomique.
///
/// C'est l'écriture des jalons 2 à 4, gardée pour les tests et pour un
/// usage simple. L'indexation incrémentale passe par [`Index`] et
/// [`crate::sync`].
pub fn save(index: &InMemoryIndex, root: &Path, dir: &Path) -> Result<SaveReport, StoreError> {
    let writer = Index::open(dir, root, false)?;
    writer.rebuild();
    let mut commit = Commit::default();
    let mut segment = None;
    if !index.docs().is_empty() {
        let staged = writer.stage(index)?;
        segment = Some(staged.name().to_string());
        commit.staged.push(staged);
    }
    let report = writer.commit(commit)?;
    let segment_path = segment.map_or_else(|| dir.to_path_buf(), |name| dir.join(name));
    let segment_bytes = fs::metadata(&segment_path).map(|m| m.len()).unwrap_or(0);
    Ok(SaveReport {
        generation: report.generation,
        segment_path,
        segment_bytes,
    })
}

/// Supprime les segments qui ne servent plus et nos fichiers temporaires.
///
/// Seuls les noms que ce programme crée sont touchés (`seg_<chiffres>.ixf`,
/// `seg_<chiffres>.ixf.tmp`, `MANIFEST.tmp`) : `--index-dir` peut désigner
/// n'importe quel dossier, et un `notes.tmp` qui s'y trouverait doit survivre.
/// Les segments de `keep` (référencés, ou en cours d'écriture) et leurs
/// fichiers temporaires sont épargnés. Les erreurs sont ignorées : un
/// fichier encore ouvert sera supprimé la fois suivante.
fn cleanup(dir: &Path, keep: &HashSet<String>) {
    let Ok(entries) = fs::read_dir(dir) else { return };
    for entry in entries.flatten() {
        let name = entry.file_name();
        let Some(name) = name.to_str() else { continue };
        let stale_segment = segment_generation(name).is_some() && !keep.contains(name);
        let our_tmp = name == MANIFEST_TMP
            || name
                .strip_suffix(".tmp")
                .is_some_and(|base| segment_generation(base).is_some() && !keep.contains(base));
        if (stale_segment || our_tmp) && entry.file_type().is_ok_and(|t| t.is_file()) {
            let _ = fs::remove_file(entry.path());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // Chemins Windows (lecteur, barres obliques inverses).
    #[cfg(windows)]
    #[test]
    fn racines_imbriquees_refusees() {
        let p = |s: &str| PathBuf::from(s);
        assert!(check_roots(&[]).is_ok());
        assert!(check_roots(&[p(r"C:\Cours"), p(r"D:\Projets"), p(r"C:\Cours2")]).is_ok());
        let inner = check_roots(&[p(r"C:\Cours"), p(r"C:\Cours\Maths")]).unwrap_err();
        assert!(inner.contains("déjà dans"), "{inner}");
        // Dans l'autre sens aussi.
        assert!(check_roots(&[p(r"C:\Cours\Maths"), p(r"C:\Cours")]).is_err());
        assert!(
            check_roots(&[p(r"C:\Cours"), p(r"C:\Cours")])
                .unwrap_err()
                .contains("deux fois")
        );
        if cfg!(windows) {
            assert!(check_roots(&[p(r"C:\Cours"), p(r"c:\cours\maths")]).is_err());
        }
        assert!(check_roots(&[p("")]).is_err());
    }

    #[test]
    fn noms_de_segments() {
        assert_eq!(segment_name(3), "seg_00000003.ixf");
        assert_eq!(segment_generation("seg_00000003.ixf"), Some(3));
        assert_eq!(segment_generation("seg_00000003.ixf.tmp"), None);
        assert_eq!(segment_generation("MANIFEST"), None);
        assert_eq!(segment_generation("seg_+5.ixf"), None);
        assert_eq!(segment_generation("seg_.ixf"), None);
        assert_eq!(segment_generation("seg_12a.ixf"), None);
    }
}
