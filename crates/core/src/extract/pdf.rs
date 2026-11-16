//! PDF : une unité par page, via la crate `lopdf` (lecture du format seulement).
//!
//! Garde-fous :
//! - la décompression de chaque page est bornée (contre les « bombes ») ;
//! - une page illisible donne une page vide, les autres restent indexées ;
//! - une panique de `lopdf` sur un fichier corrompu est rattrapée et devient
//!   une erreur ordinaire. Un débordement de pile, lui, ne se rattrape pas en
//!   Rust : ce risque est noté dans `docs/architecture.md`.
//!
//! # PDF scannés (jalon 4)
//!
//! Une page scannée ne contient pas de texte, seulement une image. Si l'OCR
//! est activé, une page dont le texte extrait est quasi vide passe par
//! Tesseract. On ne « rend » pas la page (cela demanderait un moteur de rendu
//! PDF comme pdfium) : on récupère **l'image intégrée** la plus grande de la
//! page, ce qui suffit pour un scan, où la page entière est une image.
//!
//! | Encodage de l'image (`/Filter`) | Traitement |
//! |---|---|
//! | `DCTDecode` | c'est un JPEG : passé tel quel |
//! | `JPXDecode` | c'est un JPEG 2000 : passé tel quel |
//! | `FlateDecode` ou aucun, 8 bits gris/RVB ou 1 bit gris | décompressé, puis écrit en PNM |
//! | `CCITTFaxDecode`, `JBIG2Decode`, prédicteurs… | jalon 20 : page rendue par Windows, puis lue |
//!
//! Le PNM (PGM, PPM, PBM) est le format d'image le plus simple qui soit : un
//! en-tête texte (`P5 largeur hauteur 255`) suivi des pixels bruts.

use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::Path;

use lopdf::Document;
use lopdf::xobject::PdfImage;

use super::ocr::{CacheKey, Ocr};
use super::{ExtractError, Extracted};
use crate::index::FileStamp;
use crate::location::UnitKind;

/// Taille décompressée maximale du contenu d'une page.
const MAX_PAGE_DECOMPRESSED: usize = 64 * 1024 * 1024;
/// En dessous de ce nombre de caractères alphanumériques, une page est
/// considérée comme scannée (un numéro de page seul ne suffit pas à dire
/// qu'il y a du texte).
const SCANNED_THRESHOLD: usize = 16;
/// Dimensions maximales d'une image passée à l'OCR (pixels).
const MAX_IMAGE_PIXELS: i64 = 100_000_000;
/// Grand côté d'une page rendue par Windows pour l'OCR (jalon 20) : environ
/// 280 points par pouce pour une page A4.
const OCR_RENDER_SIZE: u32 = 3_300;

/// L'OCR d'un fichier PDF : Tesseract, et l'identité du fichier pour le cache.
pub struct PdfOcr<'a> {
    pub ocr: &'a Ocr,
    pub path: &'a Path,
    pub stamp: FileStamp,
}

pub fn extract(bytes: &[u8], ocr: Option<&PdfOcr<'_>>) -> Result<Extracted, ExtractError> {
    let doc = catch_unwind(|| Document::load_mem(bytes))
        .map_err(|_| ExtractError::Pdf("fichier corrompu (panique du lecteur)".into()))?
        .map_err(|e| ExtractError::Pdf(e.to_string()))?;

    let mut text = String::new();
    let mut starts = Vec::new();
    let mut pages_needing_ocr = 0;
    for (number, page) in doc.get_pages() {
        starts.push(text.len());
        let page_text = catch_unwind(AssertUnwindSafe(|| {
            doc.extract_text_with_limit(&[number], MAX_PAGE_DECOMPRESSED)
        }));
        let page_text = match page_text {
            Ok(Ok(t)) => t,
            _ => String::new(),
        };
        let alphanumeric = page_text.chars().filter(|c| c.is_alphanumeric()).count();
        let scanned = alphanumeric < SCANNED_THRESHOLD;
        if scanned
            && let Some(ocr) = ocr
            && let Some(recognized) = ocr_page(&doc, page, number, ocr)
        {
            text.push_str(&recognized);
        } else {
            if scanned && ocr.is_none() && has_images(&doc, page) {
                pages_needing_ocr += 1;
            }
            text.push_str(&page_text);
        }
        text.push('\n');
    }
    let mut extracted = Extracted::new(UnitKind::Page, text, starts);
    extracted.pages_needing_ocr = pages_needing_ocr;
    Ok(extracted)
}

/// Vrai si la page contient au moins une image (sans la décoder).
fn has_images(doc: &Document, page: lopdf::ObjectId) -> bool {
    catch_unwind(AssertUnwindSafe(|| {
        doc.get_page_images(page).is_ok_and(|i| !i.is_empty())
    }))
    .unwrap_or(false)
}

