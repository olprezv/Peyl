//! Écriture minimale de PDF, DOCX et PPTX pour le corpus synthétique.
//!
//! Ces fichiers ne servent qu'au banc d'essai : ils doivent être lus par les
//! extracteurs du moteur avec un coût réaliste (flux compressés, archive ZIP
//! en deflate), pas être parfaits. Ils sont vérifiés par les tests du module.

use std::io::Write;

use flate2::Compression;
use flate2::write::{DeflateEncoder, ZlibEncoder};

/// Un PDF d'une page par élément de `pages`, chaque page étant une liste de
/// lignes. Police Helvetica en WinAnsiEncoding, flux compressés (FlateDecode),
/// comme la plupart des PDF exportés par un traitement de texte.
pub fn pdf(pages: &[Vec<String>]) -> Vec<u8> {
    let mut out: Vec<u8> = b"%PDF-1.4\n%\xE2\xE3\xCF\xD3\n".to_vec();
    let mut offsets: Vec<usize> = Vec::new();
    let page_count = pages.len();
    // Objets : 1 catalogue, 2 arbre des pages, 3 police, puis (page, contenu)
    // pour chaque page : 4 + 2i et 5 + 2i.
    let kids: Vec<String> = (0..page_count).map(|i| format!("{} 0 R", 4 + 2 * i)).collect();
    let mut object = |out: &mut Vec<u8>, body: &[u8]| {
        offsets.push(out.len());
        let n = offsets.len();
        out.extend_from_slice(format!("{n} 0 obj\n").as_bytes());
        out.extend_from_slice(body);
        out.extend_from_slice(b"\nendobj\n");
    };
    object(&mut out, b"<< /Type /Catalog /Pages 2 0 R >>");
    object(
        &mut out,
        format!(
            "<< /Type /Pages /Kids [{}] /Count {page_count} >>",
            kids.join(" ")
        )
        .as_bytes(),
    );
    object(
        &mut out,
        b"<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica /Encoding /WinAnsiEncoding >>",
    );
    for (i, lines) in pages.iter().enumerate() {
        let content_id = 5 + 2 * i;
        object(
            &mut out,
            format!(
                "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 595 842] /Resources << /Font << /F1 3 0 R >> >> /Contents {content_id} 0 R >>"
            )
            .as_bytes(),
        );
        let mut content: Vec<u8> = b"BT\n/F1 10 Tf\n12 TL\n40 800 Td\n".to_vec();
        for line in lines {
            content.push(b'(');
            let (encoded, _, _) = encoding_rs::WINDOWS_1252.encode(line);
            for &b in encoded.iter() {
                if matches!(b, b'(' | b')' | b'\\') {
                    content.push(b'\\');
                }
                content.push(b);
            }
            // L'espace final sépare le dernier mot d'une ligne du premier de
            // la suivante, quel que soit le lecteur.
            content.extend_from_slice(b" ) Tj T*\n");
        }
        content.extend_from_slice(b"ET");
        let mut z = ZlibEncoder::new(Vec::new(), Compression::default());
        z.write_all(&content).unwrap();
        let compressed = z.finish().unwrap();
        let mut body = format!(
            "<< /Length {} /Filter /FlateDecode >>\nstream\n",
            compressed.len()
        )
        .into_bytes();
        body.extend_from_slice(&compressed);
        body.extend_from_slice(b"\nendstream");
        object(&mut out, &body);
    }
    let xref = out.len();
    let count = offsets.len() + 1;
    out.extend_from_slice(format!("xref\n0 {count}\n0000000000 65535 f \n").as_bytes());
    for offset in &offsets {
        out.extend_from_slice(format!("{offset:010} 00000 n \n").as_bytes());
    }
    out.extend_from_slice(
        format!("trailer\n<< /Size {count} /Root 1 0 R >>\nstartxref\n{xref}\n%%EOF\n").as_bytes(),
    );
    out
}

/// Échappe le texte pour XML.
fn xml_escape(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            _ => out.push(c),
        }
    }
    out
}

