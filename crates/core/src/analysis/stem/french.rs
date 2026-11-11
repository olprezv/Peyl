//! Racinisation française : traduction de `french.sbl` (Snowball).
//!
//! Étapes, dans l'ordre :
//! 1. **élisions** : `l'avion` → `avion` ;
//! 2. **prélude** : les `u`, `i`, `y` qui jouent le rôle de consonnes passent en
//!    majuscules (`U`, `I`, `Y`) pour ne plus compter comme voyelles ; `ë` et
//!    `ï` deviennent `He` et `Hi` ;
//! 3. **zones** RV, R1, R2 ;
//! 4. **suffixes** (en partant de la fin) : suffixes standards, sinon verbes en
//!    -ir, sinon autres verbes ; à défaut, suffixes résiduels ;
//! 5. **dédoublement** (`-enn` → `-en`…) et **désaccentuation** finale (`-é-`) ;
//! 6. **postlude** : retour aux minuscules d'origine.

use super::{gopast, longest_suffix, replace, suffix_start};

fn is_v(c: char) -> bool {
    matches!(
        c,
        'a' | 'e' | 'i' | 'o' | 'u' | 'y' | 'â' | 'à' | 'ë' | 'é' | 'ê' | 'è' | 'ï' | 'î' | 'ô' | 'û' | 'ù'
    )
}

/// Racinise un mot français déjà en minuscules.
pub fn stem(word: &str) -> String {
    let mut s: Vec<char> = word.chars().collect();
    elisions(&mut s);
    prelude(&mut s);
    let r = mark_regions(&s);

    let changed = standard_suffix(&mut s, r) || i_verb_suffix(&mut s, r) || verb_suffix(&mut s, r);
    if changed {
        match s.last_mut() {
            Some(c @ 'Y') => *c = 'i',
            Some(c @ 'ç') => *c = 'c',
            _ => {}
        }
    } else {
        residual_suffix(&mut s, r);
    }
    un_double(&mut s);
    un_accent(&mut s);
    postlude(&s)
}

/// Positions de début des zones RV, R1 et R2 (`s.len()` si la zone est vide).
#[derive(Debug, Clone, Copy)]
struct Regions {
    pv: usize,
    p1: usize,
    p2: usize,
}

/// `l'`, `d'`, `qu'`… en tête de mot sont retirés s'il reste quelque chose après.
fn elisions(s: &mut Vec<char>) {
    let prefix = match s.as_slice() {
        [c, '\'', ..] if "cdjlmnstz".contains(*c) => 2,
        ['q', 'u', '\'', ..] => 3,
        _ => return,
    };
    if prefix < s.len() {
        s.drain(..prefix);
    }
}

/// Marque les `u`/`i`/`y` consonnes et décompose `ë`/`ï`.
///
/// Snowball : `repeat goto (...)`. On cherche, de gauche à droite, la première
/// position où une règle s'applique, on l'applique, puis on recommence depuis
/// cette même position.
fn prelude(s: &mut Vec<char>) {
    let mut p = 0;
    while p < s.len() {
        match prelude_rule_at(s, p) {
            // règle appliquée : on réessaie à la même position
            Some((bra, ket, with)) => replace(s, bra, ket, with),
            None => p += 1,
        }
    }
}

/// La première règle du prélude qui s'applique à la position `p`.
fn prelude_rule_at(s: &[char], p: usize) -> Option<(usize, usize, &'static str)> {
    let at = |i: usize| s.get(i).copied();
    // voyelle suivie de u/i entre deux voyelles, ou de y
    if at(p).is_some_and(is_v) {
        let q = p + 1;
        let next_is_v = at(q + 1).is_some_and(is_v);
        match at(q) {
            Some('u') if next_is_v => return Some((q, q + 1, "U")),
            Some('i') if next_is_v => return Some((q, q + 1, "I")),
            Some('y') => return Some((q, q + 1, "Y")),
            _ => {}
        }
    }
    match at(p) {
        Some('ë') => Some((p, p + 1, "He")),
        Some('ï') => Some((p, p + 1, "Hi")),
        Some('y') if at(p + 1).is_some_and(is_v) => Some((p, p + 1, "Y")),
        Some('q') if at(p + 1) == Some('u') => Some((p + 1, p + 2, "U")),
        _ => None,
    }
}

