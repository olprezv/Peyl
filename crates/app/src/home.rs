//! L'accueil de l'explorateur (jalon 14), sans Tauri : les dossiers d'accès
//! direct (Bureau, Documents…) et les dossiers de cours, **éditables** par
//! l'utilisateur (ajouter, retirer, réordonner, renommer l'étiquette, changer
//! la couleur), enregistrés dans `<dossier de données>/home.json`.
//!
//! Un fichier à part de `settings.json` : la fenêtre des réglages réécrit ses
//! réglages en entier, elle écraserait une modification faite depuis
//! l'accueil entre-temps. Tant que l'utilisateur n'a rien modifié, il n'y a
//! pas de fichier : l'accueil est calculé (dossiers connus de Windows, et les
//! sous-dossiers du dossier indexé comme dossiers de cours).
//!
//! Retirer un dossier de l'accueil ne touche jamais au disque, et renommer
//! son étiquette ne renomme pas le dossier.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use indexfiles_core::browse::{self, EntryKind, PlaceKind};
use serde::{Deserialize, Serialize};

use crate::explorer::PlaceView;

/// Couleurs des dossiers de cours, données dans l'ordre (lisibles sur le
/// fond sombre comme sur le clair, distinctes aussi par la luminosité).
pub const PALETTE: &[&str] = &[
    "#f08a4b", "#4fb3ff", "#3fc9a3", "#b58cff", "#f2c94c", "#ff7a90", "#8fd14f", "#5ad1e0",
];

/// Au plus ce nombre de dossiers dans chaque section.
const MAX_ITEMS: usize = 40;
/// Une carte lit au plus ce nombre d'entrées sur le disque.
const CARD_BUDGET: usize = 4_000;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct HomeConfig {
    /// Accès direct (« Ce PC ») : Bureau, Documents…
    pub places: Vec<HomeItem>,
    /// Les dossiers de cours, en cartes.
    pub courses: Vec<HomeItem>,
    /// Le titre de la section des cours (« Mes cours »).
    pub courses_title: String,
    /// Jalon 22 : la carte « Téléchargements » (vrai par défaut, aussi pour un
    /// `home.json` écrit avant elle).
    pub downloads: bool,
}

