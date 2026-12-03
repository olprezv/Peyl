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

// ---------------------------------------------------------------------------
// Jalon 14 : les vignettes de Windows
// ---------------------------------------------------------------------------

/// Une vignette encodée en PNG.
#[derive(Debug, Clone)]
pub struct FileThumbnail {
    pub png: Vec<u8>,
    pub width: u32,
    pub height: u32,
    /// Vraie vignette (le contenu du fichier) ; sinon, une grande icône.
    pub real: bool,
}

/// La vignette de `path` (dans un carré de `size` pixels au plus), telle que
/// l'Explorateur de Windows la montre : n'importe quel type de fichier pour
/// lequel un module de vignettes est installé (PDF, Office, images, vidéos,
/// 3D…), sinon sa grande icône. `None` : fichier disparu ou illisible.
#[cfg(windows)]
pub fn thumbnail(path: &Path, size: u32) -> Option<FileThumbnail> {
    // Le shell refuse les chemins non canoniques (`..`, barres obliques) : on
    // passe le chemin absolu, sans le préfixe `\?` de `canonicalize`.
    let path = shell_path(path)?;
    // Un PDF : sa première page, dessinée par le moteur PDF de Windows
    // (Windows n'a pas de module de vignettes PDF par défaut).
    // (Jamais pour un fichier dans le nuage : le lire le téléchargerait.)
    let is_pdf = path.extension().is_some_and(|e| e.eq_ignore_ascii_case("pdf"));
    if is_pdf
        && !crate::watch::win32::cloud_placeholder(&path)
        && let Some(page) = pdf_page(&path, 0, size)
    {
        return Some(FileThumbnail {
            png: page.png,
            width: page.width,
            height: page.height,
            real: true,
        });
    }
    let shell = crate::watch::win32::shell_thumbnail(&path, size)?;
    Some(FileThumbnail {
        png: crate::png::encode_rgba(shell.width, shell.height, &shell.rgba)?,
        width: shell.width,
        height: shell.height,
        real: shell.real,
    })
}

/// Une page de PDF rendue en PNG.
#[derive(Debug, Clone)]
pub struct PdfPage {
    pub png: Vec<u8>,
    pub width: u32,
    pub height: u32,
    pub page_count: u32,
}

/// La page `page` (à partir de 0) d'un PDF, dans un carré de `size` pixels
/// au plus, rendue par le moteur PDF de Windows. `None` : PDF illisible,
/// protégé par un mot de passe, ou page absente.
#[cfg(windows)]
pub fn pdf_page(path: &Path, page: u32, size: u32) -> Option<PdfPage> {
    let path = shell_path(path)?;
    if crate::watch::win32::cloud_placeholder(&path) {
        return None;
    }
    let render = crate::watch::win32::pdf_page(&path, page, size)?;
    let (width, height) = png_size(&render.png)?;
    Some(PdfPage {
        png: render.png,
        width,
        height,
        page_count: render.page_count,
    })
}

#[cfg(not(windows))]
pub fn pdf_page(_path: &Path, _page: u32, _size: u32) -> Option<PdfPage> {
    None
}

/// Une page de PDF rendue en PNG pour l'OCR (jalon 20), grand côté `size`
/// pixels (borné par `win32::MAX_OCR_RENDER`). Jamais pour un fichier resté
/// dans le nuage (il serait téléchargé).
#[cfg(windows)]
pub fn pdf_page_for_ocr(path: &Path, page: u32, size: u32) -> Option<Vec<u8>> {
    let path = shell_path(path)?;
    if crate::watch::win32::cloud_placeholder(&path) {
        return None;
    }
    Some(crate::watch::win32::pdf_page_for_ocr(&path, page, size)?.png)
}

#[cfg(not(windows))]
pub fn pdf_page_for_ocr(_path: &Path, _page: u32, _size: u32) -> Option<Vec<u8>> {
    None
}

