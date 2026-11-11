//! Extraction : du fichier au texte découpé en unités (pages ou lignes).
//!
//! L'extraction ne sait rien de l'index. Elle renvoie un seul `String` et la
//! liste des débuts d'unité, ce qui évite une allocation par ligne.

pub mod pdf;
pub mod text;

use std::fmt;
use std::io::Read;
use std::path::Path;

use crate::location::UnitKind;

/// Taille maximale d'un fichier lu, par défaut (50 Mo).
pub const DEFAULT_MAX_FILE_BYTES: u64 = 50 * 1024 * 1024;

/// Le texte d'un document, découpé en unités.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Extracted {
    pub kind: UnitKind,
    pub text: String,
    /// Décalage en octets du début de chaque unité dans `text`, croissant.
    unit_starts: Vec<usize>,
}

impl Extracted {
    /// `unit_starts` doit être croissant, commencer par 0 s'il n'est pas vide,
    /// et ne contenir que des frontières de caractère de `text`.
    pub fn new(kind: UnitKind, text: String, unit_starts: Vec<usize>) -> Self {
        debug_assert!(unit_starts.windows(2).all(|w| w[0] <= w[1]));
        debug_assert!(unit_starts.iter().all(|&i| text.is_char_boundary(i)));
        Extracted {
            kind,
            text,
            unit_starts,
        }
    }

    /// Les unités, dans l'ordre.
    pub fn units(&self) -> Vec<&str> {
        let ends = self.unit_starts.iter().skip(1).copied().chain([self.text.len()]);
        self.unit_starts
            .iter()
            .zip(ends)
            .map(|(&start, end)| &self.text[start..end])
            .collect()
    }
}

/// Les formats reconnus.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FileKind {
    Text,
    Pdf,
}

/// Extensions lues comme du texte : notes, Markdown, code, données.
const TEXT_EXTENSIONS: &[&str] = &[
    "txt", "md", "markdown", "rst", "tex", "csv", "log", "ini", "cfg", "conf", "toml", "yaml", "yml", "json",
    "xml", "html", "htm", "css", "scss", "rs", "py", "c", "h", "cpp", "hpp", "cc", "java", "kt", "js", "jsx",
    "ts", "tsx", "vue", "go", "cs", "swift", "rb", "php", "sh", "ps1", "bat", "sql", "m", "r", "jl", "lua",
    "hs", "ml", "asm", "vhd", "vhdl", "v", "sv",
];

/// Le format d'un fichier, d'après son extension.
pub fn file_kind(path: &Path) -> Option<FileKind> {
    let ext = path.extension()?.to_str()?.to_ascii_lowercase();
    if ext == "pdf" {
        Some(FileKind::Pdf)
    } else if TEXT_EXTENSIONS.contains(&ext.as_str()) {
        Some(FileKind::Text)
    } else {
        None
    }
}

#[derive(Debug)]
pub enum ExtractError {
    Unsupported,
    TooLarge { size: u64, max: u64 },
    Binary,
    Io(std::io::Error),
    Pdf(String),
}

impl fmt::Display for ExtractError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            ExtractError::Unsupported => write!(f, "format non pris en charge"),
            ExtractError::TooLarge { size, max } => {
                write!(
                    f,
                    "fichier trop gros ({}, maximum {})",
                    human_size(*size),
                    human_size(*max)
                )
            }
            ExtractError::Binary => write!(f, "contenu binaire"),
            ExtractError::Io(e) => write!(f, "lecture impossible : {e}"),
            ExtractError::Pdf(e) => write!(f, "PDF illisible : {e}"),
        }
    }
}

/// Taille lisible : « 40 Ko », « 50 Mo ».
fn human_size(bytes: u64) -> String {
    if bytes >= 1 << 20 {
        format!("{} Mo", bytes >> 20)
    } else {
        format!("{} Ko", bytes.div_ceil(1024))
    }
}

impl std::error::Error for ExtractError {}

impl From<std::io::Error> for ExtractError {
    fn from(e: std::io::Error) -> Self {
        ExtractError::Io(e)
    }
}

/// Lit et extrait un fichier, en refusant ceux qui dépassent `max_bytes`.
pub fn extract_file(path: &Path, max_bytes: u64) -> Result<Extracted, ExtractError> {
    let kind = file_kind(path).ok_or(ExtractError::Unsupported)?;
    let file = std::fs::File::open(path)?;
    let size = file.metadata()?.len();
    if size > max_bytes {
        return Err(ExtractError::TooLarge { size, max: max_bytes });
    }
    // `take` borne la lecture même si le fichier grossit entre-temps.
    let mut bytes = Vec::with_capacity(size as usize);
    file.take(max_bytes + 1).read_to_end(&mut bytes)?;
    if bytes.len() as u64 > max_bytes {
        return Err(ExtractError::TooLarge {
            size: bytes.len() as u64,
            max: max_bytes,
        });
    }
    match kind {
        FileKind::Text => text::extract(&bytes),
        FileKind::Pdf => pdf::extract(&bytes),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn formats_par_extension() {
        assert_eq!(file_kind(Path::new("cours.PDF")), Some(FileKind::Pdf));
        assert_eq!(file_kind(Path::new("notes.md")), Some(FileKind::Text));
        assert_eq!(file_kind(Path::new("main.rs")), Some(FileKind::Text));
        assert_eq!(file_kind(Path::new("photo.jpg")), None);
        assert_eq!(file_kind(Path::new("Makefile")), None);
    }

    #[test]
    fn unites() {
        let x = Extracted::new(UnitKind::Line, "a\nbc\n".into(), vec![0, 2, 5]);
        assert_eq!(x.units(), vec!["a\n", "bc\n", ""]);
        let empty = Extracted::new(UnitKind::Page, String::new(), vec![]);
        assert!(empty.units().is_empty());
    }
}
