//! Les formats de nombres d'Excel (jalon 19), pour l'aperçu des classeurs : une
//! cellule garde sa **valeur** (`45231.5`) et un **code de format**
//! (`dd/mm/yyyy hh:mm`, `#,##0.00 "€"`, `0%`). Sans ce code, une date s'affiche
//! comme son numéro de série, et un pourcentage comme une fraction.
//!
//! # Ce qui est compris
//!
//! - **Sections** séparées par `;` : positif ; négatif ; zéro ; texte. Une
//!   section négative montre la valeur absolue (son signe, s'il y en a un,
//!   est un littéral de la section).
//! - **Nombres** : `0` (chiffre obligatoire), `#` et `?` (facultatifs), `.`
//!   (décimales), `,` entre deux chiffres (milliers) ou à la fin (divise par
//!   mille), `%` (multiplie par cent), `E+00` (notation scientifique).
//! - **Dates et heures** : `yy`, `yyyy`, `m` à `mmmmm`, `d` à `dddd`, `h`, `hh`,
//!   `m`/`mm` après une heure ou avant des secondes (minutes, pas mois), `ss`,
//!   `AM/PM`, `A/P`, et les durées `[h]`, `[mm]`, `[ss]`.
//! - **Littéraux** : `"texte"`, `\x`, `_x` (un espace), `*x` (remplissage :
//!   ignoré), et `$ - + ( ) : / espace` tels quels. `[Red]` et les autres
//!   couleurs sont ignorées ; `[$€-40C]` donne `€`, `[$-40C]` (la langue)
//!   rien.
//! - **Rendu français**, comme sur le Windows de l'auteur : virgule décimale,
//!   espace fine insécable pour les milliers, noms de mois et de jours en
//!   français. Le format intégré 14 (date courte) est `jj/mm/aaaa`, comme
//!   Excel en français.
//!
//! Un code non compris (conditions `[>100]`, fractions `# ?/?`, secondes
//! décimales) donne `None` : l'aperçu montre alors la **valeur brute**, plutôt
//! qu'un affichage inventé.
//!
//! # Les dates d'Excel
//!
//! Le numéro de série compte les jours depuis le 0 janvier 1900, avec un défaut
//! repris de Lotus 1-2-3 : le **29 février 1900**, qui n'a jamais existé, a le
//! numéro 60. Les numéros suivants sont donc décalés d'un jour. Un classeur
//! créé sur les anciens Mac compte depuis le 1er janvier 1904
//! (`<workbookPr date1904="1"/>`), sans ce défaut.

/// Le code de format d'un format intégré d'Excel (ECMA-376, 18.8.30), ou
/// `None` s'il n'en est pas un.
pub fn builtin(id: u32) -> Option<&'static str> {
    Some(match id {
        0 => "General",
        1 => "0",
        2 => "0.00",
        3 => "#,##0",
        4 => "#,##0.00",
        9 => "0%",
        10 => "0.00%",
        11 => "0.00E+00",
        12 => "# ?/?",
        13 => "# ??/??",
        // Date courte : Excel en français l'affiche jj/mm/aaaa.
        14 => "dd/mm/yyyy",
        15 => "d-mmm-yy",
        16 => "d-mmm",
        17 => "mmm-yy",
        18 => "h:mm AM/PM",
        19 => "h:mm:ss AM/PM",
        20 => "h:mm",
        21 => "h:mm:ss",
        22 => "dd/mm/yyyy hh:mm",
        37 => "#,##0 ;(#,##0)",
        38 => "#,##0 ;[Red](#,##0)",
        39 => "#,##0.00;(#,##0.00)",
        40 => "#,##0.00;[Red](#,##0.00)",
        45 => "mm:ss",
        46 => "[h]:mm:ss",
        47 => "mm:ss.0",
        48 => "##0.0E+0",
        49 => "@",
        _ => return None,
    })
}

