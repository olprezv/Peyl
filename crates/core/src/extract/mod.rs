//! Extraction : du fichier au texte découpé en unités (pages, lignes,
//! paragraphes, diapositives).
//!
//! L'extraction ne sait rien de l'index. Elle renvoie un seul `String` et la
//! liste des débuts d'unité, ce qui évite une allocation par ligne.
//!
//! | Format | Module | Unité |
//! |---|---|---|
//! | texte, Markdown, code | `text` | ligne |
//! | PDF (scanné : OCR) | `pdf` | page |
//! | DOCX | `office` (`zip` + `xml`) | paragraphe |
//! | PPTX | `office` (`zip` + `xml`) | diapositive |
//! | images | `ocr` (Tesseract) | ligne |

pub mod chart;
pub mod color;
pub mod document;
pub mod numfmt;
pub mod ocr;
pub mod office;
pub mod pdf;
pub mod text;
pub mod xml;
pub mod zip;

/// La version du code d'extraction, notée dans le `MANIFEST` (jalon 19). À
/// augmenter dès qu'un fichier inchangé donnerait un autre texte : l'index est
/// alors reconstruit (voir `store::Rebuild::ExtractionChanged`).
///
/// - 1 (jalon 19) : en-têtes et pieds de page des DOCX, texte des images des
///   DOCX et PPTX (avec l'OCR), pages et images à l'envers retournées.
/// - 2 (jalon 20) : avec l'OCR, pages de PDF dont l'image n'est pas décodable
///   ici (CCITT, JBIG2…) rendues par Windows, puis lues.
pub const VERSION: u32 = 2;

use std::fmt;
use std::io::Read;
use std::path::Path;

use crate::index::FileStamp;
use crate::location::UnitKind;
use ocr::{CacheKey, Ocr};

/// Taille maximale d'un fichier lu, par défaut (50 Mo).
pub const DEFAULT_MAX_FILE_BYTES: u64 = 50 * 1024 * 1024;

/// Le texte d'un document, découpé en unités.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Extracted {
    pub kind: UnitKind,
    pub text: String,
    /// Décalage en octets du début de chaque unité dans `text`, croissant.
    unit_starts: Vec<usize>,
    /// Pages qui semblent scannées (sans texte, avec une image) et qui n'ont
    /// pas été lues par l'OCR, parce qu'il est désactivé.
    pub pages_needing_ocr: u32,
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
            pages_needing_ocr: 0,
        }
    }

    /// Les unités, dans l'ordre.
    pub fn units(&self) -> Vec<&str> {
        self.unit_ranges().into_iter().map(|r| &self.text[r]).collect()
    }

    /// Les unités, comme intervalles d'octets de `text`.
    pub fn unit_ranges(&self) -> Vec<std::ops::Range<usize>> {
        let ends = self.unit_starts.iter().skip(1).copied().chain([self.text.len()]);
        self.unit_starts
            .iter()
            .zip(ends)
            .map(|(&start, end)| start..end)
            .collect()
    }
}

/// Les formats reconnus.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FileKind {
    Text,
    Pdf,
    Docx,
    Pptx,
    /// Lue seulement si l'OCR est activé.
    Image,
}

/// Extensions lues comme du texte : notes, Markdown, code, données.
const TEXT_EXTENSIONS: &[&str] = &[
    "txt", "md", "markdown", "rst", "tex", "csv", "log", "ini", "cfg", "conf", "toml", "yaml", "yml", "json",
    "xml", "html", "htm", "css", "scss", "rs", "py", "c", "h", "cpp", "hpp", "cc", "java", "kt", "js", "jsx",
    "ts", "tsx", "vue", "go", "cs", "swift", "rb", "php", "sh", "ps1", "bat", "sql", "m", "r", "jl", "lua",
    "hs", "ml", "asm", "vhd", "vhdl", "v", "sv",
];

