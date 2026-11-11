//! Analyse syntaxique des requêtes booléennes.
//!
//! ```text
//! or    := and ( "OR" and )*
//! and   := unary ( "AND"? unary )*      ET implicite entre deux termes
//! unary := ( "NOT" | "-" ) unary | atom
//! atom  := MOT | "(" or ")"
//! ```
//!
//! Précédence : `NOT` > `AND` > `OR`. Les opérateurs ne sont reconnus qu'en
//! majuscules : « and » en minuscules reste un mot. Les guillemets sont
//! ignorés pour l'instant (la phrase exacte arrive au jalon 3).

use std::fmt;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Query {
    /// Un mot tel que tapé (il sera analysé à l'évaluation).
    Word(String),
    And(Vec<Query>),
    Or(Vec<Query>),
    Not(Box<Query>),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ParseError {
    Empty,
    UnexpectedEnd,
    UnexpectedOperator(&'static str),
    MissingCloseParen,
    UnmatchedCloseParen,
}

impl fmt::Display for ParseError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            ParseError::Empty => write!(f, "requête vide"),
            ParseError::UnexpectedEnd => write!(f, "requête incomplète : un terme est attendu à la fin"),
            ParseError::UnexpectedOperator(op) => write!(f, "opérateur {op} mal placé"),
            ParseError::MissingCloseParen => write!(f, "parenthèse fermante manquante"),
            ParseError::UnmatchedCloseParen => write!(f, "parenthèse fermante sans ouvrante"),
        }
    }
}

impl std::error::Error for ParseError {}

#[derive(Debug, Clone, PartialEq, Eq)]
enum Tok {
    Word(String),
    And,
    Or,
    Not,
    LParen,
    RParen,
}

fn is_word_char(c: char) -> bool {
    !(c.is_whitespace() || matches!(c, '(' | ')' | '"'))
}

fn lex(input: &str) -> Vec<Tok> {
    let mut toks = Vec::new();
    let mut chars = input.chars().peekable();
    while let Some(&c) = chars.peek() {
        match c {
            '(' => {
                chars.next();
                toks.push(Tok::LParen);
            }
            ')' => {
                chars.next();
                toks.push(Tok::RParen);
            }
            '-' => {
                chars.next();
                // « -mot » ou « -( » : négation. Un tiret isolé est ignoré.
                if chars.peek().is_some_and(|&n| is_word_char(n) || n == '(') {
                    toks.push(Tok::Not);
                }
            }
            c if !is_word_char(c) => {
                chars.next();
            }
            _ => {
                let mut word = String::new();
                while let Some(&c) = chars.peek() {
                    if !is_word_char(c) {
                        break;
                    }
                    word.push(c);
                    chars.next();
                }
                toks.push(match word.as_str() {
                    "AND" => Tok::And,
                    "OR" => Tok::Or,
                    "NOT" => Tok::Not,
                    _ => Tok::Word(word),
                });
            }
        }
    }
    toks
}

pub fn parse(input: &str) -> Result<Query, ParseError> {
    let toks = lex(input);
    if toks.is_empty() {
        return Err(ParseError::Empty);
    }
    let mut parser = Parser { toks, pos: 0 };
    let query = parser.or()?;
    match parser.peek() {
        None => Ok(query),
        Some(Tok::RParen) => Err(ParseError::UnmatchedCloseParen),
        Some(_) => unreachable!("and() consomme tout sauf OR et ')'"),
    }
}

struct Parser {
    toks: Vec<Tok>,
    pos: usize,
}

impl Parser {
    fn peek(&self) -> Option<&Tok> {
        self.toks.get(self.pos)
    }

    fn bump(&mut self) -> Option<Tok> {
        let tok = self.toks.get(self.pos).cloned();
        self.pos += 1;
        tok
    }

    fn or(&mut self) -> Result<Query, ParseError> {
        let mut items = vec![self.and()?];
        while self.peek() == Some(&Tok::Or) {
            self.bump();
            items.push(self.and()?);
        }
        Ok(if items.len() == 1 {
            items.pop().unwrap()
        } else {
            Query::Or(items)
        })
    }

