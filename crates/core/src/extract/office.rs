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
//! # Texte en double
//!
//! Un objet récent (zone de texte, SmartArt…) est souvent écrit deux fois :
//! `<mc:Choice>` pour les versions récentes d'Office, et `<mc:Fallback>` pour
//! les anciennes. On ignore le contenu de `<mc:Fallback>`, sinon chaque mot
//! compterait double (et fausserait BM25).

use std::borrow::Cow;

use super::xml::{self, Event, local_name};
use super::zip::{Archive, ZipError};
use super::{ExtractError, Extracted};
use crate::location::UnitKind;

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
    let skipped = |local: &str| local == "Fallback" || (!paragraphs && local == "fld");
    let mut in_text = 0usize;
    // Élément ignoré en cours, et profondeur d'imbrication d'éléments du même nom.
    let mut skipping: Option<(String, usize)> = None;
    for event in xml::Reader::new(xml_text) {
        match event {
            Event::Start { name, empty, .. } => {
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
    let mut parts = Parts::open(bytes)?;
    let document = parts
        .read("word/document.xml")?
        .ok_or_else(|| ExtractError::Office("word/document.xml absent : ce n'est pas un DOCX".into()))?;
    let mut out = Builder::default();
    walk_text(&document, &mut out, true);
    for extra in ["word/footnotes.xml", "word/endnotes.xml"] {
        if let Some(xml_text) = parts.read(extra)? {
            walk_text(&xml_text, &mut out, true);
        }
    }
    Ok(out.finish(UnitKind::Paragraph))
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
    let mut parts = Parts::open(bytes)?;
    let slides = slide_order(&mut parts)?;
    if slides.is_empty() {
        return Err(ExtractError::Office(
            "aucune diapositive : ce n'est pas un PPTX".into(),
        ));
    }
    let mut out = Builder::default();
    for slide in &slides {
        if let Some(xml_text) = parts.read(slide)? {
            walk_text(&xml_text, &mut out, false);
        }
        // Les notes : relation de type « notesSlide » de la diapo.
        let (dir, file) = slide.rsplit_once('/').unwrap_or(("", slide));
        if let Some(rels) = parts.read(&format!("{dir}/_rels/{file}.rels"))? {
            for (_, kind, target) in relations(&rels) {
                if kind.ends_with("/notesSlide")
                    && let Some(notes) = parts.read(&resolve(dir, &target))?
                {
                    walk_text(&notes, &mut out, false);
                }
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
