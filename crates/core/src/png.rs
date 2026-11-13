//! Encodeur PNG minimal, écrit de zéro (jalon 11) : les icônes de Windows
//! arrivent en pixels BGRA, l'interface les affiche en `data:image/png`.
//!
//! ```text
//! signature · IHDR (largeur, hauteur, 8 bits, RVBA) · IDAT (zlib) · IEND
//! ```
//!
//! Chaque ligne est précédée du filtre 0 (« aucun ») : une icône de 32×32
//! fait 4 Ko de pixels, la compression zlib (crate `flate2`, déjà utilisée
//! pour les DOCX) suffit. Chaque bloc porte un CRC-32, le même que celui des
//! segments de l'index.

use std::io::Write;

use crate::store::crc32::crc32;

/// Encode `rgba` (`width × height × 4` octets, lignes de haut en bas).
pub fn encode_rgba(width: u32, height: u32, rgba: &[u8]) -> Option<Vec<u8>> {
    let row = width as usize * 4;
    if width == 0 || height == 0 || rgba.len() != row * height as usize {
        return None;
    }
    let mut raw = Vec::with_capacity((row + 1) * height as usize);
    for line in rgba.chunks_exact(row) {
        raw.push(0);
        raw.extend_from_slice(line);
    }
    let mut zlib = flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::default());
    zlib.write_all(&raw).ok()?;
    let idat = zlib.finish().ok()?;

    let mut out = b"\x89PNG\r\n\x1a\n".to_vec();
    let mut ihdr = Vec::with_capacity(13);
    ihdr.extend_from_slice(&width.to_be_bytes());
    ihdr.extend_from_slice(&height.to_be_bytes());
    // 8 bits par canal, type 6 (RVBA), compression 0, filtre 0, pas d'entrelacement.
    ihdr.extend_from_slice(&[8, 6, 0, 0, 0]);
    chunk(&mut out, b"IHDR", &ihdr);
    chunk(&mut out, b"IDAT", &idat);
    chunk(&mut out, b"IEND", &[]);
    Some(out)
}

fn chunk(out: &mut Vec<u8>, kind: &[u8; 4], data: &[u8]) {
    out.extend_from_slice(&(data.len() as u32).to_be_bytes());
    let start = out.len();
    out.extend_from_slice(kind);
    out.extend_from_slice(data);
    let crc = crc32(&out[start..]);
    out.extend_from_slice(&crc.to_be_bytes());
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Read;

    #[test]
    fn png_valide() {
        // 2×1 : un pixel rouge opaque, un pixel transparent.
        let png = encode_rgba(2, 1, &[255, 0, 0, 255, 0, 0, 0, 0]).unwrap();
        assert_eq!(&png[..8], b"\x89PNG\r\n\x1a\n");
        assert_eq!(&png[12..16], b"IHDR");
        // CRC de IHDR : recalculé indépendamment de l'encodeur.
        let ihdr_crc = u32::from_be_bytes(png[29..33].try_into().unwrap());
        assert_eq!(ihdr_crc, crc32(&png[12..29]));
        assert!(png.ends_with(&[0, 0, 0, 0, b'I', b'E', b'N', b'D', 0xAE, 0x42, 0x60, 0x82]));
        // Les pixels se relisent : longueur du bloc IDAT, puis zlib.
        let len = u32::from_be_bytes(png[33..37].try_into().unwrap()) as usize;
        assert_eq!(&png[37..41], b"IDAT");
        let mut pixels = Vec::new();
        flate2::read::ZlibDecoder::new(&png[41..41 + len])
            .read_to_end(&mut pixels)
            .unwrap();
        assert_eq!(pixels, [0, 255, 0, 0, 255, 0, 0, 0, 0]);
        assert!(encode_rgba(2, 2, &[0; 8]).is_none(), "taille incohérente");
    }
}
