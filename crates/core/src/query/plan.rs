//! Préparation d'une requête : de l'arbre syntaxique aux listes de documents.
//!
//! Chaque feuille de la requête (un mot, un mot approché, une phrase) est
//! **résolue une seule fois** : ses termes, ses documents et, pour une
//! phrase, ses occurrences. L'évaluation booléenne puis le classement BM25
//! réutilisent ce travail sans relire l'index.
//!
//! ```text
//! "fourier transformée" -laplace
//!        │
//!        ▼
//! Node::And [ Leaf 0 (phrase : docs, tf, 1re position),
//!             Not(Leaf 1 (groupe : termes {laplac}, docs)) ]
//! ```

use super::fuzzy::{Matcher, max_distance, suffix_repairs};
use super::parser::Query;
use crate::analysis::{QueryToken, analyze_query_phrase, analyze_query_word};
use crate::index::{DocId, IndexRead, TermId};
use crate::store::StoreError;

use super::boolean::{intersect, union};

/// Au plus autant de termes proches par mot : borne le travail et le bruit.
pub const MAX_EXPANSIONS: usize = 50;

/// Un terme de l'index retenu pour un token, avec sa distance au mot tapé
/// (0 : correspondance exacte).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GroupTerm {
    pub id: TermId,
    pub distance: u32,
}

/// Les termes qui comptent pour **un** token de requête, traités comme un
/// seul terme : racine française, racine anglaise, forme sans accents, et
/// termes proches s'il y a lieu.
#[derive(Debug, Clone, Default)]
pub struct Group {
    pub terms: Vec<GroupTerm>,
    /// Union des documents de ces termes, triée.
    pub docs: Vec<DocId>,
}

/// Une phrase exacte, déjà cherchée.
#[derive(Debug, Clone, Default)]
pub struct PhraseHits {
    /// Documents où la phrase apparaît, triés.
    pub docs: Vec<DocId>,
    /// Nombre d'occurrences de la phrase dans chacun (son « tf »).
    pub counts: Vec<u32>,
    /// Position du premier mot de la première occurrence.
    pub first: Vec<u32>,
    /// Écart entre le premier et le dernier mot retenu de la phrase : une
    /// occurrence couvre les positions `first ..= first + span` (mots vides
    /// intermédiaires compris).
    pub span: u32,
}

#[derive(Debug, Clone)]
pub enum Leaf {
    Group(Group),
    Phrase(PhraseHits),
}

impl Leaf {
    pub fn docs(&self) -> &[DocId] {
        match self {
            Leaf::Group(g) => &g.docs,
            Leaf::Phrase(p) => &p.docs,
        }
    }
}

/// La requête une fois résolue. Les feuilles sont rangées à part (dans
/// [`Plan::leaves`]) ; l'arbre ne garde que leur numéro.
#[derive(Debug, Clone)]
pub enum Node {
    Leaf(usize),
    And(Vec<Node>),
    Or(Vec<Node>),
    Not(Box<Node>),
    /// Rien à chercher (mots vides) : aucune contrainte.
    Empty,
}

/// Quand chercher les termes proches d'un token.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Approx {
    /// Jamais : mots d'une phrase exacte.
    Off,
    /// Seulement si le token ne correspond à aucun terme (mot hors négation).
    Auto,
    /// Toujours : `mot~`.
    Forced,
}

/// Un mot cherché de façon approchée, pour l'annoncer à l'utilisateur.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Correction {
    /// Le mot tapé (minuscules, sans accents).
    pub word: String,
    /// Les termes proches retenus (des racines), du plus proche au plus loin
    /// (les 5 premiers).
    pub suggestions: Vec<String>,
    /// Le nombre de termes proches ajoutés à la recherche (jalon 19 : sert à
    /// mesurer le bruit, `tests/fautes.rs`).
    pub terms: usize,
    /// Vrai pour `mot~` (le mot peut exister), faux pour un mot absent de
    /// l'index.
    pub forced: bool,
}

#[derive(Debug, Clone)]
pub struct Plan {
    pub root: Node,
    pub leaves: Vec<Leaf>,
    /// `positive[i]` : la feuille `i` n'est pas sous une négation. Seules ces
    /// feuilles comptent pour le score et la localisation.
    pub positive: Vec<bool>,
    pub corrections: Vec<Correction>,
}

impl Plan {
    /// Les feuilles qui ne sont pas sous une négation.
    pub fn positive_leaves(&self) -> impl Iterator<Item = &Leaf> {
        self.leaves
            .iter()
            .zip(&self.positive)
            .filter_map(|(leaf, &positive)| positive.then_some(leaf))
    }
}

/// Résout chaque feuille de la requête.
pub fn build(index: &impl IndexRead, query: &Query) -> Result<Plan, StoreError> {
    let mut plan = Plan {
        root: Node::Empty,
        leaves: Vec::new(),
        positive: Vec::new(),
        corrections: Vec::new(),
    };
    plan.root = node(index, query, false, &mut plan)?;
    Ok(plan)
}

