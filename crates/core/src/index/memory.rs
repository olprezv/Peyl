//! Index inversé en mémoire, construit document par document.

use std::path::PathBuf;

use super::{DocId, DocMeta, FileStamp, IndexRead, Posting, TermId};
use crate::analysis::{self, Language, QueryToken, WordForms, tokenizer::tokenize};
use crate::extract::Extracted;
use crate::hash::FxHashMap;
use crate::location::LocationMap;
use crate::store::StoreError;

#[derive(Debug, Default)]
pub struct InMemoryIndex {
    vocab: FxHashMap<String, TermId>,
    /// Clé sans accents → termes qui la produisent. Permet de taper `donnee`
    /// pour trouver `données` (voir [`WordForms::unaccented`]). Le plus
    /// souvent un seul terme par clé.
    unaccented: FxHashMap<String, Vec<TermId>>,
    /// Token brut → terme, une table par langue (jalon 7). Partagé par tous
    /// les documents du lot : un mot déjà vu dans un autre document n'est pas
    /// racinisé de nouveau. `None` : mot vide ou token trop long.
    words: [FxHashMap<Box<str>, Option<TermId>>; 2],
    /// Indexé par `TermId`. Chaque liste est triée par `DocId` croissant.
    postings: Vec<Vec<Posting>>,
    /// Le terme de chaque `TermId` (inverse de `vocab`), pour l'écriture sur disque.
    terms: Vec<String>,
    /// Indexé par `DocId`.
    docs: Vec<DocMeta>,
    /// Estimation de la mémoire occupée, en octets (jalon 5 : l'indexation
    /// écrit un segment dès qu'elle dépasse son budget).
    approx_bytes: usize,
}

impl InMemoryIndex {
    pub fn new() -> Self {
        Self::default()
    }

    /// Analyse et ajoute un document. Renvoie son identifiant.
    ///
    /// L'analyse se fait **au fil de l'eau** : chaque token part directement
    /// dans l'index, sans liste intermédiaire de tous les tokens du document.
    /// Un cache (token brut → terme), partagé par tous les documents du lot,
    /// évite de raciniser plusieurs fois le même mot : dans un texte, la
    /// plupart des occurrences sont des répétitions, et d'un document à
    /// l'autre aussi (jalon 7 : l'analyse en était deux fois plus lente).
    pub fn add_document(&mut self, path: PathBuf, stamp: FileStamp, extracted: &Extracted) -> DocId {
        let doc = DocId::try_from(self.docs.len()).expect("plus de 4 milliards de documents");
        let units = extracted.units();
        let language = analysis::detect_language(&units);
        let lang = match language {
            Language::French => 0,
            Language::English => 1,
        };

        // Positions de chaque terme dans ce document.
        let mut local: FxHashMap<TermId, Vec<u32>> = FxHashMap::default();
        let mut unit_starts = Vec::with_capacity(units.len());
        let mut position: u32 = 0;

        for unit in &units {
            unit_starts.push(position);
            for token in tokenize(unit) {
                let id = match self.words[lang].get(token.text) {
                    Some(&id) => id,
                    None => {
                        let id = analysis::analyze_word(language, token.text).map(|f| self.intern(f));
                        self.approx_bytes += 48 + token.text.len();
                        self.words[lang].insert(token.text.into(), id);
                        id
                    }
                };
                // Un mot vide occupe une position sans produire de terme.
                if let Some(id) = id {
                    local.entry(id).or_default().push(position);
                }
                position = position.saturating_add(1);
            }
        }

        // `doc` est plus grand que tous les DocId déjà présents : chaque liste
        // reste triée.
        for (id, positions) in local {
            self.approx_bytes += 32 + 4 * positions.len();
            self.postings[id as usize].push(Posting { doc, positions });
        }
        self.approx_bytes += 128 + path.as_os_str().len() + 4 * unit_starts.len();
        self.docs.push(DocMeta {
            path,
            language,
            token_count: position,
            locations: LocationMap::new(extracted.kind, unit_starts),
            stamp,
        });
        doc
    }

    /// L'identifiant du terme, créé s'il est nouveau ; enregistre aussi sa clé
    /// sans accents.
    fn intern(&mut self, forms: WordForms) -> TermId {
        let id = match self.vocab.get(&forms.term) {
            Some(&id) => id,
            None => {
                let id = TermId::try_from(self.postings.len()).expect("vocabulaire trop grand");
                self.approx_bytes += 96 + 2 * forms.term.len() + forms.unaccented.len();
                self.terms.push(forms.term.clone());
                self.vocab.insert(forms.term, id);
                self.postings.push(Vec::new());
                id
            }
        };
        let ids = self.unaccented.entry(forms.unaccented).or_default();
        if !ids.contains(&id) {
            ids.push(id);
        }
        id
    }

    /// Estimation de la mémoire occupée par l'index, en octets.
    pub fn approx_bytes(&self) -> usize {
        self.approx_bytes
    }

    pub fn term_id(&self, term: &str) -> Option<TermId> {
        self.vocab.get(term).copied()
    }

    /// Le texte du terme `id`.
    pub fn term(&self, id: TermId) -> &str {
        &self.terms[id as usize]
    }

    pub fn postings_by_id(&self, id: TermId) -> &[Posting] {
        &self.postings[id as usize]
    }

    /// Les postings d'un terme déjà analysé (vide s'il est inconnu).
    pub fn postings(&self, term: &str) -> &[Posting] {
        self.term_id(term).map_or(&[], |id| self.postings_by_id(id))
    }

    /// Les positions de `term` dans `doc` (recherche dichotomique).
    pub fn positions(&self, term: &str, doc: DocId) -> Option<&[u32]> {
        let list = self.postings(term);
        list.binary_search_by_key(&doc, |p| p.doc)
            .ok()
            .map(|i| list[i].positions.as_slice())
    }

