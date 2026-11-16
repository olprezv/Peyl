//! Le `MANIFEST` : la liste des segments qui forment l'index courant.
//!
//! C'est le **point de validation** de l'index. Tout ce qu'une écriture
//! change (nouveaux segments, documents supprimés, fusion) ne devient visible
//! qu'au moment où un nouveau `MANIFEST` remplace l'ancien, d'un seul coup.
//!
//! # Version 4 (jalon 19 : version de l'extraction)
//!
//! ```text
//! "IXFMAN\r\n" · version u32 = 4 · génération u64
//! varint nombre de racines
//!   pour chacune : chemin (même codage que dans les segments)
//! u8 options : bit 0 = OCR activé
//! varint version de l'extraction (`crate::extract::VERSION`)
//! varint nombre de segments
//!   pour chaque segment : varint longueur + nom
//!                         varint nombre de documents supprimés
//!                         leurs numéros locaux (1er, puis écarts)
//! varint nombre de fichiers illisibles
//!   pour chacun : chemin absolu · varint taille · varint date
//!                 varint longueur + raison (UTF-8)
//! CRC-32 u32 de tout ce qui précède
//! ```
//!
//! **La version de l'extraction** dit avec quel code le texte des fichiers a
//! été tiré. Quand ce code change (jalon 19 : en-têtes des DOCX, texte des
//! images des DOCX et PPTX, pages à l'envers), un fichier inchangé sur le
//! disque donnerait un autre texte : son segment est périmé, et les extraits,
//! qui relisent le fichier, seraient décalés. L'écrivain compare donc ce numéro
//! au sien et reconstruit l'index d'un seul coup s'ils diffèrent
//! ([`super::Rebuild::ExtractionChanged`]), comme quand l'OCR change.
//!
//! # Version 3 (jalon 18 : plusieurs dossiers indexés)
//!
//! Comme la version 4, sans la version de l'extraction. Elle est encore lue,
//! avec une extraction notée 0 : périmée, donc reconstruite.
//!
//! Par rapport à la version 2, deux changements seulement : une **liste** de
//! racines au lieu d'une seule, et des chemins d'échecs **absolus** (un échec
//! peut appartenir à n'importe laquelle des racines). Les racines gardent
//! l'ordre choisi par l'utilisateur ; aucune n'est dans une autre (vérifié à
//! l'ouverture de l'écrivain, voir [`super::check_roots`]).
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
//! # Version 2 (jalons 5 à 17)
//!
//! Comme la version 3, mais avec **une** racine (un chemin, à la place du
//! nombre de racines et de la liste) et des chemins d'échecs relatifs à cette
//! racine. Elle est encore lue, et convertie : une liste d'une racine, des
//! échecs rendus absolus. Le manifeste suivant est écrit en version 3.
//!
//! # Version 1 (jalons 2 à 4)
//!
//! `"IXFMAN\r\n" · version u32 = 1 · génération u64 · varint longueur + nom
//! du segment · CRC-32`. Elle est encore lue : un seul segment, sans
//! suppression, racine lue dans le segment.

use std::path::PathBuf;

use super::crc32::crc32;
use super::segment::{put_path, read_path};
use super::varint::{self, Cursor};
use super::{StoreError, corrupt};
use crate::index::FileStamp;

pub const MAGIC: &[u8; 8] = b"IXFMAN\r\n";
/// Version 4 (jalon 19) : version de l'extraction.
pub const VERSION: u32 = 4;
/// Version 3 (jalon 18) : plusieurs racines, échecs en chemins absolus.
const VERSION_ROOTS: u32 = 3;
/// La version précédente, encore lue (jalon 5 : une racine).
const VERSION_ONE_ROOT: u32 = 2;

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
    /// Les dossiers indexés. `None` pour un manifeste version 1 : la racine
    /// est alors celle du segment.
    pub roots: Option<Vec<PathBuf>>,
    pub ocr: bool,
    /// La version de l'extraction qui a produit les segments (0 : avant le
    /// jalon 19).
    pub extraction: u32,
    pub segments: Vec<SegmentRef>,
    pub failures: Vec<Failure>,
}

