//! Filtres de requête (jalon 11) : `type:` et `modifié:`.
//!
//! ```text
//! type:pdf              documents PDF
//! type:pdf,docx         PDF ou DOCX
//! type:office           famille : docx, docm, pptx, pptm (aussi : image, texte)
//! -type:md              tout sauf le Markdown
//! modifié:2025          modifiés en 2025 (heure locale)
//! modifié:2025-09       en septembre 2025
//! modifié:2025-09-15    ce jour-là
//! modifié:>2025-09      après septembre 2025 (>= : à partir de septembre)
//! modifié:<=2025        jusqu'à fin 2025
//! modifié:2025-01..2025-06   de janvier à juin inclus
//! modifié:7j            les 7 derniers jours (aussi : 3s, semaines)
//! ```
//!
//! Les filtres sont retirés du texte **avant** l'analyse syntaxique : ils ne
//! sont pas des mots, et s'appliquent à toute la requête (un `ET` implicite,
//! même avec `OR` ailleurs). Ils portent sur ce que l'index sait déjà de
//! chaque document (son chemin, sa date) : aucune donnée de plus sur disque.
//! Une requête faite **seulement** de filtres liste tous les documents qui y
//! répondent (`type:pdf modifié:7j` : les PDF de la semaine).
//!
//! Les clés s'écrivent avec ou sans accent (`modifie:`), en anglais
//! (`modified:`) ; `ext:` vaut `type:`.

use std::time::{SystemTime, UNIX_EPOCH};

use crate::index::DocMeta;

/// Les filtres d'une requête. Vide : rien n'est filtré.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Filters {
    /// Extensions admises (minuscules) ; vide : toutes.
    pub types: Vec<String>,
    /// Extensions exclues (`-type:`).
    pub not_types: Vec<String>,
    /// Intervalles de dates `[début, fin)` en nanosecondes UTC depuis 1970 ;
    /// tous doivent être respectés.
    pub modified: Vec<(i64, i64)>,
}

impl Filters {
    pub fn is_empty(&self) -> bool {
        self.types.is_empty() && self.not_types.is_empty() && self.modified.is_empty()
    }

    /// Le document répond-il à tous les filtres ?
    pub fn matches(&self, doc: &DocMeta) -> bool {
        self.matches_file(&doc.path, doc.stamp.modified_ns)
    }

    /// Un fichier (chemin et date) répond-il à tous les filtres ? Jalon 17 :
    /// aussi pour les fichiers hors de l'index (recherche par nom).
    pub fn matches_file(&self, path: &std::path::Path, modified_ns: u64) -> bool {
        if !self.types.is_empty() || !self.not_types.is_empty() {
            let ext = path
                .extension()
                .map(|e| e.to_string_lossy().to_ascii_lowercase())
                .unwrap_or_default();
            if !self.types.is_empty() && !self.types.contains(&ext) {
                return false;
            }
            if self.not_types.contains(&ext) {
                return false;
            }
        }
        let modified = i64::try_from(modified_ns).unwrap_or(i64::MAX);
        self.modified
            .iter()
            .all(|&(lo, hi)| lo <= modified && modified < hi)
    }
}

/// Un filtre mal écrit : la raison, en français.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FilterError(pub String);

impl std::fmt::Display for FilterError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "filtre : {}", self.0)
    }
}

/// Sépare les filtres du reste de la requête. Les guillemets protègent :
/// `"type:pdf"` reste une phrase.
pub fn split(input: &str) -> Result<(String, Filters), FilterError> {
    split_at(input, now_ns())
}

fn now_ns() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| i64::try_from(d.as_nanos()).unwrap_or(i64::MAX))
}

/// Comme [`split`], avec l'instant présent donné (pour les tests de `7j`).
pub fn split_at(input: &str, now: i64) -> Result<(String, Filters), FilterError> {
    let mut rest = String::with_capacity(input.len());
    let mut filters = Filters::default();
    let mut in_quotes = false;
    let mut word = String::new();
    let flush = |word: &mut String, rest: &mut String, filters: &mut Filters| -> Result<(), FilterError> {
        if !word.is_empty() {
            // `NOT type:pdf` veut dire `-type:pdf` : le NOT porte sur le filtre,
            // il ne doit pas rester devant le mot suivant.
            let trimmed = rest.trim_end();
            let after_not = trimmed == "NOT" || trimmed.ends_with(" NOT") || trimmed.ends_with("(NOT");
            let candidate = match (after_not, word.strip_prefix('-')) {
                (true, Some(positive)) => positive.to_string(),
                (true, None) => format!("-{word}"),
                (false, _) => word.clone(),
            };
            if apply(&candidate, filters, now)? {
                if after_not {
                    let cut = trimmed.len() - 3;
                    rest.truncate(cut);
                }
            } else {
                rest.push_str(word);
            }
            word.clear();
        }
        Ok(())
    };
    for c in input.chars() {
        if in_quotes {
            rest.push(c);
            in_quotes = c != '"';
        } else if c == '"' {
            flush(&mut word, &mut rest, &mut filters)?;
            rest.push(c);
            in_quotes = true;
        } else if c.is_whitespace() || c == '(' || c == ')' {
            flush(&mut word, &mut rest, &mut filters)?;
            rest.push(c);
        } else {
            word.push(c);
        }
    }
    flush(&mut word, &mut rest, &mut filters)?;
    if !filters.is_empty() {
        rest = tidy(&rest);
    }
    Ok((rest, filters))
}

