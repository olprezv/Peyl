//! L'aperçu structuré des documents Office (jalon 16) : un DOCX, un PPTX ou un
//! XLSX lu **sans Office**, avec le lecteur ZIP et le lecteur XML de ce dépôt,
//! en un document à dessiner : titres, paragraphes (gras, italique,
//! souligné), listes, tableaux, images, diapositives, feuilles de calcul.
//!
//! Ce n'est pas la mise en page de Word au pixel près (pas de polices, de
//! marges, de colonnes ni de positions) : c'est **tout le contenu, lisible**,
//! pour quelques Mo de mémoire. Les modules d'aperçu d'Office (jalon 15)
//! lançaient Word en entier pour la même chose.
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
use super::office::{Parts, relations, resolve, slide_order};
use super::xml::{self, Event, local_name};

pub const MAX_BLOCKS: usize = 3_000;
pub const MAX_CHARS: usize = 300_000;
pub const MAX_IMAGES: usize = 40;
pub const MAX_IMAGE: u64 = 8 << 20;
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
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Block {
    /// `level` : 0 pour le titre du document, puis 1 à 6.
    Heading { level: u8, runs: Vec<Run> },
    /// `bullet` : niveau de liste (0 = premier), ou `None`.
    Paragraph { runs: Vec<Run>, bullet: Option<u8> },
    /// Lignes de cellules (texte seul).
    Table { rows: Vec<Vec<String>> },
    /// Une image de [`Document::images`].
    Image { index: usize },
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
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Word,
    Slides,
    Sheets,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Document {
    pub kind: Kind,
    pub sections: Vec<Section>,
    pub images: Vec<Image>,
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
            Block::Image { .. } => 0,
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
    images: Vec<usize>,
}

impl Para {
    fn push_text(&mut self, text: &str, style: &Run) {
        match self.runs.last_mut() {
            Some(last)
                if last.bold == style.bold
                    && last.italic == style.italic
                    && last.underline == style.underline =>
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
fn slides(parts: &mut Parts<'_>, doc: &mut Document, budget: &mut Budget) -> Result<(), ExtractError> {
    let order = slide_order(parts)?;
    if order.is_empty() {
        return Err(ExtractError::Office(
            "aucune diapositive : ce n'est pas un PPTX".into(),
        ));
    }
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
                    match local {
                        "Fallback" | "fld" if !empty => skipping = Some((local.to_string(), 1)),
                        "sp" if !empty => is_title = false,
                        "ph" => {
                            is_title =
                                matches!(xml::attr(attrs, "type").as_deref(), Some("title" | "ctrTitle"));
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
                            }
                        }
                        "buNone" => {
                            if let Some(p) = para.as_mut() {
                                p.bullet = None;
                            }
                        }
                        "r" if !empty => run = Run::default(),
                        "rPr" => {
                            run.bold = xml::attr(attrs, "b").is_some_and(|v| v == "1" || v == "true");
                            run.italic = xml::attr(attrs, "i").is_some_and(|v| v == "1" || v == "true");
                            run.underline = xml::attr(attrs, "u").is_some_and(|v| v != "none");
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
                                } else {
                                    let block = Block::Paragraph {
                                        runs: p.runs,
                                        bullet: p.bullet,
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
        };
        if !rows.is_empty() {
            section.blocks.push(Block::Table { rows });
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
        let Block::Paragraph { runs, bullet: None } = &blocks[1] else {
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
            matches!(&blocks[0], Block::Paragraph { bullet: Some(1), runs } if runs[0].bold && runs[0].text == "deux")
        );
        assert!(
            matches!(&blocks[1], Block::Paragraph { bullet: None, runs } if runs.len() == 1 && runs[0].text == "sans puce"),
            "pas de numéro de diapo (a:fld) : {:?}",
            blocks[1]
        );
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
}
