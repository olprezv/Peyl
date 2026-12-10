//! Filtres de requête (jalon 11) : `type:` et `modifié:` ; jalon 18 : `taille:`
//! et `dans:`.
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
//! taille:>10mo          plus de 10 Mo (aussi : >=, <, <=)
//! taille:2mo..20mo      de 2 à 20 Mo, bornes comprises
//! taille:1,5mo          environ 1,5 Mo : à la précision tapée (1,45 à 1,55 Mo)
//! -taille:<1ko          tout sauf les fichiers de moins de 1 Ko
//! dans:Maths            un dossier parent dont le nom contient « maths »
//! dans:"Web Prog"       avec des espaces : entre guillemets
//! -dans:Archives        sauf ce qui est dans un dossier « …archives… »
//! ```
//!
//! Les filtres sont retirés du texte **avant** l'analyse syntaxique : ils ne
//! sont pas des mots, et s'appliquent à toute la requête (un `ET` implicite,
//! même avec `OR` ailleurs). Ils portent sur ce que l'index sait déjà de
//! chaque document (son chemin, sa taille, sa date) : aucune donnée de plus
//! sur disque.
//!
//! Les tailles sont en unités de 1 024, comme l'explorateur et Windows
//! (`ko`, `mo`, `go`, `to` ; en anglais `kb`, `mb`… ; `o`, `b` ou rien :
//! des octets), sans casse, avec une virgule ou un point décimal.
//! Une requête faite **seulement** de filtres liste tous les documents qui y
//! répondent (`type:pdf modifié:7j` : les PDF de la semaine).
//!
//! Les clés s'écrivent avec ou sans accent (`modifie:`), en anglais
//! (`modified:`, `size:`, `in:`) ; `ext:` vaut `type:`.

use std::path::{Component, Path};
use std::time::{SystemTime, UNIX_EPOCH};

use crate::analysis::normalize::{fold_accents, lowercase, lowercase_into};
use crate::index::{DocMeta, FileStamp};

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
    /// Intervalles de tailles `[min, max]` en octets, bornes comprises ; tous
    /// doivent être respectés (jalon 18).
    pub sizes: Vec<(u64, u64)>,
    /// Intervalles exclus (`-taille:`) : aucun ne doit l'être.
    pub not_sizes: Vec<(u64, u64)>,
    /// Textes (minuscules sans accents) dont chacun doit se trouver dans le
    /// nom d'un dossier parent (`dans:`).
    pub within: Vec<String>,
    /// Textes exclus (`-dans:`) : aucun dossier parent ne doit les contenir.
    pub not_within: Vec<String>,
}

impl Filters {
    pub fn is_empty(&self) -> bool {
        self.types.is_empty()
            && self.not_types.is_empty()
            && self.modified.is_empty()
            && self.sizes.is_empty()
            && self.not_sizes.is_empty()
            && self.within.is_empty()
            && self.not_within.is_empty()
    }

    /// Les dossiers sont-ils écartés d'office ? Un dossier n'a ni extension
    /// ni taille (le catalogue lui donne 0) : `type:` et `taille:` ne
    /// gardent que des fichiers.
    pub fn files_only(&self) -> bool {
        !self.types.is_empty() || !self.sizes.is_empty() || !self.not_sizes.is_empty()
    }

    /// Le document répond-il à tous les filtres ?
    pub fn matches(&self, doc: &DocMeta) -> bool {
        self.matches_file(&doc.path, &doc.stamp)
    }

    /// Un fichier (chemin, taille et date) répond-il à tous les filtres ?
    /// Jalon 17 : aussi pour les fichiers hors de l'index (recherche par nom).
    pub fn matches_file(&self, path: &Path, stamp: &FileStamp) -> bool {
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
        let modified = i64::try_from(stamp.modified_ns).unwrap_or(i64::MAX);
        if !self
            .modified
            .iter()
            .all(|&(lo, hi)| lo <= modified && modified < hi)
        {
            return false;
        }
        let size = stamp.size;
        if !self.sizes.iter().all(|&(lo, hi)| lo <= size && size <= hi)
            || self.not_sizes.iter().any(|&(lo, hi)| lo <= size && size <= hi)
        {
            return false;
        }
        if self.within.is_empty() && self.not_within.is_empty() {
            return true;
        }
        self.matches_folders(path)
    }

