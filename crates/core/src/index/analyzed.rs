//! Analyse d'un document, séparée de l'index (jalon 8).
//!
//! Jusqu'au jalon 7, l'index en mémoire analysait lui-même chaque document
//! (découpage, racinisation, positions) : l'analyse, la phase la plus
//! coûteuse de l'indexation, restait sur un seul thread, celui qui possède
//! l'index. Elle est maintenant coupée en deux :
//!
//! ```text
//!  threads d'extraction                          thread appelant
//!  lecture ─► extraction ─► Analyzer::analyze ─► InMemoryIndex::add_analyzed
//!             (PDF, DOCX…)   tokens, racines,     vocabulaire, postings
//!                            positions par terme  (dans l'ordre du parcours)
//! ```
//!
//! - [`Analyzer::analyze`] ne touche à aucun état partagé : il produit un
//!   [`AnalyzedDoc`] autonome (les termes du document sous forme de texte, et
//!   leurs positions). Chaque thread d'extraction a son propre `Analyzer`.
//! - [`super::InMemoryIndex::add_analyzed`] trouve l'identifiant de chaque
//!   terme distinct du document (et non plus de chaque token), puis range les
//!   positions déjà calculées. Les termes sont aussi numérotés par l'analyseur
//!   (`term_refs`) : un terme que le même analyseur a déjà envoyé au lot est
//!   retrouvé par un accès à un tableau, sans hachage de son texte.
//!
//! L'analyse d'un mot ne dépend que du mot et de la langue du document : le
//! résultat est exactement celui de l'analyse en un seul morceau, quel que
//! soit le thread qui a analysé le document.

use super::strmap::StrMap;
use crate::analysis::{self, Language, WordForms, tokenizer::tokenize};
use crate::extract::Extracted;
use crate::location::LocationMap;

/// Au-delà de cette mémoire (capacités réelles de ses tables depuis le jalon 9,
/// une estimation avant), un [`Analyzer`] vide son cache entre deux documents. Le cache n'est qu'un raccourci : le vider ne change
/// pas le résultat, seulement le temps (les mots sont racinisés de nouveau).
const CACHE_BYTES: usize = 16 << 20;

/// Un document analysé, prêt à entrer dans un index en mémoire.
///
/// Les champs `analyzer`, `term_refs` et `form_refs` ne servent que de
/// raccourci à [`super::InMemoryIndex::add_analyzed`] ; ils ne font pas partie
/// du contenu (l'égalité les ignore).
#[derive(Debug, Clone)]
pub struct AnalyzedDoc {
    pub(super) language: Language,
    pub(super) token_count: u32,
    pub(super) locations: LocationMap,
    /// Les termes distincts du document, bout à bout, dans l'ordre de leur
    /// première occurrence ; `ends[i]` : fin du terme `i` dans `terms`.
    pub(super) terms: String,
    pub(super) ends: Vec<u32>,
    /// Positions (croissantes) du terme `i`.
    pub(super) positions: Vec<Vec<u32>>,
    /// Clés sans accents : `(terme i, clé)`, une fois par forme écrite
    /// distincte du document (`Données`, `données`…), dans l'ordre de première
    /// occurrence. Clés bout à bout dans `keys`, fin de chacune dans `key_ends`.
    pub(super) key_terms: Vec<u32>,
    pub(super) keys: String,
    pub(super) key_ends: Vec<u32>,
    /// L'analyseur qui a produit le document (numéro unique par cache), et
    /// les numéros propres à cet analyseur de chaque terme et de chaque clé.
    pub(super) analyzer: u64,
    pub(super) term_refs: Vec<u32>,
    pub(super) form_refs: Vec<u32>,
}

impl PartialEq for AnalyzedDoc {
    fn eq(&self, other: &Self) -> bool {
        self.language == other.language
            && self.token_count == other.token_count
            && self.locations == other.locations
            && self.terms == other.terms
            && self.ends == other.ends
            && self.positions == other.positions
            && self.key_terms == other.key_terms
            && self.keys == other.keys
            && self.key_ends == other.key_ends
    }
}

impl Eq for AnalyzedDoc {}

impl AnalyzedDoc {
    /// Nombre de termes distincts.
    pub fn term_count(&self) -> usize {
        self.ends.len()
    }

    pub(super) fn term(&self, i: usize) -> &str {
        let start = if i == 0 { 0 } else { self.ends[i - 1] as usize };
        &self.terms[start..self.ends[i] as usize]
    }

    pub(super) fn key(&self, i: usize) -> &str {
        let start = if i == 0 { 0 } else { self.key_ends[i - 1] as usize };
        &self.keys[start..self.key_ends[i] as usize]
    }
}

/// Valeur du cache de mots pour un mot vide ou un token trop long.
const STOPWORD: (u32, u32) = (u32::MAX, u32::MAX);