/// Ce qui reste autour d'un filtre retiré : `fourier AND type:pdf` laisserait
/// `fourier AND`, `(type:pdf)` laisserait `()`. On retire les opérateurs
/// orphelins (au début, à la fin, contre une parenthèse ou un autre
/// opérateur) et les parenthèses vides, jusqu'à ce que rien ne change.
fn tidy(rest: &str) -> String {
    // Lexèmes : phrase entre guillemets, parenthèse, mot.
    let mut lexemes: Vec<String> = Vec::new();
    let mut chars = rest.chars().peekable();
    while let Some(&c) = chars.peek() {
        if c.is_whitespace() {
            chars.next();
        } else if c == '(' || c == ')' {
            lexemes.push(c.to_string());
            chars.next();
        } else if c == '"' {
            let mut phrase = String::from(chars.next().unwrap_or('"'));
            for c in chars.by_ref() {
                phrase.push(c);
                if c == '"' {
                    break;
                }
            }
            lexemes.push(phrase);
        } else {
            let mut word = String::new();
            while let Some(&c) = chars.peek() {
                if c.is_whitespace() || c == '(' || c == ')' || c == '"' {
                    break;
                }
                word.push(c);
                chars.next();
            }
            lexemes.push(word);
        }
    }
    let is_op = |s: &str| matches!(s, "AND" | "OR" | "NOT");
    loop {
        let before = lexemes.len();
        let mut kept: Vec<String> = Vec::with_capacity(lexemes.len());
        for (i, lexeme) in lexemes.iter().enumerate() {
            let next = lexemes.get(i + 1).map(String::as_str);
            let prev = kept.last().map(String::as_str);
            let orphan = is_op(lexeme)
                && (lexeme != "NOT" || next.is_none_or(|n| n == ")" || n == "AND" || n == "OR"))
                && (lexeme == "NOT"
                    || prev.is_none_or(|p| p == "(" || is_op(p))
                    || next.is_none_or(|n| n == ")" || n == "AND" || n == "OR"));
            if orphan {
                continue;
            }
            if lexeme == ")" && prev == Some("(") {
                kept.pop();
                continue;
            }
            kept.push(lexeme.clone());
        }
        lexemes = kept;
        if lexemes.len() == before {
            break;
        }
    }
    lexemes.join(" ")
}

/// Si `word` est un filtre, l'ajoute et renvoie vrai.
fn apply(word: &str, filters: &mut Filters, now: i64) -> Result<bool, FilterError> {
    let (negated, body) = match word.strip_prefix('-') {
        Some(body) => (true, body),
        None => (false, word),
    };
    let Some((key, value)) = body.split_once(':') else {
        return Ok(false);
    };
    match key.to_lowercase().as_str() {
        "type" | "ext" => {
            if value.is_empty() {
                return Err(FilterError("type: attend une extension (type:pdf)".into()));
            }
            let target = if negated {
                &mut filters.not_types
            } else {
                &mut filters.types
            };
            for item in value.split(',').filter(|s| !s.is_empty()) {
                target.extend(family(&item.to_lowercase()));
            }
            Ok(true)
        }
        "modifié" | "modifie" | "modified" => {
            if negated {
                return Err(FilterError("-modifié: n'existe pas : utiliser < ou >".into()));
            }
            filters.modified.push(date_range(value, now)?);
            Ok(true)
        }
        // `http://…`, `C:\…`, `std::vec` : pas des filtres, des mots.
        _ => Ok(false),
    }
}

/// Une famille de formats, ou l'extension elle-même (sans point initial).
fn family(name: &str) -> Vec<String> {
    let list: &[&str] = match name {
        "office" => &["docx", "docm", "pptx", "pptm"],
        "word" => &["docx", "docm"],
        "powerpoint" => &["pptx", "pptm"],
        "image" | "images" => crate::extract::IMAGE_EXTENSIONS,
        "texte" | "text" => &["txt", "md", "markdown", "rst", "tex"],
        other => return vec![other.trim_start_matches('.').to_string()],
    };
    list.iter().map(|s| s.to_string()).collect()
}

