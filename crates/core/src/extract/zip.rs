//! Lecture d'archives ZIP, écrite de zéro (DOCX et PPTX sont des ZIP).
//!
//! # Le format, en bref
//!
//! ```text
//! ┌ en-tête local 1 ┐┌ données 1 ┐ … ┌ répertoire central ┐┌ fin (EOCD) ┐
//!   PK\3\4 + nom        compressées     PK\1\2 par fichier    PK\5\6
//! ```
//!
//! On lit **à rebours** : la fin de l'archive (EOCD, *end of central
//! directory*) donne la position du **répertoire central**, qui liste chaque
//! fichier avec sa méthode de compression, ses tailles, son CRC-32 et la
//! position de son en-tête local. Les données suivent l'en-tête local.
//!
//! Seules les méthodes 0 (stocké) et 8 (deflate) sont acceptées : ce sont
//! celles qu'utilisent Word et PowerPoint. La décompression deflate est faite
//! par `flate2`, déjà présent dans le projet (dépendance de `lopdf`).
//!
//! # Garde-fous
//!
//! - **Bombe ZIP** : quelques kilo-octets compressés peuvent donner des
//!   giga-octets. On ne fait **jamais confiance** à la taille annoncée : la
//!   décompression s'arrête net à `limit + 1` octets, et l'entrée est refusée.
//! - Chaque position et chaque longueur lue dans le fichier est vérifiée
//!   avant usage ; une archive tronquée ou trafiquée donne une erreur, jamais
//!   une panique.
//! - Le CRC-32 de chaque fichier décompressé est vérifié.
//! - Archives chiffrées et ZIP64 (archives de plus de 4 Go) : refusées.

use std::fmt;
use std::io::Read;

use crate::store::crc32;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ZipError {
    /// Ce n'est pas une archive ZIP, ou elle est abîmée.
    Corrupt(&'static str),
    /// Méthode de compression, chiffrement ou ZIP64.
    Unsupported(&'static str),
    /// Le fichier décompressé dépasse la limite (bombe ZIP probable).
    TooLarge { limit: u64 },
}

impl fmt::Display for ZipError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            ZipError::Corrupt(why) => write!(f, "archive ZIP abîmée : {why}"),
            ZipError::Unsupported(what) => write!(f, "archive ZIP non prise en charge : {what}"),
            ZipError::TooLarge { limit } => {
                write!(f, "contenu décompressé trop gros (plus de {} Mo)", limit >> 20)
            }
        }
    }
}

impl std::error::Error for ZipError {}

const EOCD_SIGNATURE: u32 = 0x0605_4b50; // "PK\5\6"
const CENTRAL_SIGNATURE: u32 = 0x0201_4b50; // "PK\1\2"
const LOCAL_SIGNATURE: u32 = 0x0403_4b50; // "PK\3\4"
const EOCD_LEN: usize = 22;
const CENTRAL_LEN: usize = 46;
const LOCAL_LEN: usize = 30;

/// Un fichier de l'archive, tel que décrit par le répertoire central.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Entry {
    pub name: String,
    method: u16,
    flags: u16,
    crc: u32,
    compressed: u64,
    /// Taille annoncée : sert à vérifier, jamais à allouer.
    size: u64,
    local_offset: u64,
}

/// Une archive ouverte : les octets et la liste des fichiers.
pub struct Archive<'a> {
    bytes: &'a [u8],
    entries: Vec<Entry>,
}

fn u16_at(bytes: &[u8], at: usize) -> Option<u16> {
    Some(u16::from_le_bytes(bytes.get(at..at + 2)?.try_into().ok()?))
}

fn u32_at(bytes: &[u8], at: usize) -> Option<u32> {
    Some(u32::from_le_bytes(bytes.get(at..at + 4)?.try_into().ok()?))
}

