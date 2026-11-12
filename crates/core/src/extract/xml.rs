//! Lecteur XML minimal, écrit de zéro, juste assez pour les fichiers Office.
//!
//! C'est un lecteur « à la demande » (*pull parser*) : il découpe le texte en
//! événements (balise ouvrante, balise fermante, texte) sans construire
//! d'arbre en mémoire. Un `document.xml` de 20 Mo ne coûte donc que le texte
//! extrait.
//!
//! # Ce qu'il ne fait volontairement pas
//!
//! - **Aucune DTD.** Une déclaration `<!DOCTYPE …>`, avec ses éventuelles
//!   définitions d'entités, est sautée sans être lue. Deux attaques classiques
//!   sont donc impossibles par construction :
//!   - XXE (*XML external entity*) : une entité qui désigne un fichier local
//!     (`<!ENTITY x SYSTEM "file:///C:/secret">`) et le recopie dans le texte ;
//!   - « milliard de rires » : des entités imbriquées qui se multiplient
//!     jusqu'à épuiser la mémoire.
//! - Seules les 5 entités prédéfinies (`&amp;` `&lt;` `&gt;` `&quot;`
//!   `&apos;`) et les références numériques (`&#233;`, `&#xE9;`) sont
//!   décodées. Une entité inconnue reste telle quelle.
//! - Pas de validation : un document mal formé donne des événements
//!   approximatifs ou s'arrête, mais ne fait jamais paniquer.

use std::borrow::Cow;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Event<'a> {
    /// `<a:p attr="v">` ; `empty` vaut vrai pour `<a:br/>`.
    Start {
        name: &'a str,
        attrs: &'a str,
        empty: bool,
    },
    /// `</a:p>`
    End { name: &'a str },
    /// Texte entre deux balises, entités décodées. Aussi le contenu des
    /// sections `<![CDATA[…]]>`, tel quel.
    Text(Cow<'a, str>),
}

pub struct Reader<'a> {
    s: &'a str,
    pos: usize,
}

impl<'a> Reader<'a> {
    pub fn new(s: &'a str) -> Self {
        // Une marque d'ordre des octets (BOM) en tête est ignorée.
        let pos = if s.starts_with('\u{FEFF}') { 3 } else { 0 };
        Reader { s, pos }
    }

    /// Avance jusqu'à la fin de `end` (exclu du résultat), ou jusqu'au bout.
    fn skip_past(&mut self, end: &str) {
        match self.s[self.pos..].find(end) {
            Some(i) => self.pos += i + end.len(),
            None => self.pos = self.s.len(),
        }
    }

    /// Saute `<!DOCTYPE …>`, y compris un sous-ensemble interne `[ … ]`.
    fn skip_declaration(&mut self) {
        let rest = &self.s[self.pos..];
        let close = rest.find('>');
        let bracket = rest.find('[');
        match (bracket, close) {
            (Some(b), Some(c)) if b < c => self.skip_past("]>"),
            _ => self.skip_past(">"),
        }
    }
}

impl<'a> Iterator for Reader<'a> {
    type Item = Event<'a>;

    fn next(&mut self) -> Option<Event<'a>> {
        loop {
            if self.pos >= self.s.len() {
                return None;
            }
            let rest = &self.s[self.pos..];
            if !rest.starts_with('<') {
                let end = rest.find('<').unwrap_or(rest.len());
                self.pos += end;
                return Some(Event::Text(unescape(&rest[..end])));
            }
            if rest.starts_with("<!--") {
                self.skip_past("-->");
                continue;
            }
            if let Some(body) = rest.strip_prefix("<![CDATA[") {
                let end = body.find("]]>").unwrap_or(body.len());
                self.pos += "<![CDATA[".len() + end;
                self.skip_past("]]>");
                return Some(Event::Text(Cow::Borrowed(&body[..end])));
            }
            if rest.starts_with("<?") {
                self.skip_past("?>");
                continue;
            }
            if rest.starts_with("<!") {
                self.skip_declaration();
                continue;
            }
            // Une balise : on cherche le `>` final en ignorant ceux qui sont
            // entre guillemets (`<a t="x > y">`).
            let mut quote: Option<char> = None;
            let mut end = None;
            for (i, c) in rest.char_indices().skip(1) {
                match (quote, c) {
                    (Some(q), c) if c == q => quote = None,
                    (Some(_), _) => {}
                    (None, '"' | '\'') => quote = Some(c),
                    (None, '>') => {
                        end = Some(i);
                        break;
                    }
                    _ => {}
                }
            }
            let Some(end) = end else {
                self.pos = self.s.len(); // balise jamais fermée : fin
                return None;
            };
            self.pos += end + 1;
            let inner = &rest[1..end];
            if let Some(name) = inner.strip_prefix('/') {
                return Some(Event::End { name: name.trim() });
            }
            let (inner, empty) = match inner.strip_suffix('/') {
                Some(inner) => (inner, true),
                None => (inner, false),
            };
            let split = inner.find(char::is_whitespace).unwrap_or(inner.len());
            return Some(Event::Start {
                name: &inner[..split],
                attrs: &inner[split..],
                empty,
            });
        }
    }
}

/// Le nom sans son préfixe d'espace de noms : `w:p` → `p`.
pub fn local_name(name: &str) -> &str {
    name.rsplit(':').next().unwrap_or(name)
}

/// La valeur de l'attribut `key` (nom complet, préfixe compris), décodée.
pub fn attr<'a>(attrs: &'a str, key: &str) -> Option<Cow<'a, str>> {
    let mut rest = attrs;
    loop {
        rest = rest.trim_start();
        let eq = rest.find('=')?;
        let name = rest[..eq].trim();
        let after = rest[eq + 1..].trim_start();
        let quote = after.chars().next().filter(|c| *c == '"' || *c == '\'')?;
        let value_end = after[1..].find(quote)? + 1;
        let value = &after[1..value_end];
        if name == key {
            return Some(unescape(value));
        }
        rest = &after[value_end + 1..];
    }
}