fn mark_regions(s: &[char]) -> Regions {
    let n = s.len();
    let pv = rv_start(s).unwrap_or(n);
    let (p1, p2) = match gopast(s, 0, is_v).and_then(|i| gopast(s, i, |c| !is_v(c))) {
        None => (n, n),
        Some(p1) => {
            let p2 = gopast(s, p1, is_v)
                .and_then(|i| gopast(s, i, |c| !is_v(c)))
                .unwrap_or(n);
            (p1, p2)
        }
    };
    Regions { pv, p1, p2 }
}

/// Début de RV : après la 3e lettre si le mot commence par deux voyelles,
/// après `par`/`col`/`tap` (et `ni` + voyelle), sinon après la première voyelle
/// qui n'est pas en tête de mot.
fn rv_start(s: &[char]) -> Option<usize> {
    let n = s.len();
    if n >= 3 && is_v(s[0]) && is_v(s[1]) {
        return Some(3);
    }
    if s.starts_with(&['p', 'a', 'r']) || s.starts_with(&['c', 'o', 'l']) || s.starts_with(&['t', 'a', 'p']) {
        return Some(3);
    }
    if s.starts_with(&['n', 'i']) && n >= 3 && is_v(s[2]) {
        return Some(3);
    }
    if n >= 1 { gopast(s, 1, is_v) } else { None }
}

const STANDARD: &[&str] = &[
    "ance",
    "iqUe",
    "isme",
    "able",
    "iste",
    "eux",
    "ances",
    "iqUes",
    "ismes",
    "ables",
    "istes",
    "atrice",
    "ateur",
    "ation",
    "atrices",
    "ateurs",
    "ations",
    "logie",
    "logies",
    "usion",
    "ution",
    "usions",
    "utions",
    "ence",
    "ences",
    "ement",
    "ements",
    "ité",
    "ités",
    "if",
    "ive",
    "ifs",
    "ives",
    "eaux",
    "aux",
    "oux",
    "euse",
    "euses",
    "issement",
    "issements",
    "amment",
    "emment",
    "ment",
    "ments",
];

/// Suffixes standards. Renvoie `true` si un suffixe a été traité avec succès.
fn standard_suffix(s: &mut Vec<char>, r: Regions) -> bool {
    let ket = s.len();
    let Some((suffix, bra)) = longest_suffix(s, ket, 0, STANDARD) else {
        return false;
    };
    let in_rv = bra >= r.pv;
    let in_r1 = bra >= r.p1;
    let in_r2 = bra >= r.p2;
    match suffix {
        "ance" | "iqUe" | "isme" | "able" | "iste" | "eux" | "ances" | "iqUes" | "ismes" | "ables"
        | "istes" => {
            if !in_r2 {
                return false;
            }
            s.truncate(bra);
        }
        "atrice" | "ateur" | "ation" | "atrices" | "ateurs" | "ations" => {
            if !in_r2 {
                return false;
            }
            s.truncate(bra);
            ic_to_iqu_or_delete(s, r);
        }
        "logie" | "logies" => {
            if !in_r2 {
                return false;
            }
            replace(s, bra, ket, "log");
        }
        "usion" | "ution" | "usions" | "utions" => {
            if !in_r2 {
                return false;
            }
            replace(s, bra, ket, "u");
        }
        "ence" | "ences" => {
            if !in_r2 {
                return false;
            }
            replace(s, bra, ket, "ent");
        }
        "ement" | "ements" => {
            if !in_rv {
                return false;
            }
            s.truncate(bra);
            let end = s.len();
            if let Some((sub, b)) = longest_suffix(s, end, 0, &["iv", "eus", "abl", "iqU", "ièr", "Ièr"]) {
                match sub {
                    "iv" => {
                        if b >= r.p2 {
                            s.truncate(b);
                            if let Some(b2) = suffix_start(s, b, 0, "at")
                                && b2 >= r.p2
                            {
                                s.truncate(b2);
                            }
                        }
                    }
                    "eus" => {
                        if b >= r.p2 {
                            s.truncate(b);
                        } else if b >= r.p1 {
                            replace(s, b, end, "eux");
                        }
                    }
                    "abl" | "iqU" => {
                        if b >= r.p2 {
                            s.truncate(b);
                        }
                    }
                    _ /* ièr, Ièr */ => {
                        if b >= r.pv {
                            replace(s, b, end, "i");
                        }
                    }
                }
            }
        }
        "ité" | "ités" => {
            if !in_r2 {
                return false;
            }
            s.truncate(bra);
            let end = s.len();
            if let Some((sub, b)) = longest_suffix(s, end, 0, &["abil", "ic", "iv"]) {
                let b_in_r2 = b >= r.p2;
                match sub {
                    "abil" if b_in_r2 => s.truncate(b),
                    "abil" => replace(s, b, end, "abl"),
                    "ic" if b_in_r2 => s.truncate(b),
                    "ic" => replace(s, b, end, "iqU"),
                    _ /* iv */ if b_in_r2 => s.truncate(b),
                    _ => {}
                }
            }
        }
        "if" | "ive" | "ifs" | "ives" => {
            if !in_r2 {
                return false;
            }
            s.truncate(bra);
            let end = s.len();
            if let Some(b) = suffix_start(s, end, 0, "at")
                && b >= r.p2
            {
                s.truncate(b);
                ic_to_iqu_or_delete(s, r);
            }
        }
        "eaux" => replace(s, bra, ket, "eau"),
        "aux" => {
            if !in_r1 {
                return false;
            }
            replace(s, bra, ket, "al");
        }
        "oux" => {
            if !(bra >= 1 && "bhjlnp".contains(s[bra - 1])) {
                return false;
            }
            replace(s, bra, ket, "ou");
        }
        "euse" | "euses" => {
            if in_r2 {
                s.truncate(bra);
            } else if in_r1 {
                replace(s, bra, ket, "eux");
            } else {
                return false;
            }
        }
        "issement" | "issements" => {
            if !(in_r1 && bra >= 1 && !is_v(s[bra - 1])) {
                return false;
            }
            s.truncate(bra);
        }
        // Les trois cas suivants échouent toujours (`fail`) pour laisser la
        // main aux suffixes verbaux, éventuellement après modification.
        "amment" => {
            if in_rv {
                replace(s, bra, ket, "ant");
            }
            return false;
        }
        "emment" => {
            if in_rv {
                replace(s, bra, ket, "ent");
            }
            return false;
        }
        _ /* ment, ments */ => {
            if bra > r.pv && is_v(s[bra - 1]) {
                s.truncate(bra);
            }
            return false;
        }
    }
    true
}

