//! Enregistrement atomique des petits fichiers JSON de l'application
//! (`settings.json`, `home.json`, `favoris.json`, `fenetre.json`) : écrit dans
//! un fichier temporaire, puis renommé par-dessus l'ancien.
//!
//! Les commandes de l'interface tournent en parallèle : deux enregistrements
//! du même fichier écriraient le même temporaire, et l'un des deux
//! renommages échouerait (« introuvable »), alors qu'un fichier a bien été
//! écrit. Un verrou commun les fait passer l'un après l'autre ; ils sont
//! rares et courts.

use std::fs;
use std::io;
use std::path::Path;
use std::sync::Mutex;

use serde::Serialize;

static SAVING: Mutex<()> = Mutex::new(());

/// Enregistre `value` dans `path`, de façon atomique.
pub fn save<T: Serialize>(value: &T, path: &Path) -> io::Result<()> {
    let json = serde_json::to_vec_pretty(value).map_err(io::Error::other)?;
    let _turn = SAVING.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(dir) = path.parent() {
        fs::create_dir_all(dir)?;
    }
    let tmp = path.with_extension("json.tmp");
    fs::write(&tmp, json)?;
    fs::rename(&tmp, path)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn enregistrements_simultanes() {
        let dir = std::env::temp_dir().join("indexfiles-json-file-tests");
        let _ = fs::remove_dir_all(&dir);
        let path = dir.join("favoris.json");
        let threads: Vec<_> = (0..16)
            .map(|i| {
                let path = path.clone();
                std::thread::spawn(move || {
                    for j in 0..20 {
                        save(&vec![i, j], &path).unwrap();
                    }
                })
            })
            .collect();
        for t in threads {
            t.join().unwrap();
        }
        let last: Vec<i32> = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
        assert_eq!(last.len(), 2);
        assert!(!path.with_extension("json.tmp").exists());
    }
}
