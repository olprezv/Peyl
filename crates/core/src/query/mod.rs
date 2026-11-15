//! Requêtes : analyse syntaxique, résolution, évaluation booléenne,
//! classement BM25 et localisation des résultats.
//!
//! ```text
//! texte ─► parser ─► Query ─► plan (termes, phrases, mots approchés)
//!                                 │
//!                                 ├─► boolean : quels documents ?
//!                                 └─► rank    : dans quel ordre ? où ?
//! ```

pub mod boolean;
pub mod filter;
pub mod fuzzy;
pub mod names;
pub mod parser;
pub mod plan;
pub mod rank;

pub use parser::{ParseError, Query, parse};
pub use plan::Correction;

use std::fmt;
use std::path::Path;

use crate::index::{DocId, IndexRead};
use crate::location::Location;
use crate::store::StoreError;
use boolean::Eval;

/// Une recherche peut échouer à cause de la requête (syntaxe) ou de l'index
/// (fichier abîmé).
#[derive(Debug)]
pub enum SearchError {
    Parse(ParseError),
    Store(StoreError),
    /// Un filtre `type:`, `modifié:` (jalon 11), `taille:` ou `dans:` (jalon
    /// 18) mal écrit.
    Filter(filter::FilterError),
}

impl fmt::Display for SearchError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            SearchError::Parse(e) => write!(f, "erreur de requête : {e}"),
            SearchError::Store(e) => write!(f, "erreur de lecture de l'index : {e}"),
            SearchError::Filter(e) => write!(f, "{e}"),
        }
    }
}

impl std::error::Error for SearchError {}

impl From<ParseError> for SearchError {
    fn from(e: ParseError) -> Self {
        SearchError::Parse(e)
    }
}

impl From<filter::FilterError> for SearchError {
    fn from(e: filter::FilterError) -> Self {
        SearchError::Filter(e)
    }
}

impl From<StoreError> for SearchError {
    fn from(e: StoreError) -> Self {
        SearchError::Store(e)
    }
}

