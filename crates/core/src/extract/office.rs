//! DOCX (Word) et PPTX (PowerPoint) : des archives ZIP de fichiers XML.
//!
//! ```text
//! cours.docx                         cours.pptx
//! ├── word/document.xml   le texte   ├── ppt/presentation.xml   l'ordre des diapos
//! ├── word/footnotes.xml  notes      ├── ppt/_rels/presentation.xml.rels
//! └── word/endnotes.xml              ├── ppt/slides/slide1.xml  une diapo
//!                                    ├── ppt/slides/_rels/slide1.xml.rels
//!                                    └── ppt/notesSlides/notesSlide1.xml
//! ```
//!
//! # DOCX : une unité par paragraphe
//!
//! Un DOCX n'a pas de pages : le découpage en pages dépend de la police, de
//! l'imprimante, de la version de Word. On localise donc par **paragraphe non
//! vide** (`<w:p>`), dans l'ordre du document, puis les notes de bas de page
//! et de fin. Le texte est dans les `<w:t>` ; `<w:tab/>` et `<w:br/>` donnent
//! un espace et un saut de ligne.
//!
//! # PPTX : une unité par diapositive
//!
//! L'ordre d'affichage n'est **pas** celui des noms de fichiers : une diapo
//! déplacée garde son nom `slide7.xml`. Il est donné par la liste `<p:sldId>`
//! de `presentation.xml`, dont chaque élément renvoie, via le fichier de
//! relations, au bon fichier. Le texte d'une diapo est dans les `<a:t>` ; ses
//! **notes de l'orateur** sont ajoutées à la même unité, pour qu'une recherche
//! dans les notes renvoie à la bonne diapo.
//!
//! # En-têtes et pieds de page (jalon 19)
//!
//! `word/header1.xml`, `word/footer2.xml`… : lus **après** le corps et les
//! notes, pour que les numéros des paragraphes du corps ne bougent pas. Un
//! en-tête identique à un autre (première page, pages paires) n'est compté
//! qu'une fois.
//!
//! # Texte des images (jalon 19, avec l'OCR)
//!
//! Une capture d'écran collée dans un cours, un tableau photographié dans une
//! diapo : avec l'OCR activé, chaque image (`<a:blip r:embed>`, ou
//! `<v:imagedata r:id>` des anciens documents) est lue par Tesseract et son
//! texte ajouté **à l'unité qui la contient** (son paragraphe, sa diapo). Une
//! même image n'est lue et comptée qu'une fois par document (un logo répété
//! sur chaque diapo). Sont ignorés : les dessins EMF/WMF/SVG (Tesseract ne les
//! lit pas), les images de moins de [`MIN_IMAGE`] octets (icônes, puces),
//! au-delà de [`MAX_OCR_IMAGES`] images par document, et les images des
//! en-têtes et des dispositions. Une image que Tesseract ne lit pas, ou absente
//! du cache quand on relit le document pour un extrait, ne donne aucun texte :
//! le document, lui, reste lu. La clé du cache est l'image dans l'archive
//! ([`CacheKey::part`]).
//!
//! # Texte en double
//!
//! Un objet récent (zone de texte, SmartArt…) est souvent écrit deux fois :
//! `<mc:Choice>` pour les versions récentes d'Office, et `<mc:Fallback>` pour
//! les anciennes. On ignore le contenu de `<mc:Fallback>`, sinon chaque mot
//! compterait double (et fausserait BM25).

use std::borrow::Cow;
use std::collections::HashSet;
use std::path::Path;

use super::ocr::{CacheKey, Ocr};
use super::xml::{self, Event, local_name};
use super::zip::{Archive, ZipError};
use super::{ExtractError, Extracted};
use crate::index::FileStamp;
use crate::location::UnitKind;

