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
    // Un seul tampon pour les minuscules, une seule recherche par token (jalon 9).
    let mut word = String::new();
    for token in tokens {
        normalize::lowercase_into(token.text, &mut word);
        match stopwords::flags(&word) {
            stopwords::FR => french += 1,
            stopwords::EN => english += 1,
            _ => {}
        }
    }
    if english > french {
        Language::English
    } else {
        Language::French
    }
}

/// Ce qu'un mot du texte devient dans l'index.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WordForms {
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
}

/// Analyse un token brut du texte (tel que découpé par le tokenizer).
///
/// Renvoie `None` pour un mot vide ou un token trop long : il occupe quand même
/// une position, c'est à l'appelant de la compter.
///
/// L'analyseur d'un thread ([`crate::index::Analyzer`]) appelle cette fonction
/// une seule fois par forme écrite distincte (il garde un cache) : la
/// racinisation, l'étape la plus coûteuse, n'est pas répétée pour chaque
/// occurrence.
pub fn analyze_word(language: Language, raw: &str) -> Option<WordForms> {
    let word = normalize::lowercase(raw);
    let term = index_term(language, &word)?;
    Some(WordForms {
        term,
        unaccented: unaccented_key(language, &word),
    })
}

/// Le terme indexé pour un mot en minuscules, ou `None` s'il est ignoré.
fn index_term(language: Language, word: &str) -> Option<String> {
    if word.chars().count() > MAX_TOKEN_CHARS || stopwords::is_stopword(word) {
        return None;
    }
    Some(normalize::fold_accents(&stem(language, word)))
}

/// La racine de la forme sans accents (voir [`WordForms::unaccented`]).
fn unaccented_key(language: Language, word: &str) -> String {
    stem(language, &normalize::fold_accents(word))
}

/// Un token de requête analysé.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct QueryToken {
    /// Le mot tapé, en minuscules et sans accents (`Fourrier` → `fourrier`).
    /// Sa longueur fixe la distance tolérée par la recherche approchée.
    pub word: String,
    /// Racines candidates (française, anglaise), sans doublon.
    pub stems: Vec<String>,
    /// Clés sans accents (française, anglaise), sans doublon : à chercher dans
    /// la table des clés sans accents de l'index.
    pub unaccented: Vec<String>,
}

/// Analyse un token brut de requête ; `None` pour un mot vide ou trop long.
fn query_token(raw: &str) -> Option<QueryToken> {
    let word = normalize::lowercase(raw);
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
    Some(QueryToken {
        word: normalize::fold_accents(&word),
        stems,
        unaccented,
    })
}

/// Analyse un mot de requête.
///
/// Un mot de requête peut contenir plusieurs tokens (`calcul-différentiel`) :
/// on renvoie un [`QueryToken`] par token retenu. Un mot vide ne donne rien.
pub fn analyze_query_word(raw: &str) -> Vec<QueryToken> {
    tokenize(raw)
        .filter_map(|token| query_token(token.text))
        .collect()
}

/// Analyse une phrase de requête (`"théorème de Pythagore"`).
///
/// Chaque token retenu est accompagné de son **écart** avec le premier token
/// retenu. Les mots vides et les tokens trop longs sont retirés mais comptent
/// dans les écarts, exactement comme à l'indexation, où ils consomment une
/// position : `théorème` → 0, `de` (retiré), `pythagore` → 2. Les mots vides
/// du début et de la fin n'imposent donc rien.
pub fn analyze_query_phrase(raw: &str) -> Vec<(u32, QueryToken)> {
    let mut out = Vec::new();
    let mut first: Option<u32> = None;
    for (position, token) in (0u32..).zip(tokenize(raw)) {
        if let Some(t) = query_token(token.text) {
            let start = *first.get_or_insert(position);
            out.push((position - start, t));
        }
    }
    out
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
    fn formes_d_un_mot() {
        let forms = analyze_word(Language::French, "Théorème").unwrap();
        assert_eq!(forms.term, "theorem");
        assert_eq!(forms.unaccented, "theorem");
        let forms = analyze_word(Language::French, "données").unwrap();
        assert_eq!((forms.term.as_str(), forms.unaccented.as_str()), ("don", "donne"));
    }

    #[test]
    fn mots_ignores() {
        assert_eq!(analyze_word(Language::French, "Le"), None);
        assert_eq!(analyze_word(Language::English, "the"), None);
        let long = "a".repeat(MAX_TOKEN_CHARS + 1);
        assert_eq!(analyze_word(Language::French, &long), None);
    }

    #[test]
    fn calculer_trouve_calcul() {
        let indexed = analyze_word(Language::French, "calcul").unwrap().term;
        let query = analyze_query_word("calculer");
        assert!(query[0].stems.contains(&indexed));
    }

    #[test]
    fn requete_mot_vide_et_mot_compose() {
        assert!(analyze_query_word("le").is_empty());
        let eleve = &analyze_query_word("Élève")[0];
        assert_eq!(eleve.stems[0], "elev");
        assert_eq!(eleve.unaccented, vec!["elev"]);
        assert_eq!(analyze_query_word("calcul-différentiel").len(), 2);
        assert_eq!(analyze_query_word("Fourrier")[0].word, "fourrier");
    }

    #[test]
    fn phrase_garde_les_ecarts() {
        let phrase = analyze_query_phrase("le théorème de Pythagore et");
        let shape: Vec<(u32, &str)> = phrase.iter().map(|(o, t)| (*o, t.stems[0].as_str())).collect();
        assert_eq!(shape, vec![(0, "theorem"), (2, "pythagor")]);
        assert!(analyze_query_phrase("de la").is_empty());
        // « l'algorithme » : « l » est un mot vide qui occupe une position.
        let phrase = analyze_query_phrase("tri l'algorithme");
        assert_eq!(phrase.iter().map(|(o, _)| *o).collect::<Vec<_>>(), vec![0, 2]);
    }
}
