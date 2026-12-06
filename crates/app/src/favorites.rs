//! Les favoris de l'explorateur (jalon 25) : quelques dossiers, toujours en
//! tête de la colonne de gauche, dans `<dossier de données>/favoris.json`.
//!
//! Un fichier à part de `home.json` : l'absence de `home.json` veut dire
//! « accueil calculé », et ajouter un favori ne doit pas figer l'accueil. À
//! part aussi de `settings.json`, que la fenêtre des réglages réécrit en
//! entier. Pas dans le `localStorage` de WebView2 : les favoris survivent
//! ainsi à une réinstallation et se lisent dans un éditeur de texte.
//!
//! Retirer un favori ne touche jamais au disque. Un favori dont le dossier a
//! disparu (clé USB débranchée) reste dans la liste, marqué absent.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

/// Au plus ce nombre de favoris (Ctrl+1 à Ctrl+9 vont aux neuf premiers).
pub const MAX_FAVORITES: usize = 30;

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Favorites {
    /// Les dossiers, dans l'ordre choisi.
    pub paths: Vec<PathBuf>,
}

impl Favorites {
    /// Les favoris enregistrés ; aucun si le fichier est absent ou illisible.
    pub fn load(path: &Path) -> Favorites {
        fs::read(path)
            .ok()
            .and_then(|bytes| {
                serde_json::from_slice::<Favorites>(bytes.strip_prefix(b"\xEF\xBB\xBF").unwrap_or(&bytes))
                    .ok()
            })
            .map(Favorites::cleaned)
            .unwrap_or_default()
    }

    /// Enregistre, de façon atomique.
    pub fn save(&self, path: &Path) -> io::Result<()> {
        if let Some(dir) = path.parent() {
            fs::create_dir_all(dir)?;
        }
        let json = serde_json::to_vec_pretty(self).map_err(io::Error::other)?;
        let tmp = path.with_extension("json.tmp");
        fs::write(&tmp, json)?;
        fs::rename(&tmp, path)
    }

    /// Chemins relatifs et doublons retirés (même dossier écrit autrement :
    /// casse, barre finale), liste bornée.
    pub fn cleaned(self) -> Favorites {
        let mut seen: Vec<String> = Vec::new();
        let mut paths = Vec::new();
        for p in self.paths {
            if !p.is_absolute() {
                continue;
            }
            let key = key(&p);
            if seen.contains(&key) {
                continue;
            }
            seen.push(key);
            paths.push(p);
            if paths.len() == MAX_FAVORITES {
                break;
            }
        }
        Favorites { paths }
    }
}

/// Clé de comparaison : Windows ignore la casse et la barre finale.
fn key(path: &Path) -> String {
    let text = path.display().to_string().to_lowercase();
    let trimmed = text.trim_end_matches(['\\', '/']);
    // `C:\` garde sa barre : `C:` seul serait le dossier courant du lecteur.
    if trimmed.ends_with(':') {
        text
    } else {
        trimmed.to_string()
    }
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct FavoriteView {
    pub path: String,
    /// Le nom du dossier (le chemin pour la racine d'un lecteur).
    pub name: String,
    /// Le dossier existe encore.
    pub exists: bool,
}

pub fn view(favorites: &Favorites) -> Vec<FavoriteView> {
    favorites
        .paths
        .iter()
        .map(|p| FavoriteView {
            path: p.display().to_string(),
            name: p
                .file_name()
                .map_or_else(|| p.display().to_string(), |n| n.to_string_lossy().into_owned()),
            exists: p.is_dir(),
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scratch(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join("indexfiles-favorites-tests").join(name);
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn absent_ou_abime_donne_une_liste_vide() {
        let dir = scratch("absent");
        let path = dir.join("favoris.json");
        assert_eq!(Favorites::load(&path), Favorites::default());
        fs::write(&path, b"{ pas du json").unwrap();
        assert_eq!(Favorites::load(&path), Favorites::default());
    }

    #[test]
    fn aller_retour_dans_l_ordre() {
        let dir = scratch("aller-retour");
        let a = dir.join("Thermo");
        let b = dir.join("Stage");
        fs::create_dir_all(&a).unwrap();
        let favs = Favorites {
            paths: vec![b.clone(), a.clone()],
        };
        let path = dir.join("favoris.json");
        favs.save(&path).unwrap();
        assert_eq!(Favorites::load(&path), favs);
        let v = view(&favs);
        assert_eq!(v[0].name, "Stage");
        assert!(!v[0].exists, "dossier absent : gardé, marqué absent");
        assert!(v[1].exists);
    }

    #[test]
    fn nettoyage() {
        // Des chemins absolus sous Windows comme sous Linux (CI).
        let base = std::env::temp_dir();
        let thermo = base.join("Cours").join("Thermo");
        let same = PathBuf::from(format!(
            "{}{}",
            thermo.display().to_string().to_uppercase(),
            std::path::MAIN_SEPARATOR
        ));
        let other = base.join("Stage");
        let raw = Favorites {
            paths: vec![PathBuf::from("relatif"), thermo.clone(), same, other.clone()],
        }
        .cleaned();
        assert_eq!(raw.paths, vec![thermo, other]);
        let many = Favorites {
            paths: (0..50).map(|i| base.join(format!("d{i}"))).collect(),
        }
        .cleaned();
        assert_eq!(many.paths.len(), MAX_FAVORITES);
    }

    /// Les tests tournent aussi sous Linux (CI) : `C:\…` n'y est pas absolu.
    #[cfg(windows)]
    #[test]
    fn racine_d_un_lecteur() {
        let v = view(&Favorites {
            paths: vec![PathBuf::from(r"D:\")],
        });
        assert_eq!(v[0].name, r"D:\");
    }
}
