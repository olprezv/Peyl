//! Tolérance aux fautes de frappe : automate de Levenshtein sur le vocabulaire.
//!
//! # La distance
//!
//! La distance entre deux mots est le nombre minimal de modifications d'une
//! lettre pour passer de l'un à l'autre : insertion, suppression,
//! substitution, et **inversion de deux lettres voisines** (`lenght` →
//! `length` : 1 et non 2). C'est la variante dite « OSA » (*optimal string
//! alignment*) de la distance de Damerau-Levenshtein.
//!
//! # Le calcul ligne par ligne
//!
//! On compare la requête `q` (n lettres) à un terme `t`. Le tableau classique
//! `D[i][j]` = distance entre les `i` premières lettres de `t` et les `j`
//! premières lettres de `q` se remplit **ligne par ligne** : la ligne `i` ne
//! dépend que des lignes `i − 1` et `i − 2` et de la lettre `t[i − 1]`.
//!
//! ```text
//!            q:  ""  f  o  u  r  r  i  e  r
//!   t: ""         0  1  2  3  4  5  6  7  8
//!      f          1  0  1  2  3  4  5  6  7
//!      o          2  1  0  1  2  3  4  5  6
//!      u          3  2  1  0  1  2  3  4  5
//!      r          4  3  2  1  0  1  2  3  4
//!      i          5  4  3  2  1  1  1  2  3
//!      e          6  5  4  3  2  2  2  1  2
//!      r          7  6  5  4  3  2  3  2  1   ← distance(fourier, fourrier) = 1
//! ```
//!
//! Une ligne est donc l'**état** d'un automate qui lit le terme lettre par
//! lettre : c'est un automate de Levenshtein, simulé plutôt que construit
//! d'avance.
//!
//! # Pourquoi le vocabulaire trié rend le parcours rapide
//!
//! 1. **Préfixes partagés.** Dans l'ordre alphabétique, deux termes voisins
//!    partagent souvent leur début (`transfer`, `transform`, `transformat`).
//!    Les lignes du préfixe commun sont déjà calculées : on les garde et on ne
//!    calcule que la fin.
//! 2. **Branches mortes.** Si toutes les valeurs d'une ligne dépassent la
//!    distance maximale, aucune suite ne peut redescendre sous ce seuil :
//!    tous les termes qui commencent par ce préfixe sont rejetés sans calcul.
//!    (C'est vrai aussi avec les inversions : une inversion depuis la case
//!    `D[i − 2][j − 2]` coûte 1, mais une substitution depuis cette même case,
//!    qui coûte au plus 1, aurait déjà laissé une valeur aussi petite dans la
//!    ligne `i − 1`, qui serait alors vivante.)
//!
//! Le résultat ne dépend pas de l'ordre des termes : l'ordre alphabétique ne
//! fait que réutiliser plus de lignes. L'index en mémoire, dont le vocabulaire
//! est une `HashMap`, passe donc par le même code.
//!
//! Les comparaisons se font lettre par lettre (`char`), pas octet par octet :
//! le vocabulaire contient aussi des termes non ASCII (grec, cyrillique…).

/// Suffixes courants, français et anglais. Trois lettres au moins : à une
/// faute près, un suffixe de deux lettres ressemblerait à n'importe quelle fin
/// de mot. Les suffixes français gardent leurs accents (`ité`) : le mot tapé
/// est comparé sans accents, mais c'est le suffixe accentué que le raciniseur
/// français reconnaît (`continuité` → `continu`, `continuite` → `continuit`).
const SUFFIXES: &[&str] = &[
    // français
    "tion", "tions", "sion", "sions", "ment", "ments", "ement", "ements", "ance", "ances", "ence", "ences",
    "ité", "ités", "ique", "iques", "isme", "ismes", "iste", "istes", "able", "ables", "ible", "ibles",
    "eur", "eurs", "euse", "euses", "ateur", "ateurs", "atrice", "age", "ages", "ure", "ures", "elle",
    "elles", "ière", "ières", "ier", "iers", "ant", "ants", "ante", "antes", "ent", "ents", "ente", "entes",
    "aire", "aires", "oire", "oires", "ive", "ives", "esse", "ées", "ation", "ations", "ère", "ères",
    // anglais
    "ing", "ings", "ness", "ity", "ities", "ize", "ise", "ized", "ised", "ful", "less", "ous", "ally", "ical",
    "ics", "ism", "ist", "ers", "est", "ies", "ied",
];

