//! Index inversé en mémoire (jalon 1).
//!
//! ```text
//! vocab     : "calcul" ──► TermId 7
//! postings  : [7] ──► [ (doc 0, positions [3, 41]), (doc 5, positions [12]) ]
//! docs      : [0] ──► DocMeta { chemin, langue, nb de tokens, pages/lignes }
//! ```
//!
//! Les documents reçoivent des `DocId` denses et croissants (0, 1, 2…) dans
//! l'ordre d'ajout. Chaque liste de postings est donc triée par `DocId` sans
//! tri explicite, ce qui permet les opérations booléennes par fusion en temps
//! linéaire, et plus tard la compression par écarts (jalon 2).

use std::collections::HashMap;
use std::path::PathBuf;

use crate::analysis::{self, Language, QueryToken};
use crate::extract::Extracted;
use crate::location::{Location, LocationMap};

pub type DocId = u32;
pub type TermId = u32;

/// Les occurrences d'un terme dans un document.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Posting {
    pub doc: DocId,
    /// Positions croissantes. La fréquence du terme (tf) vaut `positions.len()`.
    pub positions: Vec<u32>,
}

/// Ce que l'index sait d'un document.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DocMeta {
    pub path: PathBuf,
    pub language: Language,
    /// Longueur du document en tokens (servira à BM25 au jalon 3).
    pub token_count: u32,
    pub locations: LocationMap,
}

#[derive(Debug, Default)]
pub struct InMemoryIndex {
    vocab: HashMap<String, TermId>,
    /// Clé sans accents → termes qui la produisent. Permet de taper `donnee`
    /// pour trouver `données` (voir [`analysis::IndexedToken::unaccented`]).
    /// Le plus souvent un seul terme par clé.
    unaccented: HashMap<String, Vec<TermId>>,
    /// Indexé par `TermId`. Chaque liste est triée par `DocId` croissant.
    postings: Vec<Vec<Posting>>,
    /// Indexé par `DocId`.
    docs: Vec<DocMeta>,
}

impl InMemoryIndex {
    pub fn new() -> Self {
        Self::default()
    }

    /// Analyse et ajoute un document. Renvoie son identifiant.
    pub fn add_document(&mut self, path: PathBuf, extracted: &Extracted) -> DocId {
        let doc = DocId::try_from(self.docs.len()).expect("plus de 4 milliards de documents");
        let analyzed = analysis::analyze_document(&extracted.units());

        // Regroupe les positions par terme pour ce document.
        let mut local: HashMap<TermId, Vec<u32>> = HashMap::new();
        for token in analyzed.tokens {
            let id = match self.vocab.get(&token.term) {
                Some(&id) => id,
                None => {
                    let id = TermId::try_from(self.postings.len()).expect("vocabulaire trop grand");
                    self.vocab.insert(token.term, id);
                    self.postings.push(Vec::new());
                    id
                }
            };
            let ids = self.unaccented.entry(token.unaccented).or_default();
            if !ids.contains(&id) {
                ids.push(id);
            }
            local.entry(id).or_default().push(token.position);
        }
        // `doc` est plus grand que tous les DocId déjà présents : chaque liste
        // reste triée.
        for (id, positions) in local {
            self.postings[id as usize].push(Posting { doc, positions });
        }

        self.docs.push(DocMeta {
            path,
            language: analyzed.language,
            token_count: analyzed.token_count,
            locations: LocationMap::new(extracted.kind, analyzed.unit_starts),
        });
        doc
    }

    /// Les termes de l'index qui correspondent à un token de requête : ses
    /// racines candidates, plus les termes associés à ses clés sans accents.
    /// Triés, sans doublon.
    pub fn resolve(&self, token: &QueryToken) -> Vec<TermId> {
        let mut ids: Vec<TermId> = token
            .stems
            .iter()
            .filter_map(|stem| self.vocab.get(stem).copied())
            .chain(
                token
                    .unaccented
                    .iter()
                    .filter_map(|key| self.unaccented.get(key))
                    .flatten()
                    .copied(),
            )
            .collect();
        ids.sort_unstable();
        ids.dedup();
        ids
    }