/// Décode les entités prédéfinies et les références numériques.
pub fn unescape(s: &str) -> Cow<'_, str> {
    if !s.contains('&') {
        return Cow::Borrowed(s);
    }
    let mut out = String::with_capacity(s.len());
    let mut rest = s;
    while let Some(amp) = rest.find('&') {
        out.push_str(&rest[..amp]);
        rest = &rest[amp..];
        // Une entité tient en quelques caractères : au-delà, ce n'en est pas une.
        let semi = rest
            .char_indices()
            .take(12)
            .find(|&(_, c)| c == ';')
            .map(|(i, _)| i);
        let decoded = semi.and_then(|semi| {
            let entity = &rest[1..semi];
            let c = match entity {
                "amp" => Some('&'),
                "lt" => Some('<'),
                "gt" => Some('>'),
                "quot" => Some('"'),
                "apos" => Some('\''),
                _ => {
                    let code =
                        if let Some(hex) = entity.strip_prefix("#x").or_else(|| entity.strip_prefix("#X")) {
                            u32::from_str_radix(hex, 16).ok()
                        } else if let Some(dec) = entity.strip_prefix('#') {
                            dec.parse::<u32>().ok()
                        } else {
                            None
                        };
                    // Un code invalide (substitut, au-delà de U+10FFFF) devient « � ».
                    code.map(|c| char::from_u32(c).unwrap_or('\u{FFFD}'))
                }
            };
            c.map(|c| (c, semi))
        });
        match decoded {
            Some((c, semi)) => {
                out.push(c);
                rest = &rest[semi + 1..];
            }
            None => {
                out.push('&');
                rest = &rest[1..];
            }
        }
    }
    out.push_str(rest);
    Cow::Owned(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn events(s: &str) -> Vec<Event<'_>> {
        Reader::new(s).collect()
    }

    #[test]
    fn balises_texte_et_attributs() {
        let ev = events(r#"<?xml version="1.0"?><w:p a="1"><w:t>Bonjour</w:t><w:br/></w:p>"#);
        assert_eq!(
            ev,
            vec![
                Event::Start {
                    name: "w:p",
                    attrs: r#" a="1""#,
                    empty: false
                },
                Event::Start {
                    name: "w:t",
                    attrs: "",
                    empty: false
                },
                Event::Text("Bonjour".into()),
                Event::End { name: "w:t" },
                Event::Start {
                    name: "w:br",
                    attrs: "",
                    empty: true
                },
                Event::End { name: "w:p" },
            ]
        );
        assert_eq!(local_name("w:p"), "p");
        assert_eq!(local_name("p"), "p");
    }

    #[test]
    fn attributs() {
        let attrs = r#" Id="rId2" Target='slides/slide1.xml' t="a &amp; b""#;
        assert_eq!(attr(attrs, "Id").as_deref(), Some("rId2"));
        assert_eq!(attr(attrs, "Target").as_deref(), Some("slides/slide1.xml"));
        assert_eq!(attr(attrs, "t").as_deref(), Some("a & b"));
        assert_eq!(attr(attrs, "absent"), None);
        // Un `>` entre guillemets ne ferme pas la balise.
        let ev = events(r#"<a t="x > y">z</a>"#);
        assert_eq!(ev[1], Event::Text("z".into()));
    }

    #[test]
    fn entites() {
        assert_eq!(
            unescape("a &lt;b&gt; &amp; &quot;c&quot; &apos;"),
            "a <b> & \"c\" '"
        );
        assert_eq!(unescape("&#233;t&#xE9;"), "été");
        assert_eq!(unescape("&inconnue; & seul"), "&inconnue; & seul");
        assert_eq!(unescape("&#xD800;"), "\u{FFFD}");
        assert_eq!(unescape("&#99999999999;"), "&#99999999999;");
    }

    #[test]
    fn commentaires_cdata_doctype() {
        let ev = events("<!-- rien --><a><![CDATA[<b>brut</b>]]></a>");
        assert_eq!(ev[1], Event::Text("<b>brut</b>".into()));
    }

    /// XXE et « milliard de rires » : la DTD est sautée, les entités qu'elle
    /// définit ne sont jamais développées.
    #[test]
    fn dtd_ignoree_xxe_impossible() {
        let evil = r#"<?xml version="1.0"?>
<!DOCTYPE r [
  <!ENTITY xxe SYSTEM "file:///C:/Windows/win.ini">
  <!ENTITY lol "lol"><!ENTITY lol2 "&lol;&lol;&lol;&lol;&lol;&lol;&lol;&lol;">
]>
<r>&xxe;&lol2;</r>"#;
        let text: String = events(evil)
            .into_iter()
            .filter_map(|e| match e {
                Event::Text(t) => Some(t.into_owned()),
                _ => None,
            })
            .collect();
        assert_eq!(text.trim(), "&xxe;&lol2;");
    }

    #[test]
    fn xml_mal_forme_ne_panique_jamais() {
        for s in [
            "<",
            "<a",
            "<a b=\"",
            "</",
            "<!--",
            "<![CDATA[",
            "<!DOCTYPE [",
            "<?",
            "&",
            "&#",
            "&#x;",
            "<a/><",
            "é<é>é",
            "<a b='>'",
            "\u{FEFF}<a>",
        ] {
            let _ = events(s);
            let _ = attr(s, "b");
        }
    }
}
