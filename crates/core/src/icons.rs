//! Les icônes de Windows (jalon 11) : celles que montre l'Explorateur, et le
//! nom du type dans la langue du système (« Document Adobe Acrobat »).
//!
//! Une icône est demandée **par extension** (`.pdf` : une fois pour tous les
//! PDF, sans lire le disque), sauf pour les fichiers qui portent leur propre
//! icône (`.exe`, `.lnk`, `.ico`…), demandés par chemin. Les pixels viennent de
//! `SHGetFileInfoW` (FFI dans `watch/win32.rs`) et sont encodés en PNG par
//! [`crate::png`], écrit de zéro.

use std::path::{Path, PathBuf};

/// Ce qui détermine l'icône d'une entrée : la clé du cache de l'appelant.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum IconKey {
    Dir,
    /// Extension en minuscules, sans point (vide : fichier sans extension).
    Ext(String),
    /// Un fichier dont l'icône lui est propre.
    File(PathBuf),
}

/// Extensions dont chaque fichier a sa propre icône.
const OWN_ICON: &[&str] = &["exe", "lnk", "ico", "url", "msi", "scr", "cpl", "appref-ms"];

impl IconKey {
    pub fn of(path: &Path, is_dir: bool) -> IconKey {
        if is_dir {
            return IconKey::Dir;
        }
        let ext = path
            .extension()
            .map(|e| e.to_string_lossy().to_lowercase())
            .unwrap_or_default();
        if OWN_ICON.contains(&ext.as_str()) {
            IconKey::File(path.to_path_buf())
        } else {
            IconKey::Ext(ext)
        }
    }

    /// Texte stable pour l'interface : `dir`, `.pdf`, ou le chemin.
    pub fn as_text(&self) -> String {
        match self {
            IconKey::Dir => "dir".into(),
            IconKey::Ext(ext) => format!(".{ext}"),
            IconKey::File(path) => path.display().to_string(),
        }
    }

    pub fn from_text(text: &str) -> IconKey {
        match text {
            "dir" => IconKey::Dir,
            t if t.starts_with('.') && !t.contains(['\\', '/']) => IconKey::Ext(t[1..].to_lowercase()),
            t => IconKey::File(PathBuf::from(t)),
        }
    }
}

/// Une icône encodée.
#[derive(Debug, Clone)]
pub struct FileIcon {
    pub png: Vec<u8>,
    pub width: u32,
    pub type_name: String,
}

/// L'icône de `key`, ou `None` (fichier disparu, icône illisible).
#[cfg(windows)]
pub fn icon(key: &IconKey) -> Option<FileIcon> {
    use crate::watch::win32;
    let shell = match key {
        IconKey::Dir => win32::shell_icon(Path::new("dossier"), true, true),
        IconKey::Ext(ext) => win32::shell_icon(Path::new(&format!("fichier.{ext}")), true, false),
        IconKey::File(path) => win32::shell_icon(path, false, false),
    }?;
    Some(FileIcon {
        png: crate::png::encode_rgba(shell.width, shell.height, &shell.rgba)?,
        width: shell.width,
        type_name: shell.type_name,
    })
}

#[cfg(not(windows))]
pub fn icon(_key: &IconKey) -> Option<FileIcon> {
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cles() {
        assert_eq!(
            IconKey::of(Path::new(r"C:\a\Cours.PDF"), false),
            IconKey::Ext("pdf".into())
        );
        assert_eq!(IconKey::of(Path::new(r"C:\a\b"), true), IconKey::Dir);
        assert_eq!(IconKey::of(Path::new("sans"), false), IconKey::Ext(String::new()));
        let exe = IconKey::of(Path::new(r"C:\a\app.exe"), false);
        assert_eq!(exe, IconKey::File(PathBuf::from(r"C:\a\app.exe")));
        for key in [
            IconKey::Dir,
            IconKey::Ext("pdf".into()),
            IconKey::Ext(String::new()),
            exe,
        ] {
            assert_eq!(IconKey::from_text(&key.as_text()), key);
        }
    }

    #[cfg(windows)]
    #[test]
    fn icones_de_windows() {
        for key in [
            IconKey::Dir,
            IconKey::Ext("txt".into()),
            IconKey::Ext("zzz-inconnue".into()),
        ] {
            let icon = icon(&key).unwrap_or_else(|| panic!("icône de {key:?}"));
            assert!(icon.png.starts_with(b"\x89PNG"));
            assert!((16..=256).contains(&icon.width));
            assert!(!icon.type_name.is_empty(), "nom de type de {key:?}");
        }
        // Un exécutable : son icône propre, lue dans le fichier.
        let notepad = PathBuf::from(std::env::var("SystemRoot").unwrap()).join(r"System32\notepad.exe");
        if notepad.exists() {
            assert!(icon(&IconKey::File(notepad)).is_some());
        }
        assert!(icon(&IconKey::File(PathBuf::from(r"C:\nexiste\pas.exe"))).is_none());
    }
}

/// Écrit quelques icônes en PNG dans `%TEMP%\indexfiles-icons`, pour les
/// regarder : `cargo test -p indexfiles-core ecrire_icones -- --ignored`.
#[cfg(all(test, windows))]
#[test]
#[ignore]
fn ecrire_icones() {
    let dir = std::env::temp_dir().join("indexfiles-icons");
    std::fs::create_dir_all(&dir).unwrap();
    for (name, key) in [
        ("dossier", IconKey::Dir),
        ("pdf", IconKey::Ext("pdf".into())),
        ("txt", IconKey::Ext("txt".into())),
        ("docx", IconKey::Ext("docx".into())),
        (
            "notepad",
            IconKey::File(PathBuf::from(std::env::var("SystemRoot").unwrap()).join(r"System32\notepad.exe")),
        ),
    ] {
        if let Some(icon) = icon(&key) {
            std::fs::write(dir.join(format!("{name}.png")), &icon.png).unwrap();
            println!("{name} : {} px, « {} »", icon.width, icon.type_name);
        }
    }
}