    pub fn postings_by_id(&self, id: TermId) -> &[Posting] {
        &self.postings[id as usize]
    }

    /// Les positions du terme `id` dans `doc` (recherche dichotomique).
    pub fn positions_by_id(&self, id: TermId, doc: DocId) -> Option<&[u32]> {
        let list = self.postings_by_id(id);
        list.binary_search_by_key(&doc, |p| p.doc)
            .ok()
            .map(|i| list[i].positions.as_slice())
    }

    /// Les postings d'un terme déjà analysé (vide s'il est inconnu).
    pub fn postings(&self, term: &str) -> &[Posting] {
        match self.vocab.get(term) {
            Some(&id) => self.postings_by_id(id),
            None => &[],
        }
    }

    /// Les documents qui contiennent `term`, triés.
    pub fn doc_ids(&self, term: &str) -> Vec<DocId> {
        self.postings(term).iter().map(|p| p.doc).collect()
    }

    /// Les positions de `term` dans `doc`.
    pub fn positions(&self, term: &str, doc: DocId) -> Option<&[u32]> {
        self.positions_by_id(*self.vocab.get(term)?, doc)
    }

    /// Localisation (page, ligne) d'une position dans un document.
    pub fn locate(&self, doc: DocId, position: u32) -> Option<Location> {
        self.docs.get(doc as usize)?.locations.locate(position)
    }

    pub fn doc(&self, doc: DocId) -> &DocMeta {
        &self.docs[doc as usize]
    }

    pub fn docs(&self) -> &[DocMeta] {
        &self.docs
    }

    pub fn doc_count(&self) -> u32 {
        self.docs.len() as u32
    }

    pub fn term_count(&self) -> usize {
        self.vocab.len()
    }

    /// Nombre de clés sans accents distinctes.
    pub fn unaccented_count(&self) -> usize {
        self.unaccented.len()
    }

    /// Nombre total de couples (terme, document).
    pub fn posting_count(&self) -> usize {
        self.postings.iter().map(Vec::len).sum()
    }

    /// Nombre total d'occurrences indexées.
    pub fn position_count(&self) -> usize {
        self.postings.iter().flatten().map(|p| p.positions.len()).sum()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::extract::text::from_string;

    fn index_of(texts: &[&str]) -> InMemoryIndex {
        let mut index = InMemoryIndex::new();
        for (i, t) in texts.iter().enumerate() {
            index.add_document(PathBuf::from(format!("doc{i}.txt")), &from_string(t.to_string()));
        }
        index
    }

    #[test]
    fn postings_tries_par_document() {
        let index = index_of(&["calcul intégral", "rien ici", "le calcul, encore du calcul"]);
        assert_eq!(index.doc_ids("calcul"), vec![0, 2]);
        assert_eq!(index.positions("calcul", 2), Some(&[1u32, 4][..])); // le(0) calcul(1) encore(2) du(3) calcul(4)
        assert_eq!(index.positions("calcul", 1), None);
        assert!(index.postings("inconnu").is_empty());
    }

    #[test]
    fn localisation_des_lignes() {
        let index = index_of(&["première ligne\n\ntroisième ligne avec calcul"]);
        let pos = index.positions("calcul", 0).unwrap()[0];
        assert_eq!(index.locate(0, pos), Some(Location::Line(3)));
    }

    #[test]
    fn statistiques() {
        let index = index_of(&["chat chat chien", "chien"]);
        assert_eq!(index.doc_count(), 2);
        assert_eq!(index.term_count(), 2);
        assert_eq!(index.posting_count(), 3);
        assert_eq!(index.position_count(), 4);
        assert_eq!(index.doc(0).token_count, 3);
    }
}