fn push_leaf(plan: &mut Plan, leaf: Leaf, negated: bool) -> Node {
    plan.leaves.push(leaf);
    plan.positive.push(!negated);
    Node::Leaf(plan.leaves.len() - 1)
}

fn node(index: &impl IndexRead, query: &Query, negated: bool, plan: &mut Plan) -> Result<Node, StoreError> {
    Ok(match query {
        Query::Word(raw) => word(index, raw, false, negated, plan)?,
        Query::Fuzzy(raw) => word(index, raw, true, negated, plan)?,
        Query::Phrase(raw) => phrase(index, raw, negated, plan)?,
        Query::And(items) => Node::And(
            items
                .iter()
                .map(|q| node(index, q, negated, plan))
                .collect::<Result<_, _>>()?,
        ),
        Query::Or(items) => Node::Or(
            items
                .iter()
                .map(|q| node(index, q, negated, plan))
                .collect::<Result<_, _>>()?,
        ),
        Query::Not(inner) => Node::Not(Box::new(node(index, inner, !negated, plan)?)),
    })
}

/// Un mot de requête : ET entre ses tokens (`calcul-différentiel` en donne
/// deux), un groupe de termes par token.
fn word(
    index: &impl IndexRead,
    raw: &str,
    forced: bool,
    negated: bool,
    plan: &mut Plan,
) -> Result<Node, StoreError> {
    // Un mot nié n'est jamais élargi d'office : `-brouillon` ne doit pas
    // exclure en silence des documents qui contiennent un mot voisin.
    let approx = match (forced, negated) {
        (true, _) => Approx::Forced,
        (false, false) => Approx::Auto,
        (false, true) => Approx::Off,
    };
    let mut nodes = Vec::new();
    for token in analyze_query_word(raw) {
        let group = group(index, &token, approx, &mut plan.corrections)?;
        nodes.push(push_leaf(plan, Leaf::Group(group), negated));
    }
    Ok(match nodes.len() {
        0 => Node::Empty,
        1 => nodes.pop().unwrap(),
        _ => Node::And(nodes),
    })
}

/// Les termes d'un token : correspondances exactes, plus les termes proches
/// selon `approx`.
fn group(
    index: &impl IndexRead,
    token: &QueryToken,
    approx: Approx,
    corrections: &mut Vec<Correction>,
) -> Result<Group, StoreError> {
    let exact = index.resolve(token)?;
    let mut terms: Vec<GroupTerm> = exact.iter().map(|&id| GroupTerm { id, distance: 0 }).collect();
    let wanted = match approx {
        Approx::Off => false,
        Approx::Auto => exact.is_empty(),
        Approx::Forced => true,
    };
    if wanted {
        let forced = approx == Approx::Forced;
        let mut suggestions = Vec::new();
        for near in near_terms(index, token, forced)? {
            let new: Vec<TermId> = near.ids.into_iter().filter(|id| !exact.contains(id)).collect();
            if new.is_empty() {
                continue;
            }
            suggestions.push(near.text);
            terms.extend(new.into_iter().map(|id| GroupTerm {
                id,
                distance: near.distance,
            }));
        }
        let count = suggestions.len();
        suggestions.truncate(5);
        corrections.push(Correction {
            word: token.word.clone(),
            suggestions,
            terms: count,
            forced,
        });
    }
    let mut docs = Vec::new();
    for t in &terms {
        docs = union(&docs, &index.doc_ids(t.id)?);
    }
    Ok(Group { terms, docs })
}

