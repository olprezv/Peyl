//! Découpage d'un texte en tokens.
//!
//! Un token est une suite maximale de caractères alphanumériques Unicode.
//! Tout le reste (espaces, ponctuation, `_`, `-`, apostrophes…) sépare les tokens.
//! Les marques diacritiques combinantes (U+0300–U+036F) restent collées à leur
//! lettre, pour qu'un « é » écrit en deux caractères (e + accent aigu combinant,
//! fréquent dans les fichiers venant de macOS) ne coupe pas le mot en deux.

/// Un token renvoie à une tranche du texte source (aucune copie).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Token<'a> {
    /// Le texte brut du token, tel qu'il apparaît dans la source.
    pub text: &'a str,
    /// Décalage en octets du début du token dans le texte source.
    pub start: usize,
    /// Décalage en octets juste après la fin du token.
    pub end: usize,
}

/// Vrai si `c` fait partie d'un token.
pub fn is_token_char(c: char) -> bool {
    c.is_alphanumeric() || is_combining_mark(c)
}

/// Marques diacritiques combinantes du bloc « Combining Diacritical Marks ».
pub fn is_combining_mark(c: char) -> bool {
    ('\u{0300}'..='\u{036F}').contains(&c)
}

/// Itère sur les tokens de `text`, dans l'ordre.
pub fn tokenize(text: &str) -> Tokens<'_> {
    Tokens { text, offset: 0 }
}

/// Itérateur renvoyé par [`tokenize`].
pub struct Tokens<'a> {
    text: &'a str,
    offset: usize,
}

/// Octets ASCII qui font partie d'un token : `[0-9A-Za-z]`.
const ASCII_TOKEN: [bool; 128] = {
    let mut table = [false; 128];
    let mut b = 0;
    while b < 128 {
        table[b] = (b as u8).is_ascii_alphanumeric();
        b += 1;
    }
    table
};

impl<'a> Iterator for Tokens<'a> {
    type Item = Token<'a>;

    /// Chemin rapide pour l'ASCII (jalon 9) : un octet ASCII est sa propre
    /// classe (`[0-9A-Za-z]` fait partie d'un token, le reste sépare), lue dans
    /// une table ; on avance par `position` sur la tranche d'octets. Seul un
    /// octet non ASCII oblige à décoder le caractère et à consulter les tables
    /// Unicode. Le résultat est exactement celui du découpage caractère par
    /// caractère (un test compare les deux).
    fn next(&mut self) -> Option<Token<'a>> {
        let bytes = self.text.as_bytes();
        let mut i = self.offset;
        // Saute les séparateurs. Une marque combinante isolée (sans lettre
        // devant) n'ouvre pas de token.
        loop {
            i += bytes[i..]
                .iter()
                .position(|&b| b >= 0x80 || ASCII_TOKEN[b as usize])?;
            if bytes[i] < 0x80 {
                break;
            }
            let c = self.char_at(i);
            if c.is_alphanumeric() {
                break;
            }
            i += c.len_utf8();
        }
        let start = i;
        loop {
            i += bytes[i..]
                .iter()
                .position(|&b| b >= 0x80 || !ASCII_TOKEN[b as usize])
                .unwrap_or(bytes.len() - i);
            if i == bytes.len() || bytes[i] < 0x80 {
                break;
            }
            let c = self.char_at(i);
            if !is_token_char(c) {
                break;
            }
            i += c.len_utf8();
        }
        self.offset = i;
        Some(Token {
            text: &self.text[start..i],
            start,
            end: i,
        })
    }
}

impl Tokens<'_> {
    /// Le caractère qui commence à l'octet `i` (une frontière de caractère).
    fn char_at(&self, i: usize) -> char {
        self.text[i..].chars().next().expect("frontière de caractère")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Le chemin rapide ASCII (jalon 9) découpe exactement comme la version
    /// caractère par caractère du jalon 1, gardée ici comme référence, sur des
    /// textes mêlant ASCII, accents précomposés et décomposés, marques
    /// isolées, chiffres d'autres écritures et ponctuation Unicode.
    #[test]
    fn chemin_rapide_identique_a_la_reference() {
        fn reference(text: &str) -> Vec<(usize, usize)> {
            let mut out = Vec::new();
            let mut offset = 0;
            loop {
                let rest = &text[offset..];
                let Some(skip) = rest
                    .char_indices()
                    .find(|&(_, c)| c.is_alphanumeric())
                    .map(|(i, _)| i)
                else {
                    return out;
                };
                let start = offset + skip;
                let len = text[start..]
                    .char_indices()
                    .find(|&(_, c)| !is_token_char(c))
                    .map(|(i, _)| i)
                    .unwrap_or(text.len() - start);
                out.push((start, start + len));
                offset = start + len;
            }
        }
        let pieces = [
            "a", "Z", "9", " ", "-", "_", "'", "é", "e\u{301}", "\u{301}", "ß", "Ω", "٣", "中", "\u{a0}",
            "—", "\r\n", "x²", "ﬁ", "🙂", "l'", "Ⅻ",
        ];
        let mut state = 0x9E37_79B9u32;
        for _ in 0..3000 {
            let mut text = String::new();
            for _ in 0..(state % 12) {
                state ^= state << 13;
                state ^= state >> 17;
                state ^= state << 5;
                text.push_str(pieces[(state as usize) % pieces.len()]);
            }
            state = state.wrapping_add(1);
            let fast: Vec<(usize, usize)> = tokenize(&text).map(|t| (t.start, t.end)).collect();
            assert_eq!(fast, reference(&text), "{text:?}");
        }
    }

    fn words(s: &str) -> Vec<&str> {
        tokenize(s).map(|t| t.text).collect()
    }

    #[test]
    fn decoupe_sur_espaces_et_ponctuation() {
        assert_eq!(words("Bonjour, le monde !"), ["Bonjour", "le", "monde"]);
        assert_eq!(words("  \t\r\n  "), Vec::<&str>::new());
        assert_eq!(words(""), Vec::<&str>::new());
    }

    #[test]
    fn elisions_et_apostrophes() {
        assert_eq!(words("l'algorithme"), ["l", "algorithme"]);
        assert_eq!(words("qu’il"), ["qu", "il"]); // apostrophe typographique
        assert_eq!(words("aujourd'hui"), ["aujourd", "hui"]);
    }

    #[test]
    fn identifiants_de_code() {
        assert_eq!(words("calculer_moyenne(notes)"), ["calculer", "moyenne", "notes"]);
        assert_eq!(words("e-mail x86_64"), ["e", "mail", "x86", "64"]);
    }

    #[test]
    fn accents_et_unicode() {
        assert_eq!(words("Théorème élève Œuvre"), ["Théorème", "élève", "Œuvre"]);
        // « é » décomposé : e + U+0301
        assert_eq!(words("e\u{301}te\u{301} chaud"), ["e\u{301}te\u{301}", "chaud"]);
        // marque combinante isolée : ignorée
        assert_eq!(words("\u{301} a"), ["a"]);
    }

    #[test]
    fn crlf_et_offsets() {
        let text = "un\r\ndeux";
        let toks: Vec<_> = tokenize(text).collect();
        assert_eq!(toks.len(), 2);
        assert_eq!((toks[1].start, toks[1].end), (4, 8));
        assert_eq!(&text[toks[1].start..toks[1].end], "deux");
    }

    #[test]
    fn nombres() {
        assert_eq!(words("en 2024, π ≈ 3.14"), ["en", "2024", "π", "3", "14"]);
    }
}
