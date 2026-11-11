//! Requêtes : analyse syntaxique, évaluation booléenne, localisation des résultats.

pub mod boolean;
pub mod parser;

pub use parser::{ParseError, Query, parse};

use std::fmt;

use crate::analysis::analyze_query_word;
use crate::index::{DocId, IndexRead};
use crate::location::Location;
use crate::store::StoreError;
use boolean::Eval;

/// Une recherche peut échouer à cause de la requête (syntaxe) ou de l'index
/// (fichier abîmé).
#[derive(Debug)]
pub enum SearchError {
    Parse(ParseError),
    Store(StoreError),
}

impl fmt::Display for SearchError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            SearchError::Parse(e) => write!(f, "erreur de requête : {e}"),
            SearchError::Store(e) => write!(f, "erreur de lecture de l'index : {e}"),
        }
    }
}

impl std::error::Error for SearchError {}

impl From<ParseError> for SearchError {
    fn from(e: ParseError) -> Self {
        SearchError::Parse(e)
    }
}

impl From<StoreError> for SearchError {
    fn from(e: StoreError) -> Self {
        SearchError::Store(e)
    }
}

/// Un document trouvé.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Hit {
    pub doc: DocId,
    /// Localisation de la première occurrence d'un mot positif de la requête.
    pub location: Option<Location>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SearchOutcome {
    /// Résultats, triés par `DocId`.
    pub hits: Vec<Hit>,
    /// Vrai si la requête ne contenait que des mots vides.
    pub only_stopwords: bool,
}

/// Analyse puis évalue une requête booléenne.
pub fn search(index: &impl IndexRead, input: &str) -> Result<SearchOutcome, SearchError> {
    let query = parse(input)?;
    let (docs, only_stopwords) = match boolean::evaluate(index, &query)? {
        Eval::Unconstrained => (Vec::new(), true),
        Eval::Docs(docs) => (docs, false),
    };

    let mut positive = Vec::new();
    positive_words(&query, false, &mut positive);
    let mut terms = Vec::new();
    for token in positive.iter().flat_map(|w| analyze_query_word(w)) {
        terms.extend(index.resolve(&token)?);
    }
    terms.sort_unstable();
    terms.dedup();

    // Première occurrence d'un mot positif dans chaque résultat : un passage
    // par terme sur ses postings, pas un passage par (terme, résultat).
    let mut first: Vec<Option<u32>> = vec![None; docs.len()];
    for &id in &terms {
        for (slot, pos) in first.iter_mut().zip(index.first_positions(id, &docs)?) {
            if let Some(pos) = pos {
                *slot = Some(slot.map_or(pos, |f| f.min(pos)));
            }
        }
    }
    let hits = docs
        .iter()
        .zip(first)
        .map(|(&doc, first)| Hit {
            doc,
            location: first.and_then(|pos| index.locate(doc, pos)),
        })
        .collect();
    Ok(SearchOutcome { hits, only_stopwords })
}

/// Les mots qui ne sont pas sous une négation.
fn positive_words<'q>(query: &'q Query, negated: bool, out: &mut Vec<&'q str>) {
    match query {
        Query::Word(w) => {
            if !negated {
                out.push(w);
            }
        }
        Query::Not(inner) => positive_words(inner, !negated, out),
        Query::And(items) | Query::Or(items) => {
            for item in items {
                positive_words(item, negated, out);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use super::*;
    use crate::extract::text::from_string;
    use crate::index::{FileStamp, InMemoryIndex};

    fn index_of(texts: &[&str]) -> InMemoryIndex {
        let mut index = InMemoryIndex::new();
        for (i, t) in texts.iter().enumerate() {
            let path = PathBuf::from(format!("doc{i}.txt"));
            index.add_document(path, FileStamp::default(), &from_string(t.to_string()));
        }
        index
    }

    fn docs(index: &InMemoryIndex, q: &str) -> Vec<DocId> {
        search(index, q)
            .unwrap()
            .hits
            .into_iter()
            .map(|h| h.doc)
            .collect()
    }

    fn corpus() -> InMemoryIndex {
        index_of(&[
            "La transformée de Fourier d'un signal continu.", // 0
            "La transformée de Laplace et les équations.",    // 1
            "Fourier discrète : la FFT calcule vite.",        // 2
            "Nous avons calculé la moyenne des notes.",       // 3
            "We are computing the average of the grades.",    // 4
        ])
    }

    #[test]
    fn et_ou_non() {
        let index = corpus();
        assert_eq!(docs(&index, "fourier transformée"), vec![0]);
        assert_eq!(docs(&index, "fourier OR laplace"), vec![0, 1, 2]);
        assert_eq!(docs(&index, "fourier -discrète"), vec![0]);
        assert_eq!(docs(&index, "fourier NOT discrète"), vec![0]);
        assert_eq!(docs(&index, "(fourier OR laplace) transformée -continu"), vec![1]);
    }

    #[test]
    fn negation_seule_complement() {
        let index = corpus();
        assert_eq!(docs(&index, "-fourier"), vec![1, 3, 4]);
        assert_eq!(docs(&index, "NOT NOT fourier"), vec![0, 2]);
    }

    #[test]
    fn racinisation_et_accents() {
        let index = corpus();
        // « calculer » trouve « calcule » et « calculé ». (« calculons » donne
        // « calculon » : Snowball ne retire volontairement pas « -ons ».)
        assert_eq!(docs(&index, "calculer"), vec![2, 3]);
        // sans accents dans la requête
        assert_eq!(docs(&index, "transformee"), vec![0, 1]);
        assert_eq!(docs(&index, "EQUATION"), vec![1]);
        // racine anglaise : compute → comput
        assert_eq!(docs(&index, "compute"), vec![4]);
    }

    #[test]
    fn requetes_sans_accents_et_autre_flexion() {
        let index = index_of(&[
            "Analyse des données",
            "Calcul de la dérivée",
            "Une matrice diagonalisée",
        ]);
        assert_eq!(docs(&index, "donnee"), vec![0]);
        assert_eq!(docs(&index, "donnees"), vec![0]);
        assert_eq!(docs(&index, "derivees"), vec![1]);
        assert_eq!(docs(&index, "diagonalisee"), vec![2]);
    }

    #[test]
    fn mots_vides() {
        let index = corpus();
        assert_eq!(docs(&index, "le fourier"), docs(&index, "fourier"));
        let only = search(&index, "le la les").unwrap();
        assert!(only.only_stopwords && only.hits.is_empty());
    }

    #[test]
    fn localisation_premiere_occurrence() {
        let index = index_of(&["intro\nrien\nici Fourier\nFourier encore"]);
        let out = search(&index, "fourier").unwrap();
        assert_eq!(out.hits[0].location, Some(Location::Line(3)));
        // un mot nié ne sert pas à localiser
        let out = search(&index, "intro -absent").unwrap();
        assert_eq!(out.hits[0].location, Some(Location::Line(1)));
    }

    #[test]
    fn erreur_de_syntaxe() {
        assert!(matches!(
            search(&corpus(), "(fourier"),
            Err(SearchError::Parse(ParseError::MissingCloseParen))
        ));
    }
}
