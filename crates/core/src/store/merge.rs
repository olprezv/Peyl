//! Fusion de segments (jalon 5).
//!
//! Plusieurs segments, et leurs suppressions, deviennent un seul segment
//! sans suppression. On ne relit **aucun fichier indexé** : tout vient des
//! postings déjà stockés, qu'on décode et réencode.
//!
//! ```text
//! A : docs 0 1 2 (1 supprimé)      B : docs 0 1
//!        │   ╳ │                          │ │
//!        ▼     ▼                          ▼ ▼
//! fusion : 0   1                          2 3       remap[A] = [0, ✗, 1]
//!                                                   remap[B] = [2, 3]
//! ```
//!
//! - **Documents** : ceux de A, puis ceux de B, dans l'ordre, sans les
//!   supprimés. Les nouveaux numéros sont croissants dans chaque segment et
//!   d'un segment au suivant : une liste de postings recopiée segment après
//!   segment reste triée, sans tri.
//! - **Vocabulaire** : fusion à k voies des vocabulaires triés. Un terme qui
//!   n'a plus aucun document vivant disparaît.
//! - **Clés sans accents** : union, par clé, des termes des différents
//!   segments, renumérotés.
//!
//! La table `remap` est renvoyée : une suppression survenue *pendant* la
//! fusion (le fichier a été modifié entre-temps) est reportée sur le segment
//! fusionné grâce à elle.

use std::path::Path;

use super::StoreError;
use super::reader::{Part, merge_tables};
use super::segment::{self, PostingsSink, SegmentWriter};
use crate::index::DocMeta;

/// Marque d'un document ou d'un terme qui n'existe plus après la fusion.
pub const GONE: u32 = u32::MAX;

pub struct Merged {
    /// La section DOCS du segment fusionné, à passer à `SegmentWriter::finish`.
    pub docs: Vec<u8>,
    /// `remap[i][local]` : nouveau numéro du document `local` du segment
    /// `i`, ou [`GONE`] s'il était supprimé.
    pub remap: Vec<Vec<u32>>,
    pub doc_count: u32,
}

/// Fusionne `parts`, dans cet ordre, en tenant compte de leurs suppressions.
///
/// Les postings sont écrits dans `writer` terme par terme, au fil de la
/// fusion (jalon 8) : directement dans le fichier du nouveau segment.
pub(crate) fn merge<S: PostingsSink>(
    parts: &[&Part],
    root: &Path,
    writer: &mut SegmentWriter<S>,
) -> Result<Merged, StoreError> {
    // 1. Les documents.
    let mut remap: Vec<Vec<u32>> = Vec::with_capacity(parts.len());
    let mut docs: Vec<&DocMeta> = Vec::new();
    for part in parts {
        let mut map = vec![GONE; part.segment.doc_count() as usize];
        for &local in part.live() {
            map[local as usize] = docs.len() as u32;
            docs.push(&part.segment.docs()[local as usize]);
        }
        remap.push(map);
    }

    // 2. Le vocabulaire et les postings.
    // new_ordinal[i][ancien ordinal] : ordinal dans le segment fusionné.
    let mut new_ordinal: Vec<Vec<u32>> = parts.iter().map(|p| vec![GONE; p.segment.term_count()]).collect();
    let tables = parts
        .iter()
        .map(|p| p.segment.terms())
        .collect::<Result<Vec<_>, _>>()?;
    merge_tables(&tables, |key, group| {
        for &(i, _, payload) in group {
            let segment = &parts[i].segment;
            segment
                .postings_of(payload)?
                .for_each_posting(segment.doc_count(), |doc, positions| {
                    let new = remap[i][doc as usize];
                    if new != GONE {
                        writer.add_posting(new, positions);
                    }
                })?;
        }
        let Some(ordinal) = writer.finish_term(key)? else {
            return Ok(()); // terme mort
        };
        for &(i, old, _) in group {
            new_ordinal[i][old as usize] = ordinal;
        }
        Ok(())
    })?;

    // 3. Les clés sans accents.
    let tables = parts
        .iter()
        .map(|p| p.segment.unaccented())
        .collect::<Result<Vec<_>, _>>()?;
    let mut ordinals: Vec<u32> = Vec::new();
    merge_tables(&tables, |key, group| {
        ordinals.clear();
        for &(i, _, payload) in group {
            for old in segment::decode_ordinals(payload, parts[i].segment.term_count())? {
                let new = new_ordinal[i][old as usize];
                if new != GONE {
                    ordinals.push(new);
                }
            }
        }
        ordinals.sort_unstable();
        ordinals.dedup();
        if !ordinals.is_empty() {
            writer.push_unaccented(key, &ordinals);
        }
        Ok(())
    })?;

    let doc_count = docs.len() as u32;
    Ok(Merged {
        docs: segment::encode_docs(docs.into_iter(), root),
        remap,
        doc_count,
    })
}