impl<'a> Archive<'a> {
    pub fn open(bytes: &'a [u8]) -> Result<Self, ZipError> {
        let eocd = find_eocd(bytes).ok_or(ZipError::Corrupt("fin d'archive introuvable"))?;
        let field =
            |offset: usize| u16_at(bytes, eocd + offset).ok_or(ZipError::Corrupt("fin d'archive tronquée"));
        let count = field(10)?;
        let cd_size = u32_at(bytes, eocd + 12).ok_or(ZipError::Corrupt("fin d'archive tronquée"))?;
        let cd_offset = u32_at(bytes, eocd + 16).ok_or(ZipError::Corrupt("fin d'archive tronquée"))?;
        if count == 0xFFFF || cd_offset == 0xFFFF_FFFF || cd_size == 0xFFFF_FFFF {
            return Err(ZipError::Unsupported("ZIP64"));
        }
        let (cd_offset, cd_size) = (cd_offset as usize, cd_size as usize);
        let central = bytes
            .get(
                cd_offset
                    ..cd_offset
                        .checked_add(cd_size)
                        .ok_or(ZipError::Corrupt("répertoire hors limites"))?,
            )
            .ok_or(ZipError::Corrupt("répertoire hors limites"))?;

        // Chaque entrée occupe au moins 46 octets : borne l'allocation même si
        // le nombre annoncé est absurde.
        let mut entries = Vec::with_capacity((count as usize).min(central.len() / CENTRAL_LEN));
        let mut at = 0;
        for _ in 0..count {
            let truncated = ZipError::Corrupt("répertoire tronqué");
            if u32_at(central, at) != Some(CENTRAL_SIGNATURE) {
                return Err(ZipError::Corrupt("entrée du répertoire invalide"));
            }
            let get16 = |o: usize| u16_at(central, at + o).ok_or(truncated.clone());
            let get32 = |o: usize| u32_at(central, at + o).ok_or(truncated.clone());
            let flags = get16(8)?;
            let method = get16(10)?;
            let crc = get32(16)?;
            let compressed = get32(20)?;
            let size = get32(24)?;
            let name_len = get16(28)? as usize;
            let extra_len = get16(30)? as usize;
            let comment_len = get16(32)? as usize;
            let local_offset = get32(42)?;
            let name_start = at + CENTRAL_LEN;
            let name = central
                .get(name_start..name_start + name_len)
                .ok_or(truncated.clone())?;
            if compressed == 0xFFFF_FFFF || size == 0xFFFF_FFFF || local_offset == 0xFFFF_FFFF {
                return Err(ZipError::Unsupported("ZIP64"));
            }
            entries.push(Entry {
                // Les noms des archives Office sont en ASCII ; un octet
                // invalide devient « � » plutôt qu'une erreur.
                name: String::from_utf8_lossy(name).into_owned(),
                method,
                flags,
                crc,
                compressed: u64::from(compressed),
                size: u64::from(size),
                local_offset: u64::from(local_offset),
            });
            at = name_start + name_len + extra_len + comment_len;
        }
        Ok(Archive { bytes, entries })
    }

    pub fn entries(&self) -> &[Entry] {
        &self.entries
    }

    /// L'entrée de ce nom, s'il y en a une (comparaison exacte).
    pub fn entry(&self, name: &str) -> Option<&Entry> {
        self.entries.iter().find(|e| e.name == name)
    }