/// Plus petite image passée à l'OCR (en dessous : icône, puce, trait).
pub const MIN_IMAGE: usize = 2 * 1024;
/// Plus grande image passée à l'OCR.
const MAX_IMAGE: u64 = 32 << 20;
/// Au plus autant d'images lues par document : chacune coûte une seconde
/// ou plus.
pub const MAX_OCR_IMAGES: usize = 30;

/// L'OCR des images d'un DOCX ou d'un PPTX : Tesseract, et l'identité du
/// fichier pour le cache (comme [`super::pdf::PdfOcr`]).
pub struct OfficeOcr<'a> {
    pub ocr: &'a Ocr,
    pub path: &'a Path,
    pub stamp: FileStamp,
}

/// Les images d'une partie (le document Word, une diapo) à lire par l'OCR.
struct Images<'o, 'r> {
    ctx: &'o OfficeOcr<'o>,
    /// Le dossier de la partie, pour résoudre les cibles des relations.
    dir: &'r str,
    rels: &'r [(String, String, String)],
    /// Images déjà lues dans ce document (une fois chacune).
    seen: &'r mut HashSet<String>,
}

impl Images<'_, '_> {
    /// Le texte de l'image de relation `id`, ou rien.
    fn text(&mut self, parts: &mut Parts<'_>, id: &str) -> Option<String> {
        let (_, kind, target) = self.rels.iter().find(|(rid, _, _)| rid == id)?;
        if !kind.ends_with("/image") || self.seen.len() >= MAX_OCR_IMAGES {
            return None;
        }
        let part = resolve(self.dir, target);
        let extension = part.rsplit_once('.')?.1.to_ascii_lowercase();
        if !matches!(
            extension.as_str(),
            "png" | "jpg" | "jpeg" | "tif" | "tiff" | "bmp" | "gif"
        ) || !self.seen.insert(part.clone())
        {
            return None;
        }
        let bytes = parts.bytes(&part, MAX_IMAGE).ok()??;
        if bytes.len() < MIN_IMAGE {
            return None;
        }
        let key = CacheKey::part(self.ctx.path, self.ctx.stamp, &part);
        let text = self.ctx.ocr.recognize(&bytes, &extension, &key).ok()?;
        let text = text.trim();
        (!text.is_empty()).then(|| text.to_string())
    }
}

/// Taille décompressée maximale d'un fichier XML de l'archive.
const MAX_PART: u64 = 64 << 20;
/// Taille décompressée maximale cumulée pour un document.
const MAX_TOTAL: u64 = 256 << 20;

impl From<ZipError> for ExtractError {
    fn from(e: ZipError) -> Self {
        ExtractError::Office(e.to_string())
    }
}

/// Lit les parties d'une archive en tenant un budget total décompressé.
pub(super) struct Parts<'a> {
    pub(super) archive: Archive<'a>,
    budget: u64,
}

impl<'a> Parts<'a> {
    pub(super) fn open(bytes: &'a [u8]) -> Result<Self, ExtractError> {
        Ok(Parts {
            archive: Archive::open(bytes)?,
            budget: MAX_TOTAL,
        })
    }

    /// Les octets bruts d'une partie (une image), au plus `limit`, dans le budget.
    pub(super) fn bytes(&mut self, name: &str, limit: u64) -> Result<Option<Vec<u8>>, ExtractError> {
        let Some(entry) = self.archive.entry(name) else {
            return Ok(None);
        };
        // Trop grande, ou abîmée : pas d'image (le reste du document s'affiche).
        let Ok(bytes) = self.archive.read(entry, limit.min(self.budget)) else {
            return Ok(None);
        };
        self.budget -= bytes.len() as u64;
        Ok(Some(bytes))
    }

