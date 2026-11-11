//! Fichiers texte : notes, Markdown, code.
//!
//! Détection de l'encodage, dans l'ordre :
//! 1. BOM (UTF-8, UTF-16 LE/BE), retiré du texte ;
//! 2. octet nul dans les 8 premiers Ko → fichier binaire, refusé ;
//! 3. UTF-8 valide ;
//! 4. sinon Windows-1252 (vieux fichiers Windows). Ce décodage ne peut pas
//!    échouer : chaque octet correspond à un caractère.
//!
//! Le Markdown est traité comme du texte brut : `#`, `*`, `` ` ``… deviennent
//! des séparateurs au moment du découpage en tokens.

use encoding_rs::{Encoding, WINDOWS_1252};

use super::{ExtractError, Extracted};
use crate::location::UnitKind;

const BINARY_SNIFF_BYTES: usize = 8192;

/// Décode les octets d'un fichier texte.
pub fn decode(bytes: &[u8]) -> Result<String, ExtractError> {
    if let Some((encoding, bom_len)) = Encoding::for_bom(bytes) {
        let (text, _had_errors) = encoding.decode_without_bom_handling(&bytes[bom_len..]);
        return Ok(text.into_owned());
    }
    if bytes[..bytes.len().min(BINARY_SNIFF_BYTES)].contains(&0) {
        return Err(ExtractError::Binary);
    }
    match std::str::from_utf8(bytes) {
        Ok(text) => Ok(text.to_owned()),
        Err(_) => Ok(WINDOWS_1252.decode_without_bom_handling(bytes).0.into_owned()),
    }
}

/// Construit un document dont chaque ligne est une unité.
pub fn from_string(text: String) -> Extracted {
    let mut starts = vec![0];
    starts.extend(
        text.match_indices('\n')
            .map(|(i, _)| i + 1)
            .filter(|&i| i < text.len()),
    );
    Extracted::new(UnitKind::Line, text, starts)
}

pub fn extract(bytes: &[u8]) -> Result<Extracted, ExtractError> {
    decode(bytes).map(from_string)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn utf8_avec_bom_et_crlf() {
        let x = extract(b"\xEF\xBB\xBFligne un\r\nligne deux\r\n").unwrap();
        assert_eq!(x.units(), vec!["ligne un\r\n", "ligne deux\r\n"]);
    }

    #[test]
    fn utf16_le_avec_bom() {
        let bytes: Vec<u8> = [0xFF, 0xFE]
            .into_iter()
            .chain("été".encode_utf16().flat_map(u16::to_le_bytes))
            .collect();
        assert_eq!(decode(&bytes).unwrap(), "été");
    }

    #[test]
    fn repli_windows_1252() {
        // « élève » en Windows-1252 : é = 0xE9, è = 0xE8
        assert_eq!(decode(b"\xE9l\xE8ve").unwrap(), "élève");
    }

    #[test]
    fn binaire_refuse() {
        assert!(matches!(decode(b"MZ\x00\x01"), Err(ExtractError::Binary)));
    }

    #[test]
    fn fichier_vide() {
        let x = extract(b"").unwrap();
        assert_eq!(x.units(), vec![""]);
    }
}