/// L'analyseur d'un thread : un cache des mots déjà analysés, et de quoi
/// regrouper les positions par terme sans table de hachage par token.
///
/// Toutes les chaînes du cache sont rangées bout à bout ([`StrMap`],
/// jalon 9) : 2,5 fois moins de mémoire qu'avec une `HashMap<Box<str>, _>`
/// par table, et sa taille est mesurée sur les capacités réelles.
#[derive(Debug)]
pub struct Analyzer {
    /// Numéro unique de ce cache (un nouveau à chaque remise à zéro) : l'index
    /// en mémoire y rattache sa correspondance entre les numéros de termes de
    /// l'analyseur et les siens.
    id: u64,
    /// Token brut → (forme, terme) ([`STOPWORD`] : mot vide ou trop long), une
    /// table par langue (le même mot n'a pas la même racine en français et en
    /// anglais). Le terme est rangé avec la forme : pas d'accès de plus.
    words: [StrMap<(u32, u32)>; 2],
    /// Clé sans accents de chaque forme : (début, longueur) dans `unaccented`.
    forms: Vec<(u32, u32)>,
    unaccented: String,
    /// Les termes ; le numéro d'un terme est son numéro d'entrée.
    terms: StrMap<()>,
    /// Pour chaque terme : (numéro du document en cours, rang du terme dans
    /// ce document). Un numéro de document ancien veut dire « pas encore vu
    /// dans ce document » : rien à remettre à zéro entre deux documents.
    term_slot: Vec<(u32, u32)>,
    /// Pour chaque forme : numéro du dernier document où elle a été vue.
    form_seen: Vec<u32>,
    /// Numéro du document en cours (commence à 1 : 0 veut dire « jamais »).
    stamp: u32,
}

impl Default for Analyzer {
    fn default() -> Self {
        static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
        Analyzer {
            id: NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed),
            words: Default::default(),
            forms: Vec::new(),
            unaccented: String::new(),
            terms: StrMap::default(),
            term_slot: Vec::new(),
            form_seen: Vec::new(),
            stamp: 0,
        }
    }
}

impl Analyzer {
    pub fn new() -> Self {
        Self::default()
    }

    /// Mémoire du cache (capacités réservées, comparée à `CACHE_BYTES`).
    fn bytes(&self) -> usize {
        self.words[0].bytes()
            + self.words[1].bytes()
            + self.forms.capacity() * 8
            + self.unaccented.capacity()
            + self.terms.bytes()
            + self.term_slot.capacity() * 8
            + self.form_seen.capacity() * 4
    }

    /// Mémoire du cache, et nombre de formes écrites qu'il contient.
    pub fn cache_stats(&self) -> (usize, usize) {
        (self.bytes(), self.forms.len())
    }

    /// Analyse un document : langue, positions de chaque terme, débuts
    /// d'unité (pages, lignes…).
    ///
    /// Un mot vide ou un token trop long ne produit pas de terme mais occupe
    /// une position, comme à la requête.
    pub fn analyze(&mut self, extracted: &Extracted) -> AnalyzedDoc {
        if self.bytes() > CACHE_BYTES || self.stamp == u32::MAX {
            *self = Analyzer::default();
        }
        self.stamp += 1;
        let stamp = self.stamp;

        let units = extracted.units();
        let language = analysis::detect_language(&units);
        let lang = match language {
            Language::French => 0,
            Language::English => 1,
        };
        let mut doc = AnalyzedDoc {
            language,
            token_count: 0,
            locations: LocationMap::new(extracted.kind, Vec::new()),
            terms: String::new(),
            ends: Vec::new(),
            positions: Vec::new(),
            key_terms: Vec::new(),
            keys: String::new(),
            key_ends: Vec::new(),
            analyzer: self.id,
            term_refs: Vec::new(),
            form_refs: Vec::new(),
        };
        let mut unit_starts = Vec::with_capacity(units.len());
        let mut position: u32 = 0;

        for unit in &units {
            unit_starts.push(position);
            for token in tokenize(unit) {
                let (form, term) = match self.words[lang].get(token.text) {
                    Some(entry) => entry,
                    None => {
                        let entry = analysis::analyze_word(language, token.text)
                            .map_or(STOPWORD, |f| self.add_form(f));
                        self.words[lang].insert_new(token.text, entry);
                        entry
                    }
                };
                if form != STOPWORD.0 {
                    let term = term as usize;
                    let (seen, slot) = self.term_slot[term];
                    let slot = if seen == stamp {
                        slot as usize
                    } else {
                        let slot = doc.positions.len();
                        doc.terms.push_str(self.terms.key(term as u32));
                        doc.ends.push(doc.terms.len() as u32);
                        doc.positions.push(Vec::new());
                        doc.term_refs.push(term as u32);
                        self.term_slot[term] = (stamp, slot as u32);
                        slot
                    };
                    doc.positions[slot].push(position);
                    if self.form_seen[form as usize] != stamp {
                        self.form_seen[form as usize] = stamp;
                        let (start, len) = self.forms[form as usize];
                        doc.key_terms.push(slot as u32);
                        doc.keys
                            .push_str(&self.unaccented[start as usize..(start + len) as usize]);
                        doc.key_ends.push(doc.keys.len() as u32);
                        doc.form_refs.push(form);
                    }
                }
                position = position.saturating_add(1);
            }
        }
        doc.token_count = position;
        doc.locations = LocationMap::new(extracted.kind, unit_starts);
        doc
    }