/// La valeur `value` mise en forme selon `code`, ou `None` si le code n'est
/// pas compris. `date1904` : le classeur compte ses dates depuis 1904.
pub fn format(value: f64, code: &str, date1904: bool) -> Option<String> {
    if !value.is_finite() {
        return None;
    }
    let sections = split_sections(code);
    if sections.is_empty() || sections.len() > 4 {
        return None;
    }
    let (section, value, sign) = if value < 0.0 && sections.len() >= 2 {
        (&sections[1], -value, "")
    } else if value == 0.0 && sections.len() >= 3 {
        (&sections[2], value, "")
    } else if value < 0.0 {
        (&sections[0], -value, "-")
    } else {
        (&sections[0], value, "")
    };
    let tokens = tokenize(section)?;
    if tokens.iter().any(|t| matches!(t, Token::Date(_))) {
        // Une date négative n'existe pas (Excel affiche des ####).
        if sign == "-" {
            return None;
        }
        return format_date(&tokens, value, date1904);
    }
    if tokens.iter().any(|t| matches!(t, Token::General)) {
        let body = general(value);
        return Some(render_around(&tokens, sign, &body));
    }
    if tokens.iter().any(|t| matches!(t, Token::Digit(_))) {
        return format_number(&tokens, value, sign);
    }
    // Rien que du texte (`"-"` pour les zéros, `@`) : la valeur n'est pas montrée.
    let mut out = String::from(sign);
    for t in &tokens {
        match t {
            Token::Literal(s) => out.push_str(s),
            Token::Text => out.push_str(&general(value)),
            _ => {}
        }
    }
    Some(out)
}

/// Le format « Standard » d'Excel : au plus 10 chiffres significatifs, en
/// notation scientifique au-delà de 1E11 ou en deçà de 1E-9.
pub fn general(value: f64) -> String {
    if value == 0.0 {
        return "0".into();
    }
    let magnitude = value.abs();
    if !(1e-9..1e11).contains(&magnitude) {
        let exponent = magnitude.log10().floor() as i32;
        let mantissa = value / 10f64.powi(exponent);
        let mantissa = trim_zeros(&format!("{mantissa:.5}"));
        let sign = if exponent < 0 { '-' } else { '+' };
        return format!("{}E{sign}{:02}", mantissa.replace('.', ","), exponent.abs());
    }
    let digits = 10 - (magnitude.log10().floor() as i32 + 1);
    let decimals = digits.clamp(0, 10) as usize;
    trim_zeros(&format!("{value:.decimals$}")).replace('.', ",")
}

fn trim_zeros(s: &str) -> String {
    if s.contains('.') {
        s.trim_end_matches('0').trim_end_matches('.').to_string()
    } else {
        s.to_string()
    }
}

/// Coupe un code en sections (`;` hors guillemets, crochets et échappements).
fn split_sections(code: &str) -> Vec<String> {
    let mut out = vec![String::new()];
    let (mut quoted, mut bracket, mut escaped) = (false, false, false);
    for c in code.chars() {
        let current = out.last_mut().unwrap();
        if escaped {
            escaped = false;
            current.push(c);
            continue;
        }
        match c {
            '\\' if !quoted => {
                escaped = true;
                current.push(c);
            }
            '"' => {
                quoted = !quoted;
                current.push(c);
            }
            '[' if !quoted => {
                bracket = true;
                current.push(c);
            }
            ']' if !quoted => {
                bracket = false;
                current.push(c);
            }
            ';' if !quoted && !bracket => out.push(String::new()),
            _ => current.push(c),
        }
    }
    out
}

