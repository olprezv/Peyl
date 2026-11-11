//! Mots vides français et anglais.
//!
//! Les listes sont volontairement prudentes : un mot qui peut porter du sens
//! dans un cours (« été », « plus », « point »…) n'y figure pas. Les lettres
//! isolées issues des élisions (l', d', qu'…) et des contractions anglaises
//! (it's, don't…) y sont.

use std::collections::HashSet;
use std::sync::OnceLock;

const FRENCH: &[&str] = &[
    "a", "à", "ai", "au", "aux", "avec", "c", "ça", "car", "ce", "ceci", "cela", "celle", "celles", "celui",
    "ces", "cet", "cette", "ceux", "chez", "d", "dans", "de", "des", "donc", "dont", "du", "elle", "elles",
    "en", "est", "et", "étaient", "était", "être", "eu", "eux", "il", "ils", "j", "je", "l", "la", "le",
    "les", "leur", "leurs", "lui", "m", "ma", "mais", "me", "même", "mes", "moi", "mon", "n", "ne", "ni",
    "nos", "notre", "nous", "on", "ont", "ou", "où", "par", "pas", "pour", "qu", "que", "quel", "quelle",
    "quelles", "quels", "qui", "s", "sa", "sans", "se", "ses", "si", "son", "sont", "sous", "sur", "t", "ta",
    "te", "tes", "toi", "ton", "tu", "un", "une", "vers", "vos", "votre", "vous", "y",
];

const ENGLISH: &[&str] = &[
    "a", "an", "and", "are", "as", "at", "be", "been", "but", "by", "d", "did", "do", "does", "for", "from",
    "had", "has", "have", "he", "her", "him", "his", "i", "if", "in", "into", "is", "it", "its", "ll", "m",
    "me", "my", "of", "on", "or", "our", "re", "s", "she", "so", "t", "than", "that", "the", "their", "them",
    "then", "there", "these", "they", "this", "those", "to", "ve", "was", "we", "were", "what", "when",
    "where", "which", "who", "whom", "will", "with", "would", "you", "your",
];

fn set(
    cell: &'static OnceLock<HashSet<&'static str>>,
    words: &'static [&'static str],
) -> &'static HashSet<&'static str> {
    cell.get_or_init(|| words.iter().copied().collect())
}

static FRENCH_SET: OnceLock<HashSet<&'static str>> = OnceLock::new();
static ENGLISH_SET: OnceLock<HashSet<&'static str>> = OnceLock::new();

/// Mot vide français ? (`word` en minuscules, accents conservés)
pub fn is_french(word: &str) -> bool {
    set(&FRENCH_SET, FRENCH).contains(word)
}

/// Mot vide anglais ? (`word` en minuscules)
pub fn is_english(word: &str) -> bool {
    set(&ENGLISH_SET, ENGLISH).contains(word)
}

/// Mot vide dans l'une ou l'autre langue.
///
/// L'index et les requêtes utilisent la même liste combinée : un mot retiré à
/// l'indexation l'est aussi dans la requête, quelle que soit la langue.
pub fn is_stopword(word: &str) -> bool {
    is_french(word) || is_english(word)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reconnait_les_mots_vides() {
        assert!(is_stopword("le"));
        assert!(is_stopword("à"));
        assert!(is_stopword("the"));
        assert!(is_stopword("qu"));
        assert!(!is_stopword("théorème"));
        assert!(!is_stopword("été")); // ambigu : saison
        assert!(!is_stopword("Le")); // l'entrée doit déjà être en minuscules
    }

    #[test]
    fn listes_sans_doublon() {
        assert_eq!(set(&FRENCH_SET, FRENCH).len(), FRENCH.len());
        assert_eq!(set(&ENGLISH_SET, ENGLISH).len(), ENGLISH.len());
    }

    #[test]
    fn langue_specifique() {
        assert!(is_french("nous") && !is_english("nous"));
        assert!(is_english("which") && !is_french("which"));
    }
}
