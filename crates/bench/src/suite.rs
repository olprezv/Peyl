//! Les requêtes mesurées, par type. Une suite par corpus : `synth` pour le
//! corpus généré (ses marqueurs ont des fréquences connues, voir
//! [`crate::corpus`]), `rust` pour la documentation HTML de Rust installée
//! avec la chaîne de compilation (65 910 fichiers, en anglais).

pub struct Query {
    pub kind: &'static str,
    pub text: &'static str,
}

const fn q(kind: &'static str, text: &'static str) -> Query {
    Query { kind, text }
}

pub const SYNTH: &[Query] = &[
    q("mot rare (3 docs)", "zygomorphe"),
    q("mot peu fréquent", "pythagore"),
    q("mot fréquent", "fourier"),
    q("mot très fréquent", "cours"),
    q("ET (2 fréquents)", "cours chapitre"),
    q("ET (fréquent + rare)", "cours pythagore"),
    q("ET (3 mots)", "cours chapitre exercice"),
    q("OU", "fourier OR laplace"),
    q("négation", "fourier -laplace"),
    q("négation seule", "-cours"),
    q("sans accents", "diagonalisee"),
    q("phrase", "\"transformée de Fourier\""),
    q("phrase (anglais)", "\"binary search tree\""),
    q("faute de frappe", "fourrier"),
    q("faute de frappe (long)", "eigenvaleu"),
    q("approché forcé (~)", "laplace~"),
    q("mots vides seuls", "le la les"),
];

pub const RUST: &[Query] = &[
    q("mot rare", "zeroable"),
    q("mot peu fréquent", "rendezvous"),
    q("mot fréquent", "iterator"),
    q("mot très fréquent", "function"),
    q("ET (2 fréquents)", "vec push"),
    q("ET (3 mots)", "hash map insert"),
    q("OU", "struct OR enum"),
    q("OU (3 mots fréquents)", "iterator OR string OR vector"),
    q(
        "OU (5 mots, très fréquents)",
        "returns OR iterator OR value OR type OR function",
    ),
    q("négation", "iterator -async"),
    q("négation seule", "-iterator"),
    q("phrase", "\"mutable reference\""),
    q("phrase longue", "\"returns an iterator over the\""),
    q("faute de frappe", "itertor"),
    q("faute de frappe (long)", "implementaion"),
    q("approché forcé (~)", "borrow~"),
    q("mots vides seuls", "the of and"),
];

pub fn by_name(name: &str) -> Option<&'static [Query]> {
    match name {
        "synth" => Some(SYNTH),
        "rust" => Some(RUST),
        _ => None,
    }
}