    fn and(&mut self) -> Result<Query, ParseError> {
        let mut items = vec![self.unary()?];
        loop {
            match self.peek() {
                None | Some(Tok::Or) | Some(Tok::RParen) => break,
                Some(Tok::And) => {
                    self.bump();
                    items.push(self.unary()?);
                }
                Some(_) => items.push(self.unary()?),
            }
        }
        Ok(if items.len() == 1 {
            items.pop().unwrap()
        } else {
            Query::And(items)
        })
    }

    fn unary(&mut self) -> Result<Query, ParseError> {
        if self.peek() == Some(&Tok::Not) {
            self.bump();
            return Ok(Query::Not(Box::new(self.unary()?)));
        }
        self.atom()
    }

    fn atom(&mut self) -> Result<Query, ParseError> {
        match self.bump() {
            Some(Tok::Word(w)) => Ok(Query::Word(w)),
            Some(Tok::LParen) => {
                let inner = self.or()?;
                match self.bump() {
                    Some(Tok::RParen) => Ok(inner),
                    _ => Err(ParseError::MissingCloseParen),
                }
            }
            Some(Tok::RParen) => Err(ParseError::UnmatchedCloseParen),
            Some(Tok::And) => Err(ParseError::UnexpectedOperator("AND")),
            Some(Tok::Or) => Err(ParseError::UnexpectedOperator("OR")),
            Some(Tok::Not) => unreachable!("traité par unary()"),
            None => Err(ParseError::UnexpectedEnd),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn w(s: &str) -> Query {
        Query::Word(s.into())
    }
    fn not(q: Query) -> Query {
        Query::Not(Box::new(q))
    }

    #[test]
    fn mot_seul_et_et_implicite() {
        assert_eq!(parse("fourier"), Ok(w("fourier")));
        assert_eq!(
            parse("fourier transformée"),
            Ok(Query::And(vec![w("fourier"), w("transformée")]))
        );
        assert_eq!(parse("fourier AND transformée"), parse("fourier transformée"));
    }

    #[test]
    fn precedence_not_and_or() {
        // a OR b c  ==  a OR (b AND c)
        assert_eq!(
            parse("a OR b c"),
            Ok(Query::Or(vec![w("a"), Query::And(vec![w("b"), w("c")])]))
        );
        // NOT a b  ==  (NOT a) AND b
        assert_eq!(parse("NOT a b"), Ok(Query::And(vec![not(w("a")), w("b")])));
    }

    #[test]
    fn parentheses_et_tiret() {
        assert_eq!(
            parse("(fourier OR laplace) -discrète"),
            Ok(Query::And(vec![
                Query::Or(vec![w("fourier"), w("laplace")]),
                not(w("discrète"))
            ]))
        );
        assert_eq!(parse("e-mail"), Ok(w("e-mail"))); // tiret interne : un seul mot
        assert_eq!(parse("a - b"), Ok(Query::And(vec![w("a"), w("b")]))); // tiret isolé ignoré
    }

    #[test]
    fn operateurs_en_minuscules_sont_des_mots() {
        assert_eq!(
            parse("rock and roll"),
            Ok(Query::And(vec![w("rock"), w("and"), w("roll")]))
        );
    }

    #[test]
    fn guillemets_ignores() {
        assert_eq!(parse("\"série de Fourier\""), parse("série de Fourier"));
    }

    #[test]
    fn erreurs() {
        assert_eq!(parse(""), Err(ParseError::Empty));
        assert_eq!(parse("   "), Err(ParseError::Empty));
        assert_eq!(parse("(a OR b"), Err(ParseError::MissingCloseParen));
        assert_eq!(parse("a)"), Err(ParseError::UnmatchedCloseParen));
        assert_eq!(parse("a OR"), Err(ParseError::UnexpectedEnd));
        assert_eq!(parse("AND a"), Err(ParseError::UnexpectedOperator("AND")));
        assert_eq!(parse("NOT"), Err(ParseError::UnexpectedEnd));
        assert_eq!(parse("()"), Err(ParseError::UnmatchedCloseParen));
    }
}