/// Un document trouvé.
#[derive(Debug, Clone, PartialEq)]
pub struct Hit {
    pub doc: DocId,
    /// Score BM25 : plus il est élevé, plus le document est pertinent. Vaut 0
    /// pour une requête sans mot positif (`-brouillon`).
    pub score: f64,
    /// Localisation de la première occurrence d'un mot positif de la requête
    /// (du début de la phrase, pour une phrase).
    pub location: Option<Location>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct SearchOutcome {
    /// Résultats, du plus pertinent au moins pertinent ; à score égal, par
    /// chemin. Avec [`search_top`], seulement les meilleurs.
    pub hits: Vec<Hit>,
    /// Nombre total de documents trouvés (au-delà de ceux de `hits`).
    pub total: usize,
    /// Vrai si la requête ne contenait que des mots vides.
    pub only_stopwords: bool,
    /// Les mots cherchés de façon approchée (absents du vocabulaire, ou
    /// suivis de `~`).
    pub corrections: Vec<Correction>,
}

/// À partir de ce nombre de résultats, le classement utilise le rang des
/// chemins ([`IndexRead::path_ranks`]) au lieu de comparer les chemins. En
/// dessous, comparer quelques chemins coûte moins que de calculer les rangs
/// la première fois.
const PATH_RANKS_FROM: usize = 1000;

/// Analyse, évalue et classe une requête : tous les résultats.
pub fn search(index: &impl IndexRead, input: &str) -> Result<SearchOutcome, SearchError> {
    search_top(index, input, usize::MAX)
}

/// Comme [`search`], mais ne garde que les `limit` meilleurs résultats
/// (jalon 7). Le nombre total de résultats reste dans
/// [`SearchOutcome::total`].
///
/// Tous les documents trouvés sont notés (il le faut pour savoir lesquels
/// sont les meilleurs), mais seuls les `limit` premiers sont **triés** et
/// **localisés** (page, ligne). Sur 10 000 résultats dont l'interface en
/// montre 50, le tri complet était la phase la plus lente de la recherche.
/// Le seuil (le `limit`-ième score) est trouvé en temps linéaire sur les
/// seuls scores ; seuls les documents qui l'atteignent sont triés.
///
/// Les résultats sont exactement le début de ceux de [`search`] : même
/// ordre (score décroissant, puis chemin), mêmes scores.
pub fn search_top(index: &impl IndexRead, input: &str, limit: usize) -> Result<SearchOutcome, SearchError> {
    search_top_in(index, input, limit, None)
}

/// Comme [`search_top`], limité aux documents du dossier `scope` et de ses
/// sous-dossiers (jalon 10 : la recherche de l'explorateur porte sur le
/// dossier affiché).
///
/// Le filtre s'applique **avant** le classement : `total` compte les seuls
/// documents du dossier, et les `limit` meilleurs sont les meilleurs du
/// dossier (filtrer les 50 premiers de tout l'index en perdrait).
///
/// `scope` doit avoir la casse du disque, comme les chemins de l'index (voir
/// [`crate::walk::disk_case`]) ; seule la casse des lettres ASCII est
/// ignorée (la lettre du lecteur).
pub fn search_top_in(
    index: &impl IndexRead,
    input: &str,
    limit: usize,
    scope: Option<&Path>,
) -> Result<SearchOutcome, SearchError> {
    let (words, filters) = filter::split(input)?;
    let accept = |doc: DocId| {
        let meta = index.doc(doc);
        scope.is_none_or(|s| in_scope(&meta.path, s)) && filters.matches(meta)
    };
    // Seulement des filtres (jalon 11) : tous les documents qui y répondent,
    // à égalité (score 0), par chemin.
    if words.trim().is_empty() && !filters.is_empty() {
        let mut docs: Vec<DocId> = (0..index.doc_count()).collect();
        docs.retain(|&d| accept(d));
        let total = docs.len();
        let ranked = best(index, docs.into_iter().map(|d| (d, 0.0)).collect(), limit);
        return Ok(SearchOutcome {
            hits: ranked
                .into_iter()
                .map(|(doc, score)| Hit {
                    doc,
                    score,
                    location: None,
                })
                .collect(),
            total,
            only_stopwords: false,
            corrections: Vec::new(),
        });
    }
    let query = parse(&words)?;
    let plan = plan::build(index, &query)?;
    let (mut docs, only_stopwords) = match boolean::evaluate(index, &plan.root, &plan.leaves) {
        Eval::Unconstrained => (Vec::new(), true),
        Eval::Docs(docs) => (docs, false),
    };
    if scope.is_some() || !filters.is_empty() {
        docs.retain(|&d| accept(d));
    }
    let total = docs.len();

    let scores = rank::scores(index, &plan, &docs)?;
    let ranked = best(index, docs.into_iter().zip(scores).collect(), limit);

    // Localisation des seuls résultats gardés (il la faut triée par document).
    let mut kept: Vec<DocId> = ranked.iter().map(|&(doc, _)| doc).collect();
    kept.sort_unstable();
    let first = rank::first_positions(index, &plan, &kept)?;
    let hits = ranked
        .into_iter()
        .map(|(doc, score)| {
            let i = kept.binary_search(&doc).expect("document gardé");
            Hit {
                doc,
                score,
                location: first[i].and_then(|pos| index.locate(doc, pos)),
            }
        })
        .collect();
    Ok(SearchOutcome {
        hits,
        total,
        only_stopwords,
        corrections: plan.corrections,
    })
}

/// `path` est-il `scope` ou à l'intérieur ? Sans allocation : c'est appelé
/// pour chaque document trouvé. On compare les octets, à la casse ASCII près,
/// puis on exige une frontière de nom (`C:\Cours` ne contient pas
/// `C:\Cours2\a.txt`).
pub fn in_scope(path: &Path, scope: &Path) -> bool {
    let p = path.as_os_str().as_encoded_bytes();
    let mut s = scope.as_os_str().as_encoded_bytes();
    // `C:\Cours\` → `C:\Cours` ; mais `C:\` et `/` gardent leur séparateur.
    while let [rest @ .., last] = s
        && is_separator(*last)
        && !rest.is_empty()
        && !rest.ends_with(b":")
    {
        s = rest;
    }
    if p.len() < s.len() || !p[..s.len()].eq_ignore_ascii_case(s) {
        return false;
    }
    p.len() == s.len() || s.last().is_some_and(|&c| is_separator(c)) || is_separator(p[s.len()])
}

fn is_separator(c: u8) -> bool {
    c == b'/' || (cfg!(windows) && c == b'\\')
}

/// Les `limit` meilleurs de `ranked` (document, score), triés par score
/// décroissant puis par chemin : l'étape de classement de [`search_top`],
/// publique pour que le banc d'essai la chronomètre telle quelle.
pub fn best(index: &impl IndexRead, mut ranked: Vec<(DocId, f64)>, limit: usize) -> Vec<(DocId, f64)> {
    // Beaucoup de résultats : le rang des chemins (calculé une fois par
    // instantané) remplace la comparaison des chemins (jalon 8). L'ordre est
    // le même.
    let ranks = if ranked.len() >= PATH_RANKS_FROM {
        index.path_ranks()
    } else {
        None
    };
    let order = |a: &(DocId, f64), b: &(DocId, f64)| {
        b.1.total_cmp(&a.1).then_with(|| match ranks {
            Some(ranks) => ranks[a.0 as usize].cmp(&ranks[b.0 as usize]),
            None => index.doc(a.0).path.cmp(&index.doc(b.0).path),
        })
    };
    if limit < ranked.len() {
        if limit == 0 {
            ranked.clear();
        } else if ranks.is_some() {
            // Comparer deux résultats ne coûte plus rien : sélection directe
            // des `limit` meilleurs, en temps linéaire.
            ranked.select_nth_unstable_by(limit - 1, order);
            ranked.truncate(limit);
        } else {
            // Le `limit`-ième meilleur score, trouvé sur les seuls nombres :
            // aucune comparaison de chemins. Seuls les documents qui l'atteignent
            // peuvent être parmi les meilleurs.
            let mut scores: Vec<f64> = ranked.iter().map(|&(_, s)| s).collect();
            let (_, &mut threshold, _) = scores.select_nth_unstable_by(limit - 1, |a, b| b.total_cmp(a));
            ranked.retain(|&(_, s)| s.total_cmp(&threshold).is_ge());
        }
    }
    // Le tri reste dans l'ordre des documents en entrée, déjà presque celui des
    // chemins : à score égal (une négation seule : tous à 0), il est presque
    // linéaire.
    ranked.sort_by(order);
    ranked.truncate(limit);
    ranked
}

/// Les positions à surligner dans chacun des documents `docs` (triés) :
/// intervalles `(début, fin)` inclus, triés et fusionnés.
///
/// Ce sont les occurrences de tous les termes des feuilles positives : mots
/// exacts, autres flexions, formes sans accents, termes proches d'une faute
/// de frappe. Pour une phrase, la première occurrence en entier, mots vides
/// compris. Les mots sous une négation ne sont jamais surlignés.
///
/// Positions et non mots : l'appelant retrouve le texte en relisant le
/// document avec le même découpage qu'à l'indexation (voir
/// [`crate::snippet`]). Le surlignage est donc exactement celui de la
/// recherche, sans réanalyser le texte.
pub fn highlights(
    index: &impl IndexRead,
    input: &str,
    docs: &[DocId],
) -> Result<Vec<Vec<(u32, u32)>>, SearchError> {
    // Les filtres ne surlignent rien ; une requête faite seulement de filtres
    // n'a rien à surligner.
    let (words, _) = filter::split(input)?;
    if words.trim().is_empty() {
        return Ok(vec![Vec::new(); docs.len()]);
    }
    let query = parse(&words)?;
    let plan = plan::build(index, &query)?;
    let mut out: Vec<Vec<(u32, u32)>> = vec![Vec::new(); docs.len()];
    for leaf in plan.positive_leaves() {
        match leaf {
            plan::Leaf::Group(group) => {
                for t in &group.terms {
                    for (slot, positions) in out.iter_mut().zip(index.positions_in(t.id, docs)?) {
                        slot.extend(positions.into_iter().map(|p| (p, p)));
                    }
                }
            }
            plan::Leaf::Phrase(phrase) => {
                for (slot, doc) in out.iter_mut().zip(docs) {
                    if let Ok(i) = phrase.docs.binary_search(doc) {
                        let first = phrase.first[i];
                        slot.push((first, first.saturating_add(phrase.span)));
                    }
                }
            }
        }
    }
    for ranges in &mut out {
        *ranges = merge_ranges(std::mem::take(ranges));
    }
    Ok(out)
}

/// Trie des intervalles inclus et fusionne ceux qui se chevauchent ou se
/// touchent.
fn merge_ranges(mut ranges: Vec<(u32, u32)>) -> Vec<(u32, u32)> {
    ranges.sort_unstable();
    let mut merged: Vec<(u32, u32)> = Vec::with_capacity(ranges.len());
    for (start, end) in ranges {
        match merged.last_mut() {
            Some(last) if start <= last.1.saturating_add(1) => last.1 = last.1.max(end),
            _ => merged.push((start, end)),
        }
    }
    merged
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use super::*;
    use crate::extract::text::from_string;
    use crate::index::{FileStamp, InMemoryIndex};

    fn index_of(texts: &[&str]) -> InMemoryIndex {
        let mut index = InMemoryIndex::new();
        for (i, t) in texts.iter().enumerate() {
            let path = PathBuf::from(format!("doc{i}.txt"));
            index.add_document(path, FileStamp::default(), &from_string(t.to_string()));
        }
        index
    }

    /// Les documents trouvés, triés par identifiant (pour tester le filtrage
    /// booléen indépendamment du classement).
    fn docs(index: &InMemoryIndex, q: &str) -> Vec<DocId> {
        let mut docs: Vec<DocId> = search(index, q)
            .unwrap()
            .hits
            .into_iter()
            .map(|h| h.doc)
            .collect();
        docs.sort_unstable();
        docs
    }

    /// Les documents trouvés, dans l'ordre du classement.
    fn ranked(index: &InMemoryIndex, q: &str) -> Vec<DocId> {
        search(index, q)
            .unwrap()
            .hits
            .into_iter()
            .map(|h| h.doc)
            .collect()
    }

    fn corpus() -> InMemoryIndex {
        index_of(&[
            "La transformée de Fourier d'un signal continu.", // 0
            "La transformée de Laplace et les équations.",    // 1
            "Fourier discrète : la FFT calcule vite.",        // 2
            "Nous avons calculé la moyenne des notes.",       // 3
            "We are computing the average of the grades.",    // 4
        ])
    }

    #[test]
    fn dans_un_dossier() {
        let sep = std::path::MAIN_SEPARATOR;
        let mut index = InMemoryIndex::new();
        let root = if cfg!(windows) { r"C:\Cours" } else { "/Cours" };
        let paths = ["Maths/a.txt", "Maths/b.txt", "Maths2/c.txt", "Physique/d.txt"];
        for p in paths {
            let path = PathBuf::from(format!("{root}{sep}{}", p.replace('/', &sep.to_string())));
            index.add_document(path, FileStamp::default(), &from_string("fourier".into()));
        }
        let found = |scope: &str| {
            let outcome = search_top_in(&index, "fourier", 1, Some(Path::new(scope))).unwrap();
            (outcome.total, outcome.hits.len())
        };
        // Le total est celui du dossier, pas de tout l'index ; `Maths` ne
        // contient pas `Maths2`.
        assert_eq!(found(&format!("{root}{sep}Maths")), (2, 1));
        assert_eq!(found(&format!("{root}{sep}Maths{sep}")), (2, 1));
        assert_eq!(found(root), (4, 1));
        assert_eq!(found(&format!("{root}{sep}Chimie")), (0, 0));
        if cfg!(windows) {
            assert_eq!(found(r"c:\cours\maths"), (2, 1), "casse ASCII ignorée");
            assert_eq!(found(r"C:\"), (4, 1));
            assert!(!in_scope(Path::new(r"D:\Cours\a"), Path::new(r"C:\")));
        }
        assert_eq!(search_top(&index, "fourier", 10).unwrap().total, 4);
    }

    #[test]
    fn filtres_type_et_date() {
        let mut index = InMemoryIndex::new();
        let day = 86_400 * 1_000_000_000u64;
        // 2025-06-15 et 2024-06-15, minuit UTC (milieu de journée partout).
        let (recent, old) = (20_254 * day + day / 2, 19_889 * day + day / 2);
        for (path, text, modified_ns) in [
            ("a.pdf", "fourier série", recent),
            ("b.pdf", "fourier", old),
            ("c.docx", "fourier", recent),
            ("d.md", "laplace", recent),
        ] {
            let stamp = FileStamp { size: 1, modified_ns };
            index.add_document(PathBuf::from(path), stamp, &from_string(text.into()));
        }
        let names = |q: &str| -> Vec<String> {
            let mut v: Vec<String> = search(&index, q)
                .unwrap()
                .hits
                .iter()
                .map(|h| index.doc(h.doc).path.display().to_string())
                .collect();
            v.sort();
            v
        };
        assert_eq!(names("fourier type:pdf"), ["a.pdf", "b.pdf"]);
        assert_eq!(
            names("fourier AND type:pdf"),
            ["a.pdf", "b.pdf"],
            "opérateur orphelin retiré"
        );
        assert_eq!(names("(type:pdf) fourier"), ["a.pdf", "b.pdf"]);
        assert_eq!(
            names("fourier NOT type:pdf"),
            ["c.docx"],
            "NOT porte sur le filtre"
        );
        assert_eq!(names("fourier type:pdf modifié:2025"), ["a.pdf"]);
        assert_eq!(names("fourier -type:pdf"), ["c.docx"]);
        assert_eq!(names("fourier type:office"), ["c.docx"]);
        // Seulement des filtres : tous les documents qui y répondent.
        assert_eq!(names("modifié:2025"), ["a.pdf", "c.docx", "d.md"]);
        assert_eq!(names("type:pdf modifié:<2025"), ["b.pdf"]);
        // Le filtre s'applique à toute la requête, même avec OR.
        assert_eq!(names("fourier OR laplace type:md"), ["d.md"]);
        assert!(matches!(
            search(&index, "fourier modifié:2025-13"),
            Err(SearchError::Filter(_))
        ));
        // Les filtres ne sont pas surlignés.
        let hl = highlights(&index, "fourier type:pdf", &[0]).unwrap();
        assert_eq!(hl[0].len(), 1);
        assert_eq!(
            highlights(&index, "type:pdf", &[0]).unwrap(),
            vec![Vec::<(u32, u32)>::new()]
        );
    }

    #[test]
    fn et_ou_non() {
        let index = corpus();
        assert_eq!(docs(&index, "fourier transformée"), vec![0]);
        assert_eq!(docs(&index, "fourier OR laplace"), vec![0, 1, 2]);
        assert_eq!(docs(&index, "fourier -discrète"), vec![0]);
        assert_eq!(docs(&index, "fourier NOT discrète"), vec![0]);
        assert_eq!(docs(&index, "(fourier OR laplace) transformée -continu"), vec![1]);
    }

    #[test]
    fn negation_seule_complement() {
        let index = corpus();
        assert_eq!(docs(&index, "-fourier"), vec![1, 3, 4]);
        assert_eq!(docs(&index, "NOT NOT fourier"), vec![0, 2]);
    }

    #[test]
    fn racinisation_et_accents() {
        let index = corpus();
        // « calculer » trouve « calcule » et « calculé ». (« calculons » donne
        // « calculon » : Snowball ne retire volontairement pas « -ons ».)
        assert_eq!(docs(&index, "calculer"), vec![2, 3]);
        // sans accents dans la requête
        assert_eq!(docs(&index, "transformee"), vec![0, 1]);
        assert_eq!(docs(&index, "EQUATION"), vec![1]);
        // racine anglaise : compute → comput
        assert_eq!(docs(&index, "compute"), vec![4]);
    }

    #[test]
    fn requetes_sans_accents_et_autre_flexion() {
        let index = index_of(&[
            "Analyse des données",
            "Calcul de la dérivée",
            "Une matrice diagonalisée",
        ]);
        assert_eq!(docs(&index, "donnee"), vec![0]);
        assert_eq!(docs(&index, "donnees"), vec![0]);
        assert_eq!(docs(&index, "derivees"), vec![1]);
        assert_eq!(docs(&index, "diagonalisee"), vec![2]);
    }

    #[test]
    fn mots_vides() {
        let index = corpus();
        assert_eq!(docs(&index, "le fourier"), docs(&index, "fourier"));
        let only = search(&index, "le la les").unwrap();
        assert!(only.only_stopwords && only.hits.is_empty());
    }

    #[test]
    fn localisation_premiere_occurrence() {
        let index = index_of(&["intro\nrien\nici Fourier\nFourier encore"]);
        let out = search(&index, "fourier").unwrap();
        assert_eq!(out.hits[0].location, Some(Location::Line(3)));
        // un mot nié ne sert pas à localiser
        let out = search(&index, "intro -absent").unwrap();
        assert_eq!(out.hits[0].location, Some(Location::Line(1)));
    }

    #[test]
    fn bm25_frequence_rarete_longueur() {
        let index = index_of(&[
            "signal bruit",                                    // 0
            "signal signal signal bruit",                      // 1 : tf plus élevé
            "bruit bruit bruit bruit bruit bruit signal",      // 2
            "laplace signal",                                  // 3 : mot rare
            "signal et bien d'autres choses encore à ajouter", // 4 : plus long
        ]);
        let ranked_signal = ranked(&index, "signal");
        assert_eq!(ranked_signal[0], 1, "le tf le plus élevé passe devant");
        // Document court devant document long, à tf égal.
        let pos = |d| ranked_signal.iter().position(|&x| x == d).unwrap();
        assert!(pos(0) < pos(4));
        // « laplace » est rare : le document 3 passe en tête de « signal OR laplace ».
        assert_eq!(ranked(&index, "signal OR laplace")[0], 3);
        // Les scores sont décroissants.
        let out = search(&index, "signal OR bruit").unwrap();
        assert!(out.hits.windows(2).all(|w| w[0].score >= w[1].score));
    }

    #[test]
    fn variantes_d_un_mot_comptees_une_fois() {
        // « données » et « donnees » donnent deux termes différents (« don »,
        // « donne ») mais un seul mot de requête : même score pour les deux
        // documents, de même longueur.
        let index = index_of(&["les données", "les donnees"]);
        let out = search(&index, "données").unwrap();
        assert_eq!(out.hits.len(), 2);
        assert!((out.hits[0].score - out.hits[1].score).abs() < 1e-9);
    }

    #[test]
    fn negation_seule_triee_par_chemin() {
        let index = corpus();
        let out = search(&index, "-fourier").unwrap();
        assert!(out.hits.iter().all(|h| h.score == 0.0));
        assert_eq!(ranked(&index, "-fourier"), vec![1, 3, 4]);
    }

    #[test]
    fn mot_nie_ne_compte_pas_dans_le_score() {
        let index = index_of(&["fourier", "fourier"]);
        let a = search(&index, "fourier").unwrap().hits[0].score;
        let b = search(&index, "fourier -absent").unwrap().hits[0].score;
        assert_eq!(a, b);
    }

    #[test]
    fn phrase_exacte() {
        let index = index_of(&[
            "le théorème de Pythagore est connu",    // 0 : phrase
            "Pythagore et son théorème",             // 1 : mots dans le désordre
            "théorème de Thalès, Pythagore ensuite", // 2 : mots éloignés
            "un théorème sur Pythagore",             // 3 : un autre mot vide à la place de « de »
            "les théorèmes de Pythagore",            // 4 : autre flexion
        ]);
        assert_eq!(docs(&index, "\"théorème de Pythagore\""), vec![0, 3, 4]);
        assert_eq!(docs(&index, "théorème Pythagore"), vec![0, 1, 2, 3, 4]);
        // Sans le mot vide, les mots doivent être collés.
        assert_eq!(docs(&index, "\"théorème Pythagore\""), Vec::<DocId>::new());
        assert_eq!(docs(&index, "\"Pythagore et son théorème\""), vec![1]);
        // Négation d'une phrase.
        assert_eq!(docs(&index, "pythagore -\"théorème de pythagore\""), vec![1, 2]);
        // Phrase d'un seul mot, phrase de mots vides.
        assert_eq!(docs(&index, "\"thalès\""), vec![2]);
        assert!(search(&index, "\"de la\"").unwrap().only_stopwords);
    }

    /// Limite assumée : l'index ne sait pas quel mot occupait la place d'un
    /// mot vide, donc n'importe quel mot (même indexé) y convient.
    #[test]
    fn place_du_mot_vide_accepte_n_importe_quel_mot() {
        let index = index_of(&["théorème remarquable Pythagore"]);
        assert_eq!(docs(&index, "\"théorème de Pythagore\""), vec![0]);
    }

    #[test]
    fn phrase_localisee_et_comptee() {
        let index = index_of(&["Pythagore seul\nencore Pythagore\nthéorème de Pythagore"]);
        let out = search(&index, "\"théorème de Pythagore\"").unwrap();
        assert_eq!(out.hits[0].location, Some(Location::Line(3)));
        let twice = index_of(&["alpha beta alpha beta", "alpha beta gamma"]);
        assert_eq!(
            ranked(&twice, "\"alpha beta\"")[0],
            0,
            "deux occurrences de la phrase"
        );
    }

    #[test]
    fn phrase_sur_deux_lignes() {
        let index = index_of(&["la transformée\nde Fourier"]);
        assert_eq!(docs(&index, "\"transformée de Fourier\""), vec![0]);
    }

    #[test]
    fn faute_de_frappe_automatique() {
        let index = corpus();
        // « fourrier » n'existe pas : recherche approchée, annoncée.
        let out = search(&index, "fourrier").unwrap();
        let mut found: Vec<DocId> = out.hits.iter().map(|h| h.doc).collect();
        found.sort_unstable();
        assert_eq!(found, vec![0, 2]);
        assert_eq!(out.corrections.len(), 1);
        assert_eq!(out.corrections[0].word, "fourrier");
        assert!(out.corrections[0].suggestions.contains(&"fouri".to_string()));
        // Un mot qui existe n'est pas corrigé.
        assert!(search(&index, "fourier").unwrap().corrections.is_empty());
        // Mot court : aucune tolérance.
        assert!(search(&index, "fft").unwrap().corrections.is_empty());
        assert!(search(&index, "ffx").unwrap().hits.is_empty());
    }

    /// Jalon 19 : la faute tombe dans le suffixe, que la racinisation retire
    /// du mot de l'index (`convolution` → `convolu`, `traitement` → `trait`) :
    /// le mot tapé, lui, garde son suffixe abîmé et restait loin de la racine.
    #[test]
    fn faute_dans_le_suffixe() {
        let index = index_of(&[
            "le produit de convolution",
            "traitement du signal",
            "la convergence de la série",
            "une suite convergente",
            "rien à voir",
        ]);
        for (typo, doc) in [
            ("convolutoin", 0),  // -tion → -toin (inversion)
            ("convolutino", 0),  // -tion → -tino
            ("convolutoins", 0), // au pluriel
            ("traitemnet", 1),   // -ment → -mnet
            ("traitemant", 1),   // -ment → -mant
            ("convergance", 2),  // -ence → -ance
        ] {
            let out = search(&index, typo).unwrap();
            let found: Vec<DocId> = out.hits.iter().map(|h| h.doc).collect();
            assert!(found.contains(&doc), "« {typo} » : {found:?}");
            assert_eq!(out.corrections.len(), 1, "« {typo} » annoncé");
            assert!(!out.corrections[0].suggestions.is_empty(), "« {typo} »");
        }
        // Le mot juste n'est pas corrigé ; un mot sans rapport ne ramène rien.
        assert!(search(&index, "convolution").unwrap().corrections.is_empty());
        assert!(search(&index, "xylophonement").unwrap().hits.is_empty());
        // Jamais dans une phrase.
        assert!(
            search(&index, "\"produit de convolutoin\"")
                .unwrap()
                .hits
                .is_empty()
        );
        // Même résultat sur disque.
        let disk = crate::store::DiskIndex::from_segment_bytes(crate::store::segment::encode(
            &index,
            std::path::Path::new(""),
        ))
        .unwrap();
        for typo in ["convolutoin", "traitemnet", "convergance"] {
            let ids = |o: SearchOutcome| o.hits.into_iter().map(|h| h.doc).collect::<Vec<_>>();
            assert_eq!(
                ids(search(&disk, typo).unwrap()),
                ids(search(&index, typo).unwrap()),
                "{typo}"
            );
        }
    }

    #[test]
    fn mot_nie_jamais_elargi_d_office() {
        // « laplase » est absent ; sans précaution, la recherche approchée
        // le changerait en « laplace » et exclurait le document 0 en silence.
        let index = index_of(&["signal et laplace", "signal seul"]);
        let out = search(&index, "signal -laplase").unwrap();
        let mut found: Vec<DocId> = out.hits.iter().map(|h| h.doc).collect();
        found.sort_unstable();
        assert_eq!(found, vec![0, 1]);
        assert!(out.corrections.is_empty());
        // Demandé explicitement avec ~ : là, oui.
        assert_eq!(docs(&index, "signal -laplase~"), vec![1]);
    }

    #[test]
    fn phrase_jamais_approchee() {
        let index = index_of(&["le tri fusion"]);
        assert_eq!(docs(&index, "\"tri fusion\""), vec![0]);
        assert!(search(&index, "\"tri fussion\"").unwrap().hits.is_empty());
    }

    #[test]
    fn seuls_les_termes_les_plus_proches() {
        // « matrcie » : « matric » est à distance 1 ; « matricul » (distance
        // 2 de la forme tapée) est écarté.
        let index = index_of(&["une matrice", "un matricule"]);
        let out = search(&index, "matrcie").unwrap();
        assert_eq!(out.hits.iter().map(|h| h.doc).collect::<Vec<_>>(), vec![0]);
        assert_eq!(out.corrections[0].suggestions, vec!["matric".to_string()]);
        assert!(!out.corrections[0].forced);
    }

    #[test]
    fn seuil_par_forme() {
        // « fourrier » (8 lettres) tolère 2 erreurs, mais sa racine « fourri »
        // (6 lettres) une seule : « four » (distance 2 de la racine) n'est
        // pas ramené.
        let index = index_of(&["un four", "Fourier"]);
        assert_eq!(docs(&index, "fourrier"), vec![1]);
    }

    #[test]
    fn tilde_force_l_approche_et_penalise() {
        let index = index_of(&["laplace", "laplase"]);
        // Sans ~ : « laplace » existe, seul le document exact.
        assert_eq!(docs(&index, "laplace"), vec![0]);
        // Avec ~ : les deux, l'exact devant.
        assert_eq!(ranked(&index, "laplace~"), vec![0, 1]);
        let out = search(&index, "laplace~").unwrap();
        assert!(out.hits[0].score > out.hits[1].score);
    }

    /// `search_top(k)` = les k premiers de `search`, à l'identique, pour tous
    /// les k, et le même total.
    #[test]
    fn meilleurs_resultats_identiques_au_debut_du_classement() {
        let index = index_of(&[
            "signal bruit",
            "signal signal signal bruit",
            "bruit bruit bruit bruit bruit bruit signal",
            "laplace signal",
            "signal et bien d'autres choses encore à ajouter",
            "signal bruit",
            "rien",
            "encore signal",
        ]);
        for q in [
            "signal",
            "signal OR bruit",
            "-laplace",
            "bruit -signal",
            "\"signal bruit\"",
            "signl",
            "le",
        ] {
            let all = search(&index, q).unwrap();
            assert_eq!(all.total, all.hits.len());
            for k in 0..=all.hits.len() + 1 {
                let top = search_top(&index, q, k).unwrap();
                assert_eq!(top.total, all.total, "{q} k={k}");
                assert_eq!(top.hits, all.hits[..k.min(all.hits.len())], "{q} k={k}");
                assert_eq!(top.corrections, all.corrections);
                assert_eq!(top.only_stopwords, all.only_stopwords);
            }
        }
    }

    /// Au-delà de [`PATH_RANKS_FROM`] résultats, l'index sur disque classe
    /// les égalités par rang de chemin (jalon 8) : même ordre que l'index en
    /// mémoire, qui compare les chemins. Les documents sont ajoutés dans un
    /// ordre sans rapport avec celui des chemins (`d10` avant `d9`…).
    #[test]
    fn rang_des_chemins_meme_ordre_que_les_chemins() {
        let n = 3 * PATH_RANKS_FROM as u32;
        let mut memory = InMemoryIndex::new();
        for i in 0..n {
            let j = (i * 7919) % n;
            let text = match j % 3 {
                0 => "signal bruit",
                1 => "signal",
                _ => "bruit",
            };
            memory.add_document(
                PathBuf::from(format!("dossier/d{j}.txt")),
                FileStamp::default(),
                &from_string(text.to_string()),
            );
        }
        let disk = crate::store::DiskIndex::from_segment_bytes(crate::store::segment::encode(
            &memory,
            std::path::Path::new(""),
        ))
        .unwrap();
        assert!(disk.path_ranks().is_some());
        for q in ["-signal", "signal", "signal OR bruit", "-zzz"] {
            let all = search(&memory, q).unwrap();
            assert!(all.total >= PATH_RANKS_FROM, "{q}");
            for k in [0, 1, 7, 50, all.total - 1, all.total, all.total + 1] {
                let expected = &all.hits[..k.min(all.total)];
                let paths = |hits: &[Hit], index: &dyn Fn(DocId) -> PathBuf| {
                    hits.iter().map(|h| (index(h.doc), h.score)).collect::<Vec<_>>()
                };
                let got = search_top(&disk, q, k).unwrap();
                assert_eq!(got.total, all.total, "{q} k={k}");
                assert_eq!(
                    paths(&got.hits, &|d| disk.doc(d).path.clone()),
                    paths(expected, &|d| memory.doc(d).path.clone()),
                    "{q} k={k}"
                );
            }
        }
    }

    #[test]
    fn erreur_de_syntaxe() {
        assert!(matches!(
            search(&corpus(), "(fourier"),
            Err(SearchError::Parse(ParseError::MissingCloseParen))
        ));
    }
}
