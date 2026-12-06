//! Réglages de l'application, dans `<dossier de données>/settings.json`.
//!
//! Le dossier de données est `%LOCALAPPDATA%\IndexFiles` (celui du CLI : les
//! deux partagent le même index), ou celui de la variable
//! `INDEXFILES_DATA_DIR`, pour les essais : ne jamais toucher à l'index réel
//! de l'utilisateur pendant le développement.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

/// Variable d'environnement qui remplace le dossier de données.
pub const DATA_DIR_VAR: &str = "INDEXFILES_DATA_DIR";

/// Raccourci par défaut. Pas de Ctrl+Alt : sur un clavier français, c'est
/// AltGr, qui sert à taper `@`, `#`, `{`…
pub const DEFAULT_SHORTCUT: &str = "Alt+Shift+Space";

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Settings {
    /// Les dossiers indexés (jalon 18 : plusieurs, jamais l'un dans l'autre),
    /// dans un seul index.
    pub roots: Vec<PathBuf>,
    /// Jalons 6 à 17 : le seul dossier indexé. Lu dans un ancien fichier, puis
    /// versé dans `roots` ([`Settings::load`]) ; jamais réécrit.
    #[serde(skip_serializing)]
    pub root: Option<PathBuf>,
    /// OCR des images et des PDF scannés (désactivé par défaut).
    pub ocr: bool,
    /// `tesseract.exe`, s'il n'est pas trouvé tout seul.
    pub tesseract: Option<PathBuf>,
    /// Motifs d'exclusion, en plus de ceux par défaut (`node_modules`…).
    pub excludes: Vec<String>,
    /// Raccourci global qui ouvre la fenêtre.
    pub shortcut: String,
    /// Lancement au démarrage de Windows.
    pub autostart: bool,
    /// Aperçus de l'explorateur (jalon 14).
    pub previews: Previews,
    /// Jalon 25 : rouvrir les onglets de la dernière fois. Sinon (par
    /// défaut), l'explorateur s'ouvre sur l'accueil seul.
    pub restore_tabs: bool,
}

/// Les aperçus de l'explorateur (jalon 14).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Previews {
    /// Vignettes de tous les fichiers (demandées à Windows).
    pub thumbnails: bool,
    /// Aperçu en grand : pages des PDF, images, texte.
    pub full: bool,
}

impl Default for Previews {
    fn default() -> Self {
        Previews {
            thumbnails: true,
            full: true,
        }
    }
}

impl Default for Settings {
    fn default() -> Self {
        Settings {
            roots: Vec::new(),
            root: None,
            ocr: false,
            tesseract: None,
            excludes: Vec::new(),
            shortcut: DEFAULT_SHORTCUT.to_string(),
            autostart: false,
            previews: Previews::default(),
            restore_tabs: false,
        }
    }
}

/// Où l'application range ses fichiers.
#[derive(Debug, Clone)]
pub struct Paths {
    pub data: PathBuf,
}

impl Paths {
    /// `INDEXFILES_DATA_DIR`, sinon `%LOCALAPPDATA%\IndexFiles`.
    pub fn from_env() -> Paths {
        let data = std::env::var_os(DATA_DIR_VAR)
            .map(PathBuf::from)
            .unwrap_or_else(indexfiles_core::store::location::default_data_dir);
        Paths { data }
    }

    /// `<données>\index`, ou l'emplacement où l'index a été déplacé (jalon
    /// 18, `<données>\emplacement-index.txt`, lu aussi par le CLI).
    pub fn index(&self) -> PathBuf {
        indexfiles_core::store::location::index_dir_in(&self.data)
    }

    pub fn settings(&self) -> PathBuf {
        self.data.join("settings.json")
    }

    /// L'accueil de l'explorateur, modifié par l'utilisateur (jalon 14).
    pub fn home(&self) -> PathBuf {
        self.data.join("home.json")
    }

    /// Le cache des vignettes sur le disque (jalon 15).
    pub fn thumbs(&self) -> PathBuf {
        self.data.join("vignettes")
    }

    /// Les favoris de l'explorateur (jalon 25).
    pub fn favorites(&self) -> PathBuf {
        self.data.join("favoris.json")
    }

    /// Position et taille de l'explorateur (jalon 18).
    pub fn window_place(&self) -> PathBuf {
        self.data.join("fenetre.json")
    }
}

impl Settings {
    /// Lit les réglages. Un fichier absent donne les réglages par défaut ; un
    /// fichier abîmé aussi, avec la raison (il sera réécrit au prochain
    /// enregistrement, après avoir été gardé sous `settings.json.bak`).
    pub fn load(path: &Path) -> (Settings, Option<String>) {
        match fs::read(path) {
            // Un fichier retouché au Bloc-notes peut commencer par un BOM UTF-8.
            Ok(bytes) => match serde_json::from_slice::<Settings>(
                bytes.strip_prefix(b"\xEF\xBB\xBF").unwrap_or(&bytes),
            ) {
                Ok(settings) => (settings.normalized(), None),
                Err(e) => {
                    let _ = fs::copy(path, path.with_extension("json.bak"));
                    (
                        Settings::default(),
                        Some(format!("réglages illisibles ({e}) : valeurs par défaut")),
                    )
                }
            },
            Err(e) if e.kind() == io::ErrorKind::NotFound => (Settings::default(), None),
            Err(e) => (Settings::default(), Some(format!("réglages illisibles ({e})"))),
        }
    }