    /// Enregistre une forme nouvelle ; renvoie son numéro et celui de son terme.
    fn add_form(&mut self, forms: WordForms) -> (u32, u32) {
        let term = match self.terms.position(&forms.term) {
            Some(id) => id,
            None => {
                self.term_slot.push((0, 0));
                self.terms.insert_new(&forms.term, ())
            }
        };
        let start = u32::try_from(self.unaccented.len()).expect("cache de mots trop grand");
        self.unaccented.push_str(&forms.unaccented);
        self.forms.push((start, forms.unaccented.len() as u32));
        self.form_seen.push(0);
        ((self.forms.len() - 1) as u32, term)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::extract::text::from_string;

    fn shape(doc: &AnalyzedDoc) -> Vec<(&str, &[u32])> {
        (0..doc.term_count())
            .map(|i| (doc.term(i), doc.positions[i].as_slice()))
            .collect()
    }

    #[test]
    fn termes_dans_l_ordre_de_premiere_occurrence() {
        let mut analyzer = Analyzer::new();
        let doc = analyzer.analyze(&from_string("Le calcul, encore du Calcul ; calculs.".into()));
        // le(0) calcul(1) encore(2) du(3) calcul(4) calculs(5)
        assert_eq!(
            shape(&doc),
            vec![("calcul", &[1u32, 4, 5][..]), ("encor", &[2][..])]
        );
        assert_eq!(doc.token_count, 6);
        // Trois formes écrites distinctes de « calcul » (Calcul, calcul,
        // calculs) : une clé par forme, toutes rattachées au terme 0.
        assert_eq!(doc.key_terms, vec![0, 1, 0, 0]);
    }

    /// Le cache est un raccourci : un analyseur qui a déjà vu d'autres
    /// documents (dans l'autre langue aussi) donne le même résultat qu'un
    /// analyseur neuf, et aussi après avoir été vidé.
    #[test]
    fn meme_resultat_avec_ou_sans_cache() {
        let texts = [
            "Nous calculons la transformée de Fourier des données.",
            "We compute the Fourier transform of the data, computing again.",
            "Les données diagonalisées ; calculons encore.",
            "",
        ];
        let mut shared = Analyzer::new();
        for _ in 0..2 {
            for text in texts {
                let extracted = from_string(text.into());
                assert_eq!(shared.analyze(&extracted), Analyzer::new().analyze(&extracted));
            }
        }
        shared.stamp = u32::MAX; // remis à zéro à la prochaine analyse
        let extracted = from_string(texts[0].into());
        assert_eq!(shared.analyze(&extracted), Analyzer::new().analyze(&extracted));
        assert_eq!(shared.stamp, 1, "cache vidé");
    }

    /// Le raccourci du lot (`Link` : numéros de l'analyseur → identifiants du
    /// lot) ne change rien au segment écrit : un analyseur neuf par document
    /// (aucun raccourci), un seul analyseur, ou deux analyseurs en alternance
    /// dont l'un est remis à zéro en cours de route (nouveau numéro, mêmes
    /// textes de termes) donnent exactement les mêmes octets.
    #[test]
    fn meme_segment_quels_que_soient_les_analyseurs() {
        use crate::index::{FileStamp, InMemoryIndex};
        use std::path::{Path, PathBuf};
        let texts = [
            "Nous calculons la transformée de Fourier des Données.",
            "We compute the Fourier transform of the data, computing again.",
            "Les données diagonalisées ; calculons encore, calcul CALCUL.",
            "",
            "Théorème de Pythagore : le théorème, encore.",
            "binary search tree; the tree, searching data",
            "Données, donnees, DONNÉES : transformée, transformées.",
        ];
        const RESET_AT: usize = 10;
        let docs: Vec<Extracted> = (0..3)
            .flat_map(|_| texts.iter().map(|t| from_string(t.to_string())))
            .collect();
        type Analyze<'a> = Box<dyn FnMut(usize, &Extracted) -> AnalyzedDoc + 'a>;
        let build = |mut analyze: Analyze| {
            let mut index = InMemoryIndex::new();
            for (i, doc) in docs.iter().enumerate() {
                let path = PathBuf::from(format!("r/d{i:02}.txt"));
                index.add_analyzed(path, FileStamp::default(), analyze(i, doc));
            }
            (
                crate::store::segment::encode(&index, Path::new("r")),
                index.approx_bytes(),
            )
        };
        let fresh = build(Box::new(|_, d| Analyzer::new().analyze(d)));
        let mut one = Analyzer::new();
        let single = build(Box::new(move |_, d| one.analyze(d)));
        let (mut a, mut b) = (Analyzer::new(), Analyzer::new());
        let alternating = build(Box::new(move |i, d| {
            if i == RESET_AT {
                a.stamp = u32::MAX; // remis à zéro à la prochaine analyse
            }
            if i % 2 == 0 { a.analyze(d) } else { b.analyze(d) }
        }));
        assert_eq!(single, fresh);
        assert_eq!(alternating, fresh);
    }
}
