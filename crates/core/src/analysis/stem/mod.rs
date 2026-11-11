//! Racinisation (stemming) française et anglaise, écrite de zéro.
//!
//! Les deux algorithmes sont des traductions fidèles des définitions Snowball
//! officielles (`algorithms/french.sbl` et `algorithms/english.sbl` du dépôt
//! snowballstem/snowball). Ils sont validés mot pour mot contre les listes de
//! référence publiées par le projet (`tests/fixtures/stem/`).
//!
//! # Vocabulaire Snowball utilisé dans les commentaires
//!
//! - **R1** : la zone après la première consonne qui suit une voyelle.
//! - **R2** : la même règle appliquée à l'intérieur de R1.
//! - **RV** (français) : zone définie par des règles propres aux voyelles.
//! - Un suffixe est « dans R1 » si son début est à une position `>= p1`.
//!
//! Les mots sont manipulés en `Vec<char>` : on indexe des caractères, jamais
//! des octets. Une découpe au milieu d'un caractère UTF-8 est donc impossible.
//!
//! # Licence des algorithmes
//!
//! `french.rs` et `english.rs` sont des traductions en Rust des définitions
//! Snowball, distribuées sous licence BSD à 3 clauses :
//!
//! > Copyright (c) 2001, Dr Martin Porter
//! > Copyright (c) 2004,2005, Richard Boulton
//! > All rights reserved.
//!
//! Le texte complet de la licence est dans `tests/fixtures/stem/COPYING`.

pub mod english;
pub mod french;

/// Si `s[..end]` se termine par `suffix`, sans descendre sous `limit`,
/// renvoie la position de début du suffixe.
fn suffix_start(s: &[char], end: usize, limit: usize, suffix: &str) -> Option<usize> {
    let n = suffix.chars().count();
    if end < limit + n {
        return None;
    }
    let start = end - n;
    s[start..end].iter().copied().eq(suffix.chars()).then_some(start)
}

/// Le plus long des `candidates` qui termine `s[..end]` (sans descendre sous
/// `limit`), avec sa position de début. C'est la sémantique de `substring` +
/// `among` en Snowball : on prend le plus long, sans repli sur un plus court
/// si la règle associée échoue ensuite.
fn longest_suffix<'a>(
    s: &[char],
    end: usize,
    limit: usize,
    candidates: &[&'a str],
) -> Option<(&'a str, usize)> {
    candidates
        .iter()
        .filter_map(|&c| suffix_start(s, end, limit, c).map(|start| (c, start)))
        .min_by_key(|&(_, start)| start)
}

/// Remplace `s[bra..ket]` par `with`.
fn replace(s: &mut Vec<char>, bra: usize, ket: usize, with: &str) {
    s.splice(bra..ket, with.chars());
}

/// Index juste après la première occurrence, à partir de `from`, d'un caractère
/// vérifiant `pred` (`gopast` en Snowball).
fn gopast(s: &[char], from: usize, pred: impl Fn(char) -> bool) -> Option<usize> {
    s.get(from..)?.iter().position(|&c| pred(c)).map(|i| from + i + 1)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn chars(s: &str) -> Vec<char> {
        s.chars().collect()
    }

    #[test]
    fn suffixes() {
        let w = chars("nationales");
        assert_eq!(suffix_start(&w, w.len(), 0, "ales"), Some(6));
        assert_eq!(suffix_start(&w, w.len(), 7, "ales"), None); // sous la limite
        assert_eq!(
            longest_suffix(&w, w.len(), 0, &["s", "es", "ales", "x"]),
            Some(("ales", 6))
        );
        assert_eq!(longest_suffix(&w, w.len(), 0, &["x"]), None);
    }

    #[test]
    fn gopast_trouve_apres() {
        let w = chars("strong");
        assert_eq!(gopast(&w, 0, |c| c == 'o'), Some(4));
        assert_eq!(gopast(&w, 4, |c| c == 'o'), None);
        assert_eq!(gopast(&w, 99, |c| c == 'o'), None);
    }
}
