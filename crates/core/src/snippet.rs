//! Extraits de résultats, avec les mots trouvés surlignés.
//!
//! L'index ne garde pas le texte des documents, seulement les **positions**
//! des termes (le n-ième token du document). Pour montrer un extrait, on relit
//! donc le fichier avec les mêmes options qu'à l'indexation, puis on le
//! redécoupe exactement comme [`crate::index::InMemoryIndex::add_document`] :
//! unité par unité, chaque token (mot vide compris) prend la position
//! suivante. La position n redevient alors le n-ième token, avec ses octets
//! dans le texte.
//!
//! Le surlignage vient de [`crate::query::highlights`], qui travaille sur les
//! positions de l'index : il est **exactement** celui de la recherche (autres
//! flexions, mots sans accents, termes proches d'une faute de frappe,
//! phrases), sans réanalyser le texte.
//!
//! Deux garde-fous empêchent de surligner le mauvais mot :
//! - la taille et la date du fichier doivent être celles de l'indexation
//!   ([`SnippetError::Changed`]) ;
//! - le document relu doit redonner le même nombre de tokens et les mêmes
//!   débuts d'unités ([`SnippetError::Mismatch`]) : un extracteur qui aurait
//!   changé, ou une page OCR absente du cache, décaleraient les positions.
//!
//! Une image ou une page scannée n'est jamais repassée à Tesseract : l'OCR
//! d'un extrait ne lit que le cache ([`crate::extract::ocr::Ocr::cache_reader`]).

use std::fmt;
use std::ops::Range;

use crate::analysis::tokenizer::tokenize;
use crate::extract::{self, ExtractError, ExtractOptions, Extracted};
use crate::index::{DocId, DocMeta, FileStamp, IndexRead};
use crate::location::{Location, LocationMap};
use crate::query::{SearchError, highlights};

/// Contexte gardé avant le premier mot trouvé, en caractères.
pub const CONTEXT_BEFORE: usize = 60;
/// Longueur visée de l'extrait après le début du premier mot trouvé, en
/// caractères.
pub const CONTEXT_AFTER: usize = 180;

/// Un morceau d'extrait : texte normal ou surligné.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Fragment {
    pub text: String,
    pub highlight: bool,
}

/// Un extrait prêt à afficher. Le texte n'est **pas** échappé : c'est à
/// l'interface de l'afficher comme du texte, jamais comme du HTML.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Snippet {
    /// L'unité (page, ligne…) d'où vient l'extrait.
    pub location: Option<Location>,
    /// Les morceaux, dans l'ordre ; les blancs (sauts de ligne compris) sont
    /// réduits à une espace.
    pub fragments: Vec<Fragment>,
    /// L'unité continue avant l'extrait (à afficher : « … »).
    pub cut_before: bool,
    /// L'unité continue après l'extrait.
    pub cut_after: bool,
}

impl Snippet {
    /// Le texte de l'extrait, sans marques.
    pub fn plain(&self) -> String {
        self.fragments.iter().map(|f| f.text.as_str()).collect()
    }

    /// Les morceaux surlignés.
    pub fn highlighted(&self) -> Vec<&str> {
        self.fragments
            .iter()
            .filter(|f| f.highlight)
            .map(|f| f.text.as_str())
            .collect()
    }
}

#[derive(Debug)]
pub enum SnippetError {
    /// Le fichier a changé (taille ou date) depuis son indexation.
    Changed,
    /// Relu, le document ne donne plus le même découpage qu'à l'indexation.
    Mismatch,
    /// Aucune position à surligner (requête sans mot positif, `-brouillon`).
    NoMatch,
    /// Relecture impossible (fichier disparu, verrouillé, OCR absent du cache…).
    Extract(ExtractError),
}

impl fmt::Display for SnippetError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            SnippetError::Changed => write!(f, "fichier modifié depuis son indexation"),
            SnippetError::Mismatch => write!(f, "le fichier relu ne correspond plus à l'index"),
            SnippetError::NoMatch => write!(f, "aucun mot à montrer"),
            SnippetError::Extract(e) => write!(f, "{e}"),
        }
    }
}

impl std::error::Error for SnippetError {}

/// Un document relu et redécoupé comme à l'indexation.
#[derive(Debug)]
pub struct Tokenized {
    text: String,
    /// `tokens[p]` : les octets, dans `text`, du token de position `p`.
    tokens: Vec<Range<usize>>,
    /// Les unités (pages, lignes…), en octets de `text`.
    units: Vec<Range<usize>>,
    /// Position du premier token de chaque unité.
    locations: LocationMap,
}