    /// Le contenu texte de la partie `name`, ou `None` si elle n'existe pas.
    pub(super) fn read(&mut self, name: &str) -> Result<Option<String>, ExtractError> {
        let Some(entry) = self.archive.entry(name) else {
            return Ok(None);
        };
        let bytes = self.archive.read(entry, MAX_PART.min(self.budget))?;
        self.budget -= bytes.len() as u64;
        // Office écrit de l'UTF-8 ; un octet invalide devient « � ».
        Ok(Some(match String::from_utf8(bytes) {
            Ok(s) => s,
            Err(e) => String::from_utf8_lossy(e.as_bytes()).into_owned(),
        }))
    }
}

/// Accumule le texte et les débuts d'unité.
#[derive(Default)]
struct Builder {
    text: String,
    starts: Vec<usize>,
    /// Début de l'unité en cours.
    current: usize,
}

impl Builder {
    /// Termine l'unité en cours si elle contient du texte, et en commence
    /// une nouvelle. Les unités vides ne sont pas comptées.
    fn break_unit(&mut self) {
        if self.text[self.current..].trim().is_empty() {
            self.text.truncate(self.current);
        } else {
            self.starts.push(self.current);
            if !self.text.ends_with('\n') {
                self.text.push('\n');
            }
            self.current = self.text.len();
        }
    }

    /// Termine l'unité en cours, même vide (une diapo vide reste une diapo).
    fn force_unit(&mut self) {
        self.starts.push(self.current);
        self.text.push('\n');
        self.current = self.text.len();
    }

    fn finish(mut self, kind: UnitKind) -> Extracted {
        self.break_unit();
        Extracted::new(kind, self.text, self.starts)
    }
}

/// Le texte d'une partie XML Office : contenu des éléments `<…:t>` (Word
/// comme PowerPoint), avec un saut d'unité à chaque paragraphe si
/// `paragraphs` est vrai.
///
/// Sont ignorés avec tout leur contenu : `<mc:Fallback>` (texte en double),
/// et dans PowerPoint `<a:fld>` (numéro de diapo, date : du bruit).
fn walk_text(xml_text: &str, out: &mut Builder, paragraphs: bool) {
    walk(xml_text, out, paragraphs, None);
}

/// Comme [`walk_text`], en lisant aussi le texte des images si `images`
/// est donné (avec `parts`, d'où elles sont tirées).
fn walk(
    xml_text: &str,
    out: &mut Builder,
    paragraphs: bool,
    mut images: Option<(&mut Images<'_, '_>, &mut Parts<'_>)>,
) {
    let skipped = |local: &str| local == "Fallback" || (!paragraphs && local == "fld");
    let mut in_text = 0usize;
    // Élément ignoré en cours, et profondeur d'imbrication d'éléments du même nom.
    let mut skipping: Option<(String, usize)> = None;
    for event in xml::Reader::new(xml_text) {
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
                    l if skipped(l) && !empty => skipping = Some((l.to_string(), 1)),
                    "t" if !empty => in_text += 1,
                    "p" if paragraphs => out.break_unit(),
                    "p" => {
                        if !out.text.is_empty() && !out.text.ends_with('\n') {
                            out.text.push('\n');
                        }
                    }
                    "tab" => out.text.push('\t'),
                    "br" | "cr" => out.text.push('\n'),
                    "blip" | "imagedata" => {
                        let key = if local == "blip" { "r:embed" } else { "r:id" };
                        if let (Some((images, parts)), Some(id)) = (images.as_mut(), xml::attr(attrs, key))
                            && let Some(text) = images.text(parts, &id)
                        {
                            if !out.text.is_empty() && !out.text.ends_with(['\n', ' ']) {
                                out.text.push('\n');
                            }
                            out.text.push_str(&text);
                            out.text.push('\n');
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
                    "p" if paragraphs => out.break_unit(),
                    "p" => out.text.push('\n'),
                    _ => {}
                }
            }
            Event::Text(t) => {
                if in_text > 0 && skipping.is_none() {
                    out.text.push_str(&t);
                }
            }
        }
    }
}

