//! L'aperçu Office maison (jalon 16), sans Tauri : le document structuré de
//! `indexfiles_core::extract::document`, mis en forme pour l'interface. Les
//! images du document sont gardées en mémoire par [`MediaFiles`] et servies
//! par le protocole `ifmedia`.

use std::path::Path;

use indexfiles_core::extract::chart::{Chart, ChartKind, Grouping};
use indexfiles_core::extract::document::{self, Align, Anchor, Block, Geometry, Kind, SlideLayout};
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
    /// Taille en centièmes de point (diapositives, jalon 19).
    pub size: Option<u32>,
    /// Couleur `0xRRGGBB` (diapositives en couleurs, jalon 20).
    pub color: Option<u32>,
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
        /// `left`, `center`, `right`, `justify` (diapositives, jalon 19).
        align: Option<&'static str>,
        /// Taille par défaut, en centièmes de point (diapositives).
        size: Option<u32>,
    },
    Table {
        rows: Vec<Vec<String>>,
    },
    /// `url` : `None` si l'image n'a pas pu être gardée.
    Image {
        url: Option<String>,
    },
    /// Jalon 20.
    Chart {
        chart: ChartView,
    },
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SectionView {
    pub title: Option<String>,
    pub blocks: Vec<BlockView>,
    /// Diapositives : la place de chaque forme (jalon 19), sinon lecture linéaire.
    pub layout: Option<LayoutView>,
}

/// Un graphique (jalon 20), dessiné par l'interface en SVG.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ChartView {
    /// `bar`, `column`, `line`, `area`, `pie`, `doughnut`.
    pub kind: &'static str,
    /// `clustered`, `stacked`, `percent`.
    pub grouping: &'static str,
    pub title: Option<String>,
    pub categories: Vec<String>,
    pub series: Vec<SeriesView>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SeriesView {
    pub name: String,
    pub values: Vec<Option<f64>>,
    pub color: Option<u32>,
    pub point_colors: Vec<Option<u32>>,
}

fn chart_view(c: &Chart) -> ChartView {
    ChartView {
        kind: match c.kind {
            ChartKind::Bar => "bar",
            ChartKind::Column => "column",
            ChartKind::Line => "line",
            ChartKind::Area => "area",
            ChartKind::Pie => "pie",
            ChartKind::Doughnut => "doughnut",
        },
        grouping: match c.grouping {
            Grouping::Clustered => "clustered",
            Grouping::Stacked => "stacked",
            Grouping::Percent => "percent",
        },
        title: c.title.clone(),
        categories: c.categories.clone(),
        series: c
            .series
            .iter()
            .map(|s| SeriesView {
                name: s.name.clone(),
                values: s.values.clone(),
                color: s.color,
                point_colors: s.point_colors.clone(),
            })
            .collect(),
    }
}

/// Une forme d'une diapo (jalon 19) : place en dix-millièmes de la diapo,
/// blocs `section.blocks[start..end]`.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct FrameView {
    pub x: i32,
    pub y: i32,
    pub w: i32,
    pub h: i32,
    pub start: usize,
    pub end: usize,
    /// La forme porte le titre de la diapo (`section.title`).
    pub title: bool,
    /// Réduction du texte, en cent-millièmes (100 000 : aucune).
    pub font_scale: u32,
    /// `top`, `middle` ou `bottom`.
    pub anchor: &'static str,
    /// Jalon 20 : remplissage, contour (couleur, épaisseur en centièmes de
    /// point), forme (`rect`, `roundRect`, `ellipse`, `other`), couleur du texte.
    pub fill: Option<u32>,
    pub line: Option<LineView>,
    pub geometry: &'static str,
    pub text_color: Option<u32>,
}

#[derive(Debug, Clone, Copy, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LineView {
    pub color: u32,
    /// Épaisseur en centièmes de point.
    pub width: u32,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LayoutView {
    /// Taille de la diapo, en points.
    pub width: u32,
    pub height: u32,
    /// Taille du titre, en centièmes de point.
    pub title_size: u32,
    pub frames: Vec<FrameView>,
    /// Couleur du fond ; `None` : diapo dessinée sans couleurs (jalon 20).
    pub background: Option<u32>,
}

fn align_name(a: Align) -> &'static str {
    match a {
        Align::Left => "left",
        Align::Center => "center",
        Align::Right => "right",
        Align::Justify => "justify",
    }
}

fn layout_view(l: SlideLayout) -> LayoutView {
    LayoutView {
        width: l.width,
        height: l.height,
        title_size: l.title_size,
        background: l.background,
        frames: l
            .frames
            .into_iter()
            .map(|f| FrameView {
                x: f.x,
                y: f.y,
                w: f.w,
                h: f.h,
                start: f.blocks.0,
                end: f.blocks.1,
                title: f.title,
                font_scale: f.font_scale,
                anchor: match f.anchor {
                    Anchor::Top => "top",
                    Anchor::Middle => "middle",
                    Anchor::Bottom => "bottom",
                },
                fill: f.fill,
                line: f.line.map(|l| LineView {
                    color: l.color,
                    width: l.width / 127,
                }),
                geometry: match f.geometry {
                    Geometry::Rect => "rect",
                    Geometry::RoundRect => "roundRect",
                    Geometry::Ellipse => "ellipse",
                    Geometry::Other => "other",
                },
                text_color: f.text_color,
            })
            .collect(),
    }
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DocumentView {
    pub path: String,
    /// `word`, `slides` ou `sheets`.
    pub kind: &'static str,
    pub sections: Vec<SectionView>,
    pub skipped_images: usize,
    /// Graphiques non montrés (jalon 20).
    pub skipped_charts: usize,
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
                size: r.size,
                color: r.color,
            })
            .collect::<Vec<_>>()
    };
    let sections = doc
        .sections
        .into_iter()
        .map(|s| SectionView {
            title: s.title,
            layout: s.layout.map(layout_view),
            blocks: s
                .blocks
                .into_iter()
                .map(|b| match b {
                    Block::Heading { level, runs: r } => BlockView::Heading { level, runs: runs(r) },
                    Block::Paragraph {
                        runs: r,
                        bullet,
                        align,
                        size,
                    } => BlockView::Paragraph {
                        runs: runs(r),
                        bullet,
                        align: align.map(align_name),
                        size,
                    },
                    Block::Table { rows } => BlockView::Table { rows },
                    Block::Image { index } => BlockView::Image {
                        url: urls.get(index).cloned().flatten(),
                    },
                    Block::Chart { index } => match doc.charts.get(index) {
                        Some(c) => BlockView::Chart { chart: chart_view(c) },
                        None => BlockView::Image { url: None },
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
        skipped_charts: doc.skipped_charts,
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
        // Jalon 19 : la mise en page part vers l'interface.
        let layout = pptx.sections[0].layout.as_ref().expect("mise en page");
        assert_eq!((layout.width, layout.height), (960, 540));
        assert!(layout.frames.iter().any(|f| f.title));
        let json = serde_json::to_string(&pptx).unwrap();
        assert!(json.contains(r#""fontScale":"#) && json.contains(r#""titleSize":"#));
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