#[derive(Debug, Clone, PartialEq)]
enum Token {
    Literal(String),
    /// `0`, `#` ou `?`.
    Digit(char),
    /// Le point décimal.
    Point,
    /// Une virgule : milliers (entre deux chiffres) ou division par mille.
    Comma,
    Percent,
    /// `E+` (vrai) ou `E-` (faux) : notation scientifique.
    Exponent(bool),
    /// `General` dans une section.
    General,
    /// `@` : la valeur en texte.
    Text,
    Date(DatePart),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum DatePart {
    Year(usize),
    /// `m` : mois ou minutes, décidé après coup (voir [`resolve_minutes`]).
    M(usize),
    Minute(usize),
    Day(usize),
    Hour(usize),
    Second(usize),
    /// `AM/PM` (vrai) ou `A/P` (faux).
    AmPm(bool),
    /// `[h]`, `[mm]`, `[ss]` : durée écoulée.
    ElapsedHours,
    ElapsedMinutes,
    ElapsedSeconds,
}

/// Découpe une section ; `None` pour ce qui n'est pas compris.
fn tokenize(section: &str) -> Option<Vec<Token>> {
    let chars: Vec<char> = section.chars().collect();
    let mut out = Vec::new();
    let mut i = 0;
    let lit = |out: &mut Vec<Token>, s: &str| match out.last_mut() {
        Some(Token::Literal(prev)) => prev.push_str(s),
        _ => out.push(Token::Literal(s.to_string())),
    };
    while i < chars.len() {
        let c = chars[i];
        let rest: String = chars[i..].iter().collect::<String>().to_ascii_lowercase();
        match c {
            '"' => {
                let end = chars[i + 1..].iter().position(|&c| c == '"')? + i + 1;
                lit(&mut out, &chars[i + 1..end].iter().collect::<String>());
                i = end + 1;
            }
            '\\' => {
                lit(&mut out, &chars.get(i + 1)?.to_string());
                i += 2;
            }
            '_' => {
                lit(&mut out, " ");
                i += 2;
            }
            '*' => i += 2,
            '[' => {
                let end = chars[i..].iter().position(|&c| c == ']')? + i;
                let inner: String = chars[i + 1..end].iter().collect();
                let lower = inner.to_ascii_lowercase();
                match lower.as_str() {
                    "h" | "hh" => out.push(Token::Date(DatePart::ElapsedHours)),
                    "m" | "mm" => out.push(Token::Date(DatePart::ElapsedMinutes)),
                    "s" | "ss" => out.push(Token::Date(DatePart::ElapsedSeconds)),
                    _ if inner.starts_with('$') => {
                        // `[$€-40C]` : le symbole ; `[$-40C]` : la langue seule.
                        let symbol = inner[1..].split('-').next().unwrap_or("");
                        if !symbol.is_empty() {
                            lit(&mut out, symbol);
                        }
                    }
                    "black" | "blue" | "cyan" | "green" | "magenta" | "red" | "white" | "yellow" => {}
                    _ if lower.starts_with("color") => {}
                    // Conditions (`[>100]`) et le reste : non compris.
                    _ => return None,
                }
                i = end + 1;
            }
            '0' | '#' | '?' => {
                out.push(Token::Digit(c));
                i += 1;
            }
            '.' => {
                out.push(Token::Point);
                i += 1;
            }
            ',' => {
                out.push(Token::Comma);
                i += 1;
            }
            '%' => {
                out.push(Token::Percent);
                i += 1;
            }
            '@' => {
                out.push(Token::Text);
                i += 1;
            }
            'E' | 'e' if matches!(chars.get(i + 1), Some('+' | '-')) => {
                out.push(Token::Exponent(chars[i + 1] == '+'));
                i += 2;
            }
            _ if rest.starts_with("general") => {
                out.push(Token::General);
                i += 7;
            }
            _ if rest.starts_with("am/pm") => {
                out.push(Token::Date(DatePart::AmPm(true)));
                i += 5;
            }
            _ if rest.starts_with("a/p") => {
                out.push(Token::Date(DatePart::AmPm(false)));
                i += 3;
            }
            'y' | 'Y' | 'm' | 'M' | 'd' | 'D' | 'h' | 'H' | 's' | 'S' => {
                let lower = c.to_ascii_lowercase();
                let n = chars[i..]
                    .iter()
                    .take_while(|x| x.to_ascii_lowercase() == lower)
                    .count();
                out.push(Token::Date(match lower {
                    'y' => DatePart::Year(n),
                    'm' => DatePart::M(n),
                    'd' => DatePart::Day(n),
                    'h' => DatePart::Hour(n),
                    _ => DatePart::Second(n),
                }));
                i += n;
            }
            '$' | '-' | '+' | '(' | ')' | ':' | '/' | ' ' | '€' | '£' | '¥' | '\u{a0}' | '\'' | '!' | '^'
            | '&' | '~' | '{' | '}' | '<' | '>' | '=' => {
                lit(&mut out, &c.to_string());
                i += 1;
            }
            // Une lettre inconnue (`B`, `g`…) : on ne devine pas.
            _ if c.is_alphabetic() => return None,
            _ => {
                lit(&mut out, &c.to_string());
                i += 1;
            }
        }
    }
    resolve_minutes(&mut out);
    Some(out)
}

/// `m` et `mm` sont des **minutes** juste après une heure, ou juste avant des
/// secondes (les littéraux entre deux ne comptent pas) ; sinon, un mois.
fn resolve_minutes(tokens: &mut [Token]) {
    let parts: Vec<(usize, DatePart)> = tokens
        .iter()
        .enumerate()
        .filter_map(|(i, t)| match t {
            Token::Date(p) => Some((i, *p)),
            _ => None,
        })
        .collect();
    for (k, &(i, part)) in parts.iter().enumerate() {
        let DatePart::M(n) = part else { continue };
        if n > 2 {
            continue;
        }
        let after_hour = k > 0 && matches!(parts[k - 1].1, DatePart::Hour(_) | DatePart::ElapsedHours);
        let before_second = parts
            .get(k + 1)
            .is_some_and(|p| matches!(p.1, DatePart::Second(_) | DatePart::ElapsedSeconds));
        if after_hour || before_second {
            tokens[i] = Token::Date(DatePart::Minute(n));
        }
    }
}

const MONTHS: [&str; 12] = [
    "janvier",
    "février",
    "mars",
    "avril",
    "mai",
    "juin",
    "juillet",
    "août",
    "septembre",
    "octobre",
    "novembre",
    "décembre",
];
const MONTHS_SHORT: [&str; 12] = [
    "janv.", "févr.", "mars", "avr.", "mai", "juin", "juil.", "août", "sept.", "oct.", "nov.", "déc.",
];
const DAYS: [&str; 7] = [
    "dimanche", "lundi", "mardi", "mercredi", "jeudi", "vendredi", "samedi",
];
const DAYS_SHORT: [&str; 7] = ["dim.", "lun.", "mar.", "mer.", "jeu.", "ven.", "sam."];

/// Une date du calendrier, avec l'heure.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DateTime {
    pub year: i64,
    pub month: u32,
    pub day: u32,
    /// 0 = dimanche.
    pub weekday: u32,
    pub hour: u32,
    pub minute: u32,
    pub second: u32,
}

