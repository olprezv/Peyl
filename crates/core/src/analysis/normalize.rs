//! Normalisation des tokens : minuscules, recomposition des accents, puis
//! suppression des accents (appliquée après la racinisation).

use super::tokenizer::is_combining_mark;

/// Met en minuscules et recompose les accents décomposés.
///
/// « E » + accent aigu combinant devient « é ». On recompose parce que les
/// raciniseurs travaillent sur des lettres accentuées précomposées.
pub fn lowercase(token: &str) -> String {
    let mut out = String::with_capacity(token.len());
    lowercase_into(token, &mut out);
    out
}

/// Comme [`lowercase`], dans `out` (vidé d'abord) : sans allocation quand le
/// tampon est réutilisé (jalon 9). Un token ASCII (le cas le plus courant) est
/// converti octet par octet ; il ne peut pas contenir de marque combinante.
pub fn lowercase_into(token: &str, out: &mut String) {
    out.clear();
    if token.is_ascii() {
        out.extend(token.bytes().map(|b| char::from(b.to_ascii_lowercase())));
        return;
    }
    for c in token.chars().flat_map(char::to_lowercase) {
        if is_combining_mark(c)
            && let Some(prev) = out.pop()
        {
            match compose(prev, c) {
                Some(composed) => out.push(composed),
                None => {
                    out.push(prev);
                    out.push(c);
                }
            }
            continue;
        }
        out.push(c);
    }
}

/// Compose une lettre de base minuscule et une marque combinante.
/// Seules les combinaisons utiles au français et aux langues voisines sont gérées.
fn compose(base: char, mark: char) -> Option<char> {
    let c = match (base, mark) {
        // accent grave
        ('a', '\u{300}') => 'à',
        ('e', '\u{300}') => 'è',
        ('i', '\u{300}') => 'ì',
        ('o', '\u{300}') => 'ò',
        ('u', '\u{300}') => 'ù',
        // accent aigu
        ('a', '\u{301}') => 'á',
        ('e', '\u{301}') => 'é',
        ('i', '\u{301}') => 'í',
        ('o', '\u{301}') => 'ó',
        ('u', '\u{301}') => 'ú',
        ('y', '\u{301}') => 'ý',
        // accent circonflexe
        ('a', '\u{302}') => 'â',
        ('e', '\u{302}') => 'ê',
        ('i', '\u{302}') => 'î',
        ('o', '\u{302}') => 'ô',
        ('u', '\u{302}') => 'û',
        // tilde
        ('a', '\u{303}') => 'ã',
        ('n', '\u{303}') => 'ñ',
        ('o', '\u{303}') => 'õ',
        // tréma
        ('a', '\u{308}') => 'ä',
        ('e', '\u{308}') => 'ë',
        ('i', '\u{308}') => 'ï',
        ('o', '\u{308}') => 'ö',
        ('u', '\u{308}') => 'ü',
        ('y', '\u{308}') => 'ÿ',
        // cédille
        ('c', '\u{327}') => 'ç',
        _ => return None,
    };
    Some(c)
}

/// Supprime les accents : « é » → « e », « œ » → « oe », « ß » → « ss ».
///
/// L'entrée doit déjà être en minuscules. Les marques combinantes restantes
/// sont supprimées.
pub fn fold_accents(term: &str) -> String {
    let mut out = String::with_capacity(term.len());
    for c in term.chars() {
        if is_combining_mark(c) {
            continue;
        }
        match fold_char(c) {
            Some(s) => out.push_str(s),
            None => out.push(c),
        }
    }
    out
}

fn fold_char(c: char) -> Option<&'static str> {
    let s = match c {
        'à' | 'á' | 'â' | 'ã' | 'ä' | 'å' | 'ā' | 'ă' | 'ą' => "a",
        'æ' => "ae",
        'ç' | 'ć' | 'č' | 'ĉ' | 'ċ' => "c",
        'ď' | 'đ' => "d",
        'è' | 'é' | 'ê' | 'ë' | 'ē' | 'ĕ' | 'ė' | 'ę' | 'ě' => "e",
        'ğ' | 'ĝ' | 'ġ' | 'ģ' => "g",
        'ĥ' | 'ħ' => "h",
        'ì' | 'í' | 'î' | 'ï' | 'ĩ' | 'ī' | 'ĭ' | 'į' | 'ı' => "i",
        'ĵ' => "j",
        'ķ' => "k",
        'ĺ' | 'ļ' | 'ľ' | 'ŀ' | 'ł' => "l",
        'ñ' | 'ń' | 'ņ' | 'ň' => "n",
        'ò' | 'ó' | 'ô' | 'õ' | 'ö' | 'ø' | 'ō' | 'ŏ' | 'ő' => "o",
        'œ' => "oe",
        'ŕ' | 'ŗ' | 'ř' => "r",
        'ś' | 'ŝ' | 'ş' | 'š' => "s",
        'ß' => "ss",
        'ţ' | 'ť' | 'ŧ' => "t",
        'ù' | 'ú' | 'û' | 'ü' | 'ũ' | 'ū' | 'ŭ' | 'ů' | 'ű' | 'ų' => "u",
        'ŵ' => "w",
        'ý' | 'ÿ' | 'ŷ' => "y",
        'ź' | 'ż' | 'ž' => "z",
        _ => return None,
    };
    Some(s)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn minuscules() {
        assert_eq!(lowercase("ÉLÈVE"), "élève");
        assert_eq!(lowercase("Œuvre"), "œuvre");
        assert_eq!(lowercase("TCP"), "tcp");
    }

    #[test]
    fn recompose_les_accents_decomposes() {
        assert_eq!(lowercase("E\u{301}te\u{301}"), "été");
        assert_eq!(lowercase("franc\u{327}ais"), "français");
        // marque inconnue sur cette base : conservée telle quelle
        assert_eq!(lowercase("x\u{301}"), "x\u{301}");
    }

    #[test]
    fn suppression_des_accents() {
        assert_eq!(fold_accents("théorème"), "theoreme");
        assert_eq!(fold_accents("œuvre"), "oeuvre");
        assert_eq!(fold_accents("straße"), "strasse");
        assert_eq!(fold_accents("ça"), "ca");
        assert_eq!(fold_accents("x\u{301}"), "x");
        assert_eq!(fold_accents("plain"), "plain");
    }
}