/// L'OCR d'une page scannée, ou `None` si elle n'a pas d'image exploitable.
///
/// Jalon 20 : si la page a une image qu'IndexFiles ne sait pas décoder
/// (CCITT, JBIG2, prédicteurs, espaces de couleur indexés…, ou trop grande),
/// la page entière est rendue par le moteur PDF de Windows, puis lue. Le
/// rendu n'est fait que si le cache OCR ne connaît pas déjà la page.
fn ocr_page(doc: &Document, page: lopdf::ObjectId, number: u32, ctx: &PdfOcr<'_>) -> Option<String> {
    // `None` : aucune image ; `Some(None)` : une image, pas décodable ici.
    let image = catch_unwind(AssertUnwindSafe(|| {
        let images = doc.get_page_images(page).ok()?;
        if images.is_empty() {
            return None;
        }
        let largest = images
            .iter()
            .filter(|i| i.width > 0 && i.height > 0 && i.width.saturating_mul(i.height) <= MAX_IMAGE_PIXELS)
            .max_by_key(|i| i.width * i.height);
        Some(largest.and_then(|i| encode_for_ocr(doc, i)))
    }))
    .ok()
    .flatten()?;
    let key = CacheKey::new(ctx.path, ctx.stamp, Some(number));
    match image {
        Some((bytes, extension)) => ctx.ocr.recognize(&bytes, extension, &key).ok(),
        None => {
            // Les pages de lopdf sont numérotées à partir de 1, celles de Windows de 0.
            let rendered = ctx.ocr.recognize_lazy(&key, || {
                let png = crate::icons::pdf_page_for_ocr(ctx.path, number.checked_sub(1)?, OCR_RENDER_SIZE)?;
                ctx.ocr.note_rendered_page();
                Some((png, "png"))
            });
            match rendered {
                Some(result) => result.ok(),
                None => {
                    ctx.ocr.note_unsupported_page();
                    None
                }
            }
        }
    }
}

/// L'image dans un format que Tesseract lit, ou `None` si son encodage n'est
/// pas pris en charge.
fn encode_for_ocr(doc: &Document, image: &PdfImage<'_>) -> Option<(Vec<u8>, &'static str)> {
    let filters: Vec<&str> = image
        .filters
        .as_deref()
        .unwrap_or_default()
        .iter()
        .map(String::as_str)
        .collect();
    match filters.as_slice() {
        ["DCTDecode"] => return Some((image.content.to_vec(), "jpg")),
        ["JPXDecode"] => return Some((image.content.to_vec(), "jp2")),
        [] | ["FlateDecode"] => {}
        _ => return None,
    }
    // Un prédicteur (filtre PNG appliqué ligne par ligne avant la
    // compression) n'est pas géré.
    if let Ok(params) = image.origin_dict.get(b"DecodeParms")
        && let Ok(params) = params.as_dict()
        && params
            .get(b"Predictor")
            .and_then(|p| p.as_i64())
            .is_ok_and(|p| p > 1)
    {
        return None;
    }
    let (w, h) = (
        usize::try_from(image.width).ok()?,
        usize::try_from(image.height).ok()?,
    );
    let (magic, row_bytes, max_value) = match (components(doc, image)?, image.bits_per_component) {
        (1, Some(8)) => ("P5", w, Some(255)),
        (3, Some(8)) => ("P6", w.checked_mul(3)?, Some(255)),
        (1, Some(1)) => ("P4", w.div_ceil(8), None),
        _ => return None,
    };
    let expected = row_bytes.checked_mul(h)?;
    let mut pixels = if filters.is_empty() {
        image.content.to_vec()
    } else {
        inflate(image.content, expected)?
    };
    if pixels.len() < expected {
        return None;
    }
    pixels.truncate(expected);
    if magic == "P4" {
        // PDF : 0 = noir ; PBM : 1 = noir.
        for b in &mut pixels {
            *b = !*b;
        }
    }
    let header = match max_value {
        Some(max) => format!("{magic}\n{w} {h}\n{max}\n"),
        None => format!("{magic}\n{w} {h}\n"),
    };
    let mut out = header.into_bytes();
    out.extend_from_slice(&pixels);
    Some((out, "pnm"))
}

/// Le nombre de composantes de couleur de l'image : 1 (gris) ou 3 (RVB).
///
/// Jalon 19 : `[/ICCBased <profil>]` (un profil de couleur, ce qu'écrivent
/// Chrome et beaucoup de logiciels de scan) est lu d'après le `/N` de son
/// profil ; les espaces étalonnés `CalGray` et `CalRGB` comme leurs équivalents
/// simples. Pour l'OCR, la nuance de couleur ne compte pas.
fn components(doc: &Document, image: &PdfImage<'_>) -> Option<i64> {
    match image.color_space.as_deref()? {
        "DeviceGray" | "CalGray" => Some(1),
        "DeviceRGB" | "CalRGB" => Some(3),
        "ICCBased" => {
            let space = image.origin_dict.get(b"ColorSpace").ok()?.as_array().ok()?;
            let profile = match space.get(1)? {
                lopdf::Object::Reference(id) => doc.get_object(*id).ok()?,
                other => other,
            };
            profile.as_stream().ok()?.dict.get(b"N").ok()?.as_i64().ok()
        }
        _ => None,
    }
}