/// Le numéro de série d'Excel en date (voir l'en-tête : le faux 29 février
/// 1900 a le numéro 60). Arrondi à la seconde.
pub fn serial_to_date(serial: f64, date1904: bool) -> Option<DateTime> {
    if !(0.0..2_958_466.0).contains(&serial) {
        return None; // au-delà du 31/12/9999
    }
    let total_seconds = (serial * 86_400.0).round() as i64;
    let (days, seconds) = (total_seconds.div_euclid(86_400), total_seconds.rem_euclid(86_400));
    let time = |d: DateTime| DateTime {
        hour: (seconds / 3600) as u32,
        minute: (seconds / 60 % 60) as u32,
        second: (seconds % 60) as u32,
        ..d
    };
    if !date1904 && days == 60 {
        // Le jour qui n'a pas existé : un mercredi, selon Excel.
        return Some(time(DateTime {
            year: 1900,
            month: 2,
            day: 29,
            weekday: 3,
            hour: 0,
            minute: 0,
            second: 0,
        }));
    }
    // Jours depuis le 1er janvier 1970.
    let unix_days = if date1904 {
        days - 24_107 // 1904-01-01
    } else if days < 60 {
        days - 25_568 // 1900-01-01 = numéro 1
    } else {
        days - 25_569 // le décalage du faux 29 février
    };
    let (year, month, day) = civil_from_days(unix_days);
    let weekday = (unix_days + 4).rem_euclid(7) as u32; // 1970-01-01 : un jeudi
    Some(time(DateTime {
        year,
        month,
        day,
        weekday,
        hour: 0,
        minute: 0,
        second: 0,
    }))
}

/// Jours depuis 1970-01-01 → (année, mois, jour) du calendrier grégorien
/// (algorithme de Howard Hinnant).
fn civil_from_days(z: i64) -> (i64, u32, u32) {
    let z = z + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let month = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
    let year = yoe + era * 400 + i64::from(month <= 2);
    (year, month, day)
}