/// Les termes du vocabulaire proches de l'une des formes du token (mot tapé,
/// racines, clés sans accents).
///
/// - **Seuil par forme** : chaque forme a droit à [`max_distance`] de *sa*
///   longueur. `fourrier` (8 lettres) tolère 2 erreurs, mais sa racine
///   `fourri` (6 lettres) n'en tolère qu'une : sinon elle ramènerait `four`,
///   `pourri`, `nourri`…
/// - **Seuls les plus proches** : s'il existe des termes à distance 1, ceux à
///   distance 2 sont écartés. Les termes à distance 0 d'une forme (déjà
///   trouvés, ou non) ne comptent pas pour ce choix.
/// - Au plus [`MAX_EXPANSIONS`] termes distincts, triés par distance puis par
///   ordre alphabétique : le résultat est identique en mémoire et sur disque,
///   alors que les identifiants de termes y diffèrent (et qu'un terme a un
///   identifiant par segment sur disque).
fn near_terms(index: &impl IndexRead, token: &QueryToken, forced: bool) -> Result<Vec<NearTerm>, StoreError> {
    let mut forms: Vec<&str> = vec![token.word.as_str()];
    for form in token.stems.iter().chain(&token.unaccented) {
        if !forms.contains(&form.as_str()) {
            forms.push(form);
        }
    }
    let mut matchers: Vec<Matcher> = forms
        .iter()
        .map(|f| {
            let max = max_distance(f);
            Matcher::new(f, if forced { max.max(1) } else { max })
        })
        .filter(|m| m.max() > 0)
        .collect();
    // Jalon 19 : le mot, suffixe réparé (`convolutoin` → `convolution`), puis
    // racinisé comme à l'indexation. Ses racines sont cherchées telles quelles,
    // à distance 1 : la réparation est la faute.
    let repaired: Vec<String> = suffix_repairs(&token.word)
        .iter()
        .flat_map(|word| analyze_query_word(word))
        .flat_map(|t| t.stems.into_iter().chain(t.unaccented))
        .filter(|form| !forms.contains(&form.as_str()))
        .collect();
    if matchers.is_empty() && repaired.is_empty() {
        return Ok(Vec::new());
    }
    let mut found: Vec<NearTerm> = Vec::new();
    index.for_each_term(&mut |term, ids| {
        let fixed = repaired.iter().any(|r| r == term).then_some(1);
        let best = matchers
            .iter_mut()
            .filter_map(|m| m.distance(term))
            .chain(fixed)
            .min();
        if let Some(distance) = best {
            found.push(NearTerm {
                text: term.to_string(),
                distance,
                ids: ids.to_vec(),
            });
        }
    })?;
    let closest = found.iter().map(|t| t.distance).filter(|&d| d > 0).min();
    found.retain(|t| t.distance == 0 || Some(t.distance) == closest);
    found.sort_by(|a, b| (a.distance, &a.text).cmp(&(b.distance, &b.text)));
    found.truncate(MAX_EXPANSIONS);
    Ok(found)
}

/// Un terme proche : son texte, sa distance, ses identifiants.
struct NearTerm {
    text: String,
    distance: u32,
    ids: Vec<TermId>,
}

/// Une phrase : les tokens doivent se suivre avec les mêmes écarts que dans
/// la requête (les mots vides comptent pour une position).
fn phrase(index: &impl IndexRead, raw: &str, negated: bool, plan: &mut Plan) -> Result<Node, StoreError> {
    let slots = analyze_query_phrase(raw);
    if slots.is_empty() {
        return Ok(Node::Empty);
    }
    let mut groups = Vec::with_capacity(slots.len());
    for (_, token) in &slots {
        // Une phrase exacte n'est jamais élargie aux termes proches.
        groups.push(group(index, token, Approx::Off, &mut plan.corrections)?);
    }
    if groups.len() == 1 {
        // Un seul mot : pas besoin des positions.
        let group = groups.pop().unwrap();
        return Ok(push_leaf(plan, Leaf::Group(group), negated));
    }
    let offsets: Vec<u32> = slots.iter().map(|(o, _)| *o).collect();
    let hits = find_phrase(index, &groups, &offsets)?;
    Ok(push_leaf(plan, Leaf::Phrase(hits), negated))
}

/// Cherche la phrase en deux temps :
/// 1. les documents qui contiennent **tous** les mots (intersection, rapide) ;
/// 2. pour ceux-là seulement, les positions de chaque mot, et la vérification
///    des écarts.
fn find_phrase(index: &impl IndexRead, groups: &[Group], offsets: &[u32]) -> Result<PhraseHits, StoreError> {
    let mut lists: Vec<&[DocId]> = groups.iter().map(|g| g.docs.as_slice()).collect();
    lists.sort_by_key(|l| l.len());
    let candidates = lists
        .iter()
        .skip(1)
        .fold(lists[0].to_vec(), |acc, l| intersect(&acc, l));

    // positions[mot][candidat] : positions triées, tous termes du groupe confondus.
    let mut positions: Vec<Vec<Vec<u32>>> = Vec::with_capacity(groups.len());
    for g in groups {
        let mut merged: Vec<Vec<u32>> = vec![Vec::new(); candidates.len()];
        for t in &g.terms {
            for (slot, list) in merged.iter_mut().zip(index.positions_in(t.id, &candidates)?) {
                slot.extend(list);
            }
        }
        if g.terms.len() > 1 {
            for slot in &mut merged {
                slot.sort_unstable();
                slot.dedup();
            }
        }
        positions.push(merged);
    }

    let mut hits = PhraseHits::default();
    for (c, &doc) in candidates.iter().enumerate() {
        let mut count = 0u32;
        let mut first = None;
        for &start in &positions[0][c] {
            let matches = offsets.iter().zip(&positions).skip(1).all(|(&offset, word)| {
                start
                    .checked_add(offset)
                    .is_some_and(|p| word[c].binary_search(&p).is_ok())
            });
            if matches {
                count += 1;
                first.get_or_insert(start);
            }
        }
        if let Some(first) = first {
            hits.docs.push(doc);
            hits.counts.push(count);
            hits.first.push(first);
        }
    }
    hits.span = offsets.last().copied().unwrap_or(0);
    Ok(hits)
}
