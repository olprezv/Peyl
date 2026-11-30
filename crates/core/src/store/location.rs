//! Emplacement de l'index (jalon 18) : où le trouver, et comment le déplacer.
//!
//! Par défaut, l'index est dans `<données>\index`, le dossier de données étant
//! `%LOCALAPPDATA%\IndexFiles` (ou `INDEXFILES_DATA_DIR` pour l'application).
//! Pour le mettre ailleurs (un autre disque, plus grand), on le **déplace**, et
//! le nouveau dossier est écrit dans `<données>\emplacement-index.txt`. Le CLI
//! et l'application lisent ce même fichier : ils trouvent toujours le même index.
//!
//! Le fichier est en UTF-16LE, sans BOM ni fin de ligne : c'est ce que
//! l'installeur NSIS sait relire (`FileReadUTF16LE`) pour retirer l'index
//! déplacé à la désinstallation. Un fichier retouché à la main en UTF-8 est
//! accepté aussi.
//!
//! # Un déplacement sûr
//!
//! 1. le verrou de l'ancien index est pris (aucun écrivain ne doit tourner) ;
//! 2. la destination doit être vide (ou absente), et ni dans l'ancien dossier,
//!    ni le contenir ;
//! 3. les fichiers d'index connus sont **copiés** (rien n'est encore retiré) ;
//! 4. la copie est **rouverte** et comparée à l'original (CRC de chaque
//!    segment vérifié à l'ouverture, même génération, même nombre de
//!    documents) ; en cas d'échec, la copie est retirée et rien n'a changé ;
//! 5. le nouvel emplacement est écrit (fichier temporaire puis renommage) ;
//! 6. enfin, les fichiers d'index connus de l'ancien dossier sont supprimés,
//!    et le dossier lui-même s'il est vide. Un fichier inconnu n'est jamais
//!    touché.
//!
//! Un échec à l'étape 6 laisse une copie en trop, jamais un index perdu.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use super::{MANIFEST, MANIFEST_TMP, StoreError, segment_generation};
use crate::index::IndexRead;
use crate::store::DiskIndex;

/// Le fichier, dans le dossier de données, qui dit où est l'index.
pub const LOCATION_FILE: &str = "emplacement-index.txt";

/// Le dossier de données par défaut : `%LOCALAPPDATA%\IndexFiles` sous
/// Windows (dans le profil de l'utilisateur, jamais dans les dossiers indexés).
pub fn default_data_dir() -> PathBuf {
    let base = std::env::var_os("LOCALAPPDATA")
        .or_else(|| std::env::var_os("XDG_DATA_HOME"))
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".local/share")))
        .unwrap_or_else(|| PathBuf::from("."));
    base.join("IndexFiles")
}

/// L'index du dossier de données `data` : celui écrit dans
/// [`LOCATION_FILE`] s'il y en a un, sinon `<données>\index`.
pub fn index_dir_in(data: &Path) -> PathBuf {
    read_location(data).unwrap_or_else(|| data.join("index"))
}

/// Le dossier écrit dans [`LOCATION_FILE`], s'il y en a un (et s'il est
/// lisible et absolu).
pub fn read_location(data: &Path) -> Option<PathBuf> {
    let bytes = fs::read(data.join(LOCATION_FILE)).ok()?;
    let text = decode(&bytes)?;
    let path = PathBuf::from(text.trim_matches(['\u{feff}', '\r', '\n', ' ', '\t']));
    path.is_absolute().then_some(path)
}

/// UTF-16LE (ce que nous écrivons), ou UTF-8 (un fichier retouché à la main).
fn decode(bytes: &[u8]) -> Option<String> {
    let bytes = bytes.strip_prefix(&[0xFF, 0xFE]).unwrap_or(bytes);
    let looks_utf16 = bytes.len() >= 2 && bytes.len().is_multiple_of(2) && bytes[1] == 0;
    if looks_utf16 {
        let units: Vec<u16> = bytes
            .as_chunks::<2>()
            .0
            .iter()
            .map(|&pair| u16::from_le_bytes(pair))
            .collect();
        return String::from_utf16(&units).ok();
    }
    let bytes = bytes.strip_prefix(b"\xEF\xBB\xBF").unwrap_or(bytes);
    String::from_utf8(bytes.to_vec()).ok()
}