/// Largeur et hauteur lues dans l'en-tête `IHDR` d'un PNG.
#[cfg(windows)]
fn png_size(png: &[u8]) -> Option<(u32, u32)> {
    if png.len() < 24 || &png[12..16] != b"IHDR" {
        return None;
    }
    let read = |at: usize| u32::from_be_bytes([png[at], png[at + 1], png[at + 2], png[at + 3]]);
    Some((read(16), read(20)))
}

/// Le chemin absolu et canonique, tel que le shell l'attend : `C:\a\b`, ou
/// `\\serveur\partage\b` (le préfixe verbatim `\\?\` est retiré).
#[cfg(windows)]
fn shell_path(path: &Path) -> Option<PathBuf> {
    let canonical = std::fs::canonicalize(path).ok()?;
    let text = canonical.to_str()?;
    Some(PathBuf::from(if let Some(unc) = text.strip_prefix(r"\\?\UNC\") {
        format!(r"\\{unc}")
    } else {
        text.strip_prefix(r"\\?\").unwrap_or(text).to_string()
    }))
}

#[cfg(not(windows))]
pub fn thumbnail(_path: &Path, _size: u32) -> Option<FileThumbnail> {
    None
}

#[cfg(all(test, windows))]
mod thumbnail_tests {
    use super::*;

    fn fixture(rel: &str) -> PathBuf {
        PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../../tests/fixtures")
            .join(rel)
    }

    #[test]
    fn vignette_d_un_fichier_et_d_un_dossier() {
        // Un fichier texte n'a souvent pas de vraie vignette : la grande icône
        // la remplace. Dans les deux cas, une image PNG carrée au plus.
        let txt = std::fs::read_dir(fixture("corpus/notes"))
            .unwrap()
            .filter_map(|e| e.ok().map(|e| e.path()))
            .find(|p| p.extension().is_some_and(|e| e == "txt"))
            .expect("un .txt dans les fixtures");
        let t = thumbnail(&txt, 96).expect("vignette ou icône d'un .txt");
        assert!(t.png.starts_with(b"\x89PNG"));
        assert!(t.width <= 192 && t.height <= 192, "{}×{}", t.width, t.height);
        assert!(thumbnail(&fixture("corpus"), 96).is_some(), "dossier");
        assert!(thumbnail(Path::new(r"C:\nexiste\pas.pdf"), 96).is_none());
    }
}

/// Écrit les vignettes des fichiers d'un dossier en PNG dans
/// `target/vignettes`, pour les regarder :
/// `cargo test -p indexfiles-core ecrire_vignettes -- --ignored --nocapture`
/// (dossier : variable `VIGNETTES`, sinon `tests/fixtures/office`).
#[cfg(all(test, windows))]
#[test]
#[ignore]
fn ecrire_vignettes() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..");
    let source =
        std::env::var_os("VIGNETTES").map_or_else(|| root.join("tests/fixtures/office"), PathBuf::from);
    let out = root.join("target/vignettes");
    std::fs::create_dir_all(&out).unwrap();
    for entry in std::fs::read_dir(&source).unwrap().flatten() {
        let path = entry.path();
        let started = std::time::Instant::now();
        match thumbnail(&path, 256) {
            Some(t) => {
                let name = format!("{}.png", path.file_name().unwrap().to_string_lossy());
                std::fs::write(out.join(&name), &t.png).unwrap();
                println!(
                    "{name} : {}×{}, {} Ko, {}, {} ms",
                    t.width,
                    t.height,
                    t.png.len() / 1024,
                    if t.real { "vignette" } else { "icône" },
                    started.elapsed().as_millis()
                );
            }
            None => println!("{} : rien", path.display()),
        }
    }
}

/// Vrai si `path` est un fichier « dans le nuage » (OneDrive…) dont le contenu
/// n'est pas sur le disque : le lire le téléchargerait (jalon 16, pour ne pas
/// le servir à l'aperçu).
#[cfg(windows)]
pub fn cloud_only(path: &Path) -> bool {
    crate::watch::win32::cloud_placeholder(path)
}

#[cfg(not(windows))]
pub fn cloud_only(_path: &Path) -> bool {
    false
}