/// DOCX : une unité par paragraphe non vide.
pub fn extract_docx(bytes: &[u8]) -> Result<Extracted, ExtractError> {
    extract_docx_with(bytes, None)
}

/// DOCX, avec le texte des images si `ocr` est donné (voir l'en-tête).
pub fn extract_docx_with(bytes: &[u8], ocr: Option<&OfficeOcr<'_>>) -> Result<Extracted, ExtractError> {
    let mut parts = Parts::open(bytes)?;
    let document = parts
        .read("word/document.xml")?
        .ok_or_else(|| ExtractError::Office("word/document.xml absent : ce n'est pas un DOCX".into()))?;
    let mut out = Builder::default();
    match ocr {
        Some(ctx) => {
            let rels = parts
                .read("word/_rels/document.xml.rels")?
                .map(|r| relations(&r))
                .unwrap_or_default();
            let mut seen = HashSet::new();
            let mut images = Images {
                ctx,
                dir: "word",
                rels: &rels,
                seen: &mut seen,
            };
            walk(&document, &mut out, true, Some((&mut images, &mut parts)));
        }
        None => walk_text(&document, &mut out, true),
    }
    for extra in ["word/footnotes.xml", "word/endnotes.xml"] {
        if let Some(xml_text) = parts.read(extra)? {
            walk_text(&xml_text, &mut out, true);
        }
    }
    // Jalon 19 : en-têtes puis pieds de page, chacun une fois.
    let mut seen_texts: Vec<String> = Vec::new();
    for name in header_parts(&parts) {
        let Some(xml_text) = parts.read(&name)? else {
            continue;
        };
        out.break_unit();
        let mark = (out.text.len(), out.starts.len(), out.current);
        walk_text(&xml_text, &mut out, true);
        out.break_unit();
        let added = out.text[mark.0..].trim().to_string();
        if added.is_empty() || seen_texts.contains(&added) {
            out.text.truncate(mark.0);
            out.starts.truncate(mark.1);
            out.current = mark.2;
        } else {
            seen_texts.push(added);
        }
    }
    Ok(out.finish(UnitKind::Paragraph))
}

/// Les en-têtes puis les pieds de page d'un DOCX, dans l'ordre de leurs
/// numéros (`header1.xml`, `header2.xml`, …, puis `footer1.xml`…).
fn header_parts(parts: &Parts<'_>) -> Vec<String> {
    let mut found: Vec<(u8, u32, String)> = parts
        .archive
        .entries()
        .iter()
        .filter_map(|e| {
            let file = e.name.strip_prefix("word/")?.strip_suffix(".xml")?;
            let (kind, n) = if let Some(n) = file.strip_prefix("header") {
                (0, n)
            } else {
                (1, file.strip_prefix("footer")?)
            };
            let n = if n.is_empty() { 0 } else { n.parse().ok()? };
            Some((kind, n, e.name.clone()))
        })
        .collect();
    found.sort();
    found.into_iter().map(|(_, _, name)| name).collect()
}

/// Le chemin d'une cible de relation, relatif au dossier de la partie qui la
/// cite : `ppt/` + `slides/slide1.xml`, ou `ppt/slides/` + `../notesSlides/n.xml`.
pub(super) fn resolve(base_dir: &str, target: &str) -> String {
    if let Some(absolute) = target.strip_prefix('/') {
        return absolute.to_string();
    }
    let mut parts: Vec<&str> = base_dir.split('/').filter(|p| !p.is_empty()).collect();
    for piece in target.split('/') {
        match piece {
            "" | "." => {}
            ".." => {
                parts.pop();
            }
            p => parts.push(p),
        }
    }
    parts.join("/")
}

/// Les relations d'une partie : `(Id, Type, Target)`.
pub(super) fn relations(xml_text: &str) -> Vec<(String, String, String)> {
    xml::Reader::new(xml_text)
        .filter_map(|e| match e {
            Event::Start { name, attrs, .. } if local_name(name) == "Relationship" => {
                let get = |k| xml::attr(attrs, k).map(Cow::into_owned).unwrap_or_default();
                Some((get("Id"), get("Type"), get("Target")))
            }
            _ => None,
        })
        .collect()
}

