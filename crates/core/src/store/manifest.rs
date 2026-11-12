//! Le `MANIFEST` : la liste des segments qui forment l'index courant.
//!
//! C'est le **point de validation** de l'index. Tout ce qu'une écriture
//! change (nouveaux segments, documents supprimés, fusion) ne devient visible
//! qu'au moment où un nouveau `MANIFEST` remplace l'ancien, d'un seul coup.
//!
//! # Version 2 (jalon 5)
//!
//! ```text
//! "IXFMAN\r\n" · version u32 = 2 · génération u64
//! racine indexée (chemin, même codage que dans les segments)
//! u8 options : bit 0 = OCR activé
//! varint nombre de segments
//!   pour chaque segment : varint longueur + nom
//!                         varint nombre de documents supprimés
//!                         leurs numéros locaux (1er, puis écarts)
//! varint nombre de fichiers illisibles
//!   pour chacun : chemin relatif à la racine · varint taille · varint date
//!                 varint longueur + raison (UTF-8)
//! CRC-32 u32 de tout ce qui précède
//! ```
//!
//! **Les suppressions sont dans le manifeste**, et pas dans des fichiers à
//! part comme chez Lucene : un fichier modifié donne un nouveau segment *et*
//! la suppression de son ancienne version, qui doivent devenir visibles
//! ensemble. Avec un seul fichier remplacé d'un coup, c'est automatique. La
//! taille reste petite, car la fusion des segments purge les suppressions.
//!
//! **Les fichiers illisibles** sont notés avec leur taille et leur date :
//! la passe suivante ne les relit que s'ils ont changé.
//!
//! # Version 1 (jalons 2 à 4)
//!
//! `"IXFMAN\r\n" · version u32 = 1 · génération u64 · varint longueur + nom
//! du segment · CRC-32`. Elle est encore lue : un seul segment, sans
//! suppression, racine lue dans le segment.

use std::path::{Path, PathBuf};

use super::crc32::crc32;
use super::segment::{put_path, read_path};
use super::varint::{self, Cursor};
use super::{StoreError, corrupt};
use crate::index::FileStamp;

pub const MAGIC: &[u8; 8] = b"IXFMAN\r\n";
/// Version 2 (jalon 5) : plusieurs segments, suppressions, options, échecs.
pub const VERSION: u32 = 2;

const OPTION_OCR: u8 = 1;

/// Un segment de l'index courant.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SegmentRef {
    pub name: String,
    /// Numéros locaux (dans le segment) des documents supprimés, triés.
    pub deleted: Vec<u32>,
}

/// Un fichier qu'on n'a pas pu lire, avec son état au moment de l'essai.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Failure {
    /// Chemin absolu.
    pub path: PathBuf,
    pub stamp: FileStamp,
    pub reason: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Manifest {
    pub generation: u64,
    /// `None` pour un manifeste version 1 : la racine est alors celle du segment.
    pub root: Option<PathBuf>,
    pub ocr: bool,
    pub segments: Vec<SegmentRef>,
    pub failures: Vec<Failure>,
}

impl Manifest {
    pub fn encode(&self) -> Vec<u8> {
        let root = self.root.as_deref().unwrap_or(Path::new(""));
        let mut out = Vec::new();
        out.extend_from_slice(MAGIC);
        out.extend_from_slice(&VERSION.to_le_bytes());
        out.extend_from_slice(&self.generation.to_le_bytes());
        put_path(&mut out, root);
        out.push(if self.ocr { OPTION_OCR } else { 0 });
        varint::put(&mut out, self.segments.len() as u64);
        for segment in &self.segments {
            varint::put(&mut out, segment.name.len() as u64);
            out.extend_from_slice(segment.name.as_bytes());
            varint::put(&mut out, segment.deleted.len() as u64);
            let mut previous = 0;
            for &d in &segment.deleted {
                varint::put(&mut out, u64::from(d - previous));
                previous = d;
            }
        }
        varint::put(&mut out, self.failures.len() as u64);
        for failure in &self.failures {
            put_path(&mut out, failure.path.strip_prefix(root).unwrap_or(&failure.path));
            varint::put(&mut out, failure.stamp.size);
            varint::put(&mut out, failure.stamp.modified_ns);
            varint::put(&mut out, failure.reason.len() as u64);
            out.extend_from_slice(failure.reason.as_bytes());
        }
        let crc = crc32(&out);
        out.extend_from_slice(&crc.to_le_bytes());
        out
    }