    /// Enregistre, de façon atomique (fichier temporaire puis renommage).
    pub fn save(&self, path: &Path) -> io::Result<()> {
        if let Some(dir) = path.parent() {
            fs::create_dir_all(dir)?;
        }
        let json = serde_json::to_vec_pretty(self).map_err(io::Error::other)?;
        let tmp = path.with_extension("json.tmp");
        fs::write(&tmp, json)?;
        fs::rename(&tmp, path)
    }

    /// Valeurs vides remplacées par les valeurs par défaut.
    pub fn normalized(mut self) -> Settings {
        // Un ancien fichier (jalon 17) : son dossier devient le premier.
        if let Some(root) = self.root.take()
            && !self.roots.contains(&root)
        {
            self.roots.insert(0, root);
        }
        self.roots.retain(|r| !r.as_os_str().is_empty());
        if self.shortcut.trim().is_empty() {
            self.shortcut = DEFAULT_SHORTCUT.to_string();
        }
        self.excludes.retain(|e| !e.trim().is_empty());
        self
    }

    /// Vrai si passer de `self` à `other` demande de rouvrir l'index (et donc,
    /// pour une autre option OCR, de le reconstruire ; un dossier ajouté ou
    /// retiré ne reconstruit rien, jalon 18).
    pub fn index_changes(&self, other: &Settings) -> bool {
        self.roots != other.roots
            || self.ocr != other.ocr
            || self.tesseract != other.tesseract
            || self.excludes != other.excludes
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scratch(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join("indexfiles-app-tests").join(name);
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn absent_donne_les_valeurs_par_defaut() {
        let dir = scratch("absent");
        let (s, warning) = Settings::load(&dir.join("settings.json"));
        assert_eq!(s, Settings::default());
        assert!(warning.is_none());
        assert_eq!(s.shortcut, DEFAULT_SHORTCUT);
        assert!(!s.ocr && !s.autostart);
        // Jalon 25 : l'explorateur s'ouvre sur l'accueil seul.
        assert!(!s.restore_tabs);
        // Jalon 14 : sans les aperçus (ancien fichier), ils sont activés ;
        // un champ manquant prend sa valeur par défaut.
        assert_eq!(s.previews, Previews::default());
        let path = dir.join("settings.json");
        fs::write(&path, r#"{"previews": {"thumbnails": false}}"#).unwrap();
        let (s, _) = Settings::load(&path);
        assert!(!s.previews.thumbnails && s.previews.full);
    }

    #[test]
    fn aller_retour_et_champs_manquants() {
        let dir = scratch("aller-retour");
        let path = dir.join("settings.json");
        let s = Settings {
            roots: vec![PathBuf::from(r"D:\Cours"), PathBuf::from(r"C:\Projets")],
            ocr: true,
            excludes: vec!["*.log".into()],
            ..Settings::default()
        };
        s.save(&path).unwrap();
        assert_eq!(Settings::load(&path).0, s);
        // Un fichier d'une version précédente, sans certains champs.
        fs::write(&path, r#"{"root": "D:\\Cours", "shortcut": ""}"#).unwrap();
        let (s, warning) = Settings::load(&path);
        assert!(warning.is_none());
        assert_eq!(s.shortcut, DEFAULT_SHORTCUT);
        // Jalon 18 : l'ancien dossier unique devient la liste, et n'est plus écrit.
        assert_eq!(s.roots, vec![PathBuf::from(r"D:\Cours")]);
        assert_eq!(s.root, None);
        s.save(&path).unwrap();
        let written = fs::read_to_string(&path).unwrap();
        assert!(
            written.contains("\"roots\"") && !written.contains("\"root\""),
            "{written}"
        );
        assert_eq!(Settings::load(&path).0, s);
    }

    /// Le fichier tel que l'écrivait le jalon 17 (tous les champs).
    #[test]
    fn reglages_du_jalon_17() {
        let dir = scratch("jalon17");
        let path = dir.join("settings.json");
        fs::write(
            &path,
            r#"{
  "root": "D:\\Cours",
  "ocr": false,
  "tesseract": null,
  "excludes": ["brouillons"],
  "shortcut": "Alt+Shift+Space",
  "autostart": true,
  "previews": { "thumbnails": true, "full": false }
}"#,
        )
        .unwrap();
        let (s, warning) = Settings::load(&path);
        assert!(warning.is_none(), "{warning:?}");
        assert_eq!(s.roots, vec![PathBuf::from(r"D:\Cours")]);
        assert_eq!(s.excludes, vec!["brouillons".to_string()]);
        assert!(s.autostart && !s.previews.full);
    }

    #[test]
    fn bom_utf8_accepte() {
        let dir = scratch("bom");
        let path = dir.join("settings.json");
        fs::write(&path, b"\xEF\xBB\xBF{ \"ocr\": true }\r\n").unwrap();
        let (s, warning) = Settings::load(&path);
        assert!(warning.is_none(), "{warning:?}");
        assert!(s.ocr);
    }

    #[test]
    fn fichier_abime_garde_en_bak() {
        let dir = scratch("abime");
        let path = dir.join("settings.json");
        fs::write(&path, b"{ pas du json").unwrap();
        let (s, warning) = Settings::load(&path);
        assert_eq!(s, Settings::default());
        assert!(warning.unwrap().contains("illisibles"));
        assert_eq!(fs::read(dir.join("settings.json.bak")).unwrap(), b"{ pas du json");
    }

    #[test]
    fn ce_qui_rouvre_l_index() {
        let a = Settings::default();
        let mut b = a.clone();
        b.shortcut = "Alt+Space".into();
        b.autostart = true;
        assert!(
            !a.index_changes(&b),
            "raccourci et démarrage : pas d'effet sur l'index"
        );
        b.ocr = true;
        assert!(a.index_changes(&b));
    }
}
