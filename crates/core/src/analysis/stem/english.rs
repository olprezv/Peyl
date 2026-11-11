//! Racinisation anglaise : traduction de `english.sbl` (Snowball « Porter2 »).
//!
//! Étapes : exceptions sur le mot entier, prélude (`y` consonne → `Y`), zones
//! R1/R2, puis les étapes 1a à 5 qui retirent les suffixes de la fin vers le
//! début, et enfin le postlude (`Y` → `y`).

use super::{gopast, longest_suffix, replace, suffix_start};

fn is_v(c: char) -> bool {
    matches!(c, 'a' | 'e' | 'i' | 'o' | 'u' | 'y')
}

fn is_v_wxy(c: char) -> bool {
    is_v(c) || matches!(c, 'w' | 'x' | 'Y')
}

/// Racinise un mot anglais déjà en minuscules.
pub fn stem(word: &str) -> String {
    if let Some(special) = exception1(word) {
        return special.to_string();
    }
    let mut s: Vec<char> = word.chars().collect();
    if s.len() < 3 {
        return word.to_string();
    }
    let y_found = prelude(&mut s);
    let (p1, p2) = mark_regions(&s);

    step_1a(&mut s);
    step_1b(&mut s, p1);
    step_1c(&mut s);
    step_2(&mut s, p1);
    step_3(&mut s, p1, p2);
    step_4(&mut s, p2);
    step_5(&mut s, p1, p2);

    s.into_iter()
        .map(|c| if y_found && c == 'Y' { 'y' } else { c })
        .collect()
}

/// Mots traités à part, comparés au mot entier.
fn exception1(word: &str) -> Option<&str> {
    Some(match word {
        "skis" => "ski",
        "skies" => "sky",
        "idly" => "idl",
        "gently" => "gentl",
        "ugly" => "ugli",
        "early" => "earli",
        "only" => "onli",
        "singly" => "singl",
        "sky" | "news" | "howe" | "atlas" | "cosmos" | "bias" | "andes" => word,
        _ => return None,
    })
}

/// Retire une apostrophe initiale et marque les `y` consonnes (`Y`).
/// Renvoie vrai si au moins un `Y` a été posé.
fn prelude(s: &mut Vec<char>) -> bool {
    if s.first() == Some(&'\'') {
        s.remove(0);
    }
    let mut found = false;
    if s.first() == Some(&'y') {
        s[0] = 'Y';
        found = true;
    }
    for i in 1..s.len() {
        if s[i] == 'y' && is_v(s[i - 1]) {
            s[i] = 'Y';
            found = true;
        }
    }
    found
}

fn mark_regions(s: &[char]) -> (usize, usize) {
    let n = s.len();
    const PREFIXES: &[&str] = &[
        "gener", "commun", "arsen", "past", "univers", "later", "emerg", "organ", "inter",
    ];
    let special = PREFIXES
        .iter()
        .filter(|p| s.iter().copied().take(p.len()).eq(p.chars()))
        .map(|p| p.len())
        .max();
    let p1 = special.or_else(|| gopast(s, 0, is_v).and_then(|i| gopast(s, i, |c| !is_v(c))));
    match p1 {
        None => (n, n),
        Some(p1) => {
            let p2 = gopast(s, p1, is_v)
                .and_then(|i| gopast(s, i, |c| !is_v(c)))
                .unwrap_or(n);
            (p1, p2)
        }
    }
}

/// Syllabe courte se terminant à `c` : consonne-voyelle-consonne (la dernière
/// consonne n'étant ni `w`, `x` ni `Y`), ou voyelle-consonne en début de mot,
/// ou `past`. (En mode arrière, Snowball lit de droite à gauche.)
fn shortv(s: &[char], c: usize) -> bool {
    (c >= 3 && !is_v_wxy(s[c - 1]) && is_v(s[c - 2]) && !is_v(s[c - 3]))
        || (c == 2 && is_v(s[0]) && !is_v(s[1]))
        || suffix_start(s, c, 0, "past").is_some()
}

/// Pluriels et possessifs.
fn step_1a(s: &mut Vec<char>) {
    if let Some((_, b)) = longest_suffix(s, s.len(), 0, &["'", "'s", "'s'"]) {
        s.truncate(b);
    }
    let end = s.len();
    match longest_suffix(s, end, 0, &["sses", "ied", "ies", "s", "us", "ss"]) {
        Some(("sses", b)) => replace(s, b, end, "ss"),
        Some(("ied" | "ies", b)) => replace(s, b, end, if b >= 2 { "i" } else { "ie" }),
        // `s` supprimé s'il y a une voyelle avant la lettre qui le précède
        Some(("s", b)) if b >= 1 && s[..b - 1].iter().any(|&c| is_v(c)) => s.truncate(b),
        _ => {} // us, ss : rien
    }
}

