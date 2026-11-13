//! Mots vides français et anglais.
//!
//! Les listes sont volontairement prudentes : un mot qui peut porter du sens
//! dans un cours (« été », « plus », « point »…) n'y figure pas. Les lettres
//! isolées issues des élisions (l', d', qu'…) et des contractions anglaises
//! (it's, don't…) y sont.

use std::sync::OnceLock;

use crate::hash::FxHashMap;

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

/// Le mot est un mot vide français.
pub const FR: u8 = 1;
/// Le mot est un mot vide anglais.
pub const EN: u8 = 2;

/// Mot vide → langues ([`FR`], [`EN`], ou les deux). Une seule table, hachée
/// par FxHash (jalon 9) : la détection de la langue en fait une recherche par
/// token sur les 2 000 premiers de chaque document, et deux `HashSet` à
/// SipHash y coûtaient plus que le découpage en tokens lui-même.
fn table() -> &'static FxHashMap<&'static str, u8> {
    static TABLE: OnceLock<FxHashMap<&'static str, u8>> = OnceLock::new();
    TABLE.get_or_init(|| {
        let mut table = FxHashMap::default();
        for (words, flag) in [(FRENCH, FR), (ENGLISH, EN)] {
            for &word in words {
                *table.entry(word).or_insert(0) |= flag;
            }
        }
        table
    })
}

/// Les langues dont `word` (en minuscules, accents conservés) est un mot vide :
/// 0, [`FR`], [`EN`] ou `FR | EN`.
pub fn flags(word: &str) -> u8 {
    table().get(word).copied().unwrap_or(0)
}

/// Mot vide français ? (`word` en minuscules, accents conservés)
pub fn is_french(word: &str) -> bool {
    flags(word) & FR != 0
}

/// Mot vide anglais ? (`word` en minuscules)
pub fn is_english(word: &str) -> bool {
    flags(word) & EN != 0
}

/// Mot vide dans l'une ou l'autre langue.
///
/// L'index et les requêtes utilisent la même liste combinée : un mot retiré à
/// l'indexation l'est aussi dans la requête, quelle que soit la langue.
pub fn is_stopword(word: &str) -> bool {
    flags(word) != 0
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
        for list in [FRENCH, ENGLISH] {
            let distinct: std::collections::HashSet<&str> = list.iter().copied().collect();
            assert_eq!(distinct.len(), list.len());
        }
        // La table combinée contient chaque mot des deux listes, avec ses langues.
        assert_eq!(flags("le"), FR);
        assert_eq!(flags("the"), EN);
        let both = FRENCH.iter().filter(|w| ENGLISH.contains(w)).count();
        assert_eq!(table().len(), FRENCH.len() + ENGLISH.len() - both);
        for w in FRENCH.iter().filter(|w| ENGLISH.contains(w)) {
            assert_eq!(flags(w), FR | EN, "{w}");
        }
    }

    #[test]
    fn langue_specifique() {
        assert!(is_french("nous") && !is_english("nous"));
        assert!(is_english("which") && !is_french("which"));
    }
}