const DAY_NS: i64 = 86_400 * 1_000_000_000;

/// L'intervalle `[début, fin)` désigné par la valeur d'un `modifié:`.
fn date_range(value: &str, now: i64) -> Result<(i64, i64), FilterError> {
    let bad = || {
        FilterError(format!(
            "date « {value} » non comprise (exemples : 2025, 2025-09, 2025-09-15, >2025-09, 7j)"
        ))
    };
    if let Some((a, b)) = value.split_once("..") {
        let (start, _) = period(a).ok_or_else(bad)?;
        let (_, end) = period(b).ok_or_else(bad)?;
        return Ok((start, end));
    }
    // Relatif : `7j` (jours), `3s` (semaines), `7d`, `2w`.
    if let Some(n) = value
        .strip_suffix(['j', 'd'])
        .and_then(|n| n.parse::<i64>().ok())
        .or_else(|| {
            value
                .strip_suffix(['s', 'w'])
                .and_then(|n| n.parse::<i64>().ok())
                .map(|n| n * 7)
        })
    {
        return Ok((now.saturating_sub(n.saturating_mul(DAY_NS)), i64::MAX));
    }
    let (op, date) = [">=", "<=", ">", "<"]
        .iter()
        .find_map(|op| value.strip_prefix(op).map(|d| (*op, d)))
        .unwrap_or(("", value));
    let (start, end) = period(date).ok_or_else(bad)?;
    Ok(match op {
        ">" => (end, i64::MAX),
        ">=" => (start, i64::MAX),
        "<" => (i64::MIN, start),
        "<=" => (i64::MIN, end),
        _ => (start, end),
    })
}

/// `2025`, `2025-09`, `2025-09-15` → `[début, fin)` en heure locale.
fn period(text: &str) -> Option<(i64, i64)> {
    let parts: Vec<&str> = text.split('-').collect();
    let number = |s: &str| -> Option<u32> {
        (!s.is_empty() && s.len() <= 4 && s.bytes().all(|b| b.is_ascii_digit()))
            .then(|| s.parse().ok())
            .flatten()
    };
    let year = i32::try_from(number(parts.first()?)?).ok()?;
    if !(1601..=9999).contains(&year) || parts[0].len() != 4 {
        return None;
    }
    let (start, next) = match parts.len() {
        1 => ((year, 1, 1), (year + 1, 1, 1)),
        2 => {
            let month = number(parts[1])?;
            if !(1..=12).contains(&month) {
                return None;
            }
            let next = if month == 12 {
                (year + 1, 1, 1)
            } else {
                (year, month + 1, 1)
            };
            ((year, month, 1), next)
        }
        3 => {
            let (month, day) = (number(parts[1])?, number(parts[2])?);
            if !(1..=12).contains(&month) || day == 0 || day > days_in_month(year, month) {
                return None;
            }
            let next = if day < days_in_month(year, month) {
                (year, month, day + 1)
            } else if month < 12 {
                (year, month + 1, 1)
            } else {
                (year + 1, 1, 1)
            };
            ((year, month, day), next)
        }
        _ => return None,
    };
    Some((local_midnight(start)?, local_midnight(next)?))
}

fn days_in_month(year: i32, month: u32) -> u32 {
    match month {
        2 if (year % 4 == 0 && year % 100 != 0) || year % 400 == 0 => 29,
        2 => 28,
        4 | 6 | 9 | 11 => 30,
        _ => 31,
    }
}

/// Minuit, heure locale, en nanosecondes UTC.
#[cfg(windows)]
fn local_midnight((year, month, day): (i32, u32, u32)) -> Option<i64> {
    crate::watch::win32::local_midnight_utc_ns(year, month, day)
}

/// Hors Windows : minuit UTC (pas de fuseau sans dépendance).
#[cfg(not(windows))]
fn local_midnight((year, month, day): (i32, u32, u32)) -> Option<i64> {
    Some(days_from_civil(year, month, day) * DAY_NS)
}