/// Décompression zlib bornée : jamais plus que `expected` octets (+1 pour
/// détecter le dépassement).
fn inflate(data: &[u8], expected: usize) -> Option<Vec<u8>> {
    use std::io::Read;
    let mut out = Vec::new();
    flate2::read::ZlibDecoder::new(data)
        .take(expected as u64 + 1)
        .read_to_end(&mut out)
        .ok()?;
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    use lopdf::{Object, Stream, dictionary};
    use std::io::Write;

    /// Une page dont la seule ressource est l'image `image`.
    fn page_with_image(image: Stream) -> (Document, lopdf::ObjectId) {
        let mut doc = Document::with_version("1.5");
        let image_id = doc.add_object(image);
        let page_id = doc.add_object(dictionary! {
            "Type" => "Page",
            "Resources" => dictionary! { "XObject" => dictionary! { "Im0" => image_id } },
        });
        (doc, page_id)
    }

    fn zlib(data: &[u8]) -> Vec<u8> {
        let mut e = flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::default());
        e.write_all(data).unwrap();
        e.finish().unwrap()
    }

    fn image_dict(
        width: i64,
        height: i64,
        color: &str,
        bits: i64,
        filter: Option<&str>,
    ) -> lopdf::Dictionary {
        let mut d = dictionary! {
            "Type" => "XObject",
            "Subtype" => "Image",
            "Width" => width,
            "Height" => height,
            "ColorSpace" => Object::Name(color.as_bytes().to_vec()),
            "BitsPerComponent" => bits,
        };
        if let Some(f) = filter {
            d.set("Filter", Object::Name(f.as_bytes().to_vec()));
        }
        d
    }

    fn encode(doc: &Document, page: lopdf::ObjectId) -> Option<(Vec<u8>, &'static str)> {
        let images = doc.get_page_images(page).unwrap();
        encode_for_ocr(doc, &images[0])
    }

    #[test]
    fn image_grise_flate_devient_un_pgm() {
        let pixels = [0u8, 64, 128, 255, 10, 20];
        let stream = Stream::new(
            image_dict(3, 2, "DeviceGray", 8, Some("FlateDecode")),
            zlib(&pixels),
        );
        let (doc, page) = page_with_image(stream);
        let (bytes, ext) = encode(&doc, page).unwrap();
        assert_eq!(ext, "pnm");
        let mut expected = b"P5\n3 2\n255\n".to_vec();
        expected.extend_from_slice(&pixels);
        assert_eq!(bytes, expected);
    }

    #[test]
    fn image_1_bit_inversee_en_pbm() {
        // 1 bit par pixel, lignes complétées à l'octet : PDF 0 = noir, PBM 1 = noir.
        let stream = Stream::new(image_dict(4, 1, "DeviceGray", 1, None), vec![0b1010_0000]);
        let (doc, page) = page_with_image(stream);
        let (bytes, _) = encode(&doc, page).unwrap();
        assert_eq!(bytes, [b"P4\n4 1\n".as_slice(), &[0b0101_1111]].concat());
    }

    #[test]
    fn jpeg_passe_tel_quel_et_encodages_refuses() {
        let jpeg = Stream::new(
            image_dict(1, 1, "DeviceRGB", 8, Some("DCTDecode")),
            b"\xFF\xD8jpeg".to_vec(),
        );
        let (doc, page) = page_with_image(jpeg);
        assert_eq!(encode(&doc, page), Some((b"\xFF\xD8jpeg".to_vec(), "jpg")));

        let fax = Stream::new(
            image_dict(8, 8, "DeviceGray", 1, Some("CCITTFaxDecode")),
            vec![0; 8],
        );
        let (doc, page) = page_with_image(fax);
        assert_eq!(encode(&doc, page), None);

        // Données trop courtes pour les dimensions annoncées : refusé, pas de panique.
        let short = Stream::new(
            image_dict(100, 100, "DeviceGray", 8, Some("FlateDecode")),
            zlib(&[1, 2, 3]),
        );
        let (doc, page) = page_with_image(short);
        assert_eq!(encode(&doc, page), None);

        // Bombe : 1 Go annoncé, la décompression s'arrête à la taille attendue.
        let bomb = Stream::new(
            image_dict(10, 10, "DeviceGray", 8, Some("FlateDecode")),
            zlib(&vec![0u8; 50 << 20]),
        );
        let (doc, page) = page_with_image(bomb);
        assert_eq!(
            encode(&doc, page).unwrap().0.len(),
            "P5\n10 10\n255\n".len() + 100
        );
    }

    #[test]
    fn pdf_invalide_donne_une_erreur() {
        assert!(matches!(extract(b"pas un pdf", None), Err(ExtractError::Pdf(_))));
        assert!(matches!(extract(b"", None), Err(ExtractError::Pdf(_))));
    }
}