impl Tokenized {
    pub fn new(extracted: Extracted) -> Self {
        let units = extracted.unit_ranges();
        let mut tokens = Vec::new();
        let mut starts = Vec::with_capacity(units.len());
        for unit in &units {
            starts.push(u32::try_from(tokens.len()).unwrap_or(u32::MAX));
            for token in tokenize(&extracted.text[unit.clone()]) {
                tokens.push(unit.start + token.start..unit.start + token.end);
            }
        }
        Tokenized {
            locations: LocationMap::new(extracted.kind, starts),
            text: extracted.text,
            tokens,
            units,
        }
    }

    /// Nombre de tokens, c'est-à-dire de positions.
    pub fn token_count(&self) -> usize {
        self.tokens.len()
    }

    /// Taille du texte relu, en octets (pour borner un cache).
    pub fn text_len(&self) -> usize {
        self.text.len()
    }

    /// Vrai si ce découpage est celui que l'index a enregistré pour `meta`.
    pub fn matches(&self, meta: &DocMeta) -> bool {
        self.tokens.len() as u64 == u64::from(meta.token_count)
            && self.locations.kind() == meta.locations.kind()
            && self.locations.starts() == meta.locations.starts()
    }

    /// L'extrait autour du premier intervalle de `ranges` (positions incluses,
    /// triées), avec tous les intervalles visibles surlignés. `None` si
    /// `ranges` est vide ou hors du document.
    pub fn snippet(&self, ranges: &[(u32, u32)]) -> Option<Snippet> {
        let &(anchor, _) = ranges.first()?;
        let anchor_token = self.tokens.get(anchor as usize)?.clone();
        let unit_index = self
            .locations
            .starts()
            .partition_point(|&s| s <= anchor)
            .checked_sub(1)?;
        let unit = self.units.get(unit_index)?.clone();

        // Fenêtre en caractères autour du début du premier mot, dans l'unité.
        let before = &self.text[unit.start..anchor_token.start];
        let start = before
            .char_indices()
            .rev()
            .nth(CONTEXT_BEFORE.saturating_sub(1))
            .map_or(unit.start, |(i, _)| unit.start + i);
        let after = &self.text[anchor_token.start..unit.end];
        let end = after
            .char_indices()
            .nth(CONTEXT_AFTER)
            .map_or(unit.end, |(i, _)| anchor_token.start + i)
            // Au moins le premier mot en entier.
            .max(anchor_token.end);

        // Ne pas couper de mot : on recale sur les tokens entiers.
        let unit_tokens = self.unit_tokens(unit_index);
        let start = if start == unit.start {
            start
        } else {
            unit_tokens
                .iter()
                .find(|t| t.start >= start)
                .map_or(anchor_token.start, |t| t.start)
        };
        let end = if end == unit.end {
            end
        } else {
            unit_tokens
                .iter()
                .rev()
                .find(|t| t.end <= end)
                .map_or(anchor_token.end, |t| t.end)
                .max(anchor_token.end)
        };

        let mut fragments = Vec::new();
        let mut cursor = start;
        for &(first, last) in ranges {
            let (Some(a), Some(b)) = (
                self.tokens.get(first as usize),
                self.tokens.get(last as usize).or(self.tokens.last()),
            ) else {
                continue;
            };
            let (h_start, h_end) = (a.start.max(cursor), b.end.min(end));
            if h_start >= h_end {
                continue;
            }
            push(&mut fragments, &self.text[cursor..h_start], false);
            push(&mut fragments, &self.text[h_start..h_end], true);
            cursor = h_end;
        }
        push(&mut fragments, &self.text[cursor..end], false);
        trim_edges(&mut fragments);

        Some(Snippet {
            location: self.locations.locate(anchor),
            fragments,
            cut_before: !self.text[unit.start..start].trim().is_empty(),
            cut_after: !self.text[end..unit.end].trim().is_empty(),
        })
    }

    /// Les tokens de l'unité `unit`.
    fn unit_tokens(&self, unit: usize) -> &[Range<usize>] {
        let starts = self.locations.starts();
        let first = starts[unit] as usize;
        let last = starts.get(unit + 1).map_or(self.tokens.len(), |&s| s as usize);
        &self.tokens[first.min(self.tokens.len())..last.min(self.tokens.len())]
    }
}