fn format_date(tokens: &[Token], value: f64, date1904: bool) -> Option<String> {
    // Les chiffres, points et pourcentages n'ont pas de sens dans une date
    // (`ss.0` : secondes décimales, non gérées).
    if tokens.iter().any(|t| {
        matches!(
            t,
            Token::Digit(_) | Token::Point | Token::Percent | Token::Exponent(_)
        )
    }) {
        return None;
    }
    let d = serial_to_date(value, date1904)?;
    let twelve = tokens.iter().any(|t| matches!(t, Token::Date(DatePart::AmPm(_))));
    let total_seconds = (value * 86_400.0).round() as i64;
    let mut out = String::new();
    for t in tokens {
        match t {
            Token::Literal(s) => out.push_str(s),
            Token::Comma => out.push(','),
            Token::Date(p) => match *p {
                DatePart::Year(n) if n <= 2 => out.push_str(&format!("{:02}", d.year.rem_euclid(100))),
                DatePart::Year(_) => out.push_str(&format!("{:04}", d.year)),
                DatePart::M(1) => out.push_str(&d.month.to_string()),
                DatePart::M(2) => out.push_str(&format!("{:02}", d.month)),
                DatePart::M(3) => out.push_str(MONTHS_SHORT[d.month as usize - 1]),
                DatePart::M(4) => out.push_str(MONTHS[d.month as usize - 1]),
                DatePart::M(_) => out.push_str(&MONTHS[d.month as usize - 1][..1].to_uppercase()),
                DatePart::Minute(1) => out.push_str(&d.minute.to_string()),
                DatePart::Minute(_) => out.push_str(&format!("{:02}", d.minute)),
                DatePart::Day(1) => out.push_str(&d.day.to_string()),
                DatePart::Day(2) => out.push_str(&format!("{:02}", d.day)),
                DatePart::Day(3) => out.push_str(DAYS_SHORT[d.weekday as usize]),
                DatePart::Day(_) => out.push_str(DAYS[d.weekday as usize]),
                DatePart::Hour(n) => {
                    let h = if twelve { (d.hour + 11) % 12 + 1 } else { d.hour };
                    out.push_str(&if n == 1 { h.to_string() } else { format!("{h:02}") });
                }
                DatePart::Second(1) => out.push_str(&d.second.to_string()),
                DatePart::Second(_) => out.push_str(&format!("{:02}", d.second)),
                DatePart::AmPm(full) => out.push_str(match (d.hour < 12, full) {
                    (true, true) => "AM",
                    (false, true) => "PM",
                    (true, false) => "A",
                    (false, false) => "P",
                }),
                DatePart::ElapsedHours => out.push_str(&(total_seconds / 3600).to_string()),
                DatePart::ElapsedMinutes => out.push_str(&(total_seconds / 60).to_string()),
                DatePart::ElapsedSeconds => out.push_str(&total_seconds.to_string()),
            },
            _ => return None,
        }
    }
    Some(out)
}

/// Le texte avant et après le corps d'un nombre (`General` ou les chiffres).
fn render_around(tokens: &[Token], sign: &str, body: &str) -> String {
    let first = tokens.iter().position(|t| !matches!(t, Token::Literal(_)));
    let last = tokens.iter().rposition(|t| !matches!(t, Token::Literal(_)));
    let mut out = String::new();
    let lits = |range: &[Token], out: &mut String| {
        for t in range {
            if let Token::Literal(s) = t {
                out.push_str(s);
            }
        }
    };
    match (first, last) {
        (Some(f), Some(l)) => {
            lits(&tokens[..f], &mut out);
            out.push_str(sign);
            out.push_str(body);
            lits(&tokens[l + 1..], &mut out);
        }
        _ => {
            out.push_str(sign);
            out.push_str(body);
        }
    }
    out
}