/// Facteur de fusion : quatre segments d'un même niveau en font un.
pub const MERGE_FACTOR: usize = 4;
/// Au plus autant de segments par fusion.
const MAX_MERGE: usize = 10;
/// Taille du niveau 0.
const LEVEL_BYTES: u64 = 1 << 20;

/// Ce que la politique de fusion sait d'un segment.
#[derive(Debug, Clone, Copy)]
pub struct SegmentSize {
    pub bytes: u64,
    pub docs: u32,
    pub deleted: u32,
}

impl SegmentSize {
    /// Taille estimée des documents vivants.
    fn live_bytes(&self) -> u64 {
        if self.docs == 0 {
            return 0;
        }
        let live = u128::from(self.docs.saturating_sub(self.deleted));
        (u128::from(self.bytes) * live / u128::from(self.docs)) as u64
    }

    /// Niveau : 0 sous 4 Mo, 1 sous 16 Mo, 2 sous 64 Mo… (puissances de 4).
    fn level(&self) -> u32 {
        let mut level = 0;
        let mut limit = LEVEL_BYTES * MERGE_FACTOR as u64;
        while self.live_bytes() >= limit && level < 30 {
            level += 1;
            limit = limit.saturating_mul(MERGE_FACTOR as u64);
        }
        level
    }
}

/// Politique de fusion « par niveaux » (comme le *tiered merge* de Lucene,
/// en plus simple). Renvoie les numéros des segments à fusionner, dans
/// l'ordre.
///
/// 1. Si [`MERGE_FACTOR`] segments ou plus ont le même niveau de taille, on
///    fusionne ceux du niveau le plus bas. Chaque fusion fait donc monter les
///    documents d'un niveau, et un document n'est recopié qu'un nombre
///    logarithmique de fois.
/// 2. Sinon, un segment dont au moins 20 % des documents sont supprimés est
///    réécrit seul, pour récupérer la place et accélérer les requêtes.
pub fn plan(sizes: &[SegmentSize]) -> Option<Vec<usize>> {
    let mut levels: Vec<(u32, usize)> = sizes.iter().enumerate().map(|(i, s)| (s.level(), i)).collect();
    levels.sort_unstable();
    for chunk in levels.chunk_by(|a, b| a.0 == b.0) {
        if chunk.len() >= MERGE_FACTOR {
            let mut chosen: Vec<usize> = chunk.iter().map(|&(_, i)| i).take(MAX_MERGE).collect();
            chosen.sort_unstable();
            return Some(chosen);
        }
    }
    sizes
        .iter()
        .position(|s| s.deleted > 0 && u64::from(s.deleted) * 5 >= u64::from(s.docs))
        .map(|i| vec![i])
}

#[cfg(test)]
mod tests {
    use super::*;

    fn size(mb: u64, docs: u32, deleted: u32) -> SegmentSize {
        SegmentSize {
            bytes: mb << 20,
            docs,
            deleted,
        }
    }

    #[test]
    fn rien_a_fusionner() {
        assert_eq!(plan(&[]), None);
        assert_eq!(plan(&[size(1, 10, 0), size(1, 10, 1)]), None);
        // Trois petits et un gros : pas encore quatre du même niveau.
        assert_eq!(
            plan(&[size(100, 10, 0), size(1, 10, 0), size(1, 10, 0), size(1, 10, 0)]),
            None
        );
    }

    #[test]
    fn quatre_du_meme_niveau() {
        let sizes = [
            size(100, 10, 0),
            size(1, 10, 0),
            size(1, 10, 0),
            size(2, 10, 0),
            size(1, 10, 0),
        ];
        assert_eq!(plan(&sizes), Some(vec![1, 2, 3, 4]));
    }

    #[test]
    fn trop_de_suppressions() {
        assert_eq!(plan(&[size(50, 10, 1), size(50, 10, 2)]), Some(vec![1]));
    }

    #[test]
    fn les_suppressions_font_baisser_le_niveau() {
        // 40 Mo dont 90 % supprimés ≈ 4 Mo vivants : niveau 1, pas 2.
        assert_eq!(size(40, 100, 90).level(), 1);
        assert_eq!(size(40, 100, 0).level(), 2);
        assert_eq!(size(0, 0, 0).level(), 0);
    }
}