/// Le numéro d'un fichier `ppt/slides/slide12.xml` (12), pour l'ordre de repli.
fn slide_number(name: &str) -> Option<u32> {
    name.strip_prefix("ppt/slides/slide")?
        .strip_suffix(".xml")?
        .parse()
        .ok()
}

/// Les fichiers des diapositives, dans l'ordre d'affichage.
pub(super) fn slide_order(parts: &mut Parts<'_>) -> Result<Vec<String>, ExtractError> {
    let presentation = parts.read("ppt/presentation.xml")?;
    let rels = parts.read("ppt/_rels/presentation.xml.rels")?;
    if let (Some(presentation), Some(rels)) = (presentation, rels) {
        let rels = relations(&rels);
        let ordered: Vec<String> = xml::Reader::new(&presentation)
            .filter_map(|e| match e {
                Event::Start { name, attrs, .. } if local_name(name) == "sldId" => xml::attr(attrs, "r:id"),
                _ => None,
            })
            .filter_map(|id| rels.iter().find(|(rid, _, _)| *rid == id))
            .map(|(_, _, target)| resolve("ppt", target))
            .collect();
        if !ordered.is_empty() {
            return Ok(ordered);
        }
    }
    // Repli : l'ordre des numéros de fichier.
    let mut slides: Vec<(u32, String)> = parts
        .archive
        .entries()
        .iter()
        .filter_map(|e| slide_number(&e.name).map(|n| (n, e.name.clone())))
        .collect();
    slides.sort();
    Ok(slides.into_iter().map(|(_, name)| name).collect())
}

/// PPTX : une unité par diapositive (notes de l'orateur comprises).
pub fn extract_pptx(bytes: &[u8]) -> Result<Extracted, ExtractError> {
    extract_pptx_with(bytes, None)
}

/// PPTX, avec le texte des images de chaque diapo si `ocr` est donné.
pub fn extract_pptx_with(bytes: &[u8], ocr: Option<&OfficeOcr<'_>>) -> Result<Extracted, ExtractError> {
    let mut parts = Parts::open(bytes)?;
    let slides = slide_order(&mut parts)?;
    if slides.is_empty() {
        return Err(ExtractError::Office(
            "aucune diapositive : ce n'est pas un PPTX".into(),
        ));
    }
    let mut out = Builder::default();
    let mut seen = HashSet::new();
    for slide in &slides {
        let (dir, file) = slide.rsplit_once('/').unwrap_or(("", slide));
        let rels = parts
            .read(&format!("{dir}/_rels/{file}.rels"))?
            .map(|r| relations(&r))
            .unwrap_or_default();
        if let Some(xml_text) = parts.read(slide)? {
            match ocr {
                Some(ctx) => {
                    let mut images = Images {
                        ctx,
                        dir,
                        rels: &rels,
                        seen: &mut seen,
                    };
                    walk(&xml_text, &mut out, false, Some((&mut images, &mut parts)));
                }
                None => walk_text(&xml_text, &mut out, false),
            }
        }
        // Les notes : relation de type « notesSlide » de la diapo.
        for (_, kind, target) in &rels {
            if kind.ends_with("/notesSlide")
                && let Some(notes) = parts.read(&resolve(dir, target))?
            {
                walk_text(&notes, &mut out, false);
            }
        }
        out.force_unit();
    }
    Ok(Extracted::new(UnitKind::Slide, out.text, out.starts))
}

#[cfg(test)]
mod tests {
    use super::super::zip::testing;
    use super::*;

    const W: &str = r#"xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main""#;

