//! Analyse du texte : du texte brut aux termes indexés.
//!
//! Pipeline appliqué à chaque token, à l'indexation comme à la requête :
//! découpage → minuscules → mots vides → racinisation → suppression des accents.
//!
//! La langue (donc le raciniseur) est choisie **par document**, en comptant
//! les mots vides propres à chaque langue. Une requête n'a pas assez de mots
//! pour qu'on devine sa langue : chaque mot y est donc racinisé dans les deux
//! langues, et l'on cherche l'une ou l'autre racine.

pub mod normalize;
pub mod stem;
pub mod stopwords;
pub mod tokenizer;

use tokenizer::tokenize;

/// Les tokens plus longs (hash, base64, URL encodée…) ne sont pas indexés.
/// Ils occupent tout de même une position.
pub const MAX_TOKEN_CHARS: usize = 64;

/// Nombre de tokens examinés pour deviner la langue d'un document.
const DETECTION_SAMPLE: usize = 2000;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Language {
    French,
    English,
}

impl Language {
    pub fn code(self) -> &'static str {
        match self {
            Language::French => "fr",
            Language::English => "en",
        }
    }
}

/// Racinise `word` (déjà en minuscules) dans la langue donnée.
pub fn stem(language: Language, word: &str) -> String {
    match language {
        Language::French => stem::french::stem(word),
        Language::English => stem::english::stem(word),
    }
}

/// Devine la langue d'un texte d'après ses mots vides. Le français l'emporte
/// en cas d'égalité, y compris pour un texte sans mot vide (du code, souvent).
pub fn detect_language(units: &[&str]) -> Language {
    let (mut french, mut english) = (0usize, 0usize);
    let tokens = units.iter().flat_map(|u| tokenize(u)).take(DETECTION_SAMPLE);
    for token in tokens {
        let word = normalize::lowercase(token.text);
        match (stopwords::is_french(&word), stopwords::is_english(&word)) {
            (true, false) => french += 1,
            (false, true) => english += 1,
            _ => {}
        }
    }
    if english > french {
        Language::English
    } else {
        Language::French
    }
}

/// Un token indexé.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IndexedToken {
    /// Le terme indexé : racine, sans accents (`transformée` → `transform`).
    pub term: String,
    /// Clé « sans accents » : la racine de la forme sans accents
    /// (`données` → `donnees` → `donne`).
    ///
    /// On racinise *avant* de retirer les accents (le raciniseur français en a
    /// besoin), donc une requête tapée sans accents ne donne pas toujours la
    /// même racine : `donnee` → `donne`, alors que `données` → `don`. L'index
    /// garde donc aussi la correspondance clé sans accents → terme ; la requête
    /// calcule la même clé et s'y retrouve, quelle que soit la flexion.
    pub unaccented: String,
    pub position: u32,
}

/// Un document analysé, prêt à entrer dans l'index.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AnalyzedDocument {
    pub language: Language,
    /// Les tokens indexés, dans l'ordre du texte. Les mots vides et les tokens
    /// trop longs consomment une position mais ne produisent pas de terme.
    pub tokens: Vec<IndexedToken>,
    /// Nombre total de positions (tokens) du document.
    pub token_count: u32,
    /// Pour chaque unité (page ou ligne), la position de son premier token.
    pub unit_starts: Vec<u32>,
}

/// Analyse un document découpé en unités (pages ou lignes).
pub fn analyze_document(units: &[&str]) -> AnalyzedDocument {
    let language = detect_language(units);
    let mut tokens = Vec::new();
    let mut unit_starts = Vec::with_capacity(units.len());
    let mut position: u32 = 0;
    for unit in units {
        unit_starts.push(position);
        for token in tokenize(unit) {
            let word = normalize::lowercase(token.text);
            if let Some(term) = index_term(language, &word) {
                tokens.push(IndexedToken {
                    term,
                    unaccented: unaccented_key(language, &word),
                    position,
                });
            }
            position = position.saturating_add(1);
        }
    }
    AnalyzedDocument {
        language,
        tokens,
        token_count: position,
        unit_starts,
    }
}