    /// Décompresse une entrée, en refusant tout ce qui dépasse `limit` octets.
    pub fn read(&self, entry: &Entry, limit: u64) -> Result<Vec<u8>, ZipError> {
        if entry.flags & 1 != 0 {
            return Err(ZipError::Unsupported("fichier chiffré"));
        }
        let local =
            usize::try_from(entry.local_offset).map_err(|_| ZipError::Corrupt("position hors limites"))?;
        if u32_at(self.bytes, local) != Some(LOCAL_SIGNATURE) {
            return Err(ZipError::Corrupt("en-tête local invalide"));
        }
        let name_len =
            u16_at(self.bytes, local + 26).ok_or(ZipError::Corrupt("en-tête local tronqué"))? as usize;
        let extra_len =
            u16_at(self.bytes, local + 28).ok_or(ZipError::Corrupt("en-tête local tronqué"))? as usize;
        let start = local + LOCAL_LEN + name_len + extra_len;
        let len = usize::try_from(entry.compressed).map_err(|_| ZipError::Corrupt("taille hors limites"))?;
        let data = start
            .checked_add(len)
            .and_then(|end| self.bytes.get(start..end))
            .ok_or(ZipError::Corrupt("données hors de l'archive"))?;

        let out = match entry.method {
            0 => {
                if data.len() as u64 > limit {
                    return Err(ZipError::TooLarge { limit });
                }
                data.to_vec()
            }
            8 => {
                // `take(limit + 1)` : on lit un octet de trop pour savoir si
                // la limite est dépassée, sans jamais décompresser au-delà.
                let mut out = Vec::new();
                flate2::read::DeflateDecoder::new(data)
                    .take(limit.saturating_add(1))
                    .read_to_end(&mut out)
                    .map_err(|_| ZipError::Corrupt("données deflate invalides"))?;
                if out.len() as u64 > limit {
                    return Err(ZipError::TooLarge { limit });
                }
                out
            }
            _ => return Err(ZipError::Unsupported("méthode de compression")),
        };
        if out.len() as u64 != entry.size {
            return Err(ZipError::Corrupt("taille décompressée inattendue"));
        }
        if crc32(&out) != entry.crc {
            return Err(ZipError::Corrupt("CRC-32 incorrect"));
        }
        Ok(out)
    }

    /// Décompresse l'entrée `name`, ou `None` si elle n'existe pas.
    pub fn read_named(&self, name: &str, limit: u64) -> Result<Option<Vec<u8>>, ZipError> {
        self.entry(name).map(|e| self.read(e, limit)).transpose()
    }
}

/// La fin d'archive est dans les 22 derniers octets, suivis d'un commentaire
/// d'au plus 65 535 octets : on la cherche à rebours dans cette zone.
fn find_eocd(bytes: &[u8]) -> Option<usize> {
    let last = bytes.len().checked_sub(EOCD_LEN)?;
    let first = last.saturating_sub(0xFFFF);
    (first..=last).rev().find(|&at| {
        u32_at(bytes, at) == Some(EOCD_SIGNATURE)
            // la longueur du commentaire doit mener exactement à la fin
            && u16_at(bytes, at + 20).is_some_and(|c| at + EOCD_LEN + c as usize == bytes.len())
    })
}

/// Fabrique une archive ZIP en mémoire (tests seulement).
#[cfg(test)]
pub mod testing {
    use std::io::Write;

    use crate::store::crc32;

