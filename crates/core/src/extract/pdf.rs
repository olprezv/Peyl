//! PDF : une unité par page, via la crate `lopdf` (lecture du format seulement).
//!
//! Garde-fous :
//! - la décompression de chaque page est bornée (contre les « bombes ») ;
//! - une page illisible donne une page vide, les autres restent indexées ;
//! - une panique de `lopdf` sur un fichier corrompu est rattrapée et devient
//!   une erreur ordinaire. Un débordement de pile, lui, ne se rattrape pas en
//!   Rust : ce risque est noté dans `docs/architecture.md`.

use std::panic::{AssertUnwindSafe, catch_unwind};

use lopdf::Document;

use super::{ExtractError, Extracted};
use crate::location::UnitKind;

/// Taille décompressée maximale du contenu d'une page.
const MAX_PAGE_DECOMPRESSED: usize = 64 * 1024 * 1024;

pub fn extract(bytes: &[u8]) -> Result<Extracted, ExtractError> {
    let doc = catch_unwind(|| Document::load_mem(bytes))
        .map_err(|_| ExtractError::Pdf("fichier corrompu (panique du lecteur)".into()))?
        .map_err(|e| ExtractError::Pdf(e.to_string()))?;

    let mut text = String::new();
    let mut starts = Vec::new();
    for page in doc.get_pages().into_keys() {
        starts.push(text.len());
        let page_text = catch_unwind(AssertUnwindSafe(|| {
            doc.extract_text_with_limit(&[page], MAX_PAGE_DECOMPRESSED)
        }));
        if let Ok(Ok(page_text)) = page_text {
            text.push_str(&page_text);
        }
        text.push('\n');
    }
    Ok(Extracted::new(UnitKind::Page, text, starts))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pdf_invalide_donne_une_erreur() {
        assert!(matches!(extract(b"pas un pdf"), Err(ExtractError::Pdf(_))));
        assert!(matches!(extract(b""), Err(ExtractError::Pdf(_))));
    }
}