/// Le terme indexé pour un mot en minuscules, ou `None` s'il est ignoré.
fn index_term(language: Language, word: &str) -> Option<String> {
    if word.chars().count() > MAX_TOKEN_CHARS || stopwords::is_stopword(word) {
        return None;
    }
    Some(normalize::fold_accents(&stem(language, word)))
}

/// La racine de la forme sans accents (voir [`IndexedToken::unaccented`]).
fn unaccented_key(language: Language, word: &str) -> String {
    stem(language, &normalize::fold_accents(word))
}

/// Un token de requête analysé.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct QueryToken {
    /// Racines candidates (française, anglaise), sans doublon.
    pub stems: Vec<String>,
    /// Clés sans accents (française, anglaise), sans doublon : à chercher dans
    /// la table des clés sans accents de l'index.
    pub unaccented: Vec<String>,
}

/// Analyse un mot de requête.
///
/// Un mot de requête peut contenir plusieurs tokens (`calcul-différentiel`) :
/// on renvoie un [`QueryToken`] par token retenu. Un mot vide ne donne rien.
pub fn analyze_query_word(raw: &str) -> Vec<QueryToken> {
    tokenize(raw)
        .filter_map(|token| {
            let word = normalize::lowercase(token.text);
            let french = index_term(Language::French, &word)?;
            let english = index_term(Language::English, &word)?;
            let mut stems = vec![french];
            if stems[0] != english {
                stems.push(english);
            }
            let mut unaccented = vec![unaccented_key(Language::French, &word)];
            let english = unaccented_key(Language::English, &word);
            if unaccented[0] != english {
                unaccented.push(english);
            }
            Some(QueryToken { stems, unaccented })
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn detecte_la_langue() {
        assert_eq!(
            detect_language(&["Nous calculons la moyenne des notes."]),
            Language::French
        );
        assert_eq!(
            detect_language(&["We compute the average of the grades."]),
            Language::English
        );
        assert_eq!(detect_language(&["fn main() {}"]), Language::French);
    }

    #[test]
    fn positions_et_mots_vides() {
        let doc = analyze_document(&["Le théorème de Pythagore"]);
        assert_eq!(doc.language, Language::French);
        // « le » (0) et « de » (2) consomment une position sans être indexés
        let terms: Vec<_> = doc.tokens.iter().map(|t| (t.term.as_str(), t.position)).collect();
        assert_eq!(terms, vec![("theorem", 1), ("pythagor", 3)]);
        assert_eq!(doc.tokens[0].unaccented, "theorem");
        assert_eq!(doc.token_count, 4);
    }

    #[test]
    fn debut_des_unites() {
        let doc = analyze_document(&["un deux", "", "trois"]);
        assert_eq!(doc.unit_starts, vec![0, 2, 2]);
        assert_eq!(doc.token_count, 3);
    }

    #[test]
    fn calculer_trouve_calcul() {
        let doc = analyze_document(&["Le calcul différentiel"]);
        let query = analyze_query_word("calculer");
        assert!(
            query[0]
                .stems
                .iter()
                .any(|q| doc.tokens.iter().any(|t| &t.term == q))
        );
    }

    #[test]
    fn requete_mot_vide_et_mot_compose() {
        assert!(analyze_query_word("le").is_empty());
        let eleve = &analyze_query_word("Élève")[0];
        assert_eq!(eleve.stems[0], "elev");
        assert_eq!(eleve.unaccented, vec!["elev"]);
        assert_eq!(analyze_query_word("calcul-différentiel").len(), 2);
    }

    #[test]
    fn token_trop_long_ignore() {
        let long = "a".repeat(MAX_TOKEN_CHARS + 1);
        let doc = analyze_document(&[&format!("{long} fin")]);
        assert_eq!(doc.tokens.len(), 1);
        assert_eq!(doc.tokens[0].position, 1);
    }
}