    pub fn decode(bytes: &[u8]) -> Result<Manifest, StoreError> {
        if bytes.len() < 4 {
            return Err(corrupt("manifeste trop court"));
        }
        let (body, crc) = bytes.split_at(bytes.len() - 4);
        if crc32(body) != u32::from_le_bytes(crc.try_into().unwrap()) {
            return Err(corrupt("manifeste abîmé (CRC)"));
        }
        let mut cursor = Cursor::new(body);
        if cursor.bytes(8)? != MAGIC {
            return Err(corrupt("signature de manifeste absente"));
        }
        let version = cursor.u32_le()?;
        let generation = cursor.u64_le()?;
        let manifest = match version {
            1 => Manifest {
                generation,
                root: None,
                ocr: false,
                segments: vec![SegmentRef {
                    name: read_name(&mut cursor)?,
                    deleted: Vec::new(),
                }],
                failures: Vec::new(),
            },
            VERSION => {
                let root = read_path(&mut cursor)?;
                let options = cursor.u8()?;
                if options & !OPTION_OCR != 0 {
                    return Err(corrupt("option de manifeste inconnue"));
                }
                let count = cursor.varint_usize()?;
                let mut segments = Vec::with_capacity(count.min(cursor.rest().len()));
                for _ in 0..count {
                    let name = read_name(&mut cursor)?;
                    let n = cursor.varint_usize()?;
                    let mut deleted = Vec::with_capacity(n.min(cursor.rest().len()));
                    let mut previous: Option<u32> = None;
                    for _ in 0..n {
                        let delta = cursor.varint_u32()?;
                        let d = match previous {
                            None => delta,
                            Some(_) if delta == 0 => return Err(corrupt("suppressions non triées")),
                            Some(p) => p
                                .checked_add(delta)
                                .ok_or_else(|| corrupt("suppression hors limites"))?,
                        };
                        deleted.push(d);
                        previous = Some(d);
                    }
                    if segments.iter().any(|s: &SegmentRef| s.name == name) {
                        return Err(corrupt("segment cité deux fois"));
                    }
                    segments.push(SegmentRef { name, deleted });
                }
                let count = cursor.varint_usize()?;
                let mut failures = Vec::with_capacity(count.min(cursor.rest().len()));
                for _ in 0..count {
                    let path = root.join(read_path(&mut cursor)?);
                    let stamp = FileStamp {
                        size: cursor.varint()?,
                        modified_ns: cursor.varint()?,
                    };
                    let len = cursor.varint_usize()?;
                    let reason = std::str::from_utf8(cursor.bytes(len)?)
                        .map_err(|_| corrupt("raison d'échec invalide"))?
                        .to_string();
                    failures.push(Failure { path, stamp, reason });
                }
                Manifest {
                    generation,
                    root: Some(root),
                    ocr: options & OPTION_OCR != 0,
                    segments,
                    failures,
                }
            }
            v => {
                return Err(StoreError::UnsupportedVersion {
                    what: "manifeste",
                    found: v,
                    expected: VERSION,
                });
            }
        };
        if !cursor.is_empty() {
            return Err(corrupt("octets inattendus dans le manifeste"));
        }
        Ok(manifest)
    }
}

/// Un nom de segment. Il ne doit désigner qu'un fichier du dossier d'index :
/// un manifeste trafiqué ne doit pas faire lire `..\..\secret.txt`.
fn read_name(cursor: &mut Cursor<'_>) -> Result<String, StoreError> {
    let len = cursor.varint_usize()?;
    let name = std::str::from_utf8(cursor.bytes(len)?)
        .map_err(|_| corrupt("nom de segment invalide"))?
        .to_string();
    if super::segment_generation(&name).is_none() {
        return Err(corrupt("nom de segment invalide"));
    }
    Ok(name)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample() -> Manifest {
        Manifest {
            generation: 42,
            root: Some(PathBuf::from(r"C:\Cours")),
            ocr: true,
            segments: vec![
                SegmentRef {
                    name: "seg_00000040.ixf".into(),
                    deleted: vec![0, 3, 4, 900],
                },
                SegmentRef {
                    name: "seg_00000042.ixf".into(),
                    deleted: vec![],
                },
            ],
            failures: vec![Failure {
                path: PathBuf::from(r"C:\Cours").join("abime.pdf"),
                stamp: FileStamp {
                    size: 12,
                    modified_ns: 34,
                },
                reason: "PDF illisible".into(),
            }],
        }
    }

    #[test]
    fn aller_retour() {
        let m = sample();
        assert_eq!(Manifest::decode(&m.encode()).unwrap(), m);
        let empty = Manifest {
            generation: 1,
            root: Some(PathBuf::from("x")),
            ocr: false,
            segments: vec![],
            failures: vec![],
        };
        assert_eq!(Manifest::decode(&empty.encode()).unwrap(), empty);
    }

    #[test]
    fn lit_la_version_1() {
        // Manifeste écrit par les jalons 2 à 4.
        let mut v1 = Vec::new();
        v1.extend_from_slice(MAGIC);
        v1.extend_from_slice(&1u32.to_le_bytes());
        v1.extend_from_slice(&7u64.to_le_bytes());
        varint::put(&mut v1, 16);
        v1.extend_from_slice(b"seg_00000007.ixf");
        let crc = crc32(&v1);
        v1.extend_from_slice(&crc.to_le_bytes());
        let m = Manifest::decode(&v1).unwrap();
        assert_eq!(m.generation, 7);
        assert_eq!(m.root, None);
        assert_eq!(m.segments.len(), 1);
        assert_eq!(m.segments[0].name, "seg_00000007.ixf");
    }

    #[test]
    fn abime_ou_dangereux() {
        let mut bytes = sample().encode();
        bytes[10] ^= 1;
        assert!(matches!(Manifest::decode(&bytes), Err(StoreError::Corrupt(_))));
        assert!(Manifest::decode(&[]).is_err());
        let mut evil = sample();
        evil.segments[0].name = "..\\..\\secret.txt".into();
        assert!(Manifest::decode(&evil.encode()).is_err());
        let mut twice = sample();
        twice.segments[1].name = twice.segments[0].name.clone();
        assert!(Manifest::decode(&twice.encode()).is_err());
        // Chaque octet abîmé est détecté (CRC).
        let good = sample().encode();
        for i in 0..good.len() {
            let mut bad = good.clone();
            bad[i] ^= 0x10;
            assert!(Manifest::decode(&bad).is_err(), "octet {i}");
        }
    }

    #[test]
    fn version_inconnue() {
        let mut bytes = sample().encode();
        bytes[8] = 9;
        let len = bytes.len();
        let crc = crc32(&bytes[..len - 4]);
        bytes[len - 4..].copy_from_slice(&crc.to_le_bytes());
        assert!(matches!(
            Manifest::decode(&bytes),
            Err(StoreError::UnsupportedVersion { found: 9, .. })
        ));
    }
}