    fn docx(body: &str) -> Vec<u8> {
        let document = format!(
            r#"<?xml version="1.0" encoding="UTF-8"?><w:document {W}><w:body>{body}</w:body></w:document>"#
        );
        testing::build(&[("word/document.xml", document.as_bytes(), true)])
    }

    #[test]
    fn docx_paragraphes() {
        let x = extract_docx(&docx(
            "<w:p><w:r><w:t>Transformée </w:t></w:r><w:r><w:t>de Fourier</w:t></w:r></w:p>\
             <w:p></w:p>\
             <w:p><w:r><w:t>a</w:t><w:tab/><w:t>b</w:t><w:br/><w:t>c &amp; d</w:t></w:r></w:p>",
        ))
        .unwrap();
        assert_eq!(x.kind, UnitKind::Paragraph);
        // Le paragraphe vide n'est pas compté.
        assert_eq!(x.units(), vec!["Transformée de Fourier\n", "a\tb\nc & d\n"]);
    }

    #[test]
    fn docx_ignore_fallback_et_texte_supprime() {
        let x = extract_docx(&docx(
            "<w:p><mc:AlternateContent><mc:Choice><w:t>zone</w:t></mc:Choice>\
             <mc:Fallback><w:t>zone</w:t></mc:Fallback></mc:AlternateContent>\
             <w:del><w:r><w:delText>efface</w:delText></w:r></w:del></w:p>",
        ))
        .unwrap();
        assert_eq!(x.units(), vec!["zone\n"]);
    }