/// `-ic` final : supprimé s'il est dans R2, sinon remplacé par `iqU`.
fn ic_to_iqu_or_delete(s: &mut Vec<char>, r: Regions) {
    let end = s.len();
    if let Some(b) = suffix_start(s, end, 0, "ic") {
        if b >= r.p2 {
            s.truncate(b);
        } else {
            replace(s, b, end, "iqU");
        }
    }
}

const I_VERB: &[&str] = &[
    "îmes", "ît", "îtes", "i", "ie", "ies", "ir", "ira", "irai", "iraIent", "irais", "irait", "iras",
    "irent", "irez", "iriez", "irions", "irons", "iront", "is", "issaIent", "issais", "issait", "issant",
    "issante", "issantes", "issants", "isse", "issent", "isses", "issez", "issiez", "issions", "issons",
    "it",
];

/// Terminaisons des verbes en -ir, dans RV, précédées d'une consonne de RV
/// (autre que le marqueur `H`).
fn i_verb_suffix(s: &mut Vec<char>, r: Regions) -> bool {
    let end = s.len();
    if end < r.pv {
        return false;
    }
    let Some((_, bra)) = longest_suffix(s, end, r.pv, I_VERB) else {
        return false;
    };
    if bra > r.pv && s[bra - 1] != 'H' && !is_v(s[bra - 1]) {
        s.truncate(bra);
        true
    } else {
        false
    }
}

const VERB: &[&str] = &[
    "ions", "é", "ée", "ées", "és", "èrent", "er", "era", "erai", "eraIent", "erais", "erait", "eras",
    "erez", "eriez", "erions", "erons", "eront", "ez", "iez", "âmes", "ât", "âtes", "a", "ai", "aIent",
    "ait", "ant", "ante", "antes", "ants", "as", "asse", "assent", "asses", "assiez", "assions", "ais",
    "aise", "aises", "eais",
];