    /// `(nom, contenu, compressé ?)`
    pub fn build(files: &[(&str, &[u8], bool)]) -> Vec<u8> {
        let mut out = Vec::new();
        let mut central = Vec::new();
        for (name, content, deflate) in files {
            let data = if *deflate {
                let mut e = flate2::write::DeflateEncoder::new(Vec::new(), flate2::Compression::default());
                e.write_all(content).unwrap();
                e.finish().unwrap()
            } else {
                content.to_vec()
            };
            let method: u16 = if *deflate { 8 } else { 0 };
            let offset = out.len() as u32;
            let crc = crc32(content);
            // en-tête local
            out.extend_from_slice(&0x0403_4b50u32.to_le_bytes());
            out.extend_from_slice(&20u16.to_le_bytes());
            out.extend_from_slice(&0u16.to_le_bytes());
            out.extend_from_slice(&method.to_le_bytes());
            out.extend_from_slice(&[0; 4]);
            out.extend_from_slice(&crc.to_le_bytes());
            out.extend_from_slice(&(data.len() as u32).to_le_bytes());
            out.extend_from_slice(&(content.len() as u32).to_le_bytes());
            out.extend_from_slice(&(name.len() as u16).to_le_bytes());
            out.extend_from_slice(&0u16.to_le_bytes());
            out.extend_from_slice(name.as_bytes());
            out.extend_from_slice(&data);
            // entrée du répertoire central
            central.extend_from_slice(&0x0201_4b50u32.to_le_bytes());
            central.extend_from_slice(&20u16.to_le_bytes());
            central.extend_from_slice(&20u16.to_le_bytes());
            central.extend_from_slice(&0u16.to_le_bytes());
            central.extend_from_slice(&method.to_le_bytes());
            central.extend_from_slice(&[0; 4]);
            central.extend_from_slice(&crc.to_le_bytes());
            central.extend_from_slice(&(data.len() as u32).to_le_bytes());
            central.extend_from_slice(&(content.len() as u32).to_le_bytes());
            central.extend_from_slice(&(name.len() as u16).to_le_bytes());
            central.extend_from_slice(&[0; 12]);
            central.extend_from_slice(&offset.to_le_bytes());
            central.extend_from_slice(name.as_bytes());
        }
        let cd_offset = out.len() as u32;
        out.extend_from_slice(&central);
        out.extend_from_slice(&0x0605_4b50u32.to_le_bytes());
        out.extend_from_slice(&[0; 4]);
        out.extend_from_slice(&(files.len() as u16).to_le_bytes());
        out.extend_from_slice(&(files.len() as u16).to_le_bytes());
        out.extend_from_slice(&(central.len() as u32).to_le_bytes());
        out.extend_from_slice(&cd_offset.to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes());
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lit_stocke_et_deflate() {
        let zip = testing::build(&[("a.txt", b"bonjour", false), ("dir/b.xml", &[b'x'; 5000], true)]);
        let archive = Archive::open(&zip).unwrap();
        assert_eq!(archive.entries().len(), 2);
        assert_eq!(archive.read_named("a.txt", 100).unwrap().unwrap(), b"bonjour");
        assert_eq!(
            archive.read_named("dir/b.xml", 10_000).unwrap().unwrap(),
            vec![b'x'; 5000]
        );
        assert_eq!(archive.read_named("absent", 100).unwrap(), None);
    }

    #[test]
    fn bombe_zip_arretee_a_la_limite() {
        // 50 Mo de zéros tiennent en ~50 Ko compressés.
        let zeros = vec![0u8; 50 << 20];
        let zip = testing::build(&[("bombe.xml", &zeros, true)]);
        assert!(zip.len() < 100 << 10);
        let archive = Archive::open(&zip).unwrap();
        assert_eq!(
            archive.read_named("bombe.xml", 1 << 20),
            Err(ZipError::TooLarge { limit: 1 << 20 })
        );
    }

    #[test]
    fn crc_et_tailles_verifies() {
        let mut zip = testing::build(&[("a.txt", b"bonjour", false)]);
        // Un octet du contenu change : CRC-32 incorrect.
        let at = zip.windows(7).position(|w| w == b"bonjour").unwrap();
        zip[at] = b'B';
        let archive = Archive::open(&zip).unwrap();
        assert_eq!(
            archive.read_named("a.txt", 100),
            Err(ZipError::Corrupt("CRC-32 incorrect"))
        );
    }

    #[test]
    fn pas_un_zip() {
        assert!(Archive::open(b"").is_err());
        assert!(Archive::open(b"pas une archive du tout, rien a voir").is_err());
    }

    /// Chaque troncature et chaque octet modifié : erreur ou résultat, jamais
    /// de panique.
    #[test]
    fn archive_abimee_ne_panique_jamais() {
        let zip = testing::build(&[("a.txt", b"bonjour", false), ("b.xml", b"<a>texte</a>", true)]);
        for len in 0..zip.len() {
            if let Ok(a) = Archive::open(&zip[..len]) {
                for e in a.entries() {
                    let _ = a.read(e, 1000);
                }
            }
        }
        for i in 0..zip.len() {
            for flip in [0x01u8, 0x80, 0xFF] {
                let mut bad = zip.clone();
                bad[i] ^= flip;
                if let Ok(a) = Archive::open(&bad) {
                    for e in a.entries() {
                        let _ = a.read(e, 1000);
                    }
                }
            }
        }
    }
}