/// Ajoute un morceau, blancs réduits à une espace ; fusionne avec le
/// précédent s'il est du même genre.
fn push(fragments: &mut Vec<Fragment>, text: &str, highlight: bool) {
    if text.is_empty() {
        return;
    }
    let mut collapsed = String::with_capacity(text.len());
    let mut in_space = false;
    for c in text.chars() {
        if c.is_whitespace() || c.is_control() {
            if !in_space {
                collapsed.push(' ');
            }
            in_space = true;
        } else {
            collapsed.push(c);
            in_space = false;
        }
    }
    match fragments.last_mut() {
        Some(last) if last.highlight == highlight => last.text.push_str(&collapsed),
        _ => fragments.push(Fragment {
            text: collapsed,
            highlight,
        }),
    }
}

/// Retire les blancs au début et à la fin de l'extrait.
fn trim_edges(fragments: &mut Vec<Fragment>) {
    if let Some(first) = fragments.first_mut() {
        first.text = first.text.trim_start().to_string();
    }
    if let Some(last) = fragments.last_mut() {
        last.text = last.text.trim_end().to_string();
    }
    fragments.retain(|f| !f.text.is_empty());
}

/// Relit le document `meta` comme à l'indexation, et vérifie qu'il n'a pas
/// changé depuis.
///
/// `options` doit être celles de l'indexation (taille maximale, OCR) ; pour
/// l'OCR, passer un [`crate::extract::ocr::Ocr::cache_reader`].
pub fn load(meta: &DocMeta, options: &ExtractOptions<'_>) -> Result<Tokenized, SnippetError> {
    let current = std::fs::metadata(&meta.path).map_err(|e| SnippetError::Extract(ExtractError::Io(e)))?;
    if FileStamp::from_metadata(&current) != meta.stamp {
        return Err(SnippetError::Changed);
    }
    let extracted = extract::extract_file(&meta.path, options).map_err(SnippetError::Extract)?;
    let doc = Tokenized::new(extracted);
    if !doc.matches(meta) {
        return Err(SnippetError::Mismatch);
    }
    Ok(doc)
}

/// Les extraits de plusieurs résultats d'une même requête, dans l'ordre de
/// `docs`. La requête n'est résolue qu'une fois.
pub fn snippets(
    index: &impl IndexRead,
    input: &str,
    docs: &[DocId],
    options: &ExtractOptions<'_>,
) -> Result<Vec<Result<Snippet, SnippetError>>, SearchError> {
    let ranges = sorted_highlights(index, input, docs)?;
    Ok(docs
        .iter()
        .zip(ranges)
        .map(|(&doc, ranges)| {
            if ranges.is_empty() {
                return Err(SnippetError::NoMatch);
            }
            let doc = load(index.doc(doc), options)?;
            doc.snippet(&ranges).ok_or(SnippetError::NoMatch)
        })
        .collect())
}