/// Autres terminaisons verbales, dans RV.
fn verb_suffix(s: &mut Vec<char>, r: Regions) -> bool {
    let end = s.len();
    if end < r.pv {
        return false;
    }
    let Some((suffix, bra)) = longest_suffix(s, end, r.pv, VERB) else {
        return false;
    };
    match suffix {
        "ions" => {
            if bra < r.p2 {
                return false;
            }
            s.truncate(bra);
        }
        "âmes" | "ât" | "âtes" | "a" | "ai" | "aIent" | "ait" | "ant" | "ante" | "antes" | "ants"
        | "as" | "asse" | "assent" | "asses" | "assiez" | "assions" => {
            // un `e` qui précède, s'il est dans RV, part avec la terminaison
            let start = if bra > r.pv && s[bra - 1] == 'e' { bra - 1 } else { bra };
            s.truncate(start);
        }
        "ais" | "aise" | "aises" => {
            // balais, calais, mauvais, déplais… sont gardés intacts
            let keep = match longest_suffix(s, bra, 0, &["al", "auv", "épl"]) {
                Some(("al", b)) => b == 1,
                Some(_) => true,
                None => false,
            };
            if keep {
                return false;
            }
            s.truncate(bra);
        }
        _ /* é, er, ez, iez, eais… */ => s.truncate(bra),
    }
    true
}

/// Suffixes résiduels, quand aucune des étapes précédentes n'a abouti.
fn residual_suffix(s: &mut Vec<char>, r: Regions) {
    let n = s.len();
    if n >= 1 && s[n - 1] == 's' {
        let b = n - 1;
        let after_hi = b >= 2 && s[b - 2] == 'H' && s[b - 1] == 'i';
        let after_other = b >= 1 && !"aiouès".contains(s[b - 1]);
        if after_hi || after_other {
            s.pop();
        }
    }
    let end = s.len();
    if end < r.pv {
        return;
    }
    if let Some((suffix, bra)) = longest_suffix(s, end, r.pv, &["ion", "ier", "ière", "Ier", "Ière", "e"]) {
        match suffix {
            "ion" => {
                if bra >= r.p2 && bra > r.pv && matches!(s[bra - 1], 's' | 't') {
                    s.truncate(bra);
                }
            }
            "e" => s.truncate(bra),
            _ /* ier, ière… */ => replace(s, bra, end, "i"),
        }
    }
}

/// `-enn`, `-onn`, `-ett`, `-ell`, `-eill` : la consonne finale doublée disparaît.
fn un_double(s: &mut Vec<char>) {
    let end = s.len();
    if longest_suffix(s, end, 0, &["enn", "onn", "ett", "ell", "eill"]).is_some() {
        s.pop();
    }
}

/// Un `é` ou `è` suivi d'au moins une consonne en fin de mot devient `e`.
fn un_accent(s: &mut [char]) {
    let trailing = s.iter().rev().take_while(|&&c| !is_v(c)).count();
    if trailing >= 1 && s.len() > trailing {
        let i = s.len() - trailing - 1;
        if matches!(s[i], 'é' | 'è') {
            s[i] = 'e';
        }
    }
}

/// Retour aux lettres d'origine : `I`→`i`, `U`→`u`, `Y`→`y`, `He`→`ë`,
/// `Hi`→`ï`, `H` isolé supprimé.
fn postlude(s: &[char]) -> String {
    let mut out = String::with_capacity(s.len());
    let mut i = 0;
    while i < s.len() {
        match (s[i], s.get(i + 1)) {
            ('H', Some('e')) => {
                out.push('ë');
                i += 1;
            }
            ('H', Some('i')) => {
                out.push('ï');
                i += 1;
            }
            ('H', _) => {}
            ('I', _) => out.push('i'),
            ('U', _) => out.push('u'),
            ('Y', _) => out.push('y'),
            (c, _) => out.push(c),
        }
        i += 1;
    }
    out
}

#[cfg(test)]
mod tests {
    use super::stem;

    #[test]
    fn famille_calcul() {
        for w in ["calculer", "calculé", "calculs", "calcul", "calculée"] {
            assert_eq!(stem(w), "calcul", "{w}");
        }
    }

    #[test]
    fn exemples_classiques() {
        assert_eq!(stem("continuellement"), "continuel");
        assert_eq!(stem("nationalité"), "national");
        assert_eq!(stem("l'avion"), "avion");
        assert_eq!(stem("chevaux"), "cheval");
    }

    #[test]
    fn mots_courts_et_vides() {
        assert_eq!(stem(""), "");
        assert_eq!(stem("a"), "a");
        assert_eq!(stem("l'"), "l'");
    }
}
