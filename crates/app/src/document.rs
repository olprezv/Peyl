//! L'aperçu Office maison (jalon 16), sans Tauri : le document structuré de
//! `indexfiles_core::extract::document`, mis en forme pour l'interface. Les
//! images du document sont gardées en mémoire par [`MediaFiles`] et servies
//! par le protocole `ifmedia`.

use std::path::Path;

use indexfiles_core::extract::document::{self, Block, Kind};
use serde::Serialize;

use crate::media::MediaFiles;

/// On ne lit pas un document plus gros (il est chargé en mémoire).
const MAX_FILE: u64 = 64 << 20;

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RunView {
    pub text: String,
    pub bold: bool,
    pub italic: bool,
    pub underline: bool,
}

#[derive(Debug, Clone, Serialize)]
#[serde(tag = "type", rename_all = "camelCase")]
pub enum BlockView {
    Heading {
        level: u8,
        runs: Vec<RunView>,
    },
    Paragraph {
        runs: Vec<RunView>,
        bullet: Option<u8>,
    },
    Table {
        rows: Vec<Vec<String>>,
    },
    /// `url` : `None` si l'image n'a pas pu être gardée.
    Image {
        url: Option<String>,
    },
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SectionView {
    pub title: Option<String>,
    pub blocks: Vec<BlockView>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DocumentView {
    pub path: String,
    /// `word`, `slides` ou `sheets`.
    pub kind: &'static str,
    pub sections: Vec<SectionView>,
    pub skipped_images: usize,
    pub truncated: bool,
}

pub fn view(path: &Path, media: &MediaFiles) -> Result<DocumentView, String> {
    let kind = path
        .extension()
        .and_then(|e| e.to_str())
        .and_then(document::kind_of)
        .ok_or("pas un document Office")?;
    if indexfiles_core::icons::cloud_only(path) {
        return Err("document resté dans le nuage : il serait téléchargé".into());
    }
    let meta = std::fs::metadata(path).map_err(|e| e.to_string())?;
    if meta.len() > MAX_FILE {
        return Err("document trop gros pour l'aperçu".into());
    }
    let bytes = std::fs::read(path).map_err(|e| e.to_string())?;
    let doc = document::read(kind, &bytes).map_err(|e| e.to_string())?;
    let mut urls: Vec<Option<String>> = Vec::with_capacity(doc.images.len());
    for image in doc.images {
        urls.push(media.put_blob(image.mime, image.bytes));
    }
    let runs = |runs: Vec<document::Run>| {
        runs.into_iter()
            .map(|r| RunView {
                text: r.text,
                bold: r.bold,
                italic: r.italic,
                underline: r.underline,
            })
            .collect::<Vec<_>>()
    };
    let sections = doc
        .sections
        .into_iter()
        .map(|s| SectionView {
            title: s.title,
            blocks: s
                .blocks
                .into_iter()
                .map(|b| match b {
                    Block::Heading { level, runs: r } => BlockView::Heading { level, runs: runs(r) },
                    Block::Paragraph { runs: r, bullet, .. } => BlockView::Paragraph {
                        runs: runs(r),
                        bullet,
                    },
                    Block::Table { rows } => BlockView::Table { rows },
                    Block::Image { index } => BlockView::Image {
                        url: urls.get(index).cloned().flatten(),
                    },
                })
                .collect(),
        })
        .collect();
    Ok(DocumentView {
        path: path.display().to_string(),
        kind: match kind {
            Kind::Word => "word",
            Kind::Slides => "slides",
            Kind::Sheets => "sheets",
        },
        sections,
        skipped_images: doc.skipped_images,
        truncated: doc.truncated,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fixtures_office() {
        let root = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures/office");
        let media = MediaFiles::new();
        let docx = view(&root.join("cours_integrales.docx"), &media).unwrap();
        assert_eq!(docx.kind, "word");
        assert!(!docx.sections[0].blocks.is_empty());
        let json = serde_json::to_string(&docx).unwrap();
        assert!(json.contains(r#""type":"#), "blocs étiquetés pour l'interface");
        let pptx = view(&root.join("td_series.pptx"), &media).unwrap();
        assert_eq!(pptx.kind, "slides");
        assert!(view(&root.join("absent.docx"), &media).is_err());
    }

    #[test]
    fn images_servies_par_blob() {
        let media = MediaFiles::new();
        let url = media.put_blob("image/png", vec![1, 2, 3]).unwrap();
        let path = url.trim_start_matches(crate::media::MEDIA_ORIGIN);
        let (mime, bytes) = media.blob(path).unwrap();
        assert_eq!((mime, bytes.as_slice()), ("image/png", &[1u8, 2, 3][..]));
        assert!(media.blob("/b000000000000000").is_none());
        assert!(media.path(path).is_none(), "un blob n'est pas un fichier");
    }
}