/// Écrit `index` comme emplacement de l'index de `data` ; le retire si
/// `index` est l'emplacement par défaut.
fn write_location(data: &Path, index: &Path) -> io::Result<()> {
    let file = data.join(LOCATION_FILE);
    if same_dir(index, &data.join("index")) {
        return match fs::remove_file(&file) {
            Err(e) if e.kind() != io::ErrorKind::NotFound => Err(e),
            _ => Ok(()),
        };
    }
    fs::create_dir_all(data)?;
    let text = index
        .to_str()
        .ok_or_else(|| io::Error::other("chemin non Unicode"))?;
    let bytes: Vec<u8> = text.encode_utf16().flat_map(u16::to_le_bytes).collect();
    let tmp = data.join(format!("{LOCATION_FILE}.tmp"));
    // Forcé sur le disque avant le renommage : l'ancien dossier est vidé juste
    // après, une coupure de courant ne doit pas laisser un fichier vide.
    super::write_durably(&tmp, &bytes).map_err(|e| match e {
        StoreError::Io(e) => e,
        e => io::Error::other(e.to_string()),
    })?;
    fs::rename(&tmp, &file)
}

fn same_dir(a: &Path, b: &Path) -> bool {
    crate::walk::starts_with_fs(a, b) && crate::walk::starts_with_fs(b, a)
}

/// Un fichier ou dossier que l'index crée (et qu'on a donc le droit de
/// copier, puis de supprimer) : `MANIFEST`, `LOCK`, segments, fichiers
/// temporaires, cache de l'OCR, catalogue des noms (jalon 21).
fn is_index_entry(name: &str, is_dir: bool) -> bool {
    if is_dir {
        return name == "ocr-cache";
    }
    let base = name.strip_suffix(".tmp").unwrap_or(name);
    name == MANIFEST
        || name == MANIFEST_TMP
        || name == "LOCK"
        || name == super::catalog::FILE
        || name == super::catalog::TMP
        || segment_generation(base).is_some()
}

/// Bilan d'un déplacement.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Moved {
    pub to: PathBuf,
    pub files: usize,
    pub bytes: u64,
    /// L'ancien dossier n'a pas pu être vidé entièrement (un fichier encore
    /// ouvert ?) : l'index déplacé est valable, une copie reste à l'ancien
    /// emplacement.
    pub leftover: Option<String>,
}

/// Déplace l'index `from` du dossier de données `data` vers `to` (voir la
/// documentation du module). Aucun écrivain ne doit tenir l'index : arrêter
/// l'indexation d'abord.
pub fn move_index(data: &Path, from: &Path, to: &Path) -> Result<Moved, StoreError> {
    let invalid = |why: String| StoreError::Io(io::Error::new(io::ErrorKind::InvalidInput, why));
    if !to.is_absolute() {
        return Err(invalid(format!(
            "« {} » n'est pas un chemin complet",
            to.display()
        )));
    }
    if same_dir(from, to) {
        return Err(invalid("l'index est déjà à cet endroit".into()));
    }
    if crate::walk::starts_with_fs(to, from) || crate::walk::starts_with_fs(from, to) {
        return Err(invalid(format!(
            "« {} » et l'emplacement actuel (« {} ») sont l'un dans l'autre",
            to.display(),
            from.display()
        )));
    }
    match fs::read_dir(to) {
        Ok(mut entries) => {
            if entries.next().is_some() {
                return Err(invalid(format!(
                    "« {} » n'est pas vide : choisis un dossier vide",
                    to.display()
                )));
            }
        }
        Err(e) if e.kind() == io::ErrorKind::NotFound => {}
        Err(e) => return Err(e.into()),
    }

    // 1. Aucun écrivain : on prend le verrou le temps du déplacement.
    let lock = if from.is_dir() {
        let file = fs::OpenOptions::new()
            .create(true)
            .truncate(false)
            .read(true)
            .write(true)
            .open(from.join("LOCK"))?;
        match file.try_lock() {
            Ok(()) => {}
            Err(fs::TryLockError::WouldBlock) => return Err(StoreError::Locked(from.to_path_buf())),
            Err(fs::TryLockError::Error(e)) => return Err(e.into()),
        }
        Some(file)
    } else {
        None
    };
    let original = match DiskIndex::open(from) {
        Ok(index) => Some((index.generation(), index.doc_count())),
        Err(StoreError::NotFound(_)) => None,
        Err(e) => return Err(e),
    };

    // 3 et 4. Copie, puis vérification ; la copie est retirée si quelque chose échoue.
    let created = !to.exists();
    let copied = (|| -> Result<(usize, u64), StoreError> {
        fs::create_dir_all(to)?;
        let mut totals = (0, 0);
        if from.is_dir() {
            copy_index(from, to, &mut totals)?;
        }
        if let Some(expected) = original {
            let copy = DiskIndex::open(to)?;
            if (copy.generation(), copy.doc_count()) != expected {
                return Err(StoreError::Corrupt(
                    "la copie ne correspond pas à l'original".into(),
                ));
            }
        }
        Ok(totals)
    })();
    let (files, bytes) = match copied {
        Ok(totals) => totals,
        Err(e) => {
            remove_index_files(to);
            if created {
                let _ = fs::remove_dir(to);
            }
            return Err(e);
        }
    };

    // 5. Le nouvel emplacement est écrit : désormais, c'est lui l'index.
    if let Err(e) = write_location(data, to) {
        remove_index_files(to);
        if created {
            let _ = fs::remove_dir(to);
        }
        return Err(e.into());
    }

    // 6. L'ancien dossier : seulement nos fichiers.
    drop(lock);
    let leftover = if from.is_dir() {
        remove_index_files(from);
        // Le dossier par défaut (`<données>\index`) peut rester, vide.
        let _ = fs::remove_dir(from);
        let left: Vec<String> = fs::read_dir(from)
            .map(|entries| {
                entries
                    .flatten()
                    .filter(|e| is_index_entry(&e.file_name().to_string_lossy(), e.path().is_dir()))
                    .map(|e| e.file_name().to_string_lossy().into_owned())
                    .collect()
            })
            .unwrap_or_default();
        (!left.is_empty()).then(|| {
            format!(
                "l'ancien emplacement n'a pas pu être vidé entièrement ({}) : ces fichiers peuvent être supprimés",
                left.join(", ")
            )
        })
    } else {
        None
    };
    Ok(Moved {
        to: to.to_path_buf(),
        files,
        bytes,
        leftover,
    })
}