impl Default for HomeConfig {
    fn default() -> Self {
        HomeConfig {
            places: Vec::new(),
            courses: Vec::new(),
            courses_title: "Mes cours".into(),
            downloads: true,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct HomeItem {
    pub path: PathBuf,
    /// Étiquette choisie ; sinon, le nom du dossier.
    pub label: Option<String>,
    /// Couleur choisie (`#rrggbb`) ; sinon, celle de la palette, par rang.
    pub color: Option<String>,
}

impl Default for HomeItem {
    fn default() -> Self {
        HomeItem {
            path: PathBuf::new(),
            label: None,
            color: None,
        }
    }
}

impl HomeConfig {
    /// L'accueil enregistré, ou `None` s'il n'y en a pas (jamais modifié) ou
    /// s'il est illisible (l'accueil calculé le remplace).
    pub fn load(path: &Path) -> Option<HomeConfig> {
        let bytes = fs::read(path).ok()?;
        serde_json::from_slice::<HomeConfig>(bytes.strip_prefix(b"\xEF\xBB\xBF").unwrap_or(&bytes))
            .ok()
            .map(HomeConfig::cleaned)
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

    /// L'accueil calculé : les dossiers connus de Windows, et les
    /// sous-dossiers du dossier indexé (s'il y en a un).
    pub fn defaults(root: Option<&Path>) -> HomeConfig {
        let places = browse::places()
            .into_iter()
            .filter_map(|p| {
                let label = match p.kind {
                    PlaceKind::Home => return None,
                    PlaceKind::Desktop => "Bureau",
                    PlaceKind::Documents => "Documents",
                    PlaceKind::Downloads => "Téléchargements",
                    PlaceKind::Pictures => "Images",
                    PlaceKind::Videos => "Vidéos",
                    PlaceKind::Music => "Musique",
                };
                Some(HomeItem {
                    path: p.path,
                    label: Some(label.into()),
                    color: None,
                })
            })
            .collect();
        let mut courses: Vec<HomeItem> = root
            .and_then(|root| browse::list_dir(root).ok())
            .map(|listing| {
                let mut dirs: Vec<_> = listing
                    .entries
                    .into_iter()
                    .filter(|e| {
                        e.kind == EntryKind::Dir && !e.hidden && !e.system && !e.name.starts_with('.')
                    })
                    .collect();
                browse::sort_entries(&mut dirs, browse::SortKey::Name, false);
                dirs.into_iter()
                    .take(12)
                    .map(|e| HomeItem {
                        path: e.path,
                        ..HomeItem::default()
                    })
                    .collect()
            })
            .unwrap_or_default();
        // Un dossier indexé sans sous-dossier : lui-même.
        if courses.is_empty()
            && let Some(root) = root
        {
            courses.push(HomeItem {
                path: root.to_path_buf(),
                ..HomeItem::default()
            });
        }
        HomeConfig {
            places,
            courses,
            ..HomeConfig::default()
        }
    }

    /// Bornes et valeurs invalides retirées (fichier retouché à la main).
    pub fn cleaned(mut self) -> HomeConfig {
        for list in [&mut self.places, &mut self.courses] {
            list.retain(|i| i.path.is_absolute());
            list.truncate(MAX_ITEMS);
            for item in list.iter_mut() {
                item.label = item
                    .label
                    .take()
                    .map(|l| l.trim().chars().take(80).collect::<String>())
                    .filter(|l| !l.is_empty());
                item.color = item.color.take().filter(|c| is_color(c));
            }
        }
        let title: String = self.courses_title.trim().chars().take(80).collect();
        self.courses_title = if title.is_empty() {
            "Mes cours".into()
        } else {
            title
        };
        self
    }
}

/// `#rrggbb`.
fn is_color(text: &str) -> bool {
    text.len() == 7 && text.starts_with('#') && text[1..].chars().all(|c| c.is_ascii_hexdigit())
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct HomeItemView {
    pub path: String,
    /// L'étiquette affichée : choisie, sinon le nom du dossier.
    pub name: String,
    /// L'étiquette choisie, telle quelle (pour l'édition).
    pub label: Option<String>,
    /// La couleur affichée : choisie, sinon celle de la palette.
    pub color: String,
    /// La couleur a été choisie (sinon, elle suit le rang).
    pub custom_color: bool,
    /// Le dossier existe encore.
    pub exists: bool,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct HomeView {
    pub places: Vec<HomeItemView>,
    pub courses: Vec<HomeItemView>,
    pub courses_title: String,
    pub drives: Vec<PlaceView>,
    /// L'accueil a été modifié par l'utilisateur (sinon, il est calculé).
    pub customized: bool,
    pub palette: Vec<String>,
    /// Jalon 22 : le dossier Téléchargements de Windows (là où il a été
    /// déplacé, s'il l'a été), `None` s'il n'existe pas.
    pub downloads: Option<String>,
    /// Jalon 22 : montrer la carte « Téléchargements ».
    pub show_downloads: bool,
}

/// Le dossier Téléchargements de Windows, s'il existe.
pub fn downloads_dir() -> Option<PathBuf> {
    browse::places()
        .into_iter()
        .find(|p| p.kind == PlaceKind::Downloads)
        .map(|p| p.path)
        .filter(|p| p.is_dir())
}

pub fn view(config: &HomeConfig, customized: bool, drives: Vec<PlaceView>) -> HomeView {
    let item = |(i, item): (usize, &HomeItem), colored: bool| {
        let name = item.label.clone().unwrap_or_else(|| {
            item.path.file_name().map_or_else(
                || item.path.display().to_string(),
                |n| n.to_string_lossy().into_owned(),
            )
        });
        let color = match (&item.color, colored) {
            (Some(c), _) => c.clone(),
            (None, true) => PALETTE[i % PALETTE.len()].to_string(),
            (None, false) => String::new(),
        };
        HomeItemView {
            path: item.path.display().to_string(),
            name,
            label: item.label.clone(),
            color,
            custom_color: item.color.is_some(),
            exists: item.path.is_dir(),
        }
    };
    HomeView {
        places: config.places.iter().enumerate().map(|x| item(x, false)).collect(),
        courses: config.courses.iter().enumerate().map(|x| item(x, true)).collect(),
        courses_title: config.courses_title.clone(),
        drives,
        customized,
        palette: PALETTE.iter().map(|c| c.to_string()).collect(),
        downloads: downloads_dir().map(|p| p.display().to_string()),
        show_downloads: config.downloads,
    }
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RecentView {
    pub path: String,
    pub name: String,
    pub ext: String,
    /// Millisecondes depuis 1970.
    pub modified: u64,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CardView {
    pub path: String,
    pub files: usize,
    /// Le compte s'est arrêté (dossier immense) : « plus de N ».
    pub truncated: bool,
    pub recent: Vec<RecentView>,
    pub error: Option<String>,
}

/// Ce que la carte d'un dossier montre : nombre de fichiers et les plus
/// récemment modifiés (parcours borné).
pub fn card(path: &Path, recent: usize) -> CardView {
    match browse::summarize(path, recent.min(12), CARD_BUDGET) {
        Ok(summary) => CardView {
            path: path.display().to_string(),
            files: summary.files,
            truncated: summary.truncated,
            recent: summary
                .recent
                .into_iter()
                .map(|e| RecentView {
                    ext: e.ext(),
                    path: e.path.display().to_string(),
                    name: e.name,
                    modified: e.modified_ns / 1_000_000,
                })
                .collect(),
            error: None,
        },
        Err(e) => CardView {
            path: path.display().to_string(),
            files: 0,
            truncated: false,
            recent: Vec::new(),
            error: Some(e.to_string()),
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scratch(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join("indexfiles-home-tests").join(name);
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn calcule_puis_enregistre() {
        let dir = scratch("calcule");
        let root = dir.join("Cours");
        for d in ["Thermo", "Élec", ".cache"] {
            fs::create_dir_all(root.join(d)).unwrap();
        }
        let config = HomeConfig::defaults(Some(&root));
        let names: Vec<_> = config
            .courses
            .iter()
            .map(|c| c.path.file_name().unwrap().to_string_lossy().into_owned())
            .collect();
        // `.cache` est caché (point) ; tri naturel.
        assert!(names.contains(&"Thermo".to_string()) && names.contains(&"Élec".to_string()));
        assert!(!names.contains(&".cache".to_string()));
        let path = dir.join("home.json");
        assert!(HomeConfig::load(&path).is_none(), "jamais modifié : calculé");
        config.save(&path).unwrap();
        assert_eq!(HomeConfig::load(&path), Some(config.clone().cleaned()));
    }

    #[test]
    fn nettoyage_et_couleurs() {
        let raw = HomeConfig {
            places: vec![HomeItem {
                path: PathBuf::from("relatif"),
                ..HomeItem::default()
            }],
            courses: vec![
                HomeItem {
                    path: PathBuf::from(r"C:\Cours\A"),
                    label: Some("  ".into()),
                    color: Some("rouge".into()),
                },
                HomeItem {
                    path: PathBuf::from(r"C:\Cours\B"),
                    label: Some(" Électronique ".into()),
                    color: Some("#00ff00".into()),
                },
            ],
            courses_title: " ".into(),
            downloads: false,
        }
        .cleaned();
        assert!(raw.places.is_empty(), "chemin relatif retiré");
        assert_eq!(raw.courses[0].label, None);
        assert_eq!(raw.courses[0].color, None, "couleur invalide retirée");
        assert_eq!(raw.courses[1].label.as_deref(), Some("Électronique"));
        assert_eq!(raw.courses_title, "Mes cours");
        let v = view(&raw, true, Vec::new());
        assert_eq!(v.courses[0].name, "A");
        assert_eq!(v.courses[0].color, PALETTE[0]);
        assert!(!v.courses[0].custom_color);
        assert_eq!(v.courses[1].color, "#00ff00");
        assert_eq!(v.courses[1].name, "Électronique");
    }

    #[test]
    fn carte_telechargements_par_defaut() {
        // Un `home.json` d'avant le jalon 22 n'a pas le champ : la carte est montrée.
        let dir = scratch("telechargements");
        let path = dir.join("home.json");
        fs::write(&path, r#"{"places":[],"courses":[],"coursesTitle":"Mes cours"}"#).unwrap();
        let config = HomeConfig::load(&path).unwrap();
        assert!(config.downloads);
        assert!(view(&config, true, Vec::new()).show_downloads);
        let hidden = HomeConfig {
            downloads: false,
            ..config
        };
        hidden.save(&path).unwrap();
        assert!(!HomeConfig::load(&path).unwrap().downloads);
    }

    #[test]
    fn carte_d_un_dossier() {
        let dir = scratch("carte");
        fs::write(dir.join("a.pdf"), "x").unwrap();
        fs::create_dir_all(dir.join("TD")).unwrap();
        fs::write(dir.join("TD").join("b.md"), "x").unwrap();
        let c = card(&dir, 4);
        assert_eq!(c.files, 2);
        assert_eq!(c.recent.len(), 2);
        assert!(c.error.is_none());
        assert!(card(&dir.join("absent"), 4).error.is_some());
    }
}