    #[test]
    fn docx_notes_de_bas_de_page() {
        let document =
            format!(r#"<w:document {W}><w:body><w:p><w:t>corps</w:t></w:p></w:body></w:document>"#);
        let notes =
            format!(r#"<w:footnotes {W}><w:footnote><w:p><w:t>note</w:t></w:p></w:footnote></w:footnotes>"#);
        let zip = testing::build(&[
            ("word/document.xml", document.as_bytes(), true),
            ("word/footnotes.xml", notes.as_bytes(), false),
        ]);
        assert_eq!(extract_docx(&zip).unwrap().units(), vec!["corps\n", "note\n"]);
    }

    /// Jalon 19 : le texte des images, avec le vrai Tesseract (ignoré, avec
    /// un message, s'il n'est pas installé).
    #[test]
    fn images_lues_par_l_ocr() {
        let Some(exe) = super::super::ocr::locate(None) else {
            eprintln!("Tesseract introuvable : test ignoré");
            return;
        };
        let Ok(ocr) = Ocr::new(exe, None) else { return };
        let png: &[u8] = include_bytes!("../../../../tests/fixtures/ocr/tableau_rolle.png");
        let ctx = OfficeOcr {
            ocr: &ocr,
            path: Path::new(r"C:\essai\cours.docx"),
            stamp: FileStamp::default(),
        };
        let rels = r#"<Relationships><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/image" Target="media/image1.png"/><Relationship Id="rId2" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/image" Target="media/petit.png"/><Relationship Id="rId3" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/image" Target="media/dessin.emf"/></Relationships>"#;

        // DOCX : l'image est lue dans son paragraphe ; la petite image et le
        // dessin EMF sont ignorés ; sans OCR, rien ne change.
        let document = format!(
            r#"<w:document {W} xmlns:a="a" xmlns:r="r"><w:body><w:p><w:t>avant</w:t></w:p><w:p><w:r><w:drawing><a:blip r:embed="rId1"/></w:drawing></w:r></w:p><w:p><w:t>après</w:t><a:blip r:embed="rId2"/><a:blip r:embed="rId3"/></w:p></w:body></w:document>"#
        );
        let zip = testing::build(&[
            ("word/document.xml", document.as_bytes(), true),
            ("word/_rels/document.xml.rels", rels.as_bytes(), true),
            ("word/media/image1.png", png, false),
            ("word/media/petit.png", &png[..100], false),
            ("word/media/dessin.emf", png, false),
        ]);
        let with = extract_docx_with(&zip, Some(&ctx)).unwrap();
        let units = with.units();
        assert_eq!(units.len(), 3, "{units:?}");
        assert!(units[1].contains("théorème de Rolle"), "{units:?}");
        assert_eq!(units[2], "après\n");
        assert_eq!(ocr.stats().recognized, 1, "petite image et EMF ignorés");
        assert_eq!(extract_docx(&zip).unwrap().units(), vec!["avant\n", "après\n"]);

        // PPTX : la même image sur deux diapos n'est lue et comptée qu'une fois.
        let slide = |text: &str| {
            format!(
                r#"<p:sld xmlns:a="a" xmlns:r="r"><p:cSld><p:spTree><p:sp><p:txBody><a:p><a:r><a:t>{text}</a:t></a:r></a:p></p:txBody></p:sp><p:pic><p:blipFill><a:blip r:embed="rId1"/></p:blipFill></p:pic></p:spTree></p:cSld></p:sld>"#
            )
        };
        let slide_rels = rels.replace("media/", "../media/");
        let (s1, s2) = (slide("un"), slide("deux"));
        let zip = testing::build(&[
            ("ppt/slides/slide1.xml", s1.as_bytes(), true),
            ("ppt/slides/slide2.xml", s2.as_bytes(), true),
            ("ppt/slides/_rels/slide1.xml.rels", slide_rels.as_bytes(), true),
            ("ppt/slides/_rels/slide2.xml.rels", slide_rels.as_bytes(), true),
            ("ppt/media/image1.png", png, false),
        ]);
        let units: Vec<String> = extract_pptx_with(&zip, Some(&ctx))
            .unwrap()
            .units()
            .iter()
            .map(|u| u.to_string())
            .collect();
        assert!(
            units[0].starts_with("un\n") && units[0].contains("dérivée nulle"),
            "{units:?}"
        );
        assert_eq!(units[1].trim(), "deux");
    }

    /// Jalon 19 : en-têtes puis pieds de page, après le corps et les notes,
    /// dans l'ordre de leurs numéros ; un en-tête répété compte une fois.
    #[test]
    fn docx_en_tetes_et_pieds_de_page() {
        let part =
            |root: &str, text: &str| format!(r#"<w:{root} {W}><w:p><w:t>{text}</w:t></w:p></w:{root}>"#);
        let document = format!(
            r#"<w:document {W}><w:body><w:p><w:t>corps</w:t></w:p><w:p><w:t>suite</w:t></w:p></w:body></w:document>"#
        );
        let (h1, h2, h10) = (
            part("hdr", "Thermo L2"),
            part("hdr", "Thermo L2"),
            part("hdr", "Annexe"),
        );
        let (f1, empty) = (part("ftr", "Université"), part("ftr", " "));
        let notes =
            format!(r#"<w:footnotes {W}><w:footnote><w:p><w:t>note</w:t></w:p></w:footnote></w:footnotes>"#);
        let zip = testing::build(&[
            ("word/footer1.xml", f1.as_bytes(), true),
            ("word/header10.xml", h10.as_bytes(), true),
            ("word/header2.xml", h2.as_bytes(), true),
            ("word/document.xml", document.as_bytes(), true),
            ("word/header1.xml", h1.as_bytes(), true),
            ("word/footer2.xml", empty.as_bytes(), true),
            ("word/footnotes.xml", notes.as_bytes(), true),
            ("word/headerX.xml", h10.as_bytes(), true),
        ]);
        assert_eq!(
            extract_docx(&zip).unwrap().units(),
            vec![
                "corps\n",
                "suite\n",
                "note\n",
                "Thermo L2\n",
                "Annexe\n",
                "Université\n"
            ]
        );
    }

    fn slide(text: &str) -> String {
        format!(
            r#"<p:sld><p:cSld><p:spTree><p:sp><p:txBody><a:p><a:r><a:t>{text}</a:t></a:r></a:p></p:txBody></p:sp></p:spTree></p:cSld></p:sld>"#
        )
    }

    #[test]
    fn pptx_ordre_d_affichage_et_notes() {
        // slide1.xml est affichée en 2e : l'ordre vient de presentation.xml.
        let presentation = r#"<p:presentation><p:sldIdLst><p:sldId id="256" r:id="rId3"/><p:sldId id="257" r:id="rId2"/></p:sldIdLst></p:presentation>"#;
        let rels = r#"<Relationships><Relationship Id="rId2" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/slide" Target="slides/slide1.xml"/><Relationship Id="rId3" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/slide" Target="slides/slide2.xml"/></Relationships>"#;
        let slide_rels = r#"<Relationships><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/notesSlide" Target="../notesSlides/notesSlide1.xml"/></Relationships>"#;
        let notes = r#"<p:notes><p:txBody><a:p><a:t>dire bonjour</a:t></a:p><a:p><a:fld type="slidenum"><a:t>1</a:t></a:fld></a:p></p:txBody></p:notes>"#;
        let (s1, s2) = (slide("deuxième"), slide("première"));
        let zip = testing::build(&[
            ("ppt/presentation.xml", presentation.as_bytes(), true),
            ("ppt/_rels/presentation.xml.rels", rels.as_bytes(), true),
            ("ppt/slides/slide1.xml", s1.as_bytes(), true),
            ("ppt/slides/slide2.xml", s2.as_bytes(), true),
            ("ppt/slides/_rels/slide1.xml.rels", slide_rels.as_bytes(), true),
            ("ppt/notesSlides/notesSlide1.xml", notes.as_bytes(), true),
        ]);
        let x = extract_pptx(&zip).unwrap();
        assert_eq!(x.kind, UnitKind::Slide);
        // Le numéro de diapo des notes (`<a:fld>`) n'est pas indexé.
        assert_eq!(x.units(), vec!["première\n\n", "deuxième\ndire bonjour\n\n\n"]);
    }

    #[test]
    fn pptx_sans_presentation_ordre_des_numeros() {
        let (a, b, c) = (slide("un"), slide("deux"), slide("dix"));
        let zip = testing::build(&[
            ("ppt/slides/slide10.xml", c.as_bytes(), true),
            ("ppt/slides/slide2.xml", b.as_bytes(), true),
            ("ppt/slides/slide1.xml", a.as_bytes(), true),
        ]);
        let units: Vec<String> = extract_pptx(&zip)
            .unwrap()
            .units()
            .iter()
            .map(|u| u.trim().to_string())
            .collect();
        assert_eq!(units, vec!["un", "deux", "dix"]);
    }

    #[test]
    fn chemins_relatifs() {
        assert_eq!(resolve("ppt", "slides/slide1.xml"), "ppt/slides/slide1.xml");
        assert_eq!(
            resolve("ppt/slides", "../notesSlides/n.xml"),
            "ppt/notesSlides/n.xml"
        );
        assert_eq!(resolve("ppt/slides", "/ppt/x.xml"), "ppt/x.xml");
        assert_eq!(resolve("ppt", "../../../../etc"), "etc");
    }

    #[test]
    fn pas_un_document_office() {
        assert!(extract_docx(b"pas un zip").is_err());
        let zip = testing::build(&[("autre.txt", b"rien", false)]);
        assert!(matches!(extract_docx(&zip), Err(ExtractError::Office(_))));
        assert!(matches!(extract_pptx(&zip), Err(ExtractError::Office(_))));
    }

    #[test]
    fn bombe_dans_un_docx() {
        let huge = vec![b' '; 70 << 20];
        let zip = testing::build(&[("word/document.xml", &huge, true)]);
        let err = extract_docx(&zip).unwrap_err().to_string();
        assert!(err.contains("trop gros"), "{err}");
    }
}
