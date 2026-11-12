//! Classement BM25.
//!
//! ```text
//! score(D) = Σ  idf(m) · tf·(k1 + 1) / (tf + k1·(1 − b + b·|D|/avgdl)) · poids
//!            m
//! idf(m)   = ln(1 + (N − df + 0.5) / (df + 0.5))
//! ```
//!
//! - `m` parcourt les **feuilles positives** de la requête : un token (avec
//!   toutes ses variantes) ou une phrase. Les mots niés ne comptent pas.
//! - `tf` : nombre d'occurrences dans le document. Le score croît avec, mais
//!   de moins en moins vite (`k1` règle cette saturation).
//! - `df` : nombre de documents qui contiennent `m` ; `N` : nombre total de
//!   documents. Un mot rare pèse plus qu'un mot présent partout. Cette forme
//!   de l'idf (celle de Lucene) n'est jamais négative.
//! - `|D| / avgdl` : longueur du document comparée à la moyenne. Un mot
//!   trouvé dans un document court compte plus (`b` règle cet effet).
//! - `poids` : 1 pour une correspondance exacte, `1 / (1 + d)` pour un terme
//!   à distance `d` (moyenne pondérée par les occurrences quand plusieurs
//!   termes du groupe sont présents).
//!
//! **Un token = un seul terme.** Un mot tapé correspond souvent à plusieurs
//! termes de l'index (racine française, anglaise, forme sans accents). On
//! additionne leurs tf, et `df` est la taille de l'union de leurs documents.
//! Les additionner comme des termes séparés compterait le mot deux fois.
//!
//! Les tf sont additionnés en entiers, par distance, puis convertis : le
//! résultat ne dépend pas de l'ordre des termes, qui diffère entre l'index
//! en mémoire et l'index sur disque.

use super::plan::{Leaf, Plan};
use crate::index::{DocId, IndexRead};
use crate::store::StoreError;

pub const K1: f64 = 1.2;
pub const B: f64 = 0.75;

/// Distance maximale d'un terme approché (voir `fuzzy::max_distance`).
const MAX_DISTANCE: usize = 2;

pub fn idf(doc_count: u32, doc_freq: usize) -> f64 {
    let n = f64::from(doc_count);
    let df = doc_freq as f64;
    (1.0 + (n - df + 0.5) / (df + 0.5)).ln()
}

/// La part « fréquence et longueur » de BM25.
pub fn saturation(tf: f64, doc_len: u32, avg_doc_len: f64) -> f64 {
    if tf <= 0.0 {
        return 0.0;
    }
    let ratio = if avg_doc_len > 0.0 {
        f64::from(doc_len) / avg_doc_len
    } else {
        1.0
    };
    tf * (K1 + 1.0) / (tf + K1 * (1.0 - B + B * ratio))
}

/// Le score de chacun des documents `docs` (triés).
pub fn scores(index: &impl IndexRead, plan: &Plan, docs: &[DocId]) -> Result<Vec<f64>, StoreError> {
    let n = index.doc_count();
    let avg = index.avg_doc_len();
    let mut total = vec![0.0; docs.len()];
    for leaf in plan.positive_leaves() {
        let idf = idf(n, leaf.docs().len());
        match leaf {
            Leaf::Group(group) => {
                // tf_par_distance[document][d]
                let mut tf_by_distance = vec![[0u64; MAX_DISTANCE + 1]; docs.len()];
                for t in &group.terms {
                    let d = (t.distance as usize).min(MAX_DISTANCE);
                    for (slot, tf) in tf_by_distance.iter_mut().zip(index.tfs(t.id, docs)?) {
                        slot[d] += u64::from(tf);
                    }
                }
                for ((score, &doc), by_distance) in total.iter_mut().zip(docs).zip(&tf_by_distance) {
                    let tf: u64 = by_distance.iter().sum();
                    if tf == 0 {
                        continue;
                    }
                    let weighted: f64 = by_distance
                        .iter()
                        .enumerate()
                        .map(|(d, &count)| count as f64 / (1.0 + d as f64))
                        .sum();
                    let weight = weighted / tf as f64;
                    *score += idf * saturation(tf as f64, index.doc(doc).token_count, avg) * weight;
                }
            }
            Leaf::Phrase(phrase) => {
                for (score, &doc) in total.iter_mut().zip(docs) {
                    if let Ok(i) = phrase.docs.binary_search(&doc) {
                        let tf = f64::from(phrase.counts[i]);
                        *score += idf * saturation(tf, index.doc(doc).token_count, avg);
                    }
                }
            }
        }
    }
    Ok(total)
}

/// La première occurrence d'une feuille positive dans chacun des documents :
/// le début de la phrase pour une phrase, le premier terme sinon.
pub fn first_positions(
    index: &impl IndexRead,
    plan: &Plan,
    docs: &[DocId],
) -> Result<Vec<Option<u32>>, StoreError> {
    let mut first: Vec<Option<u32>> = vec![None; docs.len()];
    let keep = |slot: &mut Option<u32>, pos: u32| {
        *slot = Some(slot.map_or(pos, |f| f.min(pos)));
    };
    for leaf in plan.positive_leaves() {
        match leaf {
            Leaf::Group(group) => {
                // Un passage par terme sur ses postings, pas un par (terme, résultat).
                for t in &group.terms {
                    for (slot, pos) in first.iter_mut().zip(index.first_positions(t.id, docs)?) {
                        if let Some(pos) = pos {
                            keep(slot, pos);
                        }
                    }
                }
            }
            Leaf::Phrase(phrase) => {
                for (slot, doc) in first.iter_mut().zip(docs) {
                    if let Ok(i) = phrase.docs.binary_search(doc) {
                        keep(slot, phrase.first[i]);
                    }
                }
            }
        }
    }
    Ok(first)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn idf_jamais_negatif_et_decroissant() {
        assert!(idf(10, 10) > 0.0);
        assert!(idf(10, 1) > idf(10, 5));
        assert!(idf(0, 0) > 0.0);
    }

    #[test]
    fn saturation_et_longueur() {
        // tf croissant, mais de moins en moins vite.
        let s1 = saturation(1.0, 100, 100.0);
        let s2 = saturation(2.0, 100, 100.0);
        let s10 = saturation(10.0, 100, 100.0);
        assert!(s1 < s2 && s2 < s10 && s10 < K1 + 1.0);
        assert!(s2 - s1 > (s10 - saturation(9.0, 100, 100.0)));
        // Document court : score plus élevé à tf égal.
        assert!(saturation(1.0, 10, 100.0) > saturation(1.0, 1000, 100.0));
        // Index vide : pas de division par zéro.
        assert!(saturation(1.0, 0, 0.0).is_finite());
        assert_eq!(saturation(0.0, 10, 100.0), 0.0);
    }
}