/// Le mot tapé, sa fin remplacée par un suffixe courant **à une faute près**
/// (jalon 19) : `convolutoin` → `convolution`, `traitemnet` → `traitement`,
/// `convergance` → `convergence`.
///
/// Pourquoi : l'index ne garde que des racines, et la racinisation retire le
/// suffixe (`convolution` → `convolu`). Une faute dans ce suffixe empêche le
/// mot tapé d'être reconnu comme tel : `convolutoin` n'a aucun suffixe connu,
/// garde ses 11 lettres et reste à distance 4 de `convolu`. Réparé, il est
/// racinisé comme à l'indexation et retombe sur la bonne racine.
///
/// `word` est le mot tapé sans accents ; le suffixe réparé, lui, garde les
/// siens.
///
/// Seulement pour un mot de 7 lettres au moins, dont la base (ce qui précède
/// le suffixe) garde 4 lettres au moins. Une fin déjà égale à un suffixe
/// n'est pas « réparée » (le stemmer l'a déjà retirée).
pub fn suffix_repairs(word: &str) -> Vec<String> {
    let chars: Vec<char> = word.chars().collect();
    if chars.len() < 7 || !chars.iter().all(|c| c.is_alphabetic()) {
        return Vec::new();
    }
    let mut out: Vec<String> = Vec::new();
    for suffix in SUFFIXES {
        let folded = crate::analysis::normalize::fold_accents(suffix);
        let len = folded.chars().count();
        for tail in len.saturating_sub(1)..=len + 1 {
            if tail == 0 || chars.len() < tail + 4 {
                continue;
            }
            let (base, end) = chars.split_at(chars.len() - tail);
            let end: String = end.iter().collect();
            if osa_distance(&end, &folded) == 1 {
                let repaired: String = base.iter().collect::<String>() + suffix;
                if repaired != word && !out.contains(&repaired) {
                    out.push(repaired);
                }
            }
        }
    }
    out
}

/// Distance OSA calculée naïvement, avec le tableau complet. Sert de
/// référence aux tests de l'automate.
pub fn osa_distance(a: &str, b: &str) -> usize {
    let a: Vec<char> = a.chars().collect();
    let b: Vec<char> = b.chars().collect();
    let mut d = vec![vec![0usize; b.len() + 1]; a.len() + 1];
    for (i, row) in d.iter_mut().enumerate() {
        row[0] = i;
    }
    d[0] = (0..=b.len()).collect();
    for i in 1..=a.len() {
        for j in 1..=b.len() {
            let cost = usize::from(a[i - 1] != b[j - 1]);
            d[i][j] = (d[i - 1][j] + 1).min(d[i][j - 1] + 1).min(d[i - 1][j - 1] + cost);
            if i > 1 && j > 1 && a[i - 1] == b[j - 2] && a[i - 2] == b[j - 1] {
                d[i][j] = d[i][j].min(d[i - 2][j - 2] + 1);
            }
        }
    }
    d[a.len()][b.len()]
}

/// Distance maximale tolérée pour un mot tapé, selon sa longueur :
/// 0 jusqu'à 3 lettres et pour les nombres, 1 de 4 à 7 lettres, 2 au-delà.
///
/// Les mots courts n'ont pas droit à l'erreur : à distance 1, `sin` serait
/// proche de `sit`, `sic`, `sinh`, `son`… et la recherche se noierait.
pub fn max_distance(word: &str) -> u32 {
    if word.chars().all(|c| c.is_ascii_digit()) {
        return 0;
    }
    match word.chars().count() {
        0..=3 => 0,
        4..=7 => 1,
        _ => 2,
    }
}

/// L'automate pour une requête et une distance maximale.
///
/// On lui présente les termes un par un avec [`Matcher::distance`] ; il garde
/// les lignes du dernier terme pour les réutiliser sur le suivant.
pub struct Matcher {
    query: Vec<char>,
    max: u32,
    /// Les lettres du terme pour lesquelles des lignes sont calculées.
    chars: Vec<char>,
    /// `rows[i]` = ligne après `i` lettres de `chars` ; `rows.len() == chars.len() + 1`.
    rows: Vec<Vec<u32>>,
    /// Vrai si la dernière ligne calculée est morte (toutes ses valeurs > max).
    dead: bool,
    /// Tampon : les lettres du terme courant.
    scratch: Vec<char>,
}

impl Matcher {
    pub fn new(query: &str, max: u32) -> Self {
        let query: Vec<char> = query.chars().collect();
        let first: Vec<u32> = (0..=query.len() as u32).collect();
        Matcher {
            query,
            max,
            chars: Vec::new(),
            rows: vec![first],
            dead: false,
            scratch: Vec::new(),
        }
    }

    /// La distance maximale tolérée.
    pub fn max(&self) -> u32 {
        self.max
    }

    /// La distance entre la requête et `term` si elle est au plus `max`.
    pub fn distance(&mut self, term: &str) -> Option<u32> {
        let mut scratch = std::mem::take(&mut self.scratch);
        scratch.clear();
        scratch.extend(term.chars());
        let result = self.distance_chars(&scratch);
        self.scratch = scratch;
        result
    }