/// `-eed`, `-ed`, `-ing` et dérivés.
fn step_1b(s: &mut Vec<char>, p1: usize) {
    let end = s.len();
    let Some((suffix, bra)) = longest_suffix(s, end, 0, &["eed", "eedly", "ed", "edly", "ingly", "ing"])
    else {
        return;
    };
    let handled = match suffix {
        "eed" | "eedly" => {
            if bra >= p1 {
                let exception = matches!(longest_suffix(s, bra, 0, &["proc", "exc", "succ"]), Some((_, 0)));
                if !exception {
                    replace(s, bra, end, "ee");
                }
            }
            true
        }
        "ing" => match longest_suffix(s, bra, 0, &["y", "inn", "out", "cann", "herr", "earr", "even"]) {
            // dying → die, lying → lie
            Some(("y", b)) if b == 1 && !is_v(s[0]) => {
                replace(s, b, end, "ie");
                true
            }
            Some(("y", _)) | None => false,
            // inning, outing… : mot entier conservé
            Some((_, b)) => b == 0,
        },
        _ /* ed, edly, ingly */ => false,
    };
    if handled {
        return;
    }
    // Cas général : on retire le suffixe s'il reste une voyelle avant.
    if !s[..bra].iter().any(|&c| is_v(c)) {
        return;
    }
    s.truncate(bra);
    let e = s.len();
    const DOUBLES: &[&str] = &["bb", "dd", "ff", "gg", "mm", "nn", "pp", "rr", "tt"];
    match longest_suffix(
        s,
        e,
        0,
        &[
            "at", "bl", "iz", "bb", "dd", "ff", "gg", "mm", "nn", "pp", "rr", "tt",
        ],
    ) {
        Some(("at" | "bl" | "iz", _)) => s.push('e'),
        Some((d, b)) if DOUBLES.contains(&d) => {
            // hopp → hop, sauf add, egg, off… (voyelle a/e/o en tête)
            let aeo_at_start = b == 1 && matches!(s[0], 'a' | 'e' | 'o');
            if !aeo_at_start {
                s.pop();
            }
        }
        _ => {
            if e == p1 && shortv(s, e) {
                s.push('e');
            }
        }
    }
}

/// `y`/`Y` final après une consonne (qui n'est pas la première lettre) → `i`.
fn step_1c(s: &mut [char]) {
    let n = s.len();
    if n >= 3 && matches!(s[n - 1], 'y' | 'Y') && !is_v(s[n - 2]) {
        s[n - 1] = 'i';
    }
}

const STEP2: &[&str] = &[
    "tional", "enci", "anci", "abli", "entli", "izer", "ization", "ational", "ation", "ator", "alism",
    "aliti", "alli", "fulness", "ousli", "ousness", "iveness", "iviti", "biliti", "bli", "ogist", "ogi",
    "fulli", "lessli", "li",
];

fn step_2(s: &mut Vec<char>, p1: usize) {
    let end = s.len();
    let Some((suffix, bra)) = longest_suffix(s, end, 0, STEP2) else {
        return;
    };
    if bra < p1 {
        return;
    }
    let with = match suffix {
        "tional" => "tion",
        "enci" => "ence",
        "anci" => "ance",
        "abli" => "able",
        "entli" => "ent",
        "izer" | "ization" => "ize",
        "ational" | "ation" | "ator" => "ate",
        "alism" | "aliti" | "alli" => "al",
        "fulness" | "fulli" => "ful",
        "ousli" | "ousness" => "ous",
        "iveness" | "iviti" => "ive",
        "biliti" | "bli" => "ble",
        "ogist" => "og",
        "lessli" => "less",
        "ogi" => {
            if bra >= 1 && s[bra - 1] == 'l' {
                "og"
            } else {
                return;
            }
        }
        _ /* li */ => {
            if bra >= 1 && "cdeghkmnrt".contains(s[bra - 1]) {
                ""
            } else {
                return;
            }
        }
    };
    replace(s, bra, end, with);
}

fn step_3(s: &mut Vec<char>, p1: usize, p2: usize) {
    let end = s.len();
    const LIST: &[&str] = &[
        "tional", "ational", "alize", "icate", "iciti", "ical", "ful", "ness", "ative",
    ];
    let Some((suffix, bra)) = longest_suffix(s, end, 0, LIST) else {
        return;
    };
    if bra < p1 {
        return;
    }
    let with = match suffix {
        "tional" => "tion",
        "ational" => "ate",
        "alize" => "al",
        "icate" | "iciti" | "ical" => "ic",
        "ful" | "ness" => "",
        _ /* ative */ => {
            if bra < p2 {
                return;
            }
            ""
        }
    };
    replace(s, bra, end, with);
}

fn step_4(s: &mut Vec<char>, p2: usize) {
    let end = s.len();
    const LIST: &[&str] = &[
        "al", "ance", "ence", "er", "ic", "able", "ible", "ant", "ement", "ment", "ent", "ism", "ate", "iti",
        "ous", "ive", "ize", "ion",
    ];
    let Some((suffix, bra)) = longest_suffix(s, end, 0, LIST) else {
        return;
    };
    if bra < p2 {
        return;
    }
    if suffix == "ion" && !(bra >= 1 && matches!(s[bra - 1], 's' | 't')) {
        return;
    }
    s.truncate(bra);
}

fn step_5(s: &mut Vec<char>, p1: usize, p2: usize) {
    let n = s.len();
    match s.last() {
        Some('e') => {
            let bra = n - 1;
            if bra >= p2 || (bra >= p1 && !shortv(s, bra)) {
                s.pop();
            }
        }
        Some('l') => {
            let bra = n - 1;
            if bra >= p2 && bra >= 1 && s[bra - 1] == 'l' {
                s.pop();
            }
        }
        _ => {}
    }
}

#[cfg(test)]
mod tests {
    use super::stem;

    #[test]
    fn exemples_classiques() {
        assert_eq!(stem("computing"), "comput");
        assert_eq!(stem("computers"), "comput");
        assert_eq!(stem("generously"), "generous");
        assert_eq!(stem("hopping"), "hop");
        assert_eq!(stem("hoped"), "hope");
        assert_eq!(stem("dying"), "die");
        assert_eq!(stem("skies"), "sky");
    }

    #[test]
    fn mots_courts() {
        assert_eq!(stem(""), "");
        assert_eq!(stem("by"), "by");
        assert_eq!(stem("'s"), "'s");
    }
}