/// Images passées à l'OCR (formats lus par Tesseract).
pub(crate) const IMAGE_EXTENSIONS: &[&str] =
    &["png", "jpg", "jpeg", "jfif", "tif", "tiff", "bmp", "webp", "gif"];

/// Le format d'un fichier, d'après son extension.
pub fn file_kind(path: &Path) -> Option<FileKind> {
    let ext = path.extension()?.to_str()?.to_ascii_lowercase();
    match ext.as_str() {
        "pdf" => Some(FileKind::Pdf),
        "docx" | "docm" => Some(FileKind::Docx),
        "pptx" | "pptm" => Some(FileKind::Pptx),
        e if IMAGE_EXTENSIONS.contains(&e) => Some(FileKind::Image),
        e if TEXT_EXTENSIONS.contains(&e) => Some(FileKind::Text),
        _ => None,
    }
}

#[derive(Debug)]
pub enum ExtractError {
    Unsupported,
    TooLarge {
        size: u64,
        max: u64,
    },
    Binary,
    Io(std::io::Error),
    Pdf(String),
    /// DOCX ou PPTX illisible (archive ou contenu).
    Office(String),
    Ocr(ocr::OcrError),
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
            ExtractError::Office(e) => write!(f, "document Office illisible : {e}"),
            ExtractError::Ocr(e) => write!(f, "{e}"),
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

/// Comment extraire.
#[derive(Clone, Copy)]
pub struct ExtractOptions<'a> {
    pub max_bytes: u64,
    /// OCR des images et des pages scannées ; `None` : désactivé.
    pub ocr: Option<&'a Ocr>,
}

impl Default for ExtractOptions<'_> {
    fn default() -> Self {
        ExtractOptions {
            max_bytes: DEFAULT_MAX_FILE_BYTES,
            ocr: None,
        }
    }
}

/// Lit et extrait un fichier, en refusant ceux qui dépassent `max_bytes`.
pub fn extract_file(path: &Path, options: &ExtractOptions<'_>) -> Result<Extracted, ExtractError> {
    let max_bytes = options.max_bytes;
    let kind = file_kind(path).ok_or(ExtractError::Unsupported)?;
    if kind == FileKind::Image && options.ocr.is_none() {
        return Err(ExtractError::Unsupported);
    }
    let file = std::fs::File::open(path)?;
    let metadata = file.metadata()?;
    let size = metadata.len();
    let stamp = FileStamp::from_metadata(&metadata);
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
        FileKind::Pdf => {
            let ocr = options.ocr.map(|ocr| pdf::PdfOcr { ocr, path, stamp });
            pdf::extract(&bytes, ocr.as_ref())
        }
        FileKind::Docx | FileKind::Pptx => {
            let ocr = options.ocr.map(|ocr| office::OfficeOcr { ocr, path, stamp });
            if kind == FileKind::Docx {
                office::extract_docx_with(&bytes, ocr.as_ref())
            } else {
                office::extract_pptx_with(&bytes, ocr.as_ref())
            }
        }
        FileKind::Image => {
            let ocr = options.ocr.ok_or(ExtractError::Unsupported)?;
            let extension = path
                .extension()
                .and_then(|e| e.to_str())
                .unwrap_or("png")
                .to_ascii_lowercase();
            let text = ocr
                .recognize(&bytes, &extension, &CacheKey::new(path, stamp, None))
                .map_err(ExtractError::Ocr)?;
            // Le texte reconnu, une unité par ligne, comme un fichier texte.
            Ok(text::from_string(text))
        }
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
        assert_eq!(file_kind(Path::new("photo.JPG")), Some(FileKind::Image));
        assert_eq!(file_kind(Path::new("cours.docx")), Some(FileKind::Docx));
        assert_eq!(file_kind(Path::new("td.pptx")), Some(FileKind::Pptx));
        assert_eq!(file_kind(Path::new("vieux.doc")), None);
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
