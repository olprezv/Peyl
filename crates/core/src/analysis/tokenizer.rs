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

impl<'a> Iterator for Tokens<'a> {
    type Item = Token<'a>;

    fn next(&mut self) -> Option<Token<'a>> {
        let rest = &self.text[self.offset..];
        // Saute les séparateurs. Une marque combinante isolée (sans lettre
        // devant) n'ouvre pas de token.
        let skip = rest
            .char_indices()
            .find(|&(_, c)| c.is_alphanumeric())
            .map(|(i, _)| i)?;
        let start = self.offset + skip;
        let len = self.text[start..]
            .char_indices()
            .find(|&(_, c)| !is_token_char(c))
            .map(|(i, _)| i)
            .unwrap_or(self.text.len() - start);
        let end = start + len;
        self.offset = end;
        Some(Token {
            text: &self.text[start..end],
            start,
            end,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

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
