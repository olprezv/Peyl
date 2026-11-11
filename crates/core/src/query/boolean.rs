//! Évaluation booléenne par fusion de listes triées de `DocId`.
//!
//! Chaque nœud de la requête produit une liste triée de documents :
//! - ET : intersection, O(n + m) ;
//! - OU : union, O(n + m) ;
//! - `a NOT b` : différence `a \ b`, sans jamais construire le complément ;
//! - `NOT b` seul : complément par rapport à tous les documents.
//!
//! Un mot qui disparaît à l'analyse (mot vide) n'impose aucune contrainte :
//! `le AND fourier` équivaut à `fourier`.

use super::parser::Query;
use crate::analysis::analyze_query_word;
use crate::index::{DocId, IndexRead};
use crate::store::StoreError;

/// Résultat de l'évaluation d'un nœud.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Eval {
    /// Aucune contrainte (le nœud ne contenait que des mots vides).
    Unconstrained,
    /// Les documents qui satisfont le nœud, triés.
    Docs(Vec<DocId>),
}

pub fn intersect(a: &[DocId], b: &[DocId]) -> Vec<DocId> {
    let (mut i, mut j) = (0, 0);
    let mut out = Vec::with_capacity(a.len().min(b.len()));
    while i < a.len() && j < b.len() {
        match a[i].cmp(&b[j]) {
            std::cmp::Ordering::Less => i += 1,
            std::cmp::Ordering::Greater => j += 1,
            std::cmp::Ordering::Equal => {
                out.push(a[i]);
                i += 1;
                j += 1;
            }
        }
    }
    out
}

pub fn union(a: &[DocId], b: &[DocId]) -> Vec<DocId> {
    let (mut i, mut j) = (0, 0);
    let mut out = Vec::with_capacity(a.len() + b.len());
    while i < a.len() && j < b.len() {
        match a[i].cmp(&b[j]) {
            std::cmp::Ordering::Less => {
                out.push(a[i]);
                i += 1;
            }
            std::cmp::Ordering::Greater => {
                out.push(b[j]);
                j += 1;
            }
            std::cmp::Ordering::Equal => {
                out.push(a[i]);
                i += 1;
                j += 1;
            }
        }
    }
    out.extend_from_slice(&a[i..]);
    out.extend_from_slice(&b[j..]);
    out
}

/// `a \ b` : les éléments de `a` absents de `b`.
pub fn difference(a: &[DocId], b: &[DocId]) -> Vec<DocId> {
    let mut j = 0;
    let mut out = Vec::with_capacity(a.len());
    for &x in a {
        while j < b.len() && b[j] < x {
            j += 1;
        }
        if j >= b.len() || b[j] != x {
            out.push(x);
        }
    }
    out
}

fn all_docs(index: &impl IndexRead) -> Vec<DocId> {
    (0..index.doc_count()).collect()
}

pub fn evaluate(index: &impl IndexRead, query: &Query) -> Result<Eval, StoreError> {
    Ok(match query {
        Query::Word(raw) => word(index, raw)?,
        Query::Or(items) => {
            let mut acc: Option<Vec<DocId>> = None;
            for item in items {
                if let Eval::Docs(docs) = evaluate(index, item)? {
                    acc = Some(match acc {
                        None => docs,
                        Some(prev) => union(&prev, &docs),
                    });
                }
            }
            acc.map_or(Eval::Unconstrained, Eval::Docs)
        }
        Query::And(items) => {
            // Les négations directes deviennent des différences.
            let mut positives = Vec::new();
            let mut negatives = Vec::new();
            for item in items {
                match item {
                    Query::Not(inner) => {
                        if let Eval::Docs(docs) = evaluate(index, inner)? {
                            negatives.push(docs);
                        }
                    }
                    other => {
                        if let Eval::Docs(docs) = evaluate(index, other)? {
                            positives.push(docs);
                        }
                    }
                }
            }
            // Intersecter d'abord les listes courtes réduit le travail.
            positives.sort_by_key(Vec::len);
            let positive = positives.into_iter().reduce(|a, b| intersect(&a, &b));
            let negative = negatives.into_iter().reduce(|a, b| union(&a, &b));
            match (positive, negative) {
                (None, None) => Eval::Unconstrained,
                (Some(pos), None) => Eval::Docs(pos),
                (pos, Some(neg)) => {
                    let base = pos.unwrap_or_else(|| all_docs(index));
                    Eval::Docs(difference(&base, &neg))
                }
            }
        }
        Query::Not(inner) => match evaluate(index, inner)? {
            Eval::Unconstrained => Eval::Unconstrained,
            Eval::Docs(docs) => Eval::Docs(difference(&all_docs(index), &docs)),
        },
    })
}

/// Un mot de requête : ET entre ses tokens, OU entre les termes qui
/// correspondent à chaque token (racines candidates, forme sans accents).
fn word(index: &impl IndexRead, raw: &str) -> Result<Eval, StoreError> {
    let mut acc: Option<Vec<DocId>> = None;
    for token in analyze_query_word(raw) {
        let mut docs = Vec::new();
        for id in index.resolve(&token)? {
            docs = union(&docs, &index.doc_ids(id)?);
        }
        acc = Some(match acc {
            None => docs,
            Some(prev) => intersect(&prev, &docs),
        });
    }
    Ok(acc.map_or(Eval::Unconstrained, Eval::Docs))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fusions() {
        assert_eq!(intersect(&[1, 3, 5, 7], &[3, 4, 5]), vec![3, 5]);
        assert_eq!(union(&[1, 3, 5], &[2, 3, 6]), vec![1, 2, 3, 5, 6]);
        assert_eq!(difference(&[1, 2, 3, 4], &[2, 4, 9]), vec![1, 3]);
        assert_eq!(intersect(&[], &[1]), Vec::<DocId>::new());
        assert_eq!(union(&[], &[1]), vec![1]);
        assert_eq!(difference(&[1, 2], &[]), vec![1, 2]);
    }
}