/// Jours depuis le 1er janvier 1970 (algorithme de H. Hinnant, domaine public).
#[cfg(any(test, not(windows)))]
fn days_from_civil(year: i32, month: u32, day: u32) -> i64 {
    let y = i64::from(year) - i64::from(month <= 2);
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let m = i64::from(month);
    let doy = (153 * (if m > 2 { m - 3 } else { m + 9 }) + 2) / 5 + i64::from(day) - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::analysis::Language;
    use crate::index::FileStamp;
    use crate::location::{LocationMap, UnitKind};
    use std::path::PathBuf;

    fn doc(path: &str, modified_ns: i64) -> DocMeta {
        DocMeta {
            path: PathBuf::from(path),
            language: Language::French,
            token_count: 1,
            locations: LocationMap::new(UnitKind::Line, vec![0]),
            stamp: FileStamp {
                size: 1,
                modified_ns: modified_ns as u64,
            },
        }
    }

    #[test]
    fn separe_les_filtres_des_mots() {
        let (rest, f) = split("fourier type:pdf,DOCX \"type:x\" -ext:md (a OR b)").unwrap();
        assert_eq!(rest, "fourier \"type:x\" ( a OR b )");
        assert_eq!(f.types, ["pdf", "docx"]);
        assert_eq!(f.not_types, ["md"]);
        // Pas des filtres : des mots avec deux-points.
        let (rest, f) = split("std::vec http://a.b C:\\x").unwrap();
        assert!(f.is_empty());
        assert_eq!(rest, "std::vec http://a.b C:\\x");
        assert_eq!(
            split("type:office").unwrap().1.types,
            ["docx", "docm", "pptx", "pptm"]
        );
        assert!(split("type:").is_err());
        assert!(split("modifié:hier").is_err());
        assert!(split("-modifié:2025").is_err());
    }

    #[test]
    fn filtres_contre_un_operateur() {
        let rest = |q: &str| split(q).unwrap().0;
        assert_eq!(rest("fourier AND type:pdf"), "fourier");
        assert_eq!(rest("fourier OR type:pdf"), "fourier");
        assert_eq!(rest("(type:pdf)"), "");
        assert_eq!(rest("a OR (type:pdf) OR b"), "a OR b");
        assert_eq!(rest("NOT type:pdf fourier"), "fourier");
        assert_eq!(
            split("NOT type:pdf fourier").unwrap().1.not_types,
            ["pdf"],
            "NOT porte sur le filtre"
        );
        assert!(split("NOT modifié:2025").is_err());
        assert_eq!(rest("(a OR type:pdf) b"), "( a ) b");
        assert_eq!(
            rest("a type:pdf -b \"x OR\""),
            "a -b \"x OR\"",
            "guillemets intacts"
        );
        // Sans filtre, la requête n'est pas touchée (ses erreurs restent les siennes).
        assert_eq!(rest("fourier AND"), "fourier AND");
    }

    #[test]
    fn dates() {
        let range = |v: &str| split(&format!("modifié:{v}")).unwrap().1.modified[0];
        let (y0, y1) = range("2025");
        assert_eq!((y1 - y0) / DAY_NS, 365);
        let (m0, m1) = range("2024-02");
        assert_eq!((m1 - m0) / DAY_NS, 29, "février bissextile");
        let (d0, d1) = range("2025-12-31");
        assert_eq!(d1 - d0, DAY_NS);
        // Heure locale : à moins de 14 h de minuit UTC.
        let utc = days_from_civil(2025, 12, 31) * DAY_NS;
        assert!((d0 - utc).abs() <= 14 * 3600 * 1_000_000_000);
        assert_eq!(range(">2025-09").0, range("2025-10").0);
        assert_eq!(range(">=2025-09").0, range("2025-09").0);
        assert_eq!(range("<2025").1, range("2025").0);
        assert_eq!(range("<=2025").1, range("2026").0);
        assert_eq!(
            range("2025-01..2025-06"),
            (range("2025-01").0, range("2025-07").0)
        );
        assert_eq!(
            split("modifie:2025").unwrap().1,
            split("modified:2025").unwrap().1
        );
        for bad in ["2025-13", "2025-02-30", "25", "2025-1-1-1", "abc", "20250"] {
            assert!(split(&format!("modifié:{bad}")).is_err(), "{bad}");
        }
        assert!(split("modifié:2025-1").is_ok(), "mois sur un chiffre accepté");
    }

    #[test]
    fn relatif_et_correspondance() {
        let now = days_from_civil(2025, 6, 15) * DAY_NS;
        let (_, f) = split_at("type:pdf modifié:7j", now).unwrap();
        assert!(f.matches(&doc(r"C:\a\cours.PDF", now - DAY_NS)));
        assert!(
            !f.matches(&doc(r"C:\a\cours.pdf", now - 8 * DAY_NS)),
            "trop vieux"
        );
        assert!(!f.matches(&doc(r"C:\a\cours.docx", now)), "pas un PDF");
        let (_, weeks) = split_at("modifié:2s", now).unwrap();
        assert_eq!(weeks.modified[0].0, now - 14 * DAY_NS);
        let (_, not) = split_at("-type:md", now).unwrap();
        assert!(not.matches(&doc("a.txt", 0)) && !not.matches(&doc("a.md", 0)));
        assert!(Filters::default().matches(&doc("a", 0)));
    }

    #[test]
    fn jours_depuis_1970() {
        assert_eq!(days_from_civil(1970, 1, 1), 0);
        assert_eq!(days_from_civil(2000, 3, 1), 11_017);
        assert_eq!(days_from_civil(1969, 12, 31), -1);
    }
}
