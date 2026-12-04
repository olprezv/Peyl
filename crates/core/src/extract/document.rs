//! L'aperçu structuré des documents Office (jalon 16) : un DOCX, un PPTX ou un
//! XLSX lu **sans Office**, avec le lecteur ZIP et le lecteur XML de ce dépôt,
//! en un document à dessiner : titres, paragraphes (gras, italique,
//! souligné), listes, tableaux, images, diapositives, feuilles de calcul.
//!
//! Ce n'est pas la mise en page de Word au pixel près (pas de polices, de
//! marges ni de colonnes) : c'est **tout le contenu, lisible**,
//! pour quelques Mo de mémoire. Les modules d'aperçu d'Office (jalon 15)
//! lançaient Word en entier pour la même chose.
//!
//! # Les diapositives à leur place (jalon 19)
//!
//! Chaque forme d'une diapo (zone de texte, image, tableau) a une place : son
//! `<a:xfrm>` (`a:off`, `a:ext`, en EMU). Le plus souvent, un espace réservé
//! (titre, corps) n'en a **pas** dans la diapo : il hérite de sa disposition
//! (`slideLayoutN.xml`, par numéro `idx` puis par type), ou du masque (par
//! type). Les formes groupées sont placées dans le repère de leur groupe
//! (`chOff`, `chExt`). La mise en page ([`SlideLayout`]) donne chaque cadre en
//! dix-millièmes de la diapo, ses blocs, son ancrage vertical et la réduction
//! du texte décidée par PowerPoint (`normAutofit fontScale`) ; chaque
//! paragraphe a sa taille (le `sz` de ses passages, sinon celle du masque,
//! `<p:txStyles>`). Si une seule forme n'a pas trouvé sa place, la diapo
//! garde la lecture linéaire. Ni couleurs ni fonds : le texte reste sombre sur
//! une diapo claire (lire les couleurs du texte sans celles du fond donnerait du
//! blanc sur blanc).
//!
//! Rien n'est rendu en HTML ici : l'interface dessine elle-même ces blocs
//! (pas de `v-html`), donc un document piégé ne peut pas injecter de code dans
//! la page. Les images sont rendues telles quelles (PNG, JPEG, GIF, BMP, WebP) ;
//! les dessins EMF/WMF de Windows, que la WebView ne sait pas afficher, sont
//! comptés et signalés.
//!
//! Limites, pour qu'un document énorme ou piégé ne coûte jamais cher :
//! [`MAX_BLOCKS`] blocs, [`MAX_CHARS`] caractères, [`MAX_IMAGES`] images de
//! [`MAX_IMAGE`] octets au plus ; les feuilles de calcul, [`MAX_ROWS`] lignes et
//! [`MAX_COLS`] colonnes. Au-delà, `truncated` le dit.

use std::borrow::Cow;

use super::ExtractError;
use super::chart::{self as charts, Chart};
use super::color::{self, ColorMap, ColorReader, ColorSpec, Palette, Theme};
use super::office::{Parts, relations, resolve, slide_order};
use super::xml::{self, Event, local_name};

pub const MAX_BLOCKS: usize = 3_000;
pub const MAX_CHARS: usize = 300_000;
pub const MAX_IMAGES: usize = 40;
pub const MAX_IMAGE: u64 = 8 << 20;
/// Au plus autant de graphiques par document (jalon 20).
pub const MAX_CHARTS: usize = 20;
pub const MAX_SHEETS: usize = 8;
pub const MAX_ROWS: usize = 300;
pub const MAX_COLS: usize = 30;

/// Un morceau de texte et son style.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Run {
    pub text: String,
    pub bold: bool,
    pub italic: bool,
    pub underline: bool,
    /// Taille en centièmes de point (diapositives, jalon 19), si elle est donnée.
    pub size: Option<u32>,
    /// Couleur `0xRRGGBB` (diapositives placées et en couleurs, jalon 20).
    pub color: Option<u32>,
}

/// L'alignement d'un paragraphe (diapositives, jalon 19).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Align {
    Left,
    Center,
    Right,
    Justify,
}

/// L'ancrage vertical du texte dans son cadre.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Anchor {
    #[default]
    Top,
    Middle,
    Bottom,
}

/// La forme géométrique d'un cadre (jalon 20). Seules ces trois-là sont
/// dessinées quand la forme n'a pas de texte.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Geometry {
    #[default]
    Rect,
    RoundRect,
    Ellipse,
    Other,
}

/// Le contour d'une forme (jalon 20) : couleur `0xRRGGBB`, épaisseur en EMU.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Line {
    pub color: u32,
    pub width: u32,
}

/// Une forme d'une diapo et sa place (jalon 19).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Frame {
    /// Position et taille en dix-millièmes de la largeur et de la hauteur de
    /// la diapo (bornées : un cadre peut déborder, mais pas à l'infini).
    pub x: i32,
    pub y: i32,
    pub w: i32,
    pub h: i32,
    /// Les blocs de la forme : `section.blocks[start..end]`.
    pub blocks: (usize, usize),
    /// La forme est le titre de la diapo (`section.title`).
    pub title: bool,
    /// Réduction du texte, en cent-millièmes (100 000 : aucune).
    pub font_scale: u32,
    pub anchor: Anchor,
    /// Jalon 20 : remplissage et contour (`0xRRGGBB`), forme, couleur du
    /// texte par défaut. Tous `None` si la diapo est dessinée sans couleurs.
    pub fill: Option<u32>,
    pub line: Option<Line>,
    pub geometry: Geometry,
    pub text_color: Option<u32>,
}