/// Copie les fichiers d'index de `from` dans `to` (le cache de l'OCR compris).
fn copy_index(from: &Path, to: &Path, totals: &mut (usize, u64)) -> Result<(), StoreError> {
    for entry in fs::read_dir(from)? {
        let entry = entry?;
        let name = entry.file_name();
        let kind = entry.file_type()?;
        if !is_index_entry(&name.to_string_lossy(), kind.is_dir()) || name == "LOCK" {
            continue;
        }
        let target = to.join(&name);
        if kind.is_dir() {
            fs::create_dir_all(&target)?;
            for inner in fs::read_dir(entry.path())? {
                let inner = inner?;
                if inner.file_type()?.is_file() {
                    totals.1 += fs::copy(inner.path(), target.join(inner.file_name()))?;
                    totals.0 += 1;
                }
            }
        } else if kind.is_file() {
            totals.1 += fs::copy(entry.path(), &target)?;
            totals.0 += 1;
        }
    }
    Ok(())
}

/// Supprime les fichiers d'index connus de `dir` ; tout le reste est laissé.
/// Les erreurs sont ignorées (l'appelant regarde ce qui reste).
fn remove_index_files(dir: &Path) {
    let Ok(entries) = fs::read_dir(dir) else { return };
    for entry in entries.flatten() {
        let name = entry.file_name();
        let is_dir = entry.file_type().is_ok_and(|t| t.is_dir());
        if !is_index_entry(&name.to_string_lossy(), is_dir) {
            continue;
        }
        if is_dir {
            // Le cache de l'OCR : seulement ses fichiers, puis lui s'il est vide.
            if let Ok(inner) = fs::read_dir(entry.path()) {
                for file in inner.flatten() {
                    if file.file_type().is_ok_and(|t| t.is_file()) {
                        let _ = fs::remove_file(file.path());
                    }
                }
            }
            let _ = fs::remove_dir(entry.path());
        } else {
            let _ = fs::remove_file(entry.path());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::BuildOptions;
    use crate::store::Index;

    fn scratch(name: &str) -> PathBuf {
        let dir = std::env::temp_dir()
            .join("indexfiles-location-tests")
            .join(format!("{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    /// Un petit index dans `<base>\donnees\index`, d'un dossier de deux fichiers.
    fn sample(base: &Path) -> (PathBuf, PathBuf) {
        let work = base.join("cours");
        fs::create_dir_all(&work).unwrap();
        fs::write(work.join("a.txt"), "transformée de Fourier\n").unwrap();
        fs::write(work.join("b.md"), "# Pythagore\n").unwrap();
        let data = base.join("donnees");
        let index_dir = index_dir_in(&data);
        assert_eq!(index_dir, data.join("index"));
        let index = Index::open(&index_dir, &work, false).unwrap();
        crate::sync::sync(&index, &work, &BuildOptions::default()).unwrap();
        fs::create_dir_all(index_dir.join("ocr-cache")).unwrap();
        fs::write(index_dir.join("ocr-cache").join("x.txt"), "cache").unwrap();
        crate::query::names::Catalog::scan(&work, &[], Default::default())
            .save(&index_dir)
            .unwrap();
        (data, index_dir)
    }

    #[test]
    fn deplacer_puis_revenir() {
        let base = scratch("aller-retour");
        let (data, from) = sample(&base);
        // Un fichier inconnu dans l'ancien dossier : jamais touché.
        fs::write(from.join("a-moi.txt"), "à garder").unwrap();
        let to = base.join("ailleurs").join("Index é");
        let moved = move_index(&data, &from, &to).unwrap();
        assert_eq!(moved.leftover, None);
        assert!(moved.files >= 3, "{moved:?}");
        assert_eq!(index_dir_in(&data), to);
        assert_eq!(DiskIndex::open(&to).unwrap().doc_count(), 2);
        assert!(to.join("ocr-cache").join("x.txt").is_file());
        assert!(to.join(crate::store::catalog::FILE).is_file());
        assert!(!from.join(crate::store::catalog::FILE).exists());
        assert!(!from.join("MANIFEST").exists());
        assert_eq!(fs::read_to_string(from.join("a-moi.txt")).unwrap(), "à garder");
        // Le fichier d'emplacement : UTF-16LE sans BOM.
        let raw = fs::read(data.join(LOCATION_FILE)).unwrap();
        assert_eq!(&raw[..2], &[to.to_str().unwrap().as_bytes()[0], 0]);

        // Retour à l'emplacement par défaut : le fichier d'emplacement disparaît.
        fs::remove_file(from.join("a-moi.txt")).unwrap();
        move_index(&data, &to, &data.join("index")).unwrap();
        assert!(!data.join(LOCATION_FILE).exists());
        assert_eq!(index_dir_in(&data), data.join("index"));
        assert_eq!(DiskIndex::open(&data.join("index")).unwrap().doc_count(), 2);
        assert!(!to.exists(), "l'ancien dossier, vidé, est retiré");
    }

    #[test]
    fn refus_sans_rien_toucher() {
        let base = scratch("refus");
        let (data, from) = sample(&base);
        // Destination non vide.
        let full = base.join("plein");
        fs::create_dir_all(&full).unwrap();
        fs::write(full.join("x"), "x").unwrap();
        assert!(move_index(&data, &from, &full).is_err());
        // Dans l'ancien dossier, ou le contenant.
        assert!(move_index(&data, &from, &from.join("sous")).is_err());
        assert!(move_index(&data, &from, &data).is_err());
        // Un écrivain tient l'index.
        let writer = Index::open(&from, &base.join("cours"), false).unwrap();
        let busy = move_index(&data, &from, &base.join("vide"));
        assert!(matches!(busy, Err(StoreError::Locked(_))), "{busy:?}");
        assert!(!base.join("vide").exists());
        drop(writer);
        // Rien n'a bougé.
        assert_eq!(index_dir_in(&data), from);
        assert_eq!(DiskIndex::open(&from).unwrap().doc_count(), 2);
        assert_eq!(fs::read_dir(&full).unwrap().count(), 1);
    }

    #[test]
    fn emplacement_ecrit_a_la_main() {
        let data = scratch("a-la-main");
        fs::write(data.join(LOCATION_FILE), "\u{feff}D:\\Index\r\n").unwrap();
        if cfg!(windows) {
            assert_eq!(index_dir_in(&data), PathBuf::from(r"D:\Index"));
        }
        // Un chemin relatif est ignoré.
        fs::write(data.join(LOCATION_FILE), "index2").unwrap();
        assert_eq!(index_dir_in(&data), data.join("index"));
    }
}
