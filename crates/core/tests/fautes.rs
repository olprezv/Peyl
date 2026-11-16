//! Jalon 19 : mesure du bruit de la recherche approchée (refait l'essai du
//! jalon 3, `docs/jalon3.md` section 5, « Ce que j'ai mesuré »).
//!
//! Un index réaliste : les mots des listes Snowball (français et anglais,
//! `tests/fixtures/stem/`), un document par tranche de 2 000 mots, plus un
//! document cible qui contient les bons mots. Pour chaque faute : le nombre de
//! termes ramenés (le bruit), et si la cible est trouvée.
//!
//! Ignoré par défaut (quelques secondes) : `cargo test -p indexfiles-core
//! --release --test fautes -- --ignored --nocapture`.

use std::path::PathBuf;
use std::time::Instant;

use indexfiles_core::extract::text::from_string;
use indexfiles_core::index::{FileStamp, InMemoryIndex};
use indexfiles_core::{IndexRead, search};

/// (faute, bon mot).
const TYPOS: &[(&str, &str)] = &[
    // Les exemples cités au jalon 3.
    ("gradiant", "gradient"),
    ("dervivée", "dérivée"),
    ("recurssion", "récursion"),
    ("vectuer", "vecteur"),
    ("probabilté", "probabilité"),
    ("convergance", "convergence"),
    ("convolutoin", "convolution"),
    ("echantillonage", "échantillonnage"),
    ("laplase", "laplace"),
    ("integrale", "intégrale"),
    // Fautes réalistes, au milieu du mot.
    ("matrcie", "matrice"),
    ("algorihtme", "algorithme"),
    ("fonctoin", "fonction"),
    ("equaton", "équation"),
    ("theoreme", "théorème"),
    ("polynome", "polynôme"),
    ("determinant", "déterminant"),
    ("diagonalisaton", "diagonalisation"),
    // Fautes dans le suffixe (jalon 19).
    ("traitemnet", "traitement"),
    ("transformatoin", "transformation"),
    ("dérivabilté", "dérivabilité"),
    ("continuitée", "continuité"),
    ("exponentielel", "exponentielle"),
    ("interpolatoin", "interpolation"),
    ("modulaton", "modulation"),
    ("frequence", "fréquence"),
    ("resistence", "résistance"),
    ("independance", "indépendance"),
    ("computting", "computing"),
    ("recursivelly", "recursively"),
];

fn words(lang: &str) -> Vec<String> {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../tests/fixtures/stem")
        .join(lang)
        .join("voc.txt");
    std::fs::read_to_string(path)
        .unwrap()
        .lines()
        .map(str::to_string)
        .collect()
}

#[test]
#[ignore]
fn bruit_de_la_recherche_approchee() {
    let mut index = InMemoryIndex::new();
    let mut all = words("french");
    all.extend(words("english"));
    for (i, chunk) in all.chunks(2_000).enumerate() {
        index.add_document(
            PathBuf::from(format!("liste{i}.txt")),
            FileStamp::default(),
            &from_string(chunk.join("\n")),
        );
    }
    let target: Vec<&str> = TYPOS.iter().map(|(_, good)| *good).collect();
    let target_doc = index.doc_count();
    index.add_document(
        PathBuf::from("cible.txt"),
        FileStamp::default(),
        &from_string(target.join("\n")),
    );
    println!("{} termes", index.term_count());

    let (mut noise, mut found) = (0usize, 0usize);
    println!("| faute | termes ramenés | cible | suggestions |");
    for (typo, good) in TYPOS {
        let start = Instant::now();
        let out = search(&index, typo).unwrap();
        let elapsed = start.elapsed();
        let hit = out.hits.iter().any(|h| h.doc == target_doc);
        let suggestions = out
            .corrections
            .first()
            .map(|c| c.suggestions.clone())
            .unwrap_or_default();
        let terms = out.corrections.first().map_or(0, |c| c.terms);
        noise += terms;
        found += usize::from(hit);
        println!(
            "| `{typo}` ({good}) | {terms} | {} | {} | {:.1} ms",
            if hit { "oui" } else { "**non**" },
            suggestions.join(", "),
            elapsed.as_secs_f64() * 1000.0
        );
    }
    println!(
        "total : {noise} termes ramenés, cible trouvée {found} / {}",
        TYPOS.len()
    );
}
