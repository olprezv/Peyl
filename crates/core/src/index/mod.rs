//! L'index inversé : types communs et interface de lecture.
//!
//! ```text
//! vocabulaire : "calcul" ──► TermId 7
//! postings    : [7] ──► [ (doc 0, positions [3, 41]), (doc 5, positions [12]) ]
//! documents   : [0] ──► DocMeta { chemin, langue, nb de tokens, pages/lignes }
//! ```
//!
//! Deux implémentations existent :
//! - [`InMemoryIndex`] : construit pendant l'indexation, modifiable ;
//! - [`crate::store::DiskIndex`] : rechargé depuis le disque, en lecture seule.
//!
//! Les requêtes ne connaissent que le trait [`IndexRead`], et fonctionnent donc
//! sur l'une comme sur l'autre.

mod analyzed;
mod memory;
mod strmap;

pub use analyzed::{AnalyzedDoc, Analyzer};
pub use memory::InMemoryIndex;

use std::path::PathBuf;
use std::time::UNIX_EPOCH;

use crate::analysis::{Language, QueryToken};
use crate::location::{Location, LocationMap};
use crate::store::StoreError;

/// Identifiant de document : dense et croissant (0, 1, 2…) dans l'ordre d'ajout.
/// Chaque liste de postings est donc triée par `DocId` sans tri explicite.
pub type DocId = u32;

/// Identifiant de terme. En mémoire, c'est l'ordre d'apparition ; sur disque,
/// c'est le rang du terme dans le vocabulaire trié.
pub type TermId = u32;

/// Les occurrences d'un terme dans un document.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Posting {
    pub doc: DocId,
    /// Positions strictement croissantes. La fréquence du terme (tf) vaut
    /// `positions.len()`.
    pub positions: Vec<u32>,
}

/// Taille et date de modification d'un fichier au moment de l'indexation.
/// Elles serviront au jalon 5 à savoir si un fichier a changé.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct FileStamp {
    pub size: u64,
    /// Nanosecondes depuis le 1er janvier 1970 (0 si inconnue).
    pub modified_ns: u64,
}

impl FileStamp {
    pub fn from_metadata(meta: &std::fs::Metadata) -> Self {
        let modified_ns = meta
            .modified()
            .ok()
            .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
            .map_or(0, |d| u64::try_from(d.as_nanos()).unwrap_or(u64::MAX));
        FileStamp {
            size: meta.len(),
            modified_ns,
        }
    }
}

/// Ce que l'index sait d'un document.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DocMeta {
    pub path: PathBuf,
    pub language: Language,
    /// Longueur du document en tokens, mots vides compris (BM25 s'en sert
    /// pour comparer la longueur d'un document à la moyenne).
    pub token_count: u32,
    pub locations: LocationMap,
    pub stamp: FileStamp,
}

/// Ce dont les requêtes ont besoin pour lire un index.
///
/// Les méthodes qui décodent des données renvoient un `Result` : en mémoire
/// elles ne peuvent pas échouer, mais sur disque un fichier peut être abîmé.
pub trait IndexRead {
    fn doc_count(&self) -> u32;

    /// Le document `doc`. Panique si `doc >= doc_count()`.
    fn doc(&self, doc: DocId) -> &DocMeta;

    /// Les termes qui correspondent à un token de requête : ses racines
    /// candidates, plus les termes associés à ses clés sans accents. Triés,
    /// sans doublon.
    fn resolve(&self, token: &QueryToken) -> Result<Vec<TermId>, StoreError>;

    /// Les documents qui contiennent le terme, triés.
    fn doc_ids(&self, term: TermId) -> Result<Vec<DocId>, StoreError>;

    /// La première position du terme dans chacun des documents `docs`
    /// (triés), ou `None` s'il n'y apparaît pas.
    fn first_positions(&self, term: TermId, docs: &[DocId]) -> Result<Vec<Option<u32>>, StoreError>;

    /// La fréquence (tf) du terme dans chacun des documents `docs` (triés),
    /// 0 s'il n'y apparaît pas. Un seul passage, sans décoder les positions.
    fn tfs(&self, term: TermId, docs: &[DocId]) -> Result<Vec<u32>, StoreError>;

    /// Toutes les positions du terme dans chacun des documents `docs` (triés),
    /// vide s'il n'y apparaît pas. Un seul passage sur les postings.
    fn positions_in(&self, term: TermId, docs: &[DocId]) -> Result<Vec<Vec<u32>>, StoreError>;

    /// Appelle `f(terme, identifiants)` une fois pour chaque terme distinct
    /// du vocabulaire. Un terme a un seul identifiant en mémoire, mais un par
    /// segment sur disque (jalon 5). Sur disque, l'ordre est alphabétique ; en
    /// mémoire, il est quelconque.
    fn for_each_term(&self, f: &mut dyn FnMut(&str, &[TermId])) -> Result<(), StoreError>;

    /// Longueur moyenne des documents, en tokens (0 si l'index est vide).
    fn avg_doc_len(&self) -> f64 {
        let n = self.doc_count();
        if n == 0 {
            return 0.0;
        }
        let total: u64 = (0..n).map(|d| u64::from(self.doc(d).token_count)).sum();
        total as f64 / f64::from(n)
    }

    /// Le rang de chaque document dans l'ordre de leurs chemins
    /// (`ranks[doc]`), si l'index le garde (jalon 8). À score égal, les
    /// résultats sont classés par chemin ; sur des dizaines de milliers de
    /// résultats à égalité (une négation seule : tous à 0), comparer les
    /// chemins composant par composant était l'essentiel du temps de la
    /// recherche. Comparer deux rangs revient au même, en une instruction.
    ///
    /// `None` (l'index en mémoire, qui change à chaque document ajouté) :
    /// les chemins sont comparés directement.
    fn path_ranks(&self) -> Option<&[u32]> {
        None
    }

    /// La première position du terme dans un document.
    fn first_position(&self, term: TermId, doc: DocId) -> Result<Option<u32>, StoreError> {
        Ok(self.first_positions(term, &[doc])?[0])
    }

    /// Localisation (page, ligne) d'une position dans un document.
    fn locate(&self, doc: DocId, position: u32) -> Option<Location> {
        self.doc(doc).locations.locate(position)
    }
}

/// Le rang de chaque document dans l'ordre de leurs chemins
/// (voir [`IndexRead::path_ranks`]) : un tri de tous les documents, une fois.
pub fn ranks_by_path(index: &(impl IndexRead + ?Sized)) -> Vec<u32> {
    let mut by_path: Vec<DocId> = (0..index.doc_count()).collect();
    by_path.sort_by(|&a, &b| index.doc(a).path.cmp(&index.doc(b).path));
    let mut ranks = vec![0u32; by_path.len()];
    for (rank, &doc) in by_path.iter().enumerate() {
        ranks[doc as usize] = rank as u32;
    }
    ranks
}