    /// `dans:` et `-dans:` : les noms des dossiers parents de `path` (sans
    /// le lecteur, sans le nom du fichier), en minuscules sans accents. Un nom
    /// ASCII (le cas courant) n'alloue rien.
    fn matches_folders(&self, path: &Path) -> bool {
        let mut found = vec![false; self.within.len()];
        let mut lower = String::new();
        let mut folded;
        let parents = path.parent().map(Path::components).into_iter().flatten();
        for component in parents {
            let Component::Normal(name) = component else {
                continue;
            };
            lowercase_into(&name.to_string_lossy(), &mut lower);
            let key: &str = if lower.is_ascii() {
                &lower
            } else {
                folded = fold_accents(&lower);
                &folded
            };
            if self.not_within.iter().any(|n| key.contains(n.as_str())) {
                return false;
            }
            for (seen, needle) in found.iter_mut().zip(&self.within) {
                *seen |= key.contains(needle.as_str());
            }
        }
        found.iter().all(|&seen| seen)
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
    // `dans:"Web Prog"` : les guillemets qui suivent `dans:` font partie du
    // filtre (sa valeur), pas d'une phrase.
    let mut in_value_quotes = false;
    for c in input.chars() {
        if in_value_quotes {
            in_value_quotes = c != '"';
            if in_value_quotes {
                word.push(c);
            }
        } else if in_quotes {
            rest.push(c);
            in_quotes = c != '"';
        } else if c == '"' && quoted_value_key(&word) {
            in_value_quotes = true;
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

/// `word` est-il une clé de `dans:` sans valeur encore (`dans:`, `-in:`) ?
fn quoted_value_key(word: &str) -> bool {
    let key = word.strip_prefix('-').unwrap_or(word);
    key.strip_suffix(':')
        .is_some_and(|k| matches!(k.to_lowercase().as_str(), "dans" | "in"))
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
        "taille" | "size" => {
            let range = size_range(value)?;
            if negated {
                filters.not_sizes.push(range);
            } else {
                filters.sizes.push(range);
            }
            Ok(true)
        }
        "dans" | "in" => {
            let needle = fold_accents(&lowercase(value.trim()));
            if needle.is_empty() {
                return Err(FilterError(
                    "dans: attend un nom de dossier (dans:Maths, dans:\"Web Prog\")".into(),
                ));
            }
            if needle.contains(['\\', '/']) {
                return Err(FilterError(format!(
                    "dans:{value} : un seul nom de dossier, sans \\ ni / (dans:Maths dans:TD)"
                )));
            }
            if negated {
                filters.not_within.push(needle);
            } else {
                filters.within.push(needle);
            }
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
                .map(|n| n.saturating_mul(7))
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

/// L'intervalle `[min, max]` (octets, bornes comprises) d'un `taille:`.
///
/// - `>10mo`, `>=10mo`, `<10mo`, `<=10mo` : par rapport à 10 Mo exactement ;
/// - `2mo..20mo` : de 2 à 20 Mo, bornes comprises (`..20mo`, `2mo..` aussi) ;
/// - `10mo` seul : « à peu près », à la précision tapée, comme l'explorateur
///   arrondit ce qu'il affiche : `10mo` va de 9,5 à 10,5 Mo (exclu), `1,5mo`
///   de 1,45 à 1,55 Mo, `500` de 499,5 à 500,5 octets (donc 500 tout rond).
fn size_range(value: &str) -> Result<(u64, u64), FilterError> {
    let bad = || {
        FilterError(format!(
            "taille « {value} » non comprise (exemples : >10mo, <500ko, 2mo..20mo, 1,5go)"
        ))
    };
    if let Some((a, b)) = value.split_once("..") {
        let lo = if a.is_empty() { Some(0.0) } else { size_bytes(a) };
        let hi = if b.is_empty() {
            Some(f64::INFINITY)
        } else {
            size_bytes(b)
        };
        let (lo, hi) = (lo.ok_or_else(bad)?, hi.ok_or_else(bad)?);
        if a.is_empty() && b.is_empty() || lo > hi {
            return Err(bad());
        }
        return Ok((ceil_bytes(lo), floor_bytes(hi)));
    }
    let (op, text) = [">=", "<=", ">", "<"]
        .iter()
        .find_map(|op| value.strip_prefix(op).map(|t| (*op, t)))
        .unwrap_or(("", value));
    let (number, decimals, unit) = size_parts(text).ok_or_else(bad)?;
    let bytes = number * unit;
    Ok(match op {
        // Entre deux octets entiers : `>10.5` commence à 11, `<=10.5` finit à 10.
        ">" => (floor_bytes(bytes).saturating_add(1), u64::MAX),
        ">=" => (ceil_bytes(bytes), u64::MAX),
        "<" => {
            let below = ceil_bytes(bytes);
            if below == 0 {
                return Err(bad());
            }
            (0, below - 1)
        }
        "<=" => (0, floor_bytes(bytes)),
        _ => {
            // La moitié du dernier chiffre tapé, de part et d'autre.
            let half = 0.5 * 10f64.powi(-decimals) * unit;
            let hi = ceil_bytes(bytes + half);
            (ceil_bytes((bytes - half).max(0.0)), hi.saturating_sub(1))
        }
    })
}

/// Une taille (`10mo`, `1,5 Go`) en octets.
fn size_bytes(text: &str) -> Option<f64> {
    size_parts(text).map(|(number, _, unit)| number * unit)
}

/// `1,5mo` → (1,5 ; 1 décimale ; 1 048 576).
fn size_parts(text: &str) -> Option<(f64, i32, f64)> {
    let text = text.trim().to_lowercase();
    let split = text
        .find(|c: char| !(c.is_ascii_digit() || c == ',' || c == '.'))
        .unwrap_or(text.len());
    let (digits, unit) = text.split_at(split);
    let digits = digits.replace(',', ".");
    let decimals = digits.split_once('.').map_or(0, |(_, d)| d.len());
    if digits.is_empty() || digits.starts_with('.') || digits.matches('.').count() > 1 {
        return None;
    }
    let number: f64 = digits.parse().ok()?;
    // `ko`, `kb`, `kio`, `kib`, `k` ; `o`, `b` ou rien : des octets.
    let prefix = unit.trim();
    let prefix = prefix.strip_suffix(['o', 'b']).unwrap_or(prefix);
    let prefix = prefix.strip_suffix('i').unwrap_or(prefix);
    let power = match prefix {
        "" => 0,
        "k" => 1,
        "m" => 2,
        "g" => 3,
        "t" => 4,
        _ => return None,
    };
    let decimals = i32::try_from(decimals).ok()?;
    number
        .is_finite()
        .then_some((number, decimals, 1024f64.powi(power)))
}

fn ceil_bytes(bytes: f64) -> u64 {
    // `as` sature : une taille démesurée donne u64::MAX.
    bytes.ceil() as u64
}

fn floor_bytes(bytes: f64) -> u64 {
    bytes.floor() as u64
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
        // Un nombre démesuré : borné (tout depuis toujours), sans débordement.
        let (_, huge) = split_at("modifié:2000000000000000000s", now).unwrap();
        assert!(huge.matches(&doc("a.txt", 0)));
        let (_, not) = split_at("-type:md", now).unwrap();
        assert!(not.matches(&doc("a.txt", 0)) && !not.matches(&doc("a.md", 0)));
        assert!(Filters::default().matches(&doc("a", 0)));
    }

    const KO: u64 = 1024;
    const MO: u64 = 1024 * 1024;

    fn sized(path: &str, size: u64) -> DocMeta {
        let mut d = doc(path, 0);
        d.stamp.size = size;
        d
    }

    #[test]
    fn tailles_unites_et_bornes() {
        let range = |v: &str| split(&format!("taille:{v}")).unwrap().1.sizes[0];
        assert_eq!(range(">10mo"), (10 * MO + 1, u64::MAX));
        assert_eq!(range(">=10mo"), (10 * MO, u64::MAX));
        assert_eq!(range("<500ko"), (0, 500 * KO - 1));
        assert_eq!(range("<=500ko"), (0, 500 * KO));
        assert_eq!(range("2mo..20mo"), (2 * MO, 20 * MO), "bornes comprises");
        assert_eq!(range("..1ko"), (0, KO));
        assert_eq!(range("1go.."), (1024 * MO, u64::MAX));
        // Unités : français, anglais, binaire, sans casse ; octets sans unité.
        for same in [
            "1mo", "1MO", "1Mb", "1mib", "1m", "1024ko", "1048576", "1048576o", "1048576B",
        ] {
            assert_eq!(range(&format!(">={same}")).0, MO, "{same}");
        }
        assert_eq!(range(">=1to").0, 1024 * 1024 * MO);
        // Virgule ou point décimal.
        assert_eq!(range(">=1,5mo"), range(">=1.5mo"));
        assert_eq!(range(">=1,5mo").0, 3 * MO / 2);
        // Entre deux octets entiers.
        assert_eq!(range(">10.5").0, 11);
        assert_eq!(range("<=10.5").1, 10);
        // Démesuré : saturé, pas de panique.
        assert_eq!(range(">=99999999to").0, u64::MAX);
        for bad in [
            "",
            "mo",
            "10xo",
            "-5",
            "1,2,3mo",
            ",5mo",
            "<0",
            "20mo..2mo",
            "..",
            "1mo..x",
        ] {
            assert!(split(&format!("taille:{bad}")).is_err(), "{bad}");
        }
        assert_eq!(split("size:>1kb").unwrap().1, split("taille:>1ko").unwrap().1);
    }

    #[test]
    fn taille_seule_a_peu_pres() {
        let range = |v: &str| split(&format!("taille:{v}")).unwrap().1.sizes[0];
        // `10mo` : de 9,5 Mo à 10,5 Mo (exclu).
        assert_eq!(range("10mo"), (19 * MO / 2, 21 * MO / 2 - 1));
        // Une décimale : une précision dix fois plus fine.
        let (lo, hi) = range("1,5mo");
        assert_eq!((lo, hi + 1), (1_520_436, 1_625_293));
        // Des octets : exactement.
        assert_eq!(range("500"), (500, 500));
        assert_eq!(range("0"), (0, 0));
        let (_, f) = split("taille:10mo").unwrap();
        assert!(f.matches(&sized("a.pdf", 10 * MO + 400 * KO)));
        assert!(!f.matches(&sized("a.pdf", 10 * MO + 600 * KO)));
        assert!(f.matches(&sized("a.pdf", 19 * MO / 2)));
        assert!(!f.matches(&sized("a.pdf", 19 * MO / 2 - 1)));
    }

    #[test]
    fn taille_correspondance_et_negation() {
        let (rest, f) = split("fourier taille:>1mo -taille:>10mo").unwrap();
        assert_eq!(rest, "fourier");
        assert!(f.matches(&sized("a.pdf", 2 * MO)));
        assert!(!f.matches(&sized("a.pdf", MO)), "1 Mo pile n'est pas > 1 Mo");
        assert!(!f.matches(&sized("a.pdf", 11 * MO)), "exclu par -taille:");
        let (_, not) = split("NOT taille:<1ko").unwrap();
        assert_eq!(not.not_sizes, [(0, KO - 1)]);
        assert!(!not.matches(&sized("a", 10)) && not.matches(&sized("a", KO)));
        assert!(f.files_only() && not.files_only());
        assert!(!split("modifié:2025 -type:md").unwrap().1.files_only());
    }

    // Chemins Windows (lecteur, barres obliques inverses).
    #[cfg(windows)]
    #[test]
    fn dans_un_dossier() {
        let (rest, f) = split("fourier dans:maths").unwrap();
        assert_eq!(rest, "fourier");
        assert_eq!(f.within, ["maths"]);
        assert!(f.matches(&doc(r"C:\Cours\Maths\td.pdf", 0)));
        assert!(
            f.matches(&doc(r"C:\Cours\MATHS2\Chap 1\td.pdf", 0)),
            "contient, sous-dossier"
        );
        assert!(
            !f.matches(&doc(r"C:\Cours\Physique\maths.pdf", 0)),
            "pas le nom du fichier"
        );
        // Sans accents, des deux côtés.
        let (_, f) = split("dans:Équations").unwrap();
        assert!(f.matches(&doc(r"C:\Cours\equations diff\a.md", 0)));
        let (_, f) = split("dans:equations").unwrap();
        assert!(f.matches(&doc(r"C:\Cours\Équations\a.md", 0)));
        // Plusieurs : tous requis, dans des dossiers différents ou le même.
        let (_, f) = split("dans:cours dans:td").unwrap();
        assert!(f.matches(&doc(r"C:\Cours\Maths\TD3\a.pdf", 0)));
        assert!(!f.matches(&doc(r"C:\Cours\Maths\a.pdf", 0)));
        // Exclusion.
        let (_, f) = split("dans:cours -dans:archive").unwrap();
        assert!(f.matches(&doc(r"C:\Cours\Maths\a.pdf", 0)));
        assert!(!f.matches(&doc(r"C:\Cours\Archives 2023\a.pdf", 0)));
        assert_eq!(split("NOT dans:x").unwrap().1.not_within, ["x"]);
        assert_eq!(split("in:x").unwrap().1, split("DANS:x").unwrap().1);
        // Le lecteur n'est pas un dossier.
        assert!(!split("dans:c").unwrap().1.matches(&doc(r"C:\a.txt", 0)));
        for bad in [
            "dans:",
            "dans:\"\"",
            "-dans:",
            "dans:a\\b",
            "dans:a/b",
            "dans:\"  \"",
        ] {
            assert!(split(bad).is_err(), "{bad}");
        }
    }

    // Chemins Windows (lecteur, barres obliques inverses).
    #[cfg(windows)]
    #[test]
    fn dans_entre_guillemets() {
        let (rest, f) = split("cours dans:\"Web Prog\" \"type:x\" b").unwrap();
        assert_eq!(rest, "cours \"type:x\" b", "la phrase reste une phrase");
        assert_eq!(f.within, ["web prog"]);
        assert!(f.matches(&doc(r"D:\Études\Web Programming\tp.html", 0)));
        let (rest, f) = split("NOT dans:\"Web Prog\" x").unwrap();
        assert_eq!(
            (rest.as_str(), f.not_within.as_slice()),
            ("x", &["web prog".to_string()][..])
        );
        let (_, f) = split("-dans:\"a b\"").unwrap();
        assert_eq!(f.not_within, ["a b"]);
        // Guillemet non fermé : jusqu'au bout.
        assert_eq!(split("x dans:\"Web Prog").unwrap().1.within, ["web prog"]);
        // Un « dans: » à l'intérieur d'une phrase reste du texte.
        let (rest, f) = split("\"dans:a b\"").unwrap();
        assert!(f.is_empty());
        assert_eq!(rest, "\"dans:a b\"");
    }

    #[test]
    fn jours_depuis_1970() {
        assert_eq!(days_from_civil(1970, 1, 1), 0);
        assert_eq!(days_from_civil(2000, 3, 1), 11_017);
        assert_eq!(days_from_civil(1969, 12, 31), -1);
    }
}