    /// Les clés sans accents et leurs termes, dans un ordre quelconque.
    pub fn unaccented_entries(&self) -> impl Iterator<Item = (&str, &[TermId])> {
        self.unaccented.iter().map(|(k, v)| (k.as_str(), v.as_slice()))
    }

    pub fn docs(&self) -> &[DocMeta] {
        &self.docs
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

    /// Le posting de `term` pour chacun des documents `docs`, s'il existe.
    fn postings_of_docs<'s>(
        &'s self,
        term: TermId,
        docs: &'s [DocId],
    ) -> impl Iterator<Item = Option<&'s Posting>> {
        let list = self.postings_by_id(term);
        docs.iter()
            .map(move |&doc| list.binary_search_by_key(&doc, |p| p.doc).ok().map(|i| &list[i]))
    }

    /// Nombre total d'occurrences indexées.
    pub fn position_count(&self) -> usize {
        self.postings.iter().flatten().map(|p| p.positions.len()).sum()
    }
}

impl IndexRead for InMemoryIndex {
    fn doc_count(&self) -> u32 {
        self.docs.len() as u32
    }

    fn doc(&self, doc: DocId) -> &DocMeta {
        &self.docs[doc as usize]
    }

    fn resolve(&self, token: &QueryToken) -> Result<Vec<TermId>, StoreError> {
        let mut ids: Vec<TermId> = token
            .stems
            .iter()
            .filter_map(|stem| self.term_id(stem))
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
        Ok(ids)
    }

    fn doc_ids(&self, term: TermId) -> Result<Vec<DocId>, StoreError> {
        Ok(self.postings_by_id(term).iter().map(|p| p.doc).collect())
    }

    fn first_positions(&self, term: TermId, docs: &[DocId]) -> Result<Vec<Option<u32>>, StoreError> {
        let list = self.postings_by_id(term);
        Ok(docs
            .iter()
            .map(|&doc| {
                list.binary_search_by_key(&doc, |p| p.doc)
                    .ok()
                    .and_then(|i| list[i].positions.first().copied())
            })
            .collect())
    }

    fn tfs(&self, term: TermId, docs: &[DocId]) -> Result<Vec<u32>, StoreError> {
        Ok(self
            .postings_of_docs(term, docs)
            .map(|p| p.map_or(0, |p| p.positions.len() as u32))
            .collect())
    }

    fn positions_in(&self, term: TermId, docs: &[DocId]) -> Result<Vec<Vec<u32>>, StoreError> {
        Ok(self
            .postings_of_docs(term, docs)
            .map(|p| p.map_or_else(Vec::new, |p| p.positions.clone()))
            .collect())
    }

    fn for_each_term(&self, f: &mut dyn FnMut(&str, &[TermId])) -> Result<(), StoreError> {
        for (id, term) in self.terms.iter().enumerate() {
            f(term, &[id as TermId]);
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::extract::text::from_string;
    use crate::location::Location;

    fn index_of(texts: &[&str]) -> InMemoryIndex {
        let mut index = InMemoryIndex::new();
        for (i, t) in texts.iter().enumerate() {
            let path = PathBuf::from(format!("doc{i}.txt"));
            index.add_document(path, FileStamp::default(), &from_string(t.to_string()));
        }
        index
    }

    #[test]
    fn postings_tries_par_document() {
        let index = index_of(&["calcul intégral", "rien ici", "le calcul, encore du calcul"]);
        let id = index.term_id("calcul").unwrap();
        assert_eq!(index.doc_ids(id).unwrap(), vec![0, 2]);
        // le(0) calcul(1) encore(2) du(3) calcul(4)
        assert_eq!(index.positions("calcul", 2), Some(&[1u32, 4][..]));
        assert_eq!(index.positions("calcul", 1), None);
        assert!(index.postings("inconnu").is_empty());
    }

    #[test]
    fn mots_vides_consomment_une_position() {
        let index = index_of(&["Le théorème de Pythagore"]);
        assert_eq!(index.positions("theorem", 0), Some(&[1u32][..]));
        assert_eq!(index.positions("pythagor", 0), Some(&[3u32][..]));
        assert_eq!(index.doc(0).token_count, 4);
        assert_eq!(index.term_count(), 2);
    }

    #[test]
    fn token_trop_long_consomme_une_position() {
        let long = "a".repeat(analysis::MAX_TOKEN_CHARS + 1);
        let index = index_of(&[&format!("{long} fin")]);
        assert_eq!(index.positions("fin", 0), Some(&[1u32][..]));
    }

    #[test]
    fn cache_par_document_et_mots_repetes() {
        // Le même mot répété : un seul terme, toutes les positions.
        let index = index_of(&["Calcul calcul CALCUL calculs"]);
        assert_eq!(index.term_count(), 1);
        assert_eq!(index.positions("calcul", 0), Some(&[0u32, 1, 2, 3][..]));
    }

    #[test]
    fn localisation_des_lignes() {
        let index = index_of(&["première ligne\n\ntroisième ligne avec calcul"]);
        let pos = index.positions("calcul", 0).unwrap()[0];
        assert_eq!(index.locate(0, pos), Some(Location::Line(3)));
        assert_eq!(index.doc(0).locations.unit_count(), 3);
    }

    #[test]
    fn statistiques() {
        let index = index_of(&["chat chat chien", "chien"]);
        assert_eq!(index.doc_count(), 2);
        assert_eq!(index.term_count(), 2);
        assert_eq!(index.posting_count(), 3);
        assert_eq!(index.position_count(), 4);
        assert_eq!(index.doc(0).token_count, 3);
        assert_eq!(index.term(index.term_id("chien").unwrap()), "chien");
    }
}