impl Manifest {
    pub fn encode(&self) -> Vec<u8> {
        let roots = self.roots.as_deref().unwrap_or_default();
        let mut out = Vec::new();
        out.extend_from_slice(MAGIC);
        out.extend_from_slice(&VERSION.to_le_bytes());
        out.extend_from_slice(&self.generation.to_le_bytes());
        varint::put(&mut out, roots.len() as u64);
        for root in roots {
            put_path(&mut out, root);
        }
        out.push(if self.ocr { OPTION_OCR } else { 0 });
        varint::put(&mut out, u64::from(self.extraction));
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
            put_path(&mut out, &failure.path);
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
                roots: None,
                ocr: false,
                extraction: 0,
                segments: vec![SegmentRef {
                    name: read_name(&mut cursor)?,
                    deleted: Vec::new(),
                }],
                failures: Vec::new(),
            },
            VERSION_ONE_ROOT | VERSION_ROOTS | VERSION => {
                // Version 2 : une racine, échecs relatifs à elle. Version 3 :
                // une liste de racines, échecs absolus (base vide).
                let (roots, base) = if version == VERSION_ONE_ROOT {
                    let root = read_path(&mut cursor)?;
                    (vec![root.clone()], root)
                } else {
                    let count = cursor.varint_usize()?;
                    let mut roots = Vec::with_capacity(count.min(cursor.rest().len()));
                    for _ in 0..count {
                        roots.push(read_path(&mut cursor)?);
                    }
                    (roots, PathBuf::new())
                };
                let options = cursor.u8()?;
                if options & !OPTION_OCR != 0 {
                    return Err(corrupt("option de manifeste inconnue"));
                }
                let extraction = if version == VERSION {
                    cursor.varint_u32()?
                } else {
                    0
                };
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
                    let path = base.join(read_path(&mut cursor)?);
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
                    roots: Some(roots),
                    ocr: options & OPTION_OCR != 0,
                    extraction,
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
            roots: Some(vec![PathBuf::from(r"C:\Cours"), PathBuf::from(r"D:\Projets")]),
            ocr: true,
            extraction: 7,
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
            failures: vec![
                Failure {
                    path: PathBuf::from(r"C:\Cours").join("abime.pdf"),
                    stamp: FileStamp {
                        size: 12,
                        modified_ns: 34,
                    },
                    reason: "PDF illisible".into(),
                },
                Failure {
                    path: PathBuf::from(r"D:\Projets").join("x.docx"),
                    stamp: FileStamp {
                        size: 5,
                        modified_ns: 6,
                    },
                    reason: "DOCX illisible".into(),
                },
            ],
        }
    }

    #[test]
    fn aller_retour() {
        let m = sample();
        assert_eq!(Manifest::decode(&m.encode()).unwrap(), m);
        // Aucune racine (toutes retirées des réglages) : un état permis.
        let empty = Manifest {
            generation: 1,
            roots: Some(vec![]),
            ocr: false,
            extraction: 0,
            segments: vec![],
            failures: vec![],
        };
        assert_eq!(Manifest::decode(&empty.encode()).unwrap(), empty);
        let one = Manifest {
            roots: Some(vec![PathBuf::from("x")]),
            ..empty
        };
        assert_eq!(Manifest::decode(&one.encode()).unwrap(), one);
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
        assert_eq!(m.roots, None);
        assert_eq!(m.segments.len(), 1);
        assert_eq!(m.segments[0].name, "seg_00000007.ixf");
    }

    /// Un manifeste version 2, **tel que l'écrivait le jalon 17** (octets
    /// figés, produits par l'ancien `encode`) : racine `C:\Cours`, OCR, deux
    /// segments dont un avec quatre suppressions, un échec `abime.pdf` noté
    /// relativement à la racine.
    #[test]
    fn lit_et_convertit_la_version_2() {
        const V2: &str = "4958464d414e0d0a020000002a000000000000000008433a5c436f7572730102107365675f\
                          30303030303034302e697866040003018007107365675f30303030303034322e697866\
                          000100096162696d652e7064660c220d50444620696c6c697369626c6556fe0e98";
        let bytes: Vec<u8> = (0..V2.len())
            .step_by(2)
            .map(|i| u8::from_str_radix(&V2[i..i + 2], 16).unwrap())
            .collect();
        let m = Manifest::decode(&bytes).unwrap();
        assert_eq!(m.generation, 42);
        assert_eq!(m.roots, Some(vec![PathBuf::from(r"C:\Cours")]));
        assert!(m.ocr);
        assert_eq!(m.segments.len(), 2);
        assert_eq!(m.segments[0].deleted, vec![0, 3, 4, 900]);
        assert_eq!(m.failures.len(), 1);
        // L'échec, relatif dans le fichier, devient absolu.
        assert_eq!(m.failures[0].path, PathBuf::from(r"C:\Cours").join("abime.pdf"));
        assert_eq!(m.failures[0].reason, "PDF illisible");
        assert_eq!(m.extraction, 0, "avant le jalon 19");
        // Réécrit, il passe à la version courante, et se relit à l'identique.
        let current = m.encode();
        assert_eq!(u32::from_le_bytes(current[8..12].try_into().unwrap()), VERSION);
        assert_eq!(Manifest::decode(&current).unwrap(), m);
    }

    /// Un manifeste version 3, **tel que l'écrivait le jalon 18** : celui de
    /// la version 4 sans l'octet de la version de l'extraction. Il se lit, avec
    /// une extraction 0.
    #[test]
    fn lit_la_version_3() {
        let mut m = sample();
        m.extraction = 0;
        let mut v3 = m.encode();
        v3.truncate(v3.len() - 4);
        v3[8..12].copy_from_slice(&VERSION_ROOTS.to_le_bytes());
        let mut head = Vec::new();
        varint::put(&mut head, 2);
        for r in m.roots.as_deref().unwrap() {
            put_path(&mut head, r);
        }
        let options = 8 + 4 + 8 + head.len();
        assert_eq!(v3[options], OPTION_OCR);
        assert_eq!(v3.remove(options + 1), 0, "l'octet de l'extraction, retiré");
        let crc = crc32(&v3);
        v3.extend_from_slice(&crc.to_le_bytes());
        assert_eq!(Manifest::decode(&v3).unwrap(), m);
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