fn format_number(tokens: &[Token], value: f64, sign: &str) -> Option<String> {
    // Le corps du nombre : du premier au dernier jeton qui n'est pas un littéral.
    let first = tokens.iter().position(|t| !matches!(t, Token::Literal(_)))?;
    let last = tokens.iter().rposition(|t| !matches!(t, Token::Literal(_)))?;
    let body = &tokens[first..=last];
    // Un littéral au milieu du nombre (`0-00`), une fraction ou un texte : non gérés.
    if body.iter().any(|t| {
        matches!(
            t,
            Token::Literal(_) | Token::Text | Token::General | Token::Date(_)
        )
    }) {
        // Sauf le pourcentage collé après un espace (`0 %`) : rare, non géré.
        return None;
    }
    let percents = tokens.iter().filter(|t| matches!(t, Token::Percent)).count();
    let mut value = value * 100f64.powi(percents as i32);

    let exp_at = body.iter().position(|t| matches!(t, Token::Exponent(_)));
    let (mantissa_part, exponent_part) = match exp_at {
        Some(e) => (&body[..e], Some(&body[e..])),
        None => (body, None),
    };
    let point = mantissa_part.iter().position(|t| matches!(t, Token::Point));
    let (int_part, frac_part) = match point {
        Some(p) => (&mantissa_part[..p], &mantissa_part[p + 1..]),
        None => (mantissa_part, &[][..]),
    };
    // Virgules à la fin de la partie entière : division par mille.
    let trailing_commas = int_part
        .iter()
        .rev()
        .take_while(|t| matches!(t, Token::Comma | Token::Percent))
        .filter(|t| matches!(t, Token::Comma))
        .count();
    let int_digits: Vec<char> = int_part
        .iter()
        .filter_map(|t| if let Token::Digit(c) = t { Some(*c) } else { None })
        .collect();
    let grouping = {
        let last_digit = int_part.iter().rposition(|t| matches!(t, Token::Digit(_)));
        let first_digit = int_part.iter().position(|t| matches!(t, Token::Digit(_)));
        match (first_digit, last_digit) {
            (Some(f), Some(l)) => int_part[f..l].iter().any(|t| matches!(t, Token::Comma)),
            _ => false,
        }
    };
    let frac_digits: Vec<char> = frac_part
        .iter()
        .filter_map(|t| if let Token::Digit(c) = t { Some(*c) } else { None })
        .collect();
    value /= 1000f64.powi(trailing_commas as i32);

    let mut exponent_text = String::new();
    if let Some(exp) = exponent_part {
        let Token::Exponent(plus) = exp[0] else {
            return None;
        };
        let exp_digits = exp[1..]
            .iter()
            .filter(|t| matches!(t, Token::Digit(_)))
            .count()
            .max(1);
        // Mantisse : autant de chiffres entiers que de jetons entiers (au moins 1).
        let int_width = int_digits.len().max(1) as i32;
        let exponent = if value == 0.0 {
            0
        } else {
            value.log10().floor() as i32 - (int_width - 1)
        };
        value /= 10f64.powi(exponent);
        let sign = if exponent < 0 {
            "-"
        } else if plus {
            "+"
        } else {
            ""
        };
        exponent_text = format!("E{sign}{:0width$}", exponent.abs(), width = exp_digits);
    }

    let decimals = frac_digits.len();
    let rounded = round_fixed(value, decimals);
    let (int_str, frac_str) = rounded.split_once('.').unwrap_or((&rounded, ""));
    // Partie entière : au moins autant de chiffres que de `0`.
    let zeros = int_digits.iter().filter(|&&c| c == '0').count();
    let mut int_str = int_str.trim_start_matches('0').to_string();
    while int_str.len() < zeros {
        int_str.insert(0, '0');
    }
    if grouping {
        int_str = group_thousands(&int_str);
    }
    // Décimales : les `#` et `?` de la fin tombent s'ils valent zéro.
    let mut frac: Vec<char> = frac_str.chars().collect();
    while let (Some('0'), Some(&slot)) = (frac.last(), frac_digits.get(frac.len().saturating_sub(1))) {
        if slot == '0' {
            break;
        }
        frac.pop();
    }
    let mut number = int_str;
    if point.is_some() && !frac.is_empty() {
        number.push(',');
        number.extend(frac);
    } else if point.is_some() && decimals == 0 {
        // `0.` : Excel garde le séparateur.
        number.push(',');
    }
    number.push_str(&exponent_text);
    // `%` placés dans le corps : à la fin du nombre.
    for _ in 0..body.iter().filter(|t| matches!(t, Token::Percent)).count() {
        number.push('%');
    }
    let shown_zero = number.chars().all(|c| matches!(c, '0' | ',' | '%' | '\u{202f}')) || number.is_empty();
    let sign = if shown_zero { "" } else { sign };
    let mut out = String::new();
    for t in &tokens[..first] {
        if let Token::Literal(s) = t {
            out.push_str(s);
        }
    }
    out.push_str(sign);
    out.push_str(&number);
    for t in &tokens[last + 1..] {
        match t {
            Token::Literal(s) => out.push_str(s),
            Token::Percent => out.push('%'),
            _ => {}
        }
    }
    Some(out)
}