/// La mise en page d'une diapo (jalon 19).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SlideLayout {
    /// Taille de la diapo, en points.
    pub width: u32,
    pub height: u32,
    /// Taille du titre, en centièmes de point (masque).
    pub title_size: u32,
    pub frames: Vec<Frame>,
    /// Jalon 20 : la couleur du fond. `None` : la diapo est dessinée sans
    /// couleurs (une couleur n'a pas pu être résolue, ou un texte serait
    /// illisible sur son fond) ; ni remplissages ni formes sans texte.
    pub background: Option<u32>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Block {
    /// `level` : 0 pour le titre du document, puis 1 à 6.
    Heading { level: u8, runs: Vec<Run> },
    /// `bullet` : niveau de liste (0 = premier), ou `None`. `align` et
    /// `size` (centièmes de point) : diapositives seulement (jalon 19).
    Paragraph {
        runs: Vec<Run>,
        bullet: Option<u8>,
        align: Option<Align>,
        size: Option<u32>,
    },
    /// Lignes de cellules (texte seul).
    Table { rows: Vec<Vec<String>> },
    /// Une image de [`Document::images`].
    Image { index: usize },
    /// Un graphique de [`Document::charts`] (jalon 20).
    Chart { index: usize },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Image {
    pub mime: &'static str,
    pub bytes: Vec<u8>,
}

/// Une diapositive, une feuille, ou tout le document (Word).
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Section {
    pub title: Option<String>,
    pub blocks: Vec<Block>,
    /// Diapositives : la place de chaque forme, si toutes en ont une.
    pub layout: Option<SlideLayout>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Word,
    Slides,
    Sheets,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Document {
    pub kind: Kind,
    pub sections: Vec<Section>,
    pub images: Vec<Image>,
    /// Jalon 20 : les graphiques montrés, et ceux qui ne le sont pas (type non
    /// dessiné, graphiques d'Office 2016, au-delà de [`MAX_CHARTS`]).
    pub charts: Vec<Chart>,
    pub skipped_charts: usize,
    /// Images non affichables (EMF, WMF…) ou au-delà des limites.
    pub skipped_images: usize,
    /// Le document continue au-delà des limites.
    pub truncated: bool,
}

/// Le type d'un document, d'après son extension.
pub fn kind_of(ext: &str) -> Option<Kind> {
    Some(match ext.to_ascii_lowercase().as_str() {
        "docx" | "docm" => Kind::Word,
        "pptx" | "pptm" => Kind::Slides,
        "xlsx" | "xlsm" => Kind::Sheets,
        _ => return None,
    })
}

/// Lit un document Office déjà chargé en mémoire.
pub fn read(kind: Kind, bytes: &[u8]) -> Result<Document, ExtractError> {
    let mut parts = Parts::open(bytes)?;
    let mut doc = Document {
        kind,
        sections: Vec::new(),
        images: Vec::new(),
        charts: Vec::new(),
        skipped_charts: 0,
        skipped_images: 0,
        truncated: false,
    };
    let mut budget = Budget::default();
    match kind {
        Kind::Word => word(&mut parts, &mut doc, &mut budget)?,
        Kind::Slides => slides(&mut parts, &mut doc, &mut budget)?,
        Kind::Sheets => sheets(&mut parts, &mut doc)?,
    }
    doc.truncated |= budget.full();
    Ok(doc)
}

/// Les limites de taille, tenues pour tout le document.
#[derive(Default)]
struct Budget {
    blocks: usize,
    chars: usize,
}

impl Budget {
    fn full(&self) -> bool {
        self.blocks >= MAX_BLOCKS || self.chars >= MAX_CHARS
    }

    /// Compte un bloc ; faux si le document est plein.
    fn take(&mut self, block: &Block) -> bool {
        if self.full() {
            return false;
        }
        self.blocks += 1;
        self.chars += match block {
            Block::Heading { runs, .. } | Block::Paragraph { runs, .. } => {
                runs.iter().map(|r| r.text.len()).sum()
            }
            Block::Table { rows } => rows.iter().flatten().map(String::len).sum(),
            Block::Image { .. } | Block::Chart { .. } => 0,
        };
        true
    }
}

fn image_mime(name: &str) -> Option<&'static str> {
    let ext = name.rsplit('.').next()?.to_ascii_lowercase();
    Some(match ext.as_str() {
        "png" => "image/png",
        "jpg" | "jpeg" | "jfif" => "image/jpeg",
        "gif" => "image/gif",
        "bmp" => "image/bmp",
        "webp" => "image/webp",
        _ => return None,
    })
}

/// Ajoute l'image `part` au document ; son rang, ou `None` (non affichable,
/// absente, trop grande, trop d'images).
fn add_image(parts: &mut Parts<'_>, doc: &mut Document, part: &str) -> Result<Option<usize>, ExtractError> {
    let Some(mime) = image_mime(part) else {
        doc.skipped_images += 1;
        return Ok(None);
    };
    if doc.images.len() >= MAX_IMAGES {
        doc.skipped_images += 1;
        doc.truncated = true;
        return Ok(None);
    }
    match parts.bytes(part, MAX_IMAGE)? {
        Some(bytes) => {
            doc.images.push(Image { mime, bytes });
            Ok(Some(doc.images.len() - 1))
        }
        None => {
            doc.skipped_images += 1;
            Ok(None)
        }
    }
}

/// Le graphique de la partie `part` (jalon 20), ajouté au document ; `None`
/// s'il n'est pas montré (compté dans `skipped_charts`).
fn add_chart(
    parts: &mut Parts<'_>,
    doc: &mut Document,
    part: &str,
    palette: Option<&Palette>,
) -> Result<Option<usize>, ExtractError> {
    if doc.charts.len() >= MAX_CHARTS {
        doc.skipped_charts += 1;
        doc.truncated = true;
        return Ok(None);
    }
    match parts
        .read(part)?
        .and_then(|xml_text| charts::parse(&xml_text, palette))
    {
        Some(chart) => {
            doc.charts.push(chart);
            Ok(Some(doc.charts.len() - 1))
        }
        None => {
            doc.skipped_charts += 1;
            Ok(None)
        }
    }
}

/// Un graphique rencontré (`<c:chart r:id>` ou `<cx:chart r:id>`) : la
/// relation désigne la partie du graphique. Ceux d'Office 2016 (`chartEx`)
/// sont comptés, pas lus.
fn chart_reference(
    parts: &mut Parts<'_>,
    doc: &mut Document,
    attrs: &str,
    rels: &[(String, String, String)],
    dir: &str,
    palette: Option<&Palette>,
) -> Result<Option<usize>, ExtractError> {
    let id = xml::attr(attrs, "r:id").map(Cow::into_owned).unwrap_or_default();
    let Some((_, kind, target)) = rels.iter().find(|(rid, _, _)| *rid == id) else {
        return Ok(None);
    };
    if !kind.ends_with("/chart") {
        doc.skipped_charts += 1;
        return Ok(None);
    }
    add_chart(parts, doc, &resolve(dir, target), palette)
}

/// Le thème d'un document Word ou Excel (`word/theme/theme1.xml`…), pour
/// les couleurs des graphiques (jalon 20).
fn document_palette(parts: &mut Parts<'_>, part: &str) -> Result<Option<Palette>, ExtractError> {
    Ok(parts.read(part)?.map(|xml_text| Palette {
        theme: Theme::parse(&xml_text),
        map: ColorMap::default(),
    }))
}

/// Vrai pour `<w:b/>`, `<w:b w:val="1"/>` ; faux pour `w:val="0"`, `"false"`,
/// et pour un soulignement `w:val="none"`.
fn on(attrs: &str, key: &str) -> bool {
    !matches!(
        xml::attr(attrs, key).as_deref(),
        Some("0" | "false" | "none" | "off")
    )
}

/// Le niveau de titre d'un style Word (`Title`, `Heading2`, `Titre2`…).
fn heading_level(style: &str) -> Option<u8> {
    let lower = style.to_ascii_lowercase();
    if lower == "title" || lower == "titre" {
        return Some(0);
    }
    for prefix in ["heading", "titre"] {
        if let Some(n) = lower.strip_prefix(prefix) {
            return n.trim().parse::<u8>().ok().map(|n| n.clamp(1, 6));
        }
    }
    None
}

/// Un paragraphe en cours de lecture.
#[derive(Default)]
struct Para {
    runs: Vec<Run>,
    style: Option<String>,
    bullet: Option<u8>,
    /// Diapositives : niveau d'un paragraphe sans puce, et alignement.
    level: u8,
    align: Option<Align>,
    images: Vec<usize>,
}

impl Para {
    fn push_text(&mut self, text: &str, style: &Run) {
        match self.runs.last_mut() {
            Some(last)
                if last.bold == style.bold
                    && last.italic == style.italic
                    && last.underline == style.underline
                    && last.size == style.size
                    && last.color == style.color =>
            {
                last.text.push_str(text)
            }
            _ => self.runs.push(Run {
                text: text.to_string(),
                ..style.clone()
            }),
        }
    }

    fn text(&self) -> String {
        self.runs.iter().map(|r| r.text.as_str()).collect()
    }
}

/// DOCX : `word/document.xml`, dans l'ordre.
fn word(parts: &mut Parts<'_>, doc: &mut Document, budget: &mut Budget) -> Result<(), ExtractError> {
    let xml_text = parts
        .read("word/document.xml")?
        .ok_or_else(|| ExtractError::Office("word/document.xml absent : ce n'est pas un DOCX".into()))?;
    let rels = parts
        .read("word/_rels/document.xml.rels")?
        .map(|r| relations(&r))
        .unwrap_or_default();
    let palette = document_palette(parts, "word/theme/theme1.xml")?;
    let mut section = Section::default();
    // Une pile : un paragraphe d'une zone de texte (`<w:txbxContent>`) s'ouvre
    // à l'intérieur de celui qui la contient, sans l'écraser.
    let mut paras: Vec<Para> = Vec::new();
    let mut run = Run::default();
    let (mut in_text, mut in_ppr, mut in_rpr) = (0usize, false, false);
    // Tableaux : profondeur, et la ligne et la cellule du plus extérieur.
    let mut table_depth = 0usize;
    let mut rows: Vec<Vec<String>> = Vec::new();
    let mut row: Vec<String> = Vec::new();
    let mut cell = String::new();
    let mut skipping: Option<(String, usize)> = None;

    let push = |section: &mut Section, block: Block, budget: &mut Budget| {
        if budget.take(&block) {
            section.blocks.push(block);
        }
    };

    for event in xml::Reader::new(&xml_text) {
        if budget.full() {
            break;
        }
        match event {
            Event::Start { name, attrs, empty } => {
                let local = local_name(name);
                if let Some((skip, depth)) = &mut skipping {
                    if local == skip && !empty {
                        *depth += 1;
                    }
                    continue;
                }
                match local {
                    "Fallback" if !empty => skipping = Some((local.to_string(), 1)),
                    "tbl" if !empty => {
                        table_depth += 1;
                        if table_depth == 1 {
                            rows.clear();
                        }
                    }
                    "tr" if table_depth == 1 => row.clear(),
                    "tc" if table_depth == 1 => cell.clear(),
                    "p" if !empty => {
                        if table_depth > 0 {
                            if !cell.is_empty() {
                                cell.push('\n');
                            }
                        } else {
                            paras.push(Para::default());
                        }
                    }
                    "pPr" if !empty => in_ppr = true,
                    "pStyle" if in_ppr => {
                        if let Some(p) = paras.last_mut() {
                            p.style = xml::attr(attrs, "w:val").map(Cow::into_owned);
                        }
                    }
                    "ilvl" if in_ppr => {
                        if let Some(p) = paras.last_mut() {
                            p.bullet = xml::attr(attrs, "w:val").and_then(|v| v.parse().ok()).or(Some(0));
                        }
                    }
                    "numPr" if in_ppr => {
                        if let Some(p) = paras.last_mut() {
                            p.bullet.get_or_insert(0);
                        }
                    }
                    "r" if !empty => run = Run::default(),
                    "rPr" if !empty && !in_ppr => in_rpr = true,
                    "b" if in_rpr => run.bold = on(attrs, "w:val"),
                    "i" if in_rpr => run.italic = on(attrs, "w:val"),
                    "u" if in_rpr => run.underline = on(attrs, "w:val"),
                    "t" if !empty => in_text += 1,
                    "tab" if !in_ppr => text_into(&mut paras, &mut cell, table_depth, "\t", &run),
                    "br" | "cr" => text_into(&mut paras, &mut cell, table_depth, "\n", &run),
                    "blip" => {
                        let id = xml::attr(attrs, "r:embed")
                            .map(Cow::into_owned)
                            .unwrap_or_default();
                        if let Some((_, _, target)) = rels.iter().find(|(rid, _, _)| *rid == id)
                            && let Some(index) = add_image(parts, doc, &resolve("word", target))?
                        {
                            match paras.last_mut() {
                                Some(p) if table_depth == 0 => p.images.push(index),
                                _ => push(&mut section, Block::Image { index }, budget),
                            }
                        }
                    }
                    // Jalon 20 : un graphique, à sa place dans le texte.
                    "chart" => {
                        if let Some(index) =
                            chart_reference(parts, doc, attrs, &rels, "word", palette.as_ref())?
                        {
                            push(&mut section, Block::Chart { index }, budget);
                        }
                    }
                    _ => {}
                }
            }
            Event::End { name } => {
                let local = local_name(name);
                if let Some((skip, depth)) = &mut skipping {
                    if local == skip {
                        *depth -= 1;
                        if *depth == 0 {
                            skipping = None;
                        }
                    }
                    continue;
                }
                match local {
                    "t" => in_text = in_text.saturating_sub(1),
                    "pPr" => in_ppr = false,
                    "rPr" => in_rpr = false,
                    "tc" if table_depth == 1 => row.push(std::mem::take(&mut cell).trim().to_string()),
                    "tr" if table_depth == 1 => {
                        if rows.len() < MAX_ROWS {
                            rows.push(std::mem::take(&mut row));
                        } else {
                            doc.truncated = true;
                        }
                    }
                    "tbl" => {
                        table_depth = table_depth.saturating_sub(1);
                        if table_depth == 0 && !rows.is_empty() {
                            push(
                                &mut section,
                                Block::Table {
                                    rows: std::mem::take(&mut rows),
                                },
                                budget,
                            );
                        }
                    }
                    "p" if table_depth == 0 => {
                        if let Some(p) = paras.pop() {
                            finish_paragraph(p, &mut section, budget);
                        }
                    }
                    _ => {}
                }
            }
            Event::Text(t) => {
                if in_text > 0 {
                    text_into(&mut paras, &mut cell, table_depth, &t, &run);
                }
            }
        }
    }
    doc.sections.push(section);
    Ok(())
}

fn text_into(paras: &mut [Para], cell: &mut String, table_depth: usize, text: &str, run: &Run) {
    if table_depth > 0 {
        cell.push_str(text);
    } else if let Some(p) = paras.last_mut() {
        p.push_text(text, run);
    }
}

fn finish_paragraph(p: Para, section: &mut Section, budget: &mut Budget) {
    let images = p.images.clone();
    if !p.text().trim().is_empty() {
        let block = match p.style.as_deref().and_then(heading_level) {
            Some(level) => Block::Heading { level, runs: p.runs },
            None => Block::Paragraph {
                runs: p.runs,
                bullet: p.bullet,
                align: None,
                size: None,
            },
        };
        if budget.take(&block) {
            section.blocks.push(block);
        }
    }
    for index in images {
        let block = Block::Image { index };
        if budget.take(&block) {
            section.blocks.push(block);
        }
    }
}

/// PPTX : une section par diapositive, dans l'ordre d'affichage. Le texte du
/// titre devient le titre de la section ; le reste, des paragraphes (des puces,
/// sauf `<a:buNone/>`) ; les images et les tableaux suivent.
/// Un rectangle en EMU (914 400 par pouce), l'unité des fichiers Office.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
struct Emu {
    x: i64,
    y: i64,
    w: i64,
    h: i64,
}

/// Un espace réservé (`<p:ph type idx>`), et sa place s'il en a une.
#[derive(Debug, Clone, Default)]
struct Placeholder {
    kind: Option<String>,
    idx: Option<String>,
}

impl Placeholder {
    /// Le type, ramené aux familles qui se correspondent d'une disposition à
    /// son masque : `ctrTitle` est un titre ; sans type (« contenu »), `obj`
    /// et `subTitle` sont du corps.
    fn family(&self) -> &str {
        match self.kind.as_deref() {
            Some("title" | "ctrTitle") => "title",
            None | Some("body" | "obj" | "subTitle") => "body",
            Some(other) => other,
        }
    }
}

/// Un espace réservé d'une disposition ou d'un masque : sa place et l'ancrage
/// de son texte, chacun s'il est donné (hérités séparément).
struct PlaceholderShape {
    ph: Placeholder,
    rect: Option<Emu>,
    anchor: Option<Anchor>,
}

/// L'ancrage d'un `<a:bodyPr>`, s'il est donné.
fn anchor_of(attrs: &str) -> Option<Anchor> {
    match xml::attr(attrs, "anchor").as_deref() {
        Some("ctr") => Some(Anchor::Middle),
        Some("b") => Some(Anchor::Bottom),
        Some(_) => Some(Anchor::Top),
        None => None,
    }
}

/// Les espaces réservés d'une disposition ou d'un masque, avec leur place et
/// leur ancrage.
fn placeholder_rects(xml_text: &str) -> Vec<PlaceholderShape> {
    let mut out = Vec::new();
    let mut current: Option<PlaceholderShape> = None;
    let mut in_xfrm = false;
    let mut rect = Emu::default();
    for event in xml::Reader::new(xml_text) {
        match event {
            Event::Start { name, attrs, empty } => match local_name(name) {
                "sp" if !empty => {
                    current = Some(PlaceholderShape {
                        ph: Placeholder::default(),
                        rect: None,
                        anchor: None,
                    })
                }
                "ph" => {
                    if let Some(s) = current.as_mut() {
                        s.ph.kind = xml::attr(attrs, "type").map(Cow::into_owned);
                        s.ph.idx = xml::attr(attrs, "idx").map(Cow::into_owned);
                        // Repère : un `ph` a été vu.
                        s.ph.kind.get_or_insert_with(String::new);
                    }
                }
                "bodyPr" => {
                    if let Some(s) = current.as_mut() {
                        s.anchor = anchor_of(attrs);
                    }
                }
                "xfrm" if !empty => {
                    in_xfrm = true;
                    rect = Emu::default();
                }
                "off" if in_xfrm => {
                    rect.x = num(attrs, "x");
                    rect.y = num(attrs, "y");
                }
                "ext" if in_xfrm => {
                    rect.w = num(attrs, "cx");
                    rect.h = num(attrs, "cy");
                }
                _ => {}
            },
            Event::End { name } => match local_name(name) {
                "xfrm" => {
                    in_xfrm = false;
                    if let Some(s) = current.as_mut()
                        && s.rect.is_none()
                    {
                        s.rect = Some(rect);
                    }
                }
                "sp" => {
                    if let Some(mut s) = current.take()
                        && s.ph.kind.is_some()
                    {
                        s.rect = s.rect.filter(|r| r.w > 0 && r.h > 0);
                        if s.rect.is_none() && s.anchor.is_none() {
                            continue;
                        }
                        if s.ph.kind.as_deref() == Some("") {
                            s.ph.kind = None;
                        }
                        out.push(s);
                    }
                }
                _ => {}
            },
            Event::Text(_) => {}
        }
    }
    out
}

/// Les tailles de texte par défaut d'un masque (`<p:txStyles>`), en
/// centièmes de point : titres, corps (par niveau), autres zones de texte.
#[derive(Debug, Clone, Copy)]
struct TextSizes {
    title: u32,
    body: [u32; 9],
    other: [u32; 9],
}

impl Default for TextSizes {
    /// Le masque par défaut de PowerPoint.
    fn default() -> Self {
        TextSizes {
            title: 4400,
            body: [2800, 2400, 2000, 1800, 1800, 1800, 1800, 1800, 1800],
            other: [1800; 9],
        }
    }
}

fn text_sizes(master: &str) -> TextSizes {
    let mut sizes = TextSizes::default();
    // 0 : titre, 1 : corps, 2 : autres.
    let mut style: Option<usize> = None;
    let mut level: Option<usize> = None;
    for event in xml::Reader::new(master) {
        match event {
            Event::Start { name, attrs, empty } => {
                let local = local_name(name);
                match local {
                    "titleStyle" if !empty => style = Some(0),
                    "bodyStyle" if !empty => style = Some(1),
                    "otherStyle" if !empty => style = Some(2),
                    _ if style.is_some() && local.starts_with("lvl") && local.ends_with("pPr") => {
                        level = local[3..local.len() - 3]
                            .parse::<usize>()
                            .ok()
                            .filter(|l| (1..=9).contains(l));
                    }
                    "defRPr" => {
                        if let (Some(s), Some(l), Some(sz)) = (
                            style,
                            level,
                            xml::attr(attrs, "sz").and_then(|v| v.parse::<u32>().ok()),
                        ) {
                            let sz = sz.clamp(100, 40_000);
                            match s {
                                0 if l == 1 => sizes.title = sz,
                                1 => sizes.body[l - 1] = sz,
                                2 => sizes.other[l - 1] = sz,
                                _ => {}
                            }
                        }
                    }
                    _ => {}
                }
            }
            Event::End { name } => {
                let local = local_name(name);
                if matches!(local, "titleStyle" | "bodyStyle" | "otherStyle") {
                    style = None;
                } else if local.starts_with("lvl") && local.ends_with("pPr") {
                    level = None;
                }
            }
            Event::Text(_) => {}
        }
    }
    sizes
}

/// Le fond d'une diapo, d'une disposition ou d'un masque (`<p:bg>`), tel
/// qu'écrit (jalon 20) : il est résolu avec la palette de la diapo.
#[derive(Debug, Clone, PartialEq, Default)]
enum BgSpec {
    /// Pas de `<p:bg>` : hérité.
    #[default]
    Absent,
    NoFill,
    Solid(ColorSpec),
    Gradient(Vec<ColorSpec>),
    /// `<p:bgRef idx>` : un style du thème, dans la couleur donnée.
    Ref(usize, Option<ColorSpec>),
    /// Image, motif : pas d'équivalent simple.
    Unknown,
}

fn background(xml_text: &str) -> BgSpec {
    let mut bg = BgSpec::Absent;
    let mut path: Vec<String> = Vec::new();
    let mut reader = ColorReader::default();
    fn deliver(spec: ColorSpec, path: &[String], bg: &mut BgSpec) {
        let parent = path.last().map(String::as_str);
        match bg {
            BgSpec::Solid(_) if parent == Some("solidFill") => *bg = BgSpec::Solid(spec),
            BgSpec::Gradient(stops) if parent == Some("gs") => stops.push(spec),
            BgSpec::Ref(_, c) if parent == Some("bgRef") => *c = Some(spec),
            _ => {}
        }
    }
    for event in xml::Reader::new(xml_text) {
        match event {
            Event::Start { name, attrs, empty } => {
                let local = local_name(name);
                let parent = path.last().map(String::as_str);
                if parent == Some("bgPr") {
                    match local {
                        "solidFill" => bg = BgSpec::Solid(ColorSpec::unknown()),
                        "gradFill" => bg = BgSpec::Gradient(Vec::new()),
                        "noFill" => bg = BgSpec::NoFill,
                        "effectLst" | "extLst" | "effectDag" => {}
                        _ => bg = BgSpec::Unknown,
                    }
                } else if local == "bgRef" && parent == Some("bg") {
                    let idx = xml::attr(attrs, "idx").and_then(|v| v.parse().ok()).unwrap_or(0);
                    bg = BgSpec::Ref(idx, None);
                }
                if path.iter().any(|p| p == "bg")
                    && let Some(spec) = reader.start(local, attrs, empty)
                {
                    deliver(spec, &path, &mut bg);
                }
                if !empty {
                    path.push(local.to_string());
                }
            }
            Event::End { name } => {
                let local = local_name(name);
                path.pop();
                if let Some(spec) = reader.end(local) {
                    deliver(spec, &path, &mut bg);
                }
                if local == "bg" {
                    break;
                }
            }
            Event::Text(_) => {}
        }
    }
    bg
}

/// Les couleurs du texte par défaut d'un masque (`<p:txStyles>`, niveau 1) :
/// titres, corps, autres zones de texte (jalon 20).
fn text_colors(master: &str) -> [Option<ColorSpec>; 3] {
    let mut out: [Option<ColorSpec>; 3] = [None, None, None];
    let mut path: Vec<String> = Vec::new();
    let mut reader = ColorReader::default();
    fn deliver(spec: ColorSpec, path: &[String], out: &mut [Option<ColorSpec>; 3]) {
        let n = path.len();
        if n < 4 || path[n - 1] != "solidFill" || path[n - 2] != "defRPr" || path[n - 3] != "lvl1pPr" {
            return;
        }
        let slot = match path[n - 4].as_str() {
            "titleStyle" => 0,
            "bodyStyle" => 1,
            "otherStyle" => 2,
            _ => return,
        };
        out[slot].get_or_insert(spec);
    }
    for event in xml::Reader::new(master) {
        match event {
            Event::Start { name, attrs, empty } => {
                let local = local_name(name);
                if let Some(spec) = reader.start(local, attrs, empty) {
                    deliver(spec, &path, &mut out);
                }
                if !empty {
                    path.push(local.to_string());
                }
            }
            Event::End { name } => {
                path.pop();
                if let Some(spec) = reader.end(local_name(name)) {
                    deliver(spec, &path, &mut out);
                }
            }
            Event::Text(_) => {}
        }
    }
    out
}

/// Un attribut numérique, borné (un fichier piégé ne donne jamais de valeur
/// démesurée).
fn num(attrs: &str, key: &str) -> i64 {
    xml::attr(attrs, key)
        .and_then(|v| v.trim().parse::<i64>().ok())
        .unwrap_or(0)
        .clamp(-(1 << 40), 1 << 40)
}

/// La disposition et le masque d'une diapo : leurs espaces réservés, les
/// tailles de texte du masque, et (jalon 20) les couleurs : thème, table de
/// correspondance, fonds, couleurs de texte par défaut.
struct Inherited {
    layout: Vec<PlaceholderShape>,
    master: Vec<PlaceholderShape>,
    sizes: TextSizes,
    theme: Theme,
    master_map: Option<ColorMap>,
    layout_map: Option<ColorMap>,
    layout_bg: BgSpec,
    master_bg: BgSpec,
    /// Titres, corps, autres zones de texte.
    text_colors: [Option<ColorSpec>; 3],
}

impl Inherited {
    fn read(
        parts: &mut Parts<'_>,
        slide_dir: &str,
        rels: &[(String, String, String)],
    ) -> Result<Inherited, ExtractError> {
        let mut out = Inherited {
            layout: Vec::new(),
            master: Vec::new(),
            sizes: TextSizes::default(),
            theme: Theme::default(),
            master_map: None,
            layout_map: None,
            layout_bg: BgSpec::Absent,
            master_bg: BgSpec::Absent,
            text_colors: [None, None, None],
        };
        let Some((_, _, target)) = rels.iter().find(|(_, kind, _)| kind.ends_with("/slideLayout")) else {
            return Ok(out);
        };
        let layout = resolve(slide_dir, target);
        if let Some(xml_text) = parts.read(&layout)? {
            out.layout = placeholder_rects(&xml_text);
            out.layout_map = ColorMap::find(&xml_text);
            out.layout_bg = background(&xml_text);
        }
        let (dir, file) = layout.rsplit_once('/').unwrap_or(("", layout.as_str()));
        let layout_rels = parts
            .read(&format!("{dir}/_rels/{file}.rels"))?
            .map(|r| relations(&r))
            .unwrap_or_default();
        if let Some((_, _, target)) = layout_rels
            .iter()
            .find(|(_, kind, _)| kind.ends_with("/slideMaster"))
        {
            let master = resolve(dir, target);
            if let Some(xml_text) = parts.read(&master)? {
                out.master = placeholder_rects(&xml_text);
                out.sizes = text_sizes(&xml_text);
                out.master_map = ColorMap::find(&xml_text);
                out.master_bg = background(&xml_text);
                out.text_colors = text_colors(&xml_text);
            }
            let (mdir, mfile) = master.rsplit_once('/').unwrap_or(("", master.as_str()));
            let master_rels = parts
                .read(&format!("{mdir}/_rels/{mfile}.rels"))?
                .map(|r| relations(&r))
                .unwrap_or_default();
            if let Some((_, _, target)) = master_rels.iter().find(|(_, kind, _)| kind.ends_with("/theme"))
                && let Some(xml_text) = parts.read(&resolve(mdir, target))?
            {
                out.theme = Theme::parse(&xml_text);
            }
        }
        Ok(out)
    }

    /// Le premier espace réservé qui correspond et qui a `what` : dans la
    /// disposition, par numéro puis par type ; sinon dans le masque, par type.
    fn find<T>(&self, ph: &Placeholder, what: impl Fn(&PlaceholderShape) -> Option<T>) -> Option<T> {
        let by_idx = ph.idx.as_ref().and_then(|idx| {
            self.layout
                .iter()
                .filter(|s| s.ph.idx.as_ref() == Some(idx))
                .find_map(&what)
        });
        by_idx
            .or_else(|| {
                self.layout
                    .iter()
                    .filter(|s| s.ph.family() == ph.family())
                    .find_map(&what)
            })
            .or_else(|| {
                self.master
                    .iter()
                    .filter(|s| s.ph.family() == ph.family())
                    .find_map(&what)
            })
    }

    /// La place d'un espace réservé de la diapo.
    fn place(&self, ph: &Placeholder) -> Option<Emu> {
        self.find(ph, |s| s.rect)
    }

    /// L'ancrage du texte d'un espace réservé (le titre du masque est
    /// souvent centré verticalement), hérité à part de la place.
    fn anchor(&self, ph: &Placeholder) -> Option<Anchor> {
        self.find(ph, |s| s.anchor)
    }

    /// La palette d'une diapo : le thème, et la table de correspondance de la
    /// diapo, sinon de sa disposition, sinon du masque.
    fn palette(&self, slide_xml: &str) -> Palette {
        Palette {
            theme: self.theme.clone(),
            map: ColorMap::find(slide_xml)
                .or_else(|| self.layout_map.clone())
                .or_else(|| self.master_map.clone())
                .unwrap_or_default(),
        }
    }

    /// La couleur du fond : celui de la diapo, sinon de sa disposition, sinon
    /// du masque, sinon `bg1`. `Err` : image, motif, ou couleur inconnue.
    fn background(&self, slide: &BgSpec, palette: &Palette) -> Result<u32, ()> {
        let blank = || palette.scheme("bg1").ok_or(());
        for spec in [slide, &self.layout_bg, &self.master_bg] {
            return match spec {
                BgSpec::Absent => continue,
                BgSpec::NoFill => blank(),
                BgSpec::Unknown => Err(()),
                BgSpec::Solid(c) => palette.resolve(c, None).ok_or(()),
                BgSpec::Gradient(stops) => {
                    let colors: Option<Vec<u32>> = stops.iter().map(|s| palette.resolve(s, None)).collect();
                    color::mean(&colors.ok_or(())?).ok_or(())
                }
                BgSpec::Ref(idx, c) => {
                    let ph = match c {
                        Some(c) => Some(palette.resolve(c, None).ok_or(())?),
                        None => None,
                    };
                    match theme_fill(&self.theme, *idx).map(|style| palette.fill(style, ph)) {
                        Some(Ok(Some(c))) => Ok(c),
                        Some(Ok(None)) => blank(),
                        _ => Err(()),
                    }
                }
            };
        }
        blank()
    }
}

/// Le style de remplissage du thème désigné par `idx` : 1 à 999 dans les
/// remplissages, 1001 et plus dans ceux des fonds ; 0 : aucun.
fn theme_fill(theme: &Theme, idx: usize) -> Option<&color::FillStyle> {
    match idx {
        0 => None,
        1..=999 => theme.fills.get(idx - 1),
        _ => theme.bg_fills.get(idx - 1001),
    }
}

/// Un remplissage ou un contour tel que lu (jalon 20).
#[derive(Debug, Default, Clone, Copy, PartialEq)]
enum Paint {
    /// Rien d'écrit dans la forme : le style (`<p:style>`) décide.
    #[default]
    Unset,
    None,
    Color(u32),
    /// Image, motif, ou couleur qu'on ne sait pas résoudre.
    Unknown,
}

/// Une forme en cours de lecture (`p:sp`, `p:pic`, `p:graphicFrame`).
#[derive(Default)]
struct Shape {
    /// Premier bloc de la forme dans la section.
    start: usize,
    rect: Option<Emu>,
    ph: Option<Placeholder>,
    font_scale: u32,
    /// Ancrage donné par la diapo ; sinon hérité (voir [`Inherited::anchor`]).
    anchor: Option<Anchor>,
    /// La forme a apporté du texte au titre de la diapo.
    titled: bool,
    /// Jalon 20 : forme, remplissage (`spPr`), arrêts d'un dégradé, contour
    /// et son épaisseur, références de style (`idx`, couleur), couleur d'un
    /// passage du titre.
    geometry: Geometry,
    fill: Paint,
    gradient: Option<Vec<u32>>,
    line: Paint,
    line_width: Option<u32>,
    style_fill: Option<(usize, Option<u32>)>,
    style_line: Option<(usize, Option<u32>)>,
    style_font: Option<u32>,
    title_color: Option<u32>,
    /// Une couleur de la forme n'a pas pu être résolue.
    unresolved: bool,
}

/// Un groupe (`p:grpSp`) : ses enfants sont placés dans son propre repère.
#[derive(Default, Clone, Copy)]
struct Group {
    off: Emu,
    child: Emu,
}

/// Un conteneur ouvert : c'est lui qui reçoit le `xfrm` qui suit.
enum Open {
    Shape(Shape),
    Group(Group),
}

/// Contraste minimal entre un texte et son fond (rapport du WCAG). En
/// dessous, le texte serait illisible : la diapo est dessinée sans couleurs
/// (jalon 20). Bas exprès : PowerPoint laisse l'auteur choisir.
const MIN_CONTRAST: f64 = 1.5;

/// Au début d'un élément : ce qui décrit l'aspect de la forme en cours
/// (jalon 20). `path` : les éléments ouverts, sans celui-ci.
fn shape_paint(open: &mut [Open], path: &[String], local: &str, attrs: &str) {
    let Some(Open::Shape(s)) = open.last_mut() else {
        return;
    };
    let n = path.len();
    let parent = path.last().map(String::as_str);
    let grand = n.checked_sub(2).map(|i| path[i].as_str());
    let idx = || {
        xml::attr(attrs, "idx")
            .and_then(|v| v.parse::<usize>().ok())
            .unwrap_or(0)
    };
    match (grand, parent, local) {
        (_, Some("spPr"), "prstGeom") => {
            s.geometry = match xml::attr(attrs, "prst").as_deref() {
                Some("rect") => Geometry::Rect,
                Some("roundRect") => Geometry::RoundRect,
                Some("ellipse") => Geometry::Ellipse,
                _ => Geometry::Other,
            }
        }
        (_, Some("spPr"), "custGeom") => s.geometry = Geometry::Other,
        (_, Some("spPr"), "noFill") => s.fill = Paint::None,
        // En attendant la couleur, qui suit.
        (_, Some("spPr"), "solidFill" | "blipFill" | "pattFill" | "grpFill") => s.fill = Paint::Unknown,
        (_, Some("spPr"), "gradFill") => {
            s.fill = Paint::Unknown;
            s.gradient = Some(Vec::new());
        }
        (_, Some("spPr"), "ln") => {
            s.line_width = xml::attr(attrs, "w")
                .and_then(|v| v.parse::<u32>().ok())
                .map(|w| w.min(50 * 12_700));
        }
        (Some("spPr"), Some("ln"), "noFill") => s.line = Paint::None,
        (Some("spPr"), Some("ln"), "solidFill" | "gradFill" | "pattFill") => s.line = Paint::Unknown,
        (_, Some("style"), "fillRef") => s.style_fill = Some((idx(), None)),
        (_, Some("style"), "lnRef") => s.style_line = Some((idx(), None)),
        _ => {}
    }
}

/// Une couleur complète : à qui elle revient, d'après les éléments ouverts
/// (jalon 20). Une couleur de texte inconnue empêche les couleurs de la diapo.
fn deliver_color(
    spec: &ColorSpec,
    path: &[String],
    palette: &Palette,
    open: &mut [Open],
    run: &mut Run,
    failed: &mut bool,
) {
    let n = path.len();
    let at = |k: usize| n.checked_sub(k).map(|i| path[i].as_str());
    let c = palette.resolve(spec, None);
    if (at(2), at(1)) == (Some("rPr"), Some("solidFill")) {
        match c {
            Some(c) => run.color = Some(c),
            None => *failed = true,
        }
        return;
    }
    let Some(Open::Shape(s)) = open.last_mut() else {
        return;
    };
    let paint = c.map_or(Paint::Unknown, Paint::Color);
    match (at(3), at(2), at(1)) {
        (_, Some("spPr"), Some("solidFill")) => s.fill = paint,
        (Some("spPr"), Some("ln"), Some("solidFill")) => s.line = paint,
        (Some("gradFill"), Some("gsLst"), Some("gs")) if at(4) == Some("spPr") => match c {
            Some(c) => {
                if let Some(stops) = s.gradient.as_mut() {
                    stops.push(c);
                }
            }
            None => s.gradient = None,
        },
        (_, Some("style"), Some("fillRef")) => {
            if let Some((_, color)) = s.style_fill.as_mut() {
                *color = c;
            }
            s.unresolved |= c.is_none();
        }
        (_, Some("style"), Some("lnRef")) => {
            if let Some((_, color)) = s.style_line.as_mut() {
                *color = c;
            }
        }
        (_, Some("style"), Some("fontRef")) => {
            s.style_font = c;
            s.unresolved |= c.is_none();
        }
        _ => {}
    }
}

/// Le remplissage (`Err` : impossible à dire) et le contour d'une forme :
/// ceux écrits dans la forme, sinon ceux de son style (jalon 20).
fn shape_fill_and_line(
    s: &Shape,
    theme: &Theme,
    palette: &Palette,
) -> (Result<Option<u32>, ()>, Option<Line>) {
    let fill = match s.fill {
        Paint::Color(c) => Ok(Some(c)),
        Paint::None => Ok(None),
        Paint::Unknown => Err(()),
        Paint::Unset => match s.style_fill {
            None | Some((0, _)) => Ok(None),
            Some((idx, ph)) => {
                theme_fill(theme, idx).map_or(Err(()), |style| palette.fill(style, ph).map_err(|_| ()))
            }
        },
    };
    // Épaisseurs des trois styles de contour du thème Office : ½, 1 et 1½ pt.
    let width = |idx: usize| {
        s.line_width.unwrap_or(match idx {
            1 => 6_350,
            2 => 12_700,
            _ => 19_050,
        })
    };
    let line = match s.line {
        // 0,75 pt : l'épaisseur par défaut de PowerPoint.
        Paint::Color(color) => Some(Line {
            color,
            width: s.line_width.unwrap_or(9_525),
        }),
        Paint::None | Paint::Unknown => None,
        Paint::Unset => match s.style_line {
            Some((idx, Some(color))) if idx > 0 => Some(Line {
                color,
                width: width(idx),
            }),
            _ => None,
        },
    };
    (fill, line)
}

/// La couleur du texte d'une forme par défaut : celle de son style, sinon
/// celle du masque pour son type (titre, corps, autres), sinon `tx1`.
fn text_color(s: &Shape, inherited: &Inherited, palette: &Palette) -> Option<u32> {
    if s.style_font.is_some() {
        return s.style_font;
    }
    let slot = match s.ph.as_ref().map(Placeholder::family) {
        Some("title") => 0,
        Some("body") => 1,
        _ => 2,
    };
    match &inherited.text_colors[slot] {
        Some(spec) => palette.resolve(spec, None),
        None => palette.scheme("tx1"),
    }
}

/// Fin d'une diapo (jalon 20) : vérifie que chaque texte reste lisible sur
/// son fond. Sinon, ou sans fond connu, retire toutes les couleurs et les
/// formes sans texte : la diapo est dessinée comme au jalon 19. Rend le fond.
fn settle_colors(blocks: &mut [Block], frames: &mut Vec<Frame>, background: Option<u32>) -> Option<u32> {
    // Une image dessinée avant, qui recouvre au moins la moitié du cadre : le
    // fond réel du texte est cette image (un titre blanc sur une photo), qu'on
    // ne sait pas juger. On garde alors le choix de l'auteur.
    let over_image = |k: usize| {
        let f = &frames[k];
        frames[..k].iter().any(|g| {
            let image = blocks
                .get(g.blocks.0..g.blocks.1)
                .is_some_and(|b| b.iter().any(|b| matches!(b, Block::Image { .. })));
            let w = (f.x + f.w).min(g.x + g.w) - f.x.max(g.x);
            let h = (f.y + f.h).min(g.y + g.h) - f.y.max(g.y);
            image && w > 0 && h > 0 && i64::from(w) * i64::from(h) * 2 >= i64::from(f.w) * i64::from(f.h)
        })
    };
    let readable = background.is_some_and(|bg| {
        frames.iter().enumerate().all(|(k, f)| {
            if f.fill.is_none() && over_image(k) {
                return true;
            }
            let under = f.fill.unwrap_or(bg);
            let default = f.text_color.unwrap_or(0);
            let ok = |c: u32| color::contrast(c, under) >= MIN_CONTRAST;
            let runs_ok = blocks
                .get(f.blocks.0..f.blocks.1)
                .unwrap_or_default()
                .iter()
                .all(|b| match b {
                    Block::Paragraph { runs, .. } => runs
                        .iter()
                        .all(|r| r.text.trim().is_empty() || ok(r.color.unwrap_or(default))),
                    Block::Table { .. } | Block::Heading { .. } => ok(default),
                    Block::Image { .. } | Block::Chart { .. } => true,
                });
            runs_ok && (!f.title || ok(default))
        })
    });
    if readable {
        return background;
    }
    strip_colors(blocks);
    frames.retain(|f| f.blocks.0 < f.blocks.1 || f.title);
    for f in frames.iter_mut() {
        f.fill = None;
        f.line = None;
        f.text_color = None;
    }
    None
}

/// Retire les couleurs des passages (lecture linéaire, ou diapo sans couleurs).
fn strip_colors(blocks: &mut [Block]) {
    for b in blocks {
        if let Block::Paragraph { runs, .. } = b {
            for r in runs {
                r.color = None;
            }
        }
    }
}

fn slides(parts: &mut Parts<'_>, doc: &mut Document, budget: &mut Budget) -> Result<(), ExtractError> {
    let order = slide_order(parts)?;
    if order.is_empty() {
        return Err(ExtractError::Office(
            "aucune diapositive : ce n'est pas un PPTX".into(),
        ));
    }
    // Taille des diapos (16:9 par défaut).
    let (slide_w, slide_h) = parts
        .read("ppt/presentation.xml")?
        .and_then(|p| {
            xml::Reader::new(&p).find_map(|e| match e {
                Event::Start { name, attrs, .. } if local_name(name) == "sldSz" => {
                    Some((num(attrs, "cx"), num(attrs, "cy")))
                }
                _ => None,
            })
        })
        .filter(|(w, h)| *w > 0 && *h > 0)
        .unwrap_or((12_192_000, 6_858_000));
    for slide in order {
        if budget.full() {
            doc.truncated = true;
            break;
        }
        let Some(xml_text) = parts.read(&slide)? else {
            doc.sections.push(Section::default());
            continue;
        };
        let (dir, file) = slide.rsplit_once('/').unwrap_or(("", slide.as_str()));
        let rels = parts
            .read(&format!("{dir}/_rels/{file}.rels"))?
            .map(|r| relations(&r))
            .unwrap_or_default();
        let inherited = Inherited::read(parts, dir, &rels)?;
        let mut section = Section::default();
        let mut title = String::new();
        let mut is_title = false;
        let mut para: Option<Para> = None;
        let mut run = Run::default();
        let mut in_text = 0usize;
        let mut table: Option<Vec<Vec<String>>> = None;
        let mut row: Vec<String> = Vec::new();
        let mut cell = String::new();
        let mut in_cell = false;
        let mut skipping: Option<(String, usize)> = None;
        // Jalon 19 : la place des formes.
        let mut open: Vec<Open> = Vec::new();
        let mut in_xfrm = false;
        let mut xfrm = (Emu::default(), Emu::default());
        let mut frames: Vec<Frame> = Vec::new();
        let mut missing = false;
        // Jalon 20 : les couleurs. `path` : les éléments ouverts (hors parties
        // sautées) ; `color_failed` : la diapo sera dessinée sans couleurs.
        let palette = inherited.palette(&xml_text);
        let slide_background = inherited.background(&background(&xml_text), &palette);
        let mut color_failed = slide_background.is_err();
        let mut path: Vec<String> = Vec::new();
        let mut colors = ColorReader::default();
        for event in xml::Reader::new(&xml_text) {
            match event {
                Event::Start { name, attrs, empty } => {
                    let local = local_name(name);
                    if let Some((skip, depth)) = &mut skipping {
                        if local == skip && !empty {
                            *depth += 1;
                        }
                        continue;
                    }
                    // Jalon 20 : forme, remplissage, contour, styles, couleurs.
                    shape_paint(&mut open, &path, local, attrs);
                    if let Some(spec) = colors.start(local, attrs, empty) {
                        deliver_color(&spec, &path, &palette, &mut open, &mut run, &mut color_failed);
                    }
                    if !empty && !matches!(local, "Fallback" | "fld") {
                        path.push(local.to_string());
                    }
                    match local {
                        "Fallback" | "fld" if !empty => skipping = Some((local.to_string(), 1)),
                        "sp" | "pic" | "graphicFrame" if !empty => {
                            if local == "sp" {
                                is_title = false;
                            }
                            open.push(Open::Shape(Shape {
                                start: section.blocks.len(),
                                font_scale: 100_000,
                                ..Shape::default()
                            }));
                        }
                        "grpSp" if !empty => open.push(Open::Group(Group::default())),
                        "xfrm" if !empty => {
                            in_xfrm = true;
                            xfrm = (Emu::default(), Emu::default());
                        }
                        "off" if in_xfrm => {
                            xfrm.0.x = num(attrs, "x");
                            xfrm.0.y = num(attrs, "y");
                        }
                        "ext" if in_xfrm => {
                            xfrm.0.w = num(attrs, "cx");
                            xfrm.0.h = num(attrs, "cy");
                        }
                        "chOff" if in_xfrm => {
                            xfrm.1.x = num(attrs, "x");
                            xfrm.1.y = num(attrs, "y");
                        }
                        "chExt" if in_xfrm => {
                            xfrm.1.w = num(attrs, "cx");
                            xfrm.1.h = num(attrs, "cy");
                        }
                        "ph" => {
                            is_title =
                                matches!(xml::attr(attrs, "type").as_deref(), Some("title" | "ctrTitle"));
                            if let Some(Open::Shape(s)) = open.last_mut() {
                                s.ph = Some(Placeholder {
                                    kind: xml::attr(attrs, "type").map(Cow::into_owned),
                                    idx: xml::attr(attrs, "idx").map(Cow::into_owned),
                                });
                            }
                        }
                        "normAutofit" => {
                            if let Some(Open::Shape(s)) = open.last_mut() {
                                s.font_scale = xml::attr(attrs, "fontScale")
                                    .and_then(|v| v.parse::<u32>().ok())
                                    .unwrap_or(100_000)
                                    .clamp(10_000, 100_000);
                            }
                        }
                        "bodyPr" => {
                            if let Some(Open::Shape(s)) = open.last_mut() {
                                s.anchor = anchor_of(attrs);
                            }
                        }
                        "tbl" if !empty => table = Some(Vec::new()),
                        "tr" if table.is_some() => row.clear(),
                        "tc" if table.is_some() && !empty => {
                            cell.clear();
                            in_cell = true;
                        }
                        "p" if !empty => {
                            if in_cell {
                                if !cell.is_empty() {
                                    cell.push('\n');
                                }
                            } else {
                                para = Some(Para {
                                    bullet: Some(0),
                                    ..Para::default()
                                });
                            }
                        }
                        "pPr" => {
                            if let Some(p) = para.as_mut() {
                                p.bullet =
                                    Some(xml::attr(attrs, "lvl").and_then(|v| v.parse().ok()).unwrap_or(0));
                                p.align = match xml::attr(attrs, "algn").as_deref() {
                                    Some("ctr") => Some(Align::Center),
                                    Some("r") => Some(Align::Right),
                                    Some("just" | "dist") => Some(Align::Justify),
                                    Some("l") => Some(Align::Left),
                                    _ => None,
                                };
                            }
                        }
                        "buNone" => {
                            if let Some(p) = para.as_mut() {
                                p.level = p.bullet.unwrap_or(0);
                                p.bullet = None;
                            }
                        }
                        "r" if !empty => run = Run::default(),
                        "rPr" => {
                            run.bold = xml::attr(attrs, "b").is_some_and(|v| v == "1" || v == "true");
                            run.italic = xml::attr(attrs, "i").is_some_and(|v| v == "1" || v == "true");
                            run.underline = xml::attr(attrs, "u").is_some_and(|v| v != "none");
                            run.size = xml::attr(attrs, "sz")
                                .and_then(|v| v.parse::<u32>().ok())
                                .map(|s| s.clamp(100, 40_000));
                        }
                        "t" if !empty => in_text += 1,
                        "br" => {
                            if in_cell {
                                cell.push('\n');
                            } else if let Some(p) = para.as_mut() {
                                p.push_text("\n", &run);
                            }
                        }
                        "blip" => {
                            let id = xml::attr(attrs, "r:embed")
                                .map(Cow::into_owned)
                                .unwrap_or_default();
                            if let Some((_, _, target)) = rels.iter().find(|(rid, _, _)| *rid == id)
                                && let Some(index) = add_image(parts, doc, &resolve(dir, target))?
                            {
                                let block = Block::Image { index };
                                if budget.take(&block) {
                                    section.blocks.push(block);
                                }
                            }
                        }
                        // Jalon 20 : un graphique, dans le cadre de sa forme.
                        "chart" => {
                            if let Some(index) =
                                chart_reference(parts, doc, attrs, &rels, dir, Some(&palette))?
                            {
                                let block = Block::Chart { index };
                                if budget.take(&block) {
                                    section.blocks.push(block);
                                }
                            }
                        }
                        _ => {}
                    }
                }
                Event::End { name } => {
                    let local = local_name(name);
                    if let Some((skip, depth)) = &mut skipping {
                        if local == skip {
                            *depth -= 1;
                            if *depth == 0 {
                                skipping = None;
                            }
                        }
                        continue;
                    }
                    path.pop();
                    if let Some(spec) = colors.end(local) {
                        deliver_color(&spec, &path, &palette, &mut open, &mut run, &mut color_failed);
                    }
                    // Fin d'un dégradé de la forme : dessiné uni, de la couleur moyenne.
                    if local == "gradFill"
                        && path.last().map(String::as_str) == Some("spPr")
                        && let Some(Open::Shape(s)) = open.last_mut()
                        && let Some(stops) = s.gradient.take()
                    {
                        s.fill = color::mean(&stops).map_or(Paint::Unknown, Paint::Color);
                    }
                    match local {
                        "xfrm" => {
                            in_xfrm = false;
                            match open.last_mut() {
                                Some(Open::Shape(s)) if s.rect.is_none() => s.rect = Some(xfrm.0),
                                Some(Open::Group(g)) => {
                                    g.off = xfrm.0;
                                    g.child = xfrm.1;
                                }
                                _ => {}
                            }
                        }
                        "grpSp" => {
                            if let Some(Open::Group(_)) = open.last() {
                                open.pop();
                            }
                        }
                        "sp" | "pic" | "graphicFrame" => {
                            let Some(Open::Shape(shape)) = open.pop() else {
                                continue;
                            };
                            let has_blocks = section.blocks.len() > shape.start;
                            let has_content = has_blocks || shape.titled;
                            // Jalon 20 : remplissage, contour et couleur du texte.
                            let (fill, line) = shape_fill_and_line(&shape, &inherited.theme, &palette);
                            let text_color = text_color(&shape, &inherited, &palette);
                            if has_content {
                                if shape.unresolved || fill.is_err() || text_color.is_none() {
                                    color_failed = true;
                                }
                            } else {
                                // Une forme sans texte n'est dessinée que si elle est simple
                                // et visible ; sinon elle est ignorée, sans rien empêcher.
                                let simple = matches!(
                                    shape.geometry,
                                    Geometry::Rect | Geometry::RoundRect | Geometry::Ellipse
                                );
                                let visible = matches!(fill, Ok(Some(_))) || line.is_some();
                                if !simple || !visible || shape.unresolved {
                                    continue;
                                }
                            }
                            let rect = shape
                                .rect
                                .filter(|r| r.w > 0 && r.h > 0)
                                .or_else(|| shape.ph.as_ref().and_then(|ph| inherited.place(ph)));
                            let Some(mut rect) = rect else {
                                if has_content {
                                    missing = true;
                                }
                                continue;
                            };
                            // Des groupes, du plus proche au plus lointain.
                            for g in open.iter().rev().filter_map(|o| match o {
                                Open::Group(g) => Some(g),
                                Open::Shape(_) => None,
                            }) {
                                if g.child.w > 0 && g.child.h > 0 && g.off.w > 0 && g.off.h > 0 {
                                    rect = Emu {
                                        x: g.off.x + (rect.x - g.child.x) * g.off.w / g.child.w,
                                        y: g.off.y + (rect.y - g.child.y) * g.off.h / g.child.h,
                                        w: rect.w * g.off.w / g.child.w,
                                        h: rect.h * g.off.h / g.child.h,
                                    };
                                }
                            }
                            let frac = |v: i64, total: i64, lo: i64, hi: i64| {
                                (v * 10_000 / total).clamp(lo, hi) as i32
                            };
                            frames.push(Frame {
                                x: frac(rect.x, slide_w, -5_000, 15_000),
                                y: frac(rect.y, slide_h, -5_000, 15_000),
                                w: frac(rect.w, slide_w, 1, 20_000),
                                h: frac(rect.h, slide_h, 1, 20_000),
                                blocks: (shape.start, section.blocks.len()),
                                title: shape.titled,
                                font_scale: shape.font_scale,
                                anchor: shape
                                    .anchor
                                    .or_else(|| shape.ph.as_ref().and_then(|ph| inherited.anchor(ph)))
                                    .unwrap_or_default(),
                                fill: fill.ok().flatten(),
                                line,
                                geometry: shape.geometry,
                                text_color: shape.title_color.filter(|_| shape.titled).or(text_color),
                            });
                        }
                        "t" => in_text = in_text.saturating_sub(1),
                        "tc" if in_cell => {
                            in_cell = false;
                            row.push(std::mem::take(&mut cell).trim().to_string());
                        }
                        "tr" => {
                            if let Some(t) = table.as_mut() {
                                t.push(std::mem::take(&mut row));
                            }
                        }
                        "tbl" => {
                            if let Some(rows) = table.take().filter(|r| !r.is_empty()) {
                                let block = Block::Table { rows };
                                if budget.take(&block) {
                                    section.blocks.push(block);
                                }
                            }
                        }
                        "p" if !in_cell => {
                            if let Some(p) = para.take() {
                                let text = p.text();
                                if text.trim().is_empty() {
                                    continue;
                                }
                                if is_title {
                                    if !title.is_empty() {
                                        title.push(' ');
                                    }
                                    title.push_str(text.trim());
                                    if let Some(Open::Shape(s)) = open.last_mut() {
                                        s.titled = true;
                                        if s.title_color.is_none() {
                                            s.title_color = p.runs.iter().find_map(|r| r.color);
                                        }
                                    }
                                } else {
                                    let level = p.bullet.unwrap_or(p.level) as usize;
                                    let shape_ph = open.iter().rev().find_map(|o| match o {
                                        Open::Shape(s) => Some(s.ph.as_ref()),
                                        Open::Group(_) => None,
                                    });
                                    let size = match shape_ph.flatten().map(Placeholder::family) {
                                        Some("title") => inherited.sizes.title,
                                        Some("body") => inherited.sizes.body[level.min(8)],
                                        _ => inherited.sizes.other[level.min(8)],
                                    };
                                    let block = Block::Paragraph {
                                        runs: p.runs,
                                        bullet: p.bullet,
                                        align: p.align,
                                        size: Some(size),
                                    };
                                    if budget.take(&block) {
                                        section.blocks.push(block);
                                    }
                                }
                            }
                        }
                        _ => {}
                    }
                }
                Event::Text(t) => {
                    if in_text > 0 {
                        if in_cell {
                            cell.push_str(&t);
                        } else if let Some(p) = para.as_mut() {
                            p.push_text(&t, &run);
                        }
                    }
                }
            }
        }
        section.title = (!title.is_empty()).then_some(title);
        // Jalon 19 : la mise en page, seulement si chaque forme a trouvé sa
        // place ; sinon l'aperçu garde la lecture linéaire (sans couleurs).
        if !missing && frames.iter().any(|f| f.blocks.0 < f.blocks.1 || f.title) {
            let background = settle_colors(
                &mut section.blocks,
                &mut frames,
                slide_background.ok().filter(|_| !color_failed),
            );
            section.layout = Some(SlideLayout {
                width: (slide_w / 12_700).clamp(1, 100_000) as u32,
                height: (slide_h / 12_700).clamp(1, 100_000) as u32,
                title_size: inherited.sizes.title,
                frames,
                background,
            });
        } else {
            strip_colors(&mut section.blocks);
        }
        doc.sections.push(section);
    }
    Ok(())
}

/// La colonne d'une référence `AB12` (0 pour `A`), ou `None`.
fn column_of(reference: &str) -> Option<usize> {
    let letters: String = reference.chars().take_while(char::is_ascii_alphabetic).collect();
    if letters.is_empty() || letters.len() > 3 {
        return None;
    }
    Some(
        letters.bytes().fold(0usize, |n, b| {
            n * 26 + (b.to_ascii_uppercase() - b'A') as usize + 1
        }) - 1,
    )
}

/// XLSX : une section par feuille (au plus [`MAX_SHEETS`]), un tableau de ses
/// cellules. Jalon 19 : les nombres sont mis en forme selon le format de leur
/// cellule (dates, pourcentages, monnaies : voir [`super::numfmt`]).
fn sheets(parts: &mut Parts<'_>, doc: &mut Document) -> Result<(), ExtractError> {
    let workbook = parts
        .read("xl/workbook.xml")?
        .ok_or_else(|| ExtractError::Office("xl/workbook.xml absent : ce n'est pas un XLSX".into()))?;
    let rels = parts
        .read("xl/_rels/workbook.xml.rels")?
        .map(|r| relations(&r))
        .unwrap_or_default();
    let palette = document_palette(parts, "xl/theme/theme1.xml")?;
    let shared = parts
        .read("xl/sharedStrings.xml")?
        .map(|s| shared_strings(&s))
        .unwrap_or_default();
    let mut styles = parts
        .read("xl/styles.xml")?
        .map(|s| cell_formats(&s))
        .unwrap_or_default();
    styles.date1904 = xml::Reader::new(&workbook).any(|e| match e {
        Event::Start { name, attrs, .. } if local_name(name) == "workbookPr" => {
            xml::attr(attrs, "date1904").is_some_and(|v| v == "1" || v == "true")
        }
        _ => false,
    });
    let list: Vec<(String, String)> = xml::Reader::new(&workbook)
        .filter_map(|e| match e {
            Event::Start { name, attrs, .. } if local_name(name) == "sheet" => Some((
                xml::attr(attrs, "name").map(Cow::into_owned).unwrap_or_default(),
                xml::attr(attrs, "r:id").map(Cow::into_owned).unwrap_or_default(),
            )),
            _ => None,
        })
        .collect();
    if list.len() > MAX_SHEETS {
        doc.truncated = true;
    }
    for (title, id) in list.into_iter().take(MAX_SHEETS) {
        let Some((_, _, target)) = rels.iter().find(|(rid, _, _)| *rid == id) else {
            continue;
        };
        let Some(xml_text) = parts.read(&resolve("xl", target))? else {
            continue;
        };
        let (rows, cut) = sheet_rows(&xml_text, &shared, &styles);
        doc.truncated |= cut;
        let mut section = Section {
            title: Some(title),
            blocks: Vec::new(),
            layout: None,
        };
        if !rows.is_empty() {
            section.blocks.push(Block::Table { rows });
        }
        // Jalon 20 : les graphiques de la feuille, sous ses cellules (feuille →
        // dessin → graphique, chacun par ses relations).
        let sheet_part = resolve("xl", target);
        let (sdir, sfile) = sheet_part.rsplit_once('/').unwrap_or(("", sheet_part.as_str()));
        let sheet_rels = parts
            .read(&format!("{sdir}/_rels/{sfile}.rels"))?
            .map(|r| relations(&r))
            .unwrap_or_default();
        for (_, _, target) in sheet_rels
            .iter()
            .filter(|(_, kind, _)| kind.ends_with("/drawing"))
        {
            let drawing = resolve(sdir, target);
            let Some(drawing_xml) = parts.read(&drawing)? else {
                continue;
            };
            let (ddir, dfile) = drawing.rsplit_once('/').unwrap_or(("", drawing.as_str()));
            let drawing_rels = parts
                .read(&format!("{ddir}/_rels/{dfile}.rels"))?
                .map(|r| relations(&r))
                .unwrap_or_default();
            for event in xml::Reader::new(&drawing_xml) {
                if let Event::Start { name, attrs, .. } = event
                    && local_name(name) == "chart"
                    && let Some(index) =
                        chart_reference(parts, doc, attrs, &drawing_rels, ddir, palette.as_ref())?
                {
                    section.blocks.push(Block::Chart { index });
                }
            }
        }
        doc.sections.push(section);
    }
    Ok(())
}

/// Les formats des cellules d'un classeur : pour chaque style de cellule
/// (`<cellXfs><xf numFmtId>`, dans l'ordre), son code de format, intégré ou
/// déclaré dans `<numFmts>`.
#[derive(Debug, Default)]
struct CellFormats {
    codes: Vec<Option<String>>,
    date1904: bool,
}

impl CellFormats {
    /// Le code du style `index` (l'attribut `s` d'une cellule) ; le style 0,
    /// ou un style inconnu, est « Standard ».
    fn code(&self, index: Option<usize>) -> &str {
        index
            .and_then(|i| self.codes.get(i))
            .and_then(|c| c.as_deref())
            .unwrap_or("General")
    }
}

fn cell_formats(xml_text: &str) -> CellFormats {
    let mut custom: Vec<(u32, String)> = Vec::new();
    let mut ids: Vec<Option<u32>> = Vec::new();
    let mut in_xfs = false;
    for event in xml::Reader::new(xml_text) {
        match event {
            Event::Start { name, attrs, empty } => match local_name(name) {
                "numFmt" => {
                    if let (Some(id), Some(code)) = (
                        xml::attr(attrs, "numFmtId").and_then(|v| v.parse().ok()),
                        xml::attr(attrs, "formatCode"),
                    ) {
                        custom.push((id, code.into_owned()));
                    }
                }
                "cellXfs" if !empty => in_xfs = true,
                "xf" if in_xfs => ids.push(xml::attr(attrs, "numFmtId").and_then(|v| v.parse().ok())),
                _ => {}
            },
            Event::End { name } => {
                if local_name(name) == "cellXfs" {
                    in_xfs = false;
                }
            }
            Event::Text(_) => {}
        }
        if ids.len() > 100_000 {
            break;
        }
    }
    let codes = ids
        .into_iter()
        .map(|id| {
            let id = id?;
            custom
                .iter()
                .find(|(c, _)| *c == id)
                .map(|(_, code)| code.clone())
                .or_else(|| super::numfmt::builtin(id).map(str::to_string))
        })
        .collect();
    CellFormats {
        codes,
        date1904: false,
    }
}

/// Une valeur numérique mise en forme ; brute si le format n'est pas compris.
fn formatted(value: &str, code: &str, date1904: bool) -> String {
    let trimmed = value.trim();
    match trimmed.parse::<f64>() {
        Ok(v) => super::numfmt::format(v, code, date1904).unwrap_or_else(|| trimmed.to_string()),
        Err(_) => value.to_string(),
    }
}

/// Les chaînes partagées d'un classeur (`<si>`, texte riche compris).
fn shared_strings(xml_text: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut current = String::new();
    let (mut in_si, mut in_t, mut in_phonetic) = (false, false, false);
    for event in xml::Reader::new(xml_text) {
        match event {
            Event::Start { name, empty, .. } => match local_name(name) {
                "si" if !empty => {
                    in_si = true;
                    current.clear();
                }
                "si" => out.push(String::new()),
                "rPh" if !empty => in_phonetic = true,
                "t" if !empty && in_si => in_t = true,
                _ => {}
            },
            Event::End { name } => match local_name(name) {
                "si" => {
                    in_si = false;
                    out.push(std::mem::take(&mut current));
                }
                "rPh" => in_phonetic = false,
                "t" => in_t = false,
                _ => {}
            },
            Event::Text(t) => {
                if in_t && !in_phonetic {
                    current.push_str(&t);
                }
            }
        }
        if out.len() > 1_000_000 {
            break;
        }
    }
    out
}

/// Les lignes d'une feuille (au plus [`MAX_ROWS`] × [`MAX_COLS`]), et vrai si
/// elle a été coupée.
fn sheet_rows(xml_text: &str, shared: &[String], styles: &CellFormats) -> (Vec<Vec<String>>, bool) {
    let mut rows: Vec<Vec<String>> = Vec::new();
    let mut cut = false;
    let mut row: Vec<String> = Vec::new();
    let mut col = 0usize;
    let mut kind = String::new();
    let mut style: Option<usize> = None;
    let mut value = String::new();
    let (mut in_v, mut in_is_t) = (false, false);
    for event in xml::Reader::new(xml_text) {
        match event {
            Event::Start { name, attrs, empty } => match local_name(name) {
                "row" if !empty => {
                    if rows.len() >= MAX_ROWS {
                        cut = true;
                        break;
                    }
                    row.clear();
                    col = 0;
                }
                "c" => {
                    col = xml::attr(attrs, "r")
                        .and_then(|r| column_of(&r))
                        .unwrap_or(row.len());
                    kind = xml::attr(attrs, "t").map(Cow::into_owned).unwrap_or_default();
                    style = xml::attr(attrs, "s").and_then(|v| v.parse().ok());
                    value.clear();
                    if empty {
                        continue;
                    }
                }
                "v" if !empty => in_v = true,
                "t" if !empty => in_is_t = true,
                _ => {}
            },
            Event::End { name } => match local_name(name) {
                "v" => in_v = false,
                "t" => in_is_t = false,
                "c" => {
                    let text = match kind.as_str() {
                        "s" => value
                            .trim()
                            .parse::<usize>()
                            .ok()
                            .and_then(|i| shared.get(i))
                            .cloned()
                            .unwrap_or_default(),
                        "b" => (if value.trim() == "1" { "VRAI" } else { "FAUX" }).to_string(),
                        "" | "n" if !value.trim().is_empty() => {
                            formatted(&value, styles.code(style), styles.date1904)
                        }
                        _ => value.clone(),
                    };
                    if col >= MAX_COLS {
                        if !text.is_empty() {
                            cut = true;
                        }
                    } else if !text.is_empty() {
                        if row.len() <= col {
                            row.resize(col + 1, String::new());
                        }
                        row[col] = text;
                    }
                }
                "row" => rows.push(std::mem::take(&mut row)),
                _ => {}
            },
            Event::Text(t) => {
                if in_v || in_is_t {
                    value.push_str(&t);
                }
            }
        }
    }
    // Les lignes vides de la fin, et des colonnes égales partout.
    while rows.last().is_some_and(|r| r.iter().all(String::is_empty)) {
        rows.pop();
    }
    let width = rows.iter().map(Vec::len).max().unwrap_or(0);
    for r in &mut rows {
        r.resize(width, String::new());
    }
    (rows, cut)
}

#[cfg(test)]
mod tests {
    use super::super::zip::testing;
    use super::*;

    const PNG: &[u8] = &[0x89, b'P', b'N', b'G', 0, 0, 0, 0];

    #[test]
    fn styles_et_titres() {
        assert_eq!(heading_level("Heading2"), Some(2));
        assert_eq!(heading_level("Titre1"), Some(1));
        assert_eq!(heading_level("Title"), Some(0));
        assert_eq!(heading_level("Normal"), None);
        assert_eq!(column_of("A1"), Some(0));
        assert_eq!(column_of("AB12"), Some(27));
        assert_eq!(column_of("12"), None);
        assert!(on("", "w:val") && !on(r#"w:val="0""#, "w:val") && !on(r#"w:val="none""#, "w:val"));
    }

    #[test]
    fn docx_structure() {
        let document = r#"<w:document xmlns:w="w" xmlns:r="r"><w:body>
            <w:p><w:pPr><w:pStyle w:val="Titre1"/></w:pPr><w:r><w:t>Intégrales</w:t></w:r></w:p>
            <w:p><w:r><w:rPr><w:b/></w:rPr><w:t>Gras</w:t></w:r><w:r><w:t xml:space="preserve"> normal</w:t></w:r></w:p>
            <w:p><w:pPr><w:numPr><w:ilvl w:val="1"/></w:numPr></w:pPr><w:r><w:t>Puce</w:t></w:r></w:p>
            <w:tbl><w:tr><w:tc><w:p><w:r><w:t>a</w:t></w:r></w:p></w:tc><w:tc><w:p><w:r><w:t>b</w:t></w:r></w:p></w:tc></w:tr></w:tbl>
            <w:p><w:r><w:drawing><a:blip xmlns:a="a" r:embed="rId1"/></w:drawing></w:r></w:p>
            <w:p><w:r><w:drawing><a:blip xmlns:a="a" r:embed="rId2"/></w:drawing></w:r></w:p>
            <mc:AlternateContent><mc:Choice/><mc:Fallback><w:p><w:r><w:t>double</w:t></w:r></w:p></mc:Fallback></mc:AlternateContent>
        </w:body></w:document>"#;
        let rels = r#"<Relationships><Relationship Id="rId1" Type="image" Target="media/image1.png"/><Relationship Id="rId2" Type="image" Target="media/image2.emf"/></Relationships>"#;
        let zip = testing::build(&[
            ("word/document.xml", document.as_bytes(), true),
            ("word/_rels/document.xml.rels", rels.as_bytes(), true),
            ("word/media/image1.png", PNG, false),
            ("word/media/image2.emf", b"emf", false),
        ]);
        let doc = read(Kind::Word, &zip).unwrap();
        let blocks = &doc.sections[0].blocks;
        assert!(matches!(&blocks[0], Block::Heading { level: 1, runs } if runs[0].text == "Intégrales"));
        let Block::Paragraph {
            runs, bullet: None, ..
        } = &blocks[1]
        else {
            panic!("{:?}", blocks[1])
        };
        assert!(runs[0].bold && runs[0].text == "Gras" && !runs[1].bold && runs[1].text == " normal");
        assert!(matches!(&blocks[2], Block::Paragraph { bullet: Some(1), .. }));
        assert_eq!(
            blocks[3],
            Block::Table {
                rows: vec![vec!["a".into(), "b".into()]]
            }
        );
        assert_eq!(blocks[4], Block::Image { index: 0 });
        assert_eq!(doc.images[0].mime, "image/png");
        assert_eq!(doc.skipped_images, 1, "EMF non affichable");
        assert_eq!(blocks.len(), 5, "rien de <mc:Fallback>");
    }

    #[test]
    fn docx_zone_de_texte_dans_un_paragraphe() {
        let document = r#"<w:document><w:body>
            <w:p><w:r><w:t>avant</w:t></w:r><w:r><w:pict><w:txbxContent><w:p><w:r><w:t>boîte</w:t></w:r></w:p></w:txbxContent></w:pict></w:r><w:r><w:t xml:space="preserve"> après</w:t></w:r></w:p>
        </w:body></w:document>"#;
        let zip = testing::build(&[("word/document.xml", document.as_bytes(), true)]);
        let doc = read(Kind::Word, &zip).unwrap();
        let texts: Vec<String> = doc.sections[0]
            .blocks
            .iter()
            .map(|b| match b {
                Block::Paragraph { runs, .. } => runs.iter().map(|r| r.text.as_str()).collect(),
                other => format!("{other:?}"),
            })
            .collect();
        assert_eq!(
            texts,
            ["boîte", "avant après"],
            "le paragraphe qui contient la zone de texte reste entier"
        );
    }

    #[test]
    fn pptx_diapos_titres_et_puces() {
        let presentation = r#"<p:presentation xmlns:p="p" xmlns:r="r"><p:sldIdLst><p:sldId r:id="rId2"/><p:sldId r:id="rId1"/></p:sldIdLst></p:presentation>"#;
        let prels = r#"<Relationships><Relationship Id="rId1" Target="slides/slide1.xml"/><Relationship Id="rId2" Target="slides/slide2.xml"/></Relationships>"#;
        let slide = |title: &str, body: &str| {
            format!(
                r#"<p:sld xmlns:p="p" xmlns:a="a"><p:sp><p:nvSpPr><p:nvPr><p:ph type="title"/></p:nvPr></p:nvSpPr><p:txBody><a:p><a:r><a:t>{title}</a:t></a:r></a:p></p:txBody></p:sp><p:sp><p:txBody><a:p><a:pPr lvl="1"/><a:r><a:rPr b="1"/><a:t>{body}</a:t></a:r></a:p><a:p><a:pPr><a:buNone/></a:pPr><a:r><a:t>sans puce</a:t></a:r><a:fld><a:t>3</a:t></a:fld></a:p></p:txBody></p:sp></p:sld>"#
            )
        };
        let (s1, s2) = (slide("Premier", "un"), slide("Second", "deux"));
        let zip = testing::build(&[
            ("ppt/presentation.xml", presentation.as_bytes(), true),
            ("ppt/_rels/presentation.xml.rels", prels.as_bytes(), true),
            ("ppt/slides/slide1.xml", s1.as_bytes(), true),
            ("ppt/slides/slide2.xml", s2.as_bytes(), true),
        ]);
        let doc = read(Kind::Slides, &zip).unwrap();
        assert_eq!(doc.sections.len(), 2);
        assert_eq!(
            doc.sections[0].title.as_deref(),
            Some("Second"),
            "ordre de presentation.xml"
        );
        let blocks = &doc.sections[0].blocks;
        assert!(
            matches!(&blocks[0], Block::Paragraph { bullet: Some(1), runs, .. } if runs[0].bold && runs[0].text == "deux")
        );
        assert!(
            matches!(&blocks[1], Block::Paragraph { bullet: None, runs, .. } if runs.len() == 1 && runs[0].text == "sans puce"),
            "pas de numéro de diapo (a:fld) : {:?}",
            blocks[1]
        );
    }

    /// Jalon 23 : un classeur abîmé (octet changé, troncature, morceau
    /// effacé), à chaque position : erreur ou résultat, jamais de panique.
    /// Les autres formats le sont dans `tests/corrupt_files.rs`, à partir
    /// des fixtures (il n'y a pas de fixture XLSX).
    #[test]
    fn xlsx_abime_ne_panique_jamais() {
        let workbook = r#"<workbook xmlns:r="r"><sheets><sheet name="N" r:id="rId1"/></sheets></workbook>"#;
        let rels =
            r#"<Relationships><Relationship Id="rId1" Target="worksheets/sheet1.xml"/></Relationships>"#;
        let styles = r#"<styleSheet><numFmts count="1"><numFmt numFmtId="164" formatCode="0.00"/></numFmts><cellXfs><xf numFmtId="164"/></cellXfs></styleSheet>"#;
        let shared = r#"<sst><si><t>Nom</t></si></sst>"#;
        let sheet = r#"<worksheet><sheetData><row r="1"><c r="A1" t="s"><v>0</v></c><c r="XFD1048576" s="0"><v>1.5</v></c></row></sheetData></worksheet>"#;
        for deflate in [false, true] {
            let zip = testing::build(&[
                ("xl/workbook.xml", workbook.as_bytes(), deflate),
                ("xl/_rels/workbook.xml.rels", rels.as_bytes(), deflate),
                ("xl/styles.xml", styles.as_bytes(), deflate),
                ("xl/sharedStrings.xml", shared.as_bytes(), deflate),
                ("xl/worksheets/sheet1.xml", sheet.as_bytes(), deflate),
            ]);
            assert!(read(Kind::Sheets, &zip).is_ok());
            for i in 0..zip.len() {
                let _ = read(Kind::Sheets, &zip[..i]);
                for flip in [0x01u8, 0x20, 0xFF] {
                    let mut bad = zip.clone();
                    bad[i] ^= flip;
                    let _ = read(Kind::Sheets, &bad);
                }
                let mut zeroed = zip.clone();
                zeroed[i..(i + 16).min(zip.len())].fill(0);
                let _ = read(Kind::Sheets, &zeroed);
            }
        }
    }

    #[test]
    fn xlsx_feuilles() {
        let workbook =
            r#"<workbook xmlns:r="r"><sheets><sheet name="Notes" r:id="rId1"/></sheets></workbook>"#;
        let rels =
            r#"<Relationships><Relationship Id="rId1" Target="worksheets/sheet1.xml"/></Relationships>"#;
        let shared = r#"<sst><si><t>Nom</t></si><si><r><t>Mo</t></r><r><t>yenne</t></r></si></sst>"#;
        let sheet = r#"<worksheet><sheetData>
            <row r="1"><c r="A1" t="s"><v>0</v></c><c r="C1" t="s"><v>1</v></c></row>
            <row r="2"><c r="A2" t="inlineStr"><is><t>Ada</t></is></c><c r="C2"><v>15.5</v></c><c r="D2" t="b"><v>1</v></c></row>
            <row r="3"/>
        </sheetData></worksheet>"#;
        let zip = testing::build(&[
            ("xl/workbook.xml", workbook.as_bytes(), true),
            ("xl/_rels/workbook.xml.rels", rels.as_bytes(), true),
            ("xl/sharedStrings.xml", shared.as_bytes(), true),
            ("xl/worksheets/sheet1.xml", sheet.as_bytes(), true),
        ]);
        let doc = read(Kind::Sheets, &zip).unwrap();
        assert_eq!(doc.sections[0].title.as_deref(), Some("Notes"));
        let Block::Table { rows } = &doc.sections[0].blocks[0] else {
            panic!()
        };
        assert_eq!(rows[0], ["Nom", "", "Moyenne", ""]);
        assert_eq!(rows[1], ["Ada", "", "15,5", "VRAI"], "nombre au format Standard");
        assert_eq!(rows.len(), 2, "ligne vide de la fin retirée");
    }

    /// Jalon 19 : les formats des cellules (styles intégrés et déclarés), et
    /// les dates d'un classeur de 1904.
    #[test]
    fn xlsx_formats_des_cellules() {
        let styles = r##"<styleSheet><numFmts count="2"><numFmt numFmtId="164" formatCode="#,##0.00\ &quot;€&quot;"/><numFmt numFmtId="165" formatCode="[&gt;100]0;0.0"/></numFmts>
            <cellStyleXfs><xf numFmtId="0"/></cellStyleXfs>
            <cellXfs count="6"><xf numFmtId="0"/><xf numFmtId="14"/><xf numFmtId="10"/><xf numFmtId="164"/><xf numFmtId="165"/><xf numFmtId="22"/></cellXfs></styleSheet>"##;
        let sheet = r#"<worksheet><sheetData><row r="1">
            <c r="A1" s="1"><v>45231</v></c><c r="B1" s="2"><v>0.1234</v></c><c r="C1" s="3"><v>1234.5</v></c>
            <c r="D1" s="4"><v>150</v></c><c r="E1"><v>0.30000000000000004</v></c><c r="F1" s="5"><v>45231.75</v></c>
            <c r="G1" s="1" t="str"><v>texte</v></c><c r="H1" s="9"><v>2</v></c></row></sheetData></worksheet>"#;
        let book = |pr: &str| {
            format!(r#"<workbook xmlns:r="r">{pr}<sheets><sheet name="F" r:id="rId1"/></sheets></workbook>"#)
        };
        let rels =
            r#"<Relationships><Relationship Id="rId1" Target="worksheets/sheet1.xml"/></Relationships>"#;
        let row = |workbook: &str| {
            let zip = testing::build(&[
                ("xl/workbook.xml", workbook.as_bytes(), true),
                ("xl/_rels/workbook.xml.rels", rels.as_bytes(), true),
                ("xl/styles.xml", styles.as_bytes(), true),
                ("xl/worksheets/sheet1.xml", sheet.as_bytes(), true),
            ]);
            let doc = read(Kind::Sheets, &zip).unwrap();
            let Block::Table { rows } = &doc.sections[0].blocks[0] else {
                panic!()
            };
            rows[0].clone()
        };
        let r = row(&book(""));
        assert_eq!(r[0], "01/11/2023", "date courte (format intégré 14)");
        assert_eq!(r[1], "12,34%");
        assert_eq!(r[2], "1\u{202f}234,50 €");
        assert_eq!(r[3], "150", "condition non comprise : valeur brute");
        assert_eq!(r[4], "0,3", "Standard");
        assert_eq!(r[5], "01/11/2023 18:00");
        assert_eq!(r[6], "texte", "une formule texte n'est pas un nombre");
        assert_eq!(r[7], "2", "style inconnu : Standard");
        // Classeur de 1904 : 45231 jours après le 1er janvier 1904.
        let r = row(&book(r#"<workbookPr date1904="1"/>"#));
        assert_eq!(r[0], "02/11/2027");
    }

    #[test]
    fn limites_et_fichiers_abimes() {
        assert!(read(Kind::Word, b"pas un zip").is_err());
        let zip = testing::build(&[("autre.xml", b"<a/>", true)]);
        assert!(read(Kind::Word, &zip).is_err());
        assert!(read(Kind::Slides, &zip).is_err());
        assert!(read(Kind::Sheets, &zip).is_err());
        // Beaucoup de paragraphes : coupé à MAX_BLOCKS, et dit.
        let mut body = String::from("<w:document><w:body>");
        for i in 0..(MAX_BLOCKS + 50) {
            body.push_str(&format!("<w:p><w:r><w:t>p{i}</w:t></w:r></w:p>"));
        }
        body.push_str("</w:body></w:document>");
        let zip = testing::build(&[("word/document.xml", body.as_bytes(), true)]);
        let doc = read(Kind::Word, &zip).unwrap();
        assert!(doc.truncated);
        assert_eq!(doc.sections[0].blocks.len(), MAX_BLOCKS);
    }

    #[test]
    fn fixtures_reelles() {
        let root = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures/office");
        let docx = std::fs::read(root.join("cours_integrales.docx")).unwrap();
        let doc = read(Kind::Word, &docx).unwrap();
        assert!(!doc.sections[0].blocks.is_empty());
        let pptx = std::fs::read(root.join("td_series.pptx")).unwrap();
        let doc = read(Kind::Slides, &pptx).unwrap();
        assert!(!doc.sections.is_empty());
    }

    /// Jalon 19 : la fixture enregistrée par PowerPoint. Ses espaces réservés
    /// n'ont pas de place dans la diapo, ni dans leur disposition : elle vient
    /// du masque (titre en 838 200, 365 125 ; 10 515 600 × 1 325 563 EMU).
    #[test]
    fn diapos_de_powerpoint_a_leur_place() {
        let root = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures/office");
        let doc = read(Kind::Slides, &std::fs::read(root.join("td_series.pptx")).unwrap()).unwrap();
        for (i, s) in doc.sections.iter().enumerate() {
            let layout = s
                .layout
                .as_ref()
                .unwrap_or_else(|| panic!("diapo {i} sans mise en page"));
            assert_eq!((layout.width, layout.height), (960, 540));
            let title = layout.frames.iter().find(|f| f.title).expect("cadre du titre");
            assert_eq!((title.x, title.y, title.w, title.h), (687, 532, 8625, 1932));
            assert_eq!(layout.title_size, 4400);
            // L'ancrage aussi vient du masque (`anchor="ctr"` pour le titre).
            assert_eq!(title.anchor, Anchor::Middle);
            let body = layout.frames.iter().find(|f| !f.title).expect("cadre du corps");
            assert_eq!((body.x, body.y, body.w, body.h), (687, 2662, 8625, 6344));
            assert_eq!(body.anchor, Anchor::Top);
            // Les paragraphes du corps ont la taille du masque (niveau 1 : 28 pt).
            let Block::Paragraph { size, .. } = &s.blocks[body.blocks.0] else {
                panic!()
            };
            assert_eq!(*size, Some(2800));
        }
    }

    /// Jalon 19 : place propre, groupe, réduction du texte, ancrage, taille et
    /// alignement ; une forme sans place garde la lecture linéaire.
    #[test]
    fn diapos_groupes_et_repli() {
        let presentation = r#"<p:presentation xmlns:p="p" xmlns:r="r"><p:sldSz cx="10000" cy="5000"/><p:sldIdLst><p:sldId r:id="rId1"/><p:sldId r:id="rId2"/></p:sldIdLst></p:presentation>"#;
        let prels = r#"<Relationships><Relationship Id="rId1" Target="slides/slide1.xml"/><Relationship Id="rId2" Target="slides/slide2.xml"/></Relationships>"#;
        let s1 = r#"<p:sld xmlns:p="p" xmlns:a="a"><p:cSld><p:spTree>
            <p:sp><p:spPr><a:xfrm><a:off x="1000" y="500"/><a:ext cx="4000" cy="1000"/></a:xfrm></p:spPr>
              <p:txBody><a:bodyPr anchor="ctr"><a:normAutofit fontScale="62500"/></a:bodyPr><a:p><a:pPr algn="ctr"/><a:r><a:rPr sz="3200"/><a:t>centré</a:t></a:r></a:p></p:txBody></p:sp>
            <p:grpSp><p:grpSpPr><a:xfrm><a:off x="5000" y="2500"/><a:ext cx="4000" cy="2000"/><a:chOff x="0" y="0"/><a:chExt cx="2000" cy="1000"/></a:xfrm></p:grpSpPr>
              <p:sp><p:spPr><a:xfrm><a:off x="1000" y="500"/><a:ext cx="1000" cy="500"/></a:xfrm></p:spPr><p:txBody><a:p><a:r><a:t>groupé</a:t></a:r></a:p></p:txBody></p:sp>
            </p:grpSp>
            <p:sp><p:spPr><a:xfrm><a:off x="0" y="0"/><a:ext cx="10" cy="10"/></a:xfrm></p:spPr></p:sp>
            </p:spTree></p:cSld></p:sld>"#;
        let s2 = r#"<p:sld xmlns:p="p" xmlns:a="a"><p:cSld><p:spTree>
            <p:sp><p:spPr><a:xfrm><a:off x="0" y="0"/><a:ext cx="100" cy="100"/></a:xfrm></p:spPr><p:txBody><a:p><a:r><a:t>placé</a:t></a:r></a:p></p:txBody></p:sp>
            <p:sp><p:nvSpPr><p:nvPr><p:ph type="body" idx="7"/></p:nvPr></p:nvSpPr><p:spPr/><p:txBody><a:p><a:r><a:t>sans place</a:t></a:r></a:p></p:txBody></p:sp>
            </p:spTree></p:cSld></p:sld>"#;
        let zip = testing::build(&[
            ("ppt/presentation.xml", presentation.as_bytes(), true),
            ("ppt/_rels/presentation.xml.rels", prels.as_bytes(), true),
            ("ppt/slides/slide1.xml", s1.as_bytes(), true),
            ("ppt/slides/slide2.xml", s2.as_bytes(), true),
        ]);
        let doc = read(Kind::Slides, &zip).unwrap();
        let layout = doc.sections[0].layout.as_ref().expect("mise en page");
        assert_eq!(layout.frames.len(), 2, "la forme vide n'a pas de cadre");
        let a = &layout.frames[0];
        assert_eq!((a.x, a.y, a.w, a.h), (1000, 1000, 4000, 2000));
        assert_eq!((a.font_scale, a.anchor), (62_500, Anchor::Middle));
        let Block::Paragraph { align, runs, .. } = &doc.sections[0].blocks[0] else {
            panic!()
        };
        assert_eq!(*align, Some(Align::Center));
        assert_eq!(runs[0].size, Some(3200));
        // Groupe : (1000, 500) dans un repère 2000 × 1000 posé en (5000, 2500),
        // deux fois plus grand → (7000, 3500), 2000 × 1000 EMU.
        let g = &layout.frames[1];
        assert_eq!((g.x, g.y, g.w, g.h), (7000, 7000, 2000, 2000));
        assert_eq!(g.blocks, (1, 2));
        // Une forme sans place (ni disposition ni masque) : lecture linéaire.
        assert!(doc.sections[1].layout.is_none());
        assert_eq!(doc.sections[1].blocks.len(), 2);
    }
    /// Jalon 20 : la fixture enregistrée par PowerPoint (thème Office) : fond
    /// blanc (`bg1` du masque), titre noir (`tx1`).
    #[test]
    fn diapos_de_powerpoint_en_couleurs() {
        let root = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures/office");
        let doc = read(Kind::Slides, &std::fs::read(root.join("td_series.pptx")).unwrap()).unwrap();
        for s in &doc.sections {
            let layout = s.layout.as_ref().unwrap();
            assert_eq!(layout.background, Some(0xffffff));
            let title = layout.frames.iter().find(|f| f.title).unwrap();
            assert_eq!(title.text_color, Some(0x000000));
            assert_eq!(title.fill, None);
        }
    }

    /// Jalon 20 : une présentation complète écrite à la main (thème, masque
    /// sombre, disposition vide) autour des diapos données.
    fn colored_pptx(slides: &[&str]) -> Vec<u8> {
        let theme = r#"<a:theme xmlns:a="a"><a:themeElements><a:clrScheme name="t">
            <a:dk1><a:srgbClr val="000000"/></a:dk1><a:lt1><a:srgbClr val="FFFFFF"/></a:lt1>
            <a:dk2><a:srgbClr val="1F2A44"/></a:dk2><a:lt2><a:srgbClr val="EEEEEE"/></a:lt2>
            <a:accent1><a:srgbClr val="4472C4"/></a:accent1><a:accent2><a:srgbClr val="ED7D31"/></a:accent2>
          </a:clrScheme><a:fmtScheme>
            <a:fillStyleLst><a:solidFill><a:schemeClr val="phClr"/></a:solidFill></a:fillStyleLst>
            <a:bgFillStyleLst><a:solidFill><a:schemeClr val="phClr"/></a:solidFill></a:bgFillStyleLst>
          </a:fmtScheme></a:themeElements></a:theme>"#;
        // Masque sombre : le texte est lt1, le fond dk2.
        let master = r#"<p:sldMaster xmlns:p="p" xmlns:a="a"><p:cSld>
            <p:bg><p:bgRef idx="1001"><a:schemeClr val="bg1"/></p:bgRef></p:bg>
            <p:spTree/></p:cSld>
            <p:clrMap bg1="dk2" tx1="lt1" bg2="dk1" tx2="lt2" accent1="accent1" accent2="accent2"/>
            <p:txStyles><p:titleStyle><a:lvl1pPr><a:defRPr sz="4000"><a:solidFill><a:schemeClr val="tx1"/></a:solidFill></a:defRPr></a:lvl1pPr></p:titleStyle></p:txStyles>
            </p:sldMaster>"#;
        let layout = r#"<p:sldLayout xmlns:p="p" xmlns:a="a"><p:cSld><p:spTree/></p:cSld></p:sldLayout>"#;
        let ids: String = (1..=slides.len())
            .map(|i| format!(r#"<p:sldId r:id="rId{i}"/>"#))
            .collect();
        let presentation = format!(
            r#"<p:presentation xmlns:p="p" xmlns:r="r"><p:sldSz cx="10000" cy="5000"/><p:sldIdLst>{ids}</p:sldIdLst></p:presentation>"#
        );
        let targets: String = (1..=slides.len())
            .map(|i| format!(r#"<Relationship Id="rId{i}" Target="slides/slide{i}.xml"/>"#))
            .collect();
        let prels = format!("<Relationships>{targets}</Relationships>");
        let slide_rels = r#"<Relationships><Relationship Id="rId1" Type="http://x/slideLayout" Target="../slideLayouts/slideLayout1.xml"/><Relationship Id="rId9" Target="../media/image1.png"/></Relationships>"#;
        let layout_rels = r#"<Relationships><Relationship Id="rId1" Type="http://x/slideMaster" Target="../slideMasters/slideMaster1.xml"/></Relationships>"#;
        let master_rels = r#"<Relationships><Relationship Id="rId1" Type="http://x/theme" Target="../theme/theme1.xml"/></Relationships>"#;
        let names: Vec<String> = (1..=slides.len())
            .map(|i| format!("ppt/slides/slide{i}.xml"))
            .collect();
        let rel_names: Vec<String> = (1..=slides.len())
            .map(|i| format!("ppt/slides/_rels/slide{i}.xml.rels"))
            .collect();
        let mut files: Vec<(&str, &[u8], bool)> = vec![
            ("ppt/presentation.xml", presentation.as_bytes(), true),
            ("ppt/_rels/presentation.xml.rels", prels.as_bytes(), true),
            ("ppt/slideLayouts/slideLayout1.xml", layout.as_bytes(), true),
            (
                "ppt/slideLayouts/_rels/slideLayout1.xml.rels",
                layout_rels.as_bytes(),
                true,
            ),
            ("ppt/slideMasters/slideMaster1.xml", master.as_bytes(), true),
            (
                "ppt/slideMasters/_rels/slideMaster1.xml.rels",
                master_rels.as_bytes(),
                true,
            ),
            ("ppt/theme/theme1.xml", theme.as_bytes(), true),
            ("ppt/media/image1.png", PNG, false),
        ];
        for (name, xml) in names.iter().zip(slides) {
            files.push((name, xml.as_bytes(), true));
        }
        for name in &rel_names {
            files.push((name, slide_rels.as_bytes(), true));
        }
        testing::build(&files)
    }

    #[test]
    fn diapos_en_couleurs() {
        let sp = |inner: &str| {
            format!(r#"<p:sld xmlns:p="p" xmlns:a="a" xmlns:r="r"><p:cSld>{inner}</p:cSld></p:sld>"#)
        };
        // 1. Fond du masque (bg1 → dk2), titre lt1 ; une forme pleine accent1 dont
        //    le style donne un texte blanc ; une ellipse sans texte ; une étoile
        //    (forme non dessinée) ; un passage jaune.
        let s1 = sp(r#"<p:spTree>
            <p:sp><p:nvSpPr><p:nvPr><p:ph type="title"/></p:nvPr></p:nvSpPr>
              <p:spPr><a:xfrm><a:off x="500" y="250"/><a:ext cx="9000" cy="1000"/></a:xfrm></p:spPr>
              <p:txBody><a:p><a:r><a:t>Titre</a:t></a:r></a:p></p:txBody></p:sp>
            <p:sp><p:spPr><a:xfrm><a:off x="500" y="1500"/><a:ext cx="4000" cy="2000"/></a:xfrm><a:prstGeom prst="roundRect"/></p:spPr>
              <p:style><a:lnRef idx="2"><a:schemeClr val="accent1"><a:shade val="50000"/></a:schemeClr></a:lnRef>
                <a:fillRef idx="1"><a:schemeClr val="accent1"/></a:fillRef>
                <a:fontRef idx="minor"><a:schemeClr val="lt1"/></a:fontRef></p:style>
              <p:txBody><a:p><a:r><a:t>dans la forme </a:t></a:r><a:r><a:rPr><a:solidFill><a:srgbClr val="FFFF00"/></a:solidFill></a:rPr><a:t>jaune</a:t></a:r></a:p></p:txBody></p:sp>
            <p:sp><p:spPr><a:xfrm><a:off x="6000" y="1500"/><a:ext cx="2000" cy="2000"/></a:xfrm><a:prstGeom prst="ellipse"/>
              <a:solidFill><a:schemeClr val="accent2"/></a:solidFill><a:ln><a:noFill/></a:ln></p:spPr></p:sp>
            <p:sp><p:spPr><a:xfrm><a:off x="0" y="0"/><a:ext cx="100" cy="100"/></a:xfrm><a:prstGeom prst="star5"/>
              <a:solidFill><a:srgbClr val="00FF00"/></a:solidFill></p:spPr></p:sp>
            </p:spTree>"#);
        // 2. Fond en image : couleurs impossibles à dire.
        let s2 = sp(
            r#"<p:bg><p:bgPr><a:blipFill><a:blip r:embed="rId9"/></a:blipFill></p:bgPr></p:bg><p:spTree>
            <p:sp><p:spPr><a:xfrm><a:off x="0" y="0"/><a:ext cx="5000" cy="1000"/></a:xfrm>
              <a:solidFill><a:srgbClr val="FF0000"/></a:solidFill></p:spPr>
              <p:txBody><a:p><a:r><a:t>texte</a:t></a:r></a:p></p:txBody></p:sp></p:spTree>"#,
        );
        // 3. Fond blanc (la diapo), texte presque blanc : illisible.
        let s3 = sp(
            r#"<p:bg><p:bgPr><a:solidFill><a:srgbClr val="FFFFFF"/></a:solidFill></p:bgPr></p:bg><p:spTree>
            <p:sp><p:spPr><a:xfrm><a:off x="0" y="0"/><a:ext cx="5000" cy="1000"/></a:xfrm></p:spPr>
              <p:txBody><a:p><a:r><a:rPr><a:solidFill><a:srgbClr val="F4F4F4"/></a:solidFill></a:rPr><a:t>pâle</a:t></a:r></a:p></p:txBody></p:sp>
            <p:sp><p:spPr><a:xfrm><a:off x="0" y="2000"/><a:ext cx="1000" cy="1000"/></a:xfrm><a:prstGeom prst="rect"/>
              <a:solidFill><a:srgbClr val="0000FF"/></a:solidFill></p:spPr></p:sp></p:spTree>"#,
        );
        let doc = read(Kind::Slides, &colored_pptx(&[&s1, &s2, &s3])).unwrap();

        let l = doc.sections[0].layout.as_ref().expect("diapo 1 placée");
        assert_eq!(l.background, Some(0x1f2a44), "bgRef 1001 dans bg1 → dk2");
        assert_eq!(l.frames.len(), 3, "titre, forme, ellipse ; l'étoile est ignorée");
        let title = &l.frames[0];
        assert!(title.title);
        assert_eq!(title.text_color, Some(0xffffff), "tx1 → lt1");
        let shape = &l.frames[1];
        assert_eq!(shape.geometry, Geometry::RoundRect);
        assert_eq!(shape.fill, Some(0x4472c4), "fillRef 1 : uni, accent1");
        assert_eq!(shape.text_color, Some(0xffffff), "fontRef : lt1");
        let line = shape.line.expect("lnRef 2");
        assert_eq!(line.width, 12_700);
        assert!(line.color < 0x4472c4, "accent1 assombri");
        let Block::Paragraph { runs, .. } = &doc.sections[0].blocks[shape.blocks.0] else {
            panic!()
        };
        assert_eq!(runs.len(), 2, "couleur différente : passage à part");
        assert_eq!((runs[0].color, runs[1].color), (None, Some(0xffff00)));
        let ellipse = &l.frames[2];
        assert_eq!(ellipse.blocks.0, ellipse.blocks.1, "sans texte");
        assert_eq!(
            (ellipse.geometry, ellipse.fill, ellipse.line),
            (Geometry::Ellipse, Some(0xed7d31), None)
        );

        // 2 : placée, mais sans couleurs ni remplissages.
        let l = doc.sections[1].layout.as_ref().expect("diapo 2 placée");
        assert_eq!(l.background, None);
        assert_eq!(l.frames[0].fill, None);

        // 3 : texte illisible → sans couleurs ; le rectangle sans texte disparaît.
        let l = doc.sections[2].layout.as_ref().expect("diapo 3 placée");
        assert_eq!(l.background, None);
        assert_eq!(l.frames.len(), 1);
        let Block::Paragraph { runs, .. } = &doc.sections[2].blocks[0] else {
            panic!()
        };
        assert_eq!(runs[0].color, None);
    }
    /// Jalon 20 : un graphique en barres, tel que l'écrit Office (données en
    /// cache, couleur de série écrite).
    const CHART: &str = r#"<c:chartSpace xmlns:c="c" xmlns:a="a"><c:chart><c:plotArea>
        <c:barChart><c:barDir val="col"/><c:grouping val="clustered"/>
          <c:ser><c:tx><c:v>Notes</c:v></c:tx>
            <c:spPr><a:solidFill><a:srgbClr val="70AD47"/></a:solidFill></c:spPr>
            <c:cat><c:strRef><c:strCache><c:pt idx="0"><c:v>Maths</c:v></c:pt><c:pt idx="1"><c:v>Physique</c:v></c:pt></c:strCache></c:strRef></c:cat>
            <c:val><c:numRef><c:numCache><c:pt idx="0"><c:v>14</c:v></c:pt><c:pt idx="1"><c:v>12.5</c:v></c:pt></c:numCache></c:numRef></c:val>
          </c:ser></c:barChart></c:plotArea></c:chart></c:chartSpace>"#;

    /// Jalon 20 : les graphiques d'un DOCX (à leur place dans le texte), d'un
    /// XLSX (sous les cellules) et d'un PPTX (dans le cadre de leur forme) ;
    /// un graphique d'Office 2016 (`chartEx`) est compté, pas montré.
    #[test]
    fn graphiques_des_trois_formats() {
        // DOCX.
        let document = r#"<w:document xmlns:w="w" xmlns:c="c" xmlns:cx="cx" xmlns:r="r"><w:body>
            <w:p><w:r><w:t>Avant</w:t></w:r></w:p>
            <w:p><w:r><w:drawing><c:chart r:id="rId5"/></w:drawing></w:r></w:p>
            <w:p><w:r><w:drawing><cx:chart r:id="rId6"/></w:drawing></w:r></w:p>
            <w:p><w:r><w:t>Après</w:t></w:r></w:p></w:body></w:document>"#;
        let rels = r#"<Relationships>
            <Relationship Id="rId5" Type="http://x/relationships/chart" Target="charts/chart1.xml"/>
            <Relationship Id="rId6" Type="http://x/relationships/chartEx" Target="charts/chartEx1.xml"/></Relationships>"#;
        let zip = testing::build(&[
            ("word/document.xml", document.as_bytes(), true),
            ("word/_rels/document.xml.rels", rels.as_bytes(), true),
            ("word/charts/chart1.xml", CHART.as_bytes(), true),
        ]);
        let doc = read(Kind::Word, &zip).unwrap();
        assert_eq!(doc.charts.len(), 1);
        assert_eq!(doc.skipped_charts, 1, "chartEx");
        let kinds: Vec<&str> = doc.sections[0]
            .blocks
            .iter()
            .map(|b| match b {
                Block::Chart { .. } => "graphique",
                Block::Paragraph { .. } => "paragraphe",
                _ => "autre",
            })
            .collect();
        assert_eq!(kinds, ["paragraphe", "graphique", "paragraphe"]);
        let chart = &doc.charts[0];
        assert_eq!(chart.categories, ["Maths", "Physique"]);
        assert_eq!(chart.series[0].name, "Notes");
        assert_eq!(chart.series[0].values, [Some(14.0), Some(12.5)]);
        assert_eq!(chart.series[0].color, Some(0x70ad47));

        // XLSX : feuille → dessin → graphique.
        let workbook =
            r#"<workbook xmlns:r="r"><sheets><sheet name="Notes" r:id="rId1"/></sheets></workbook>"#;
        let wrels =
            r#"<Relationships><Relationship Id="rId1" Target="worksheets/sheet1.xml"/></Relationships>"#;
        let sheet = r#"<worksheet><sheetData><row r="1"><c r="A1"><v>1</v></c></row></sheetData><drawing r:id="rId1"/></worksheet>"#;
        let srels = r#"<Relationships><Relationship Id="rId1" Type="http://x/relationships/drawing" Target="../drawings/drawing1.xml"/></Relationships>"#;
        let drawing = r#"<xdr:wsDr xmlns:xdr="x" xmlns:c="c" xmlns:r="r"><xdr:twoCellAnchor><xdr:graphicFrame><a:graphic><a:graphicData><c:chart r:id="rId1"/></a:graphicData></a:graphic></xdr:graphicFrame></xdr:twoCellAnchor></xdr:wsDr>"#;
        let drels = r#"<Relationships><Relationship Id="rId1" Type="http://x/relationships/chart" Target="../charts/chart1.xml"/></Relationships>"#;
        let zip = testing::build(&[
            ("xl/workbook.xml", workbook.as_bytes(), true),
            ("xl/_rels/workbook.xml.rels", wrels.as_bytes(), true),
            ("xl/worksheets/sheet1.xml", sheet.as_bytes(), true),
            ("xl/worksheets/_rels/sheet1.xml.rels", srels.as_bytes(), true),
            ("xl/drawings/drawing1.xml", drawing.as_bytes(), true),
            ("xl/drawings/_rels/drawing1.xml.rels", drels.as_bytes(), true),
            ("xl/charts/chart1.xml", CHART.as_bytes(), true),
        ]);
        let doc = read(Kind::Sheets, &zip).unwrap();
        assert!(matches!(
            doc.sections[0].blocks[..],
            [Block::Table { .. }, Block::Chart { index: 0 }]
        ));
        assert_eq!(doc.charts[0].series[0].values, [Some(14.0), Some(12.5)]);

        // PPTX : dans le cadre de sa forme (graphicFrame).
        let presentation = r#"<p:presentation xmlns:p="p" xmlns:r="r"><p:sldSz cx="10000" cy="5000"/><p:sldIdLst><p:sldId r:id="rId1"/></p:sldIdLst></p:presentation>"#;
        let prels = r#"<Relationships><Relationship Id="rId1" Target="slides/slide1.xml"/></Relationships>"#;
        let slide = r#"<p:sld xmlns:p="p" xmlns:a="a" xmlns:c="c" xmlns:r="r"><p:cSld><p:spTree>
            <p:graphicFrame><p:xfrm><a:off x="1000" y="1000"/><a:ext cx="8000" cy="3000"/></p:xfrm>
              <a:graphic><a:graphicData><c:chart r:id="rId2"/></a:graphicData></a:graphic></p:graphicFrame>
            </p:spTree></p:cSld></p:sld>"#;
        let slrels = r#"<Relationships><Relationship Id="rId2" Type="http://x/relationships/chart" Target="../charts/chart1.xml"/></Relationships>"#;
        let zip = testing::build(&[
            ("ppt/presentation.xml", presentation.as_bytes(), true),
            ("ppt/_rels/presentation.xml.rels", prels.as_bytes(), true),
            ("ppt/slides/slide1.xml", slide.as_bytes(), true),
            ("ppt/slides/_rels/slide1.xml.rels", slrels.as_bytes(), true),
            ("ppt/charts/chart1.xml", CHART.as_bytes(), true),
        ]);
        let doc = read(Kind::Slides, &zip).unwrap();
        assert_eq!(doc.charts.len(), 1);
        let layout = doc.sections[0].layout.as_ref().expect("placée");
        assert_eq!(layout.frames.len(), 1);
        assert_eq!((layout.frames[0].x, layout.frames[0].w), (1000, 8000));
        assert!(matches!(doc.sections[0].blocks[..], [Block::Chart { index: 0 }]));
    }
    /// Jalon 20 : un titre blanc sur une photo pleine page, la diapo étant
    /// blanche dessous : le fond réel du texte est l'image, le contraste n'est
    /// pas jugé, les couleurs restent.
    #[test]
    fn texte_blanc_sur_une_photo() {
        let slide = r#"<p:sld xmlns:p="p" xmlns:a="a" xmlns:r="r"><p:cSld>
            <p:bg><p:bgPr><a:solidFill><a:srgbClr val="FFFFFF"/></a:solidFill></p:bgPr></p:bg><p:spTree>
            <p:pic><p:blipFill><a:blip r:embed="rId9"/></p:blipFill>
              <p:spPr><a:xfrm><a:off x="0" y="0"/><a:ext cx="10000" cy="5000"/></a:xfrm><a:prstGeom prst="rect"/></p:spPr></p:pic>
            <p:sp><p:spPr><a:xfrm><a:off x="500" y="2000"/><a:ext cx="9000" cy="1000"/></a:xfrm></p:spPr>
              <p:txBody><a:p><a:r><a:rPr><a:solidFill><a:srgbClr val="FFFFFF"/></a:solidFill></a:rPr><a:t>Sur la photo</a:t></a:r></a:p></p:txBody></p:sp>
            </p:spTree></p:cSld></p:sld>"#;
        let doc = read(Kind::Slides, &colored_pptx(&[slide])).unwrap();
        let l = doc.sections[0].layout.as_ref().unwrap();
        assert_eq!(l.background, Some(0xffffff));
        assert_eq!(l.frames.len(), 2);
        let Block::Paragraph { runs, .. } = &doc.sections[0].blocks[l.frames[1].blocks.0] else {
            panic!()
        };
        assert_eq!(runs[0].color, Some(0xffffff));
    }
}