/// Un DOCX d'un paragraphe par élément de `paragraphs`.
pub fn docx(paragraphs: &[String]) -> Vec<u8> {
    let mut body = String::from(
        r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><w:body>"#,
    );
    for p in paragraphs {
        body.push_str(r#"<w:p><w:pPr><w:pStyle w:val="Normal"/></w:pPr><w:r><w:rPr><w:lang w:val="fr-FR"/></w:rPr><w:t xml:space="preserve">"#);
        body.push_str(&xml_escape(p));
        body.push_str("</w:t></w:r></w:p>");
    }
    body.push_str("</w:body></w:document>");
    zip(&[
        ("[Content_Types].xml", CONTENT_TYPES_DOCX.as_bytes()),
        ("_rels/.rels", RELS_DOCX.as_bytes()),
        ("word/document.xml", body.as_bytes()),
    ])
}

/// Un PPTX d'une diapositive par élément de `slides` (une liste de lignes).
pub fn pptx(slides: &[Vec<String>]) -> Vec<u8> {
    let xml: Vec<(String, String)> = slides
        .iter()
        .enumerate()
        .map(|(i, lines)| {
            let mut s = String::from(
                r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<p:sld xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main" xmlns:p="http://schemas.openxmlformats.org/presentationml/2006/main"><p:cSld><p:spTree><p:sp><p:txBody>"#,
            );
            for line in lines {
                s.push_str("<a:p><a:r><a:rPr lang=\"fr-FR\"/><a:t>");
                s.push_str(&xml_escape(line));
                s.push_str("</a:t></a:r></a:p>");
            }
            s.push_str("</p:txBody></p:sp></p:spTree></p:cSld></p:sld>");
            (format!("ppt/slides/slide{}.xml", i + 1), s)
        })
        .collect();
    let mut entries: Vec<(&str, &[u8])> = vec![("[Content_Types].xml", CONTENT_TYPES_PPTX.as_bytes())];
    entries.extend(xml.iter().map(|(name, s)| (name.as_str(), s.as_bytes())));
    zip(&entries)
}

const CONTENT_TYPES_DOCX: &str = r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"><Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/><Default Extension="xml" ContentType="application/xml"/><Override PartName="/word/document.xml" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.document.main+xml"/></Types>"#;

const RELS_DOCX: &str = r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument" Target="word/document.xml"/></Relationships>"#;

const CONTENT_TYPES_PPTX: &str = r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"><Default Extension="xml" ContentType="application/xml"/></Types>"#;

/// Une archive ZIP, chaque entrée compressée en deflate.
fn zip(entries: &[(&str, &[u8])]) -> Vec<u8> {
    let mut out = Vec::new();
    let mut central = Vec::new();
    for (name, data) in entries {
        let mut crc = flate2::Crc::new();
        crc.update(data);
        let crc = crc.sum();
        let mut z = DeflateEncoder::new(Vec::new(), Compression::default());
        z.write_all(data).unwrap();
        let compressed = z.finish().unwrap();
        let offset = out.len() as u32;
        // En-tête local.
        out.extend_from_slice(&0x0403_4b50u32.to_le_bytes());
        put_common(&mut out, name, crc, compressed.len(), data.len());
        out.extend_from_slice(name.as_bytes());
        out.extend_from_slice(&compressed);
        // Entrée du répertoire central.
        central.extend_from_slice(&0x0201_4b50u32.to_le_bytes());
        central.extend_from_slice(&20u16.to_le_bytes()); // version de l'auteur
        put_common(&mut central, name, crc, compressed.len(), data.len());
        central.extend_from_slice(&0u16.to_le_bytes()); // commentaire
        central.extend_from_slice(&0u16.to_le_bytes()); // disque
        central.extend_from_slice(&0u16.to_le_bytes()); // attributs internes
        central.extend_from_slice(&0u32.to_le_bytes()); // attributs externes
        central.extend_from_slice(&offset.to_le_bytes());
        central.extend_from_slice(name.as_bytes());
    }
    let central_offset = out.len() as u32;
    let central_len = central.len() as u32;
    out.extend_from_slice(&central);
    out.extend_from_slice(&0x0605_4b50u32.to_le_bytes());
    out.extend_from_slice(&[0, 0, 0, 0]); // disques
    let n = entries.len() as u16;
    out.extend_from_slice(&n.to_le_bytes());
    out.extend_from_slice(&n.to_le_bytes());
    out.extend_from_slice(&central_len.to_le_bytes());
    out.extend_from_slice(&central_offset.to_le_bytes());
    out.extend_from_slice(&0u16.to_le_bytes());
    out
}

/// Champs communs à l'en-tête local et à l'entrée centrale, de « version
/// requise » à « longueur du champ extra ».
fn put_common(out: &mut Vec<u8>, name: &str, crc: u32, compressed: usize, size: usize) {
    out.extend_from_slice(&20u16.to_le_bytes()); // version requise
    out.extend_from_slice(&0x0800u16.to_le_bytes()); // noms en UTF-8
    out.extend_from_slice(&8u16.to_le_bytes()); // deflate
    out.extend_from_slice(&0u16.to_le_bytes()); // heure
    out.extend_from_slice(&0x0021u16.to_le_bytes()); // 1er janvier 1980
    out.extend_from_slice(&crc.to_le_bytes());
    out.extend_from_slice(&(compressed as u32).to_le_bytes());
    out.extend_from_slice(&(size as u32).to_le_bytes());
    out.extend_from_slice(&(name.len() as u16).to_le_bytes());
    out.extend_from_slice(&0u16.to_le_bytes()); // extra
}

#[cfg(test)]
mod tests {
    use super::*;
    use indexfiles_core::extract::{office, pdf as pdf_reader};

    fn words(text: &str) -> Vec<String> {
        text.split_whitespace().map(str::to_string).collect()
    }

    #[test]
    fn pdf_relu_par_le_moteur() {
        let bytes = pdf(&[
            vec!["La transformée de Fourier".into(), "(entre parenthèses)".into()],
            vec!["deuxième page".into()],
        ]);
        let x = pdf_reader::extract(&bytes, None).unwrap();
        let pages = x.units();
        assert_eq!(pages.len(), 2);
        assert_eq!(
            words(pages[0]),
            words("La transformée de Fourier (entre parenthèses)")
        );
        assert_eq!(words(pages[1]), words("deuxième page"));
    }

    #[test]
    fn docx_et_pptx_relus_par_le_moteur() {
        let x = office::extract_docx(&docx(&["Un & deux".into(), "trois <quatre>".into()])).unwrap();
        assert_eq!(x.units().len(), 2);
        assert!(x.text.contains("Un & deux") && x.text.contains("trois <quatre>"));
        let x =
            office::extract_pptx(&pptx(&[vec!["titre".into()], vec!["suite".into(), "fin".into()]])).unwrap();
        assert_eq!(x.units().len(), 2);
        assert!(x.units()[1].contains("suite") && x.units()[1].contains("fin"));
    }
}