    fn distance_chars(&mut self, term: &[char]) -> Option<u32> {
        let n = self.query.len();
        // Une différence de longueur coûte au moins autant d'insertions ou de
        // suppressions : inutile de calculer quoi que ce soit.
        if term.len().abs_diff(n) > self.max as usize {
            return None;
        }

        let common = self.chars.iter().zip(term).take_while(|(a, b)| a == b).count();
        if self.dead && common == self.chars.len() {
            // Le terme commence par un préfixe déjà jugé sans espoir.
            return None;
        }
        // Toutes les lignes sauf la dernière sont vivantes (on s'arrête à la
        // première ligne morte) : la ligne `common` l'est donc aussi.
        self.chars.truncate(common);
        self.rows.truncate(common + 1);
        self.dead = false;

        for &c in &term[common..] {
            let i = self.chars.len() + 1; // numéro de la nouvelle ligne
            let previous = &self.rows[i - 1];
            let mut row = Vec::with_capacity(n + 1);
            row.push(i as u32);
            for j in 1..=n {
                let cost = u32::from(self.query[j - 1] != c);
                let mut best = (previous[j] + 1).min(row[j - 1] + 1).min(previous[j - 1] + cost);
                // Inversion : t[i-2..i] = q[j-1], q[j-2].
                if i > 1 && j > 1 && self.query[j - 1] == self.chars[i - 2] && self.query[j - 2] == c {
                    best = best.min(self.rows[i - 2][j - 2] + 1);
                }
                row.push(best);
            }
            let alive = row.iter().any(|&v| v <= self.max);
            self.chars.push(c);
            self.rows.push(row);
            if !alive {
                self.dead = true;
                return None;
            }
        }
        let distance = self.rows[term.len()][n];
        (distance <= self.max).then_some(distance)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn distances_connues() {
        assert_eq!(osa_distance("fourier", "fourrier"), 1);
        assert_eq!(osa_distance("length", "lenght"), 1); // inversion
        assert_eq!(osa_distance("theorem", "theroem"), 1);
        assert_eq!(osa_distance("chat", "chien"), 3);
        assert_eq!(osa_distance("", "abc"), 3);
        assert_eq!(osa_distance("été", "ete"), 2); // lettre par lettre, pas octet
    }

    #[test]
    fn seuils() {
        assert_eq!(max_distance("sin"), 0);
        assert_eq!(max_distance("2024"), 0);
        assert_eq!(max_distance("laplase"), 1);
        assert_eq!(max_distance("fourrier"), 2);
    }

    #[test]
    fn suffixes_repares() {
        let has = |word: &str, repaired: &str| suffix_repairs(word).iter().any(|r| r == repaired);
        assert!(has("convolutoin", "convolution"));
        assert!(has("convolutoins", "convolutions"));
        assert!(has("traitemnet", "traitement"));
        assert!(has("convergance", "convergence"));
        // Comparé sans accents, réparé avec : c'est `-ité` que le raciniseur connaît.
        assert!(has("continuitee", "continuité"));
        assert!(has("derivabilte", "derivabilité"));
        assert!(has("computting", "computing"));
        // Une fin déjà juste n'est pas « réparée » en elle-même.
        assert!(!has("convolution", "convolution"));
        // Mots trop courts, ou avec des chiffres : rien.
        assert!(suffix_repairs("action").is_empty());
        assert!(suffix_repairs("mp3tion4x").is_empty());
        // La base garde au moins 4 lettres.
        assert!(suffix_repairs("abcment").iter().all(|r| r.chars().count() >= 7));
    }

    #[test]
    fn automate_sur_un_vocabulaire_trie() {
        let mut vocab = [
            "fouri", "four", "fourmi", "fourri", "fourrier", "fourier", "zeta", "f",
        ];
        vocab.sort_unstable();
        let mut m = Matcher::new("fourier", 1);
        let found: Vec<(&str, u32)> = vocab
            .iter()
            .filter_map(|t| m.distance(t).map(|d| (*t, d)))
            .collect();
        // `fouri` et `fourri` sont à distance 2 : hors seuil.
        assert_eq!(found, vec![("fourier", 0), ("fourrier", 1)]);
    }

    /// Générateur pseudo-aléatoire minimal (xorshift) : tests reproductibles
    /// sans dépendance.
    struct Rng(u64);
    impl Rng {
        fn next(&mut self) -> u64 {
            self.0 ^= self.0 << 13;
            self.0 ^= self.0 >> 7;
            self.0 ^= self.0 << 17;
            self.0
        }
        fn word(&mut self, alphabet: &[char]) -> String {
            let len = (self.next() % 7) as usize;
            (0..len)
                .map(|_| alphabet[(self.next() % alphabet.len() as u64) as usize])
                .collect()
        }
    }

    /// L'automate donne exactement la distance naïve, sur des milliers de mots
    /// aléatoires présentés triés **et** dans le désordre.
    #[test]
    fn automate_identique_au_calcul_naif() {
        let alphabet = ['a', 'b', 'c', 'é', 'ω'];
        let mut rng = Rng(0x9E37_79B9_7F4A_7C15);
        for round in 0..200 {
            let query = rng.word(&alphabet);
            let max = (round % 3) as u32;
            let mut vocab: Vec<String> = (0..60).map(|_| rng.word(&alphabet)).collect();
            if round % 2 == 0 {
                vocab.sort();
            }
            let mut m = Matcher::new(&query, max);
            for term in &vocab {
                let expected = osa_distance(&query, term) as u32;
                let expected = (expected <= max).then_some(expected);
                assert_eq!(
                    m.distance(term),
                    expected,
                    "« {query} » contre « {term} », max {max}"
                );
            }
        }
    }
}