/// [`highlights`] pour des documents dans un ordre quelconque (celui des
/// résultats) : elle les veut triés.
pub fn sorted_highlights(
    index: &impl IndexRead,
    input: &str,
    docs: &[DocId],
) -> Result<Vec<Vec<(u32, u32)>>, SearchError> {
    let mut order: Vec<usize> = (0..docs.len()).collect();
    order.sort_by_key(|&i| docs[i]);
    order.dedup_by_key(|i| docs[*i]);
    let sorted: Vec<DocId> = order.iter().map(|&i| docs[i]).collect();
    let found = highlights(index, input, &sorted)?;
    Ok(docs
        .iter()
        .map(|doc| {
            sorted
                .binary_search(doc)
                .map_or_else(|_| Vec::new(), |i| found[i].clone())
        })
        .collect())
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use super::*;
    use crate::extract::text::from_string;
    use crate::index::InMemoryIndex;
    use crate::query::search;

    /// Indexe des textes en mémoire et renvoie l'extrait du premier résultat.
    fn first_snippet(texts: &[&str], query: &str) -> Option<Snippet> {
        let mut index = InMemoryIndex::default();
        for (i, text) in texts.iter().enumerate() {
            index.add_document(
                PathBuf::from(format!("doc{i}.txt")),
                FileStamp::default(),
                &from_string(text.to_string()),
            );
        }
        let hit = search(&index, query).unwrap().hits.into_iter().next()?;
        let ranges = sorted_highlights(&index, query, &[hit.doc]).unwrap().remove(0);
        let doc = Tokenized::new(from_string(texts[hit.doc as usize].to_string()));
        assert!(
            doc.matches(index.doc(hit.doc)),
            "même découpage qu'à l'indexation"
        );
        doc.snippet(&ranges)
    }

    #[test]
    fn mot_trouve_et_autres_flexions() {
        let s = first_snippet(
            &["Les transformées de Fourier. Une transformation rapide."],
            "transformée",
        )
        .unwrap();
        assert_eq!(s.highlighted(), vec!["transformées", "transformation"]);
        assert_eq!(
            s.plain(),
            "Les transformées de Fourier. Une transformation rapide."
        );
        assert_eq!(s.location, Some(Location::Line(1)));
        assert!(!s.cut_before && !s.cut_after);
    }

    #[test]
    fn sans_accents_et_faute_de_frappe() {
        let s = first_snippet(&["La théorie des graphes"], "theorie").unwrap();
        assert_eq!(s.highlighted(), vec!["théorie"]);
        let s = first_snippet(&["La transformée de Fourier discrète"], "fourrier").unwrap();
        assert_eq!(s.highlighted(), vec!["Fourier"]);
    }

    #[test]
    fn phrase_avec_mot_vide_surlignee_en_entier() {
        let s = first_snippet(
            &["Rappel : le théorème de Pythagore, puis le théorème de Thalès."],
            "\"théorème de pythagore\"",
        )
        .unwrap();
        assert_eq!(s.highlighted(), vec!["théorème de Pythagore"]);
    }

    #[test]
    fn negation_jamais_surlignee() {
        let s = first_snippet(&["intégrale et brouillon"], "intégrale -brouillon");
        assert!(s.is_none(), "le document contient le mot exclu : pas de résultat");
        let s = first_snippet(&["intégrale double", "brouillon"], "intégrale -brouillon").unwrap();
        assert_eq!(s.highlighted(), vec!["intégrale"]);
        assert!(first_snippet(&["brouillon", "autre"], "-brouillon").is_none());
    }

    #[test]
    fn fenetre_dans_la_bonne_ligne_sans_couper_de_mot() {
        let long = "mot ".repeat(100);
        let text = format!("première ligne\n{long}cible {long}\ndernière ligne");
        let s = first_snippet(&[&text], "cible").unwrap();
        assert_eq!(s.location, Some(Location::Line(2)));
        assert!(s.cut_before && s.cut_after);
        assert_eq!(s.highlighted(), vec!["cible"]);
        let plain = s.plain();
        assert!(plain.starts_with("mot ") && plain.ends_with(" mot"), "{plain}");
        assert!(plain.chars().count() <= CONTEXT_BEFORE + CONTEXT_AFTER + 5);
        assert!(!plain.contains("ligne"));
    }

    #[test]
    fn crlf_et_blancs_reduits() {
        let mut index = InMemoryIndex::default();
        let text = "a\r\n\tsuite   du  cours\r\nfin".to_string();
        index.add_document(
            PathBuf::from("x.txt"),
            FileStamp::default(),
            &from_string(text.clone()),
        );
        let ranges = sorted_highlights(&index, "cours", &[0]).unwrap().remove(0);
        let s = Tokenized::new(from_string(text)).snippet(&ranges).unwrap();
        assert_eq!(s.plain(), "suite du cours");
        assert_eq!(s.location, Some(Location::Line(2)));
    }

    #[test]
    fn positions_hors_document_sans_panique() {
        let doc = Tokenized::new(from_string("deux mots".to_string()));
        assert!(doc.snippet(&[]).is_none());
        assert!(doc.snippet(&[(7, 9)]).is_none());
        // Un intervalle qui déborde est tronqué, pas une panique.
        let s = doc.snippet(&[(1, 40)]).unwrap();
        assert_eq!(s.highlighted(), vec!["mots"]);
    }

    #[test]
    fn plusieurs_resultats_dans_l_ordre_demande() {
        let mut index = InMemoryIndex::default();
        index.add_document(
            PathBuf::from("a.txt"),
            FileStamp::default(),
            &from_string("graphe".into()),
        );
        index.add_document(
            PathBuf::from("b.txt"),
            FileStamp::default(),
            &from_string("autre chose".into()),
        );
        index.add_document(
            PathBuf::from("c.txt"),
            FileStamp::default(),
            &from_string("un graphe orienté".into()),
        );
        let ranges = sorted_highlights(&index, "graphe", &[2, 1, 0, 2]).unwrap();
        assert_eq!(ranges, vec![vec![(1, 1)], vec![], vec![(0, 0)], vec![(1, 1)]]);
    }
}