/// `value` arrondi à `decimals` décimales comme Excel : la moitié s'éloigne de
/// zéro (`12,5` → `13`), là où le format de Rust arrondit au pair (`12`).
fn round_fixed(value: f64, decimals: usize) -> String {
    let scale = 10f64.powi(decimals as i32);
    let scaled = (value * scale).round();
    if scaled.abs() < 1e17 {
        let n = scaled.abs() as u64;
        let digits = format!("{n:0width$}", width = decimals + 1);
        let (int, frac) = digits.split_at(digits.len() - decimals);
        let sign = if scaled < 0.0 { "-" } else { "" };
        return if decimals == 0 {
            format!("{sign}{int}")
        } else {
            format!("{sign}{int}.{frac}")
        };
    }
    format!("{value:.decimals$}")
}

/// `1234567` → `1 234 567` (espace fine insécable, comme Excel en français).
fn group_thousands(digits: &str) -> String {
    let n = digits.len();
    let mut out = String::with_capacity(n + n / 3 * 3);
    for (i, c) in digits.chars().enumerate() {
        if i > 0 && (n - i).is_multiple_of(3) {
            out.push('\u{202f}');
        }
        out.push(c);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn f(value: f64, code: &str) -> Option<String> {
        format(value, code, false)
    }
    const NB: &str = "\u{202f}";

    #[test]
    fn nombres() {
        assert_eq!(f(1234.567, "0").as_deref(), Some("1235"));
        assert_eq!(f(1234.567, "0.00").as_deref(), Some("1234,57"));
        assert_eq!(f(1234567.891, "#,##0.00"), Some(format!("1{NB}234{NB}567,89")));
        assert_eq!(f(0.5, "#.##").as_deref(), Some(",5"));
        assert_eq!(f(1.5, "0.0#").as_deref(), Some("1,5"));
        assert_eq!(f(1.256, "0.0#").as_deref(), Some("1,26"));
        assert_eq!(f(7.0, "000").as_deref(), Some("007"));
        assert_eq!(f(0.256, "0%").as_deref(), Some("26%"));
        assert_eq!(f(0.256, "0.0%").as_deref(), Some("25,6%"));
        assert_eq!(f(12345.0, "0.00E+00").as_deref(), Some("1,23E+04"));
        assert_eq!(f(0.00012, "0.00E+00").as_deref(), Some("1,20E-04"));
        assert_eq!(f(12_500_000.0, "#,##0,,\" M\"").as_deref(), Some("13 M"));
        assert_eq!(f(-5.0, "0").as_deref(), Some("-5"));
        assert_eq!(f(-0.004, "0.00").as_deref(), Some("0,00"), "pas de -0,00");
    }

    #[test]
    fn sections_couleurs_monnaies() {
        assert_eq!(f(-1234.0, "#,##0 ;(#,##0)"), Some(format!("(1{NB}234)")));
        assert_eq!(f(1234.0, "#,##0 ;[Red](#,##0)"), Some(format!("1{NB}234 ")));
        assert_eq!(f(-3.0, "0.00;[Red]-0.00").as_deref(), Some("-3,00"));
        assert_eq!(f(0.0, "0;-0;\"zéro\"").as_deref(), Some("zéro"));
        assert_eq!(f(12.5, "#,##0.00 \"€\"").as_deref(), Some("12,50 €"));
        assert_eq!(f(12.5, "#,##0.00 [$€-40C]").as_deref(), Some("12,50 €"));
        assert_eq!(f(12.5, "[$-40C]0.0").as_deref(), Some("12,5"));
        assert_eq!(f(12.5, "\\$0.00").as_deref(), Some("$12,50"));
        assert_eq!(f(3.0, "0_)").as_deref(), Some("3 "));
        assert_eq!(f(3.0, "General").as_deref(), Some("3"));
        assert_eq!(f(-3.5, "General").as_deref(), Some("-3,5"));
        // Non compris : la valeur brute sera montrée.
        assert_eq!(f(150.0, "[>100]0;0.0"), None);
        assert_eq!(f(0.5, "# ?/?"), None);
        assert_eq!(f(1.0, "0 B"), None);
    }

    #[test]
    fn dates_et_heures() {
        // 45231 = 1er novembre 2023 (un mercredi) ; ,75 = 18 h.
        assert_eq!(f(45231.0, "dd/mm/yyyy").as_deref(), Some("01/11/2023"));
        assert_eq!(f(45231.0, "d mmmm yyyy").as_deref(), Some("1 novembre 2023"));
        assert_eq!(f(45231.0, "dddd d mmm yy").as_deref(), Some("mercredi 1 nov. 23"));
        assert_eq!(f(45231.0, "mmmmm").as_deref(), Some("N"));
        assert_eq!(
            f(45231.75, "dd/mm/yyyy hh:mm").as_deref(),
            Some("01/11/2023 18:00")
        );
        assert_eq!(f(45231.75, "h:mm AM/PM").as_deref(), Some("6:00 PM"));
        assert_eq!(f(0.5, "h:mm A/P").as_deref(), Some("12:00 P"));
        // `m` : minutes après une heure ou avant des secondes, sinon mois.
        assert_eq!(f(45231.0 + 0.5 + 5.0 / 1440.0, "h:m").as_deref(), Some("12:5"));
        assert_eq!(f(45231.0 + 65.0 / 86400.0, "mm:ss").as_deref(), Some("01:05"));
        assert_eq!(f(45231.0, "m/yy").as_deref(), Some("11/23"));
        // Durées.
        assert_eq!(f(1.5, "[h]:mm:ss").as_deref(), Some("36:00:00"));
        assert_eq!(f(0.25, "[mm]").as_deref(), Some("360"));
        // Secondes décimales : non gérées.
        assert_eq!(f(0.25, "mm:ss.0"), None);
        assert_eq!(f(-1.0, "dd/mm/yyyy"), None);
    }

    #[test]
    fn calendrier_d_excel() {
        let d = |s: f64| {
            let x = serial_to_date(s, false).unwrap();
            (x.year, x.month, x.day)
        };
        assert_eq!(d(1.0), (1900, 1, 1));
        assert_eq!(d(59.0), (1900, 2, 28));
        assert_eq!(d(60.0), (1900, 2, 29), "le jour qui n'a pas existé");
        assert_eq!(d(61.0), (1900, 3, 1));
        assert_eq!(d(36526.0), (2000, 1, 1));
        assert_eq!(d(2_958_465.0), (9999, 12, 31));
        assert_eq!(serial_to_date(2_958_466.0, false), None);
        // 1904 : le numéro 0 est le 1er janvier 1904.
        let x = serial_to_date(0.0, true).unwrap();
        assert_eq!((x.year, x.month, x.day), (1904, 1, 1));
        assert_eq!(
            format(43_769.0, "dd/mm/yyyy", true).as_deref(),
            Some("01/11/2023")
        );
        // Jours de la semaine : le 1er janvier 2000 était un samedi.
        assert_eq!(serial_to_date(36526.0, false).unwrap().weekday, 6);
        // Arrondi à la seconde.
        let t = serial_to_date(0.999_999_9, false).unwrap();
        assert_eq!((t.day, t.hour, t.minute, t.second), (1, 0, 0, 0));
    }

    #[test]
    fn standard() {
        assert_eq!(general(0.1 + 0.2), "0,3");
        assert_eq!(general(1234.0), "1234");
        assert_eq!(general(1.0 / 3.0), "0,3333333333");
        assert_eq!(general(123_456_789_012.0), "1,23457E+11");
        assert_eq!(general(-2.5), "-2,5");
        assert_eq!(builtin(14), Some("dd/mm/yyyy"));
        assert_eq!(builtin(7), None);
    }
}
