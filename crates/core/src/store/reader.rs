//! Lecture d'un index formé de plusieurs segments (jalon 5).
//!
//! # Des identifiants globaux, denses, sans trou
//!
//! Chaque segment numérote ses documents à partir de 0 (numéros *locaux*).
//! L'index courant les met bout à bout, en **sautant les documents
//! supprimés** :
//!
//! ```text
//! segment A : locaux 0 1 2 3   supprimé : 1      → globaux 0 · 1 2
//! segment B : locaux 0 1 2     supprimé : aucun  → globaux 3 4 5
//!                                   (base de B = 3 = nombre de vivants de A)
//! ```
//!
//! Les requêtes voient donc un index ordinaire, de `doc_count()` documents
//! numérotés `0..doc_count()` : la négation (`-mot`, complément sur tous les
//! documents), le nombre de documents `N` et la longueur moyenne de BM25 ne
//! comptent jamais un document supprimé. Le module `query` n'a pas changé.
//!
//! Pour chaque segment, deux tables font la conversion :
//! - `live[i]` : numéro local du i-ième document vivant (global → local) ;
//! - `rank[local]` : son rang parmi les vivants, ou [`DELETED`] (local → global).
//!
//! Les deux sont croissantes : une liste triée de documents reste triée
//! quand on la convertit, ce dont les fusions de listes ont besoin.
//!
//! # Termes
//!
//! Un même mot a un identifiant différent dans chaque segment :
//! `TermId global = base du segment + ordinal local`. Un mot de requête
//! devient un *groupe* qui réunit tous ses identifiants, ce que le classement
//! sait déjà faire (il additionne les tf et prend l'union des documents :
//! c'est exactement le df global). Un terme dont tous les documents sont
//! supprimés est **mort** : il est ignoré, sinon il empêcherait la recherche
//! approchée de se déclencher, ou passerait devant un terme vivant.

use std::path::{Path, PathBuf};
use std::sync::{Arc, OnceLock};

use super::manifest::{Failure, Manifest};
use super::segment::{self, Segment, TermPostings};
use super::strtable::{Iter, Table};
use super::{MANIFEST, StoreError, corrupt, with_retry};
use crate::analysis::QueryToken;
use crate::index::{DocId, DocMeta, IndexRead, TermId};

/// Marque d'un document supprimé dans `rank`.
const DELETED: u32 = u32::MAX;

/// Un segment de l'index courant, avec ses suppressions. Partagé (`Arc`)
/// entre les instantanés successifs tant que ses suppressions ne changent pas.
#[derive(Debug)]
pub struct Part {
    pub(crate) name: String,
    pub(crate) segment: Arc<Segment>,
    /// Numéros locaux supprimés, triés.
    pub(crate) deleted: Vec<u32>,
    live: Vec<u32>,
    rank: Vec<u32>,
    /// Calculé à la première demande, seulement s'il y a des suppressions.
    alive_terms: OnceLock<Result<Vec<bool>, String>>,
}

impl Part {
    pub(crate) fn new(name: String, segment: Arc<Segment>, deleted: Vec<u32>) -> Result<Part, StoreError> {
        let n = segment.doc_count();
        if deleted.windows(2).any(|w| w[0] >= w[1]) || deleted.last().is_some_and(|&d| d >= n) {
            return Err(corrupt("suppressions incohérentes avec le segment"));
        }
        let mut rank = vec![0; n as usize];
        let mut live = Vec::with_capacity(n as usize - deleted.len());
        let mut next_deleted = deleted.iter().peekable();
        for local in 0..n {
            if next_deleted.next_if_eq(&&local).is_some() {
                rank[local as usize] = DELETED;
            } else {
                rank[local as usize] = live.len() as u32;
                live.push(local);
            }
        }
        Ok(Part {
            name,
            segment,
            deleted,
            live,
            rank,
            alive_terms: OnceLock::new(),
        })
    }

    pub(crate) fn live_count(&self) -> u32 {
        self.live.len() as u32
    }

    /// Les numéros locaux des documents vivants.
    pub(crate) fn live(&self) -> &[u32] {
        &self.live
    }

    pub(crate) fn is_live(&self, local: u32) -> bool {
        self.rank.get(local as usize).is_some_and(|&r| r != DELETED)
    }

    /// Le terme de charge utile `payload` a-t-il encore un document vivant ?
    /// Ne décode que ce terme : c'est le test d'une recherche exacte, qui ne
    /// doit pas payer la table complète de [`Self::term_alive`].
    fn payload_alive(&self, payload: &[u8]) -> Result<bool, StoreError> {
        if self.deleted.is_empty() {
            return Ok(true);
        }
        let docs = self
            .segment
            .postings_of(payload)?
            .doc_ids(self.segment.doc_count())?;
        Ok(docs.iter().any(|&d| self.is_live(d)))
    }

    /// Le terme d'ordinal `ordinal` a-t-il encore un document vivant ? La
    /// réponse vient d'une table calculée une fois pour tout le segment (à la
    /// première recherche approchée, qui parcourt tout le vocabulaire).
    fn term_alive(&self, ordinal: u32) -> Result<bool, StoreError> {
        if self.deleted.is_empty() {
            return Ok(true);
        }
        let alive = self.alive_terms.get_or_init(|| {
            let compute = || -> Result<Vec<bool>, StoreError> {
                let mut alive = Vec::with_capacity(self.segment.term_count());
                let mut iter = self.segment.terms()?.iter()?;
                while let Some((_, _, payload)) = iter.next_entry()? {
                    let docs = self
                        .segment
                        .postings_of(payload)?
                        .doc_ids(self.segment.doc_count())?;
                    alive.push(docs.iter().any(|&d| self.is_live(d)));
                }
                Ok(alive)
            };
            compute().map_err(|e| e.to_string())
        });
        match alive {
            Ok(alive) => Ok(alive.get(ordinal as usize).copied().unwrap_or(false)),
            Err(why) => Err(StoreError::Corrupt(why.clone())),
        }
    }
}

/// Description d'un segment, pour `stats`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SegmentInfo {
    pub name: String,
    pub docs: u32,
    pub deleted: u32,
    pub bytes: u64,
}

/// L'index courant, en lecture seule : un **instantané**. Il ne change
/// jamais ; une écriture produit un nouvel instantané (voir
/// [`super::writer::Index`]).
#[derive(Debug)]
pub struct DiskIndex {
    dir: PathBuf,
    /// Les dossiers indexés (jalon 18 : plusieurs).
    roots: Vec<PathBuf>,
    generation: u64,
    ocr: bool,
    /// La version de l'extraction des segments (jalon 19).
    extraction: u32,
    parts: Vec<Arc<Part>>,
    /// Premier identifiant global de chaque segment.
    doc_bases: Vec<u32>,
    /// Premier identifiant de terme global de chaque segment.
    term_bases: Vec<u32>,
    doc_count: u32,
    avg_doc_len: f64,
    failures: Vec<Failure>,
    /// Le vocabulaire vivant, à plat, construit à la première recherche
    /// approchée (jalon 7, voir [`Vocabulary`]).
    vocabulary: OnceLock<Result<Vocabulary, String>>,
    /// Rang de chaque document dans l'ordre des chemins, calculé à la première
    /// recherche qui en a besoin (jalon 8, voir [`IndexRead::path_ranks`]).
    path_ranks: OnceLock<Vec<u32>>,
}

/// Le vocabulaire vivant d'un instantané, fusionné et mis à plat : tous les
/// termes bout à bout dans une seule chaîne, dans l'ordre alphabétique.
///
/// La recherche approchée compare chaque terme du vocabulaire à la requête.
/// Sur 198 000 termes répartis en deux segments, décoder les tables (clés
/// compressées par préfixes) et les fusionner coûtait 24 ms par recherche,
/// l'automate de Levenshtein presque rien. Un instantané ne change jamais :
/// on fait ce travail une fois, et les recherches suivantes parcourent une
/// chaîne contiguë (environ 20 octets par terme).
#[derive(Debug, Default)]
struct Vocabulary {
    text: String,
    /// Fin de chaque terme dans `text`.
    ends: Vec<u32>,
    ids: Vec<TermId>,
    /// Fin des identifiants de chaque terme dans `ids`.
    id_ends: Vec<u32>,
}

impl Vocabulary {
    fn for_each(&self, f: &mut dyn FnMut(&str, &[TermId])) {
        let (mut start, mut id_start) = (0usize, 0usize);
        for (&end, &id_end) in self.ends.iter().zip(&self.id_ends) {
            let (end, id_end) = (end as usize, id_end as usize);
            f(&self.text[start..end], &self.ids[id_start..id_end]);
            start = end;
            id_start = id_end;
        }
    }

    fn bytes(&self) -> usize {
        self.text.len() + 4 * (self.ends.len() + self.ids.len() + self.id_ends.len())
    }
}

impl DiskIndex {
    /// Ouvre l'index courant du dossier `dir`.
    ///
    /// Une indexation peut remplacer l'index entre la lecture du manifeste et
    /// celle des segments, et supprimer d'anciens segments au passage. Dans
    /// ce cas, on relit le manifeste, qui désigne alors les nouveaux.
    ///
    /// On recommence tant que la génération avance : l'écrivain progresse,
    /// et chaque essai perdu veut seulement dire qu'il a validé pendant notre
    /// lecture. Un écrivain qui valide en boucle serrée peut nous faire
    /// perdre plusieurs courses de suite ; d'où une borne large, qui ne sert
    /// qu'à ne jamais tourner indéfiniment.
    pub fn open(dir: &Path) -> Result<DiskIndex, StoreError> {
        const ATTEMPTS: usize = 64;
        let mut previous_generation = None;
        for _ in 0..ATTEMPTS {
            let manifest = read_manifest(dir)?;
            match load_segments(dir, &manifest) {
                Ok(segments) => {
                    let parts = manifest
                        .segments
                        .iter()
                        .zip(segments)
                        .map(|(s, seg)| Part::new(s.name.clone(), seg, s.deleted.clone()).map(Arc::new))
                        .collect::<Result<Vec<_>, _>>()?;
                    return DiskIndex::assemble(dir, &manifest, parts);
                }
                Err(LoadError::Missing) => {
                    // Même génération qu'à l'essai précédent : un segment a
                    // vraiment disparu, ce n'est pas une indexation en cours.
                    if previous_generation == Some(manifest.generation) {
                        return Err(corrupt("un segment désigné par le manifeste est absent"));
                    }
                    previous_generation = Some(manifest.generation);
                }
                Err(LoadError::Store(e)) => return Err(e),
            }
        }
        Err(StoreError::Busy(ATTEMPTS))
    }

    /// Ouvre un segment déjà chargé en mémoire (sans manifeste). Sert aux
    /// tests de corruption, qui modifient des octets sans passer par le disque.
    pub fn from_segment_bytes(bytes: Vec<u8>) -> Result<DiskIndex, StoreError> {
        let segment = Arc::new(Segment::from_bytes(bytes)?);
        let manifest = Manifest {
            generation: 0,
            roots: Some(
                Some(segment.root().to_path_buf())
                    .filter(|r| !r.as_os_str().is_empty())
                    .into_iter()
                    .collect(),
            ),
            ocr: false,
            extraction: crate::extract::VERSION,
            segments: Vec::new(),
            failures: Vec::new(),
        };
        let part = Part::new(String::new(), segment, Vec::new())?;
        DiskIndex::assemble(Path::new(""), &manifest, vec![Arc::new(part)])
    }

    /// Construit l'instantané : bases des segments, nombre de documents,
    /// longueur moyenne.
    pub(crate) fn assemble(
        dir: &Path,
        manifest: &Manifest,
        parts: Vec<Arc<Part>>,
    ) -> Result<DiskIndex, StoreError> {
        // Jalon 18 : la « racine » d'un segment n'est plus que le début commun
        // de ses chemins, et un index mêle des segments de racines différentes
        // (anciens : la racine indexée ; nouveaux : le dossier commun à leurs
        // documents). Seul un manifeste version 1 prend sa racine du segment.
        let roots = match (&manifest.roots, parts.first()) {
            (Some(roots), _) => roots.clone(),
            (None, Some(first)) if !first.segment.root().as_os_str().is_empty() => {
                vec![first.segment.root().to_path_buf()]
            }
            (None, _) => Vec::new(),
        };
        let mut doc_bases = Vec::with_capacity(parts.len());
        let mut term_bases = Vec::with_capacity(parts.len());
        let (mut docs, mut terms) = (0u32, 0u32);
        let mut total_tokens = 0u64;
        for part in &parts {
            doc_bases.push(docs);
            term_bases.push(terms);
            docs = docs
                .checked_add(part.live_count())
                .ok_or_else(|| corrupt("trop de documents"))?;
            terms = u32::try_from(part.segment.term_count())
                .ok()
                .and_then(|t| terms.checked_add(t))
                .ok_or_else(|| corrupt("trop de termes"))?;
            total_tokens += part
                .live()
                .iter()
                .map(|&l| u64::from(part.segment.docs()[l as usize].token_count))
                .sum::<u64>();
        }
        // Même calcul que l'index en mémoire (somme entière, puis division) :
        // les scores sont identiques au bit près.
        let avg_doc_len = if docs == 0 {
            0.0
        } else {
            total_tokens as f64 / f64::from(docs)
        };
        Ok(DiskIndex {
            dir: dir.to_path_buf(),
            roots,
            generation: manifest.generation,
            ocr: manifest.ocr,
            extraction: manifest.extraction,
            parts,
            doc_bases,
            term_bases,
            doc_count: docs,
            avg_doc_len,
            failures: manifest.failures.clone(),
            vocabulary: OnceLock::new(),
            path_ranks: OnceLock::new(),
        })
    }

    /// Les dossiers indexés (jalon 18 : plusieurs, dans l'ordre des réglages).
    pub fn roots(&self) -> &[PathBuf] {
        &self.roots
    }

    /// Le dossier indexé qui contient `path` (casse ignorée sous Windows).
    pub fn root_of(&self, path: &Path) -> Option<&Path> {
        super::root_of(&self.roots, path)
    }

    /// Le dossier de l'index.
    pub fn dir(&self) -> &Path {
        &self.dir
    }

    pub fn generation(&self) -> u64 {
        self.generation
    }

    /// L'OCR était-il activé pour construire cet index ?
    pub fn ocr(&self) -> bool {
        self.ocr
    }

    /// La version de l'extraction qui a produit cet index (0 : avant le
    /// jalon 19), à comparer à [`crate::extract::VERSION`].
    pub fn extraction(&self) -> u32 {
        self.extraction
    }

    /// Les documents vivants, dans l'ordre de leurs identifiants.
    pub fn docs(&self) -> impl Iterator<Item = &DocMeta> {
        self.parts
            .iter()
            .flat_map(|p| p.live.iter().map(|&l| &p.segment.docs()[l as usize]))
    }

    /// Les fichiers illisibles notés lors de la dernière passe.
    pub fn failures(&self) -> &[Failure] {
        &self.failures
    }

    pub fn segments(&self) -> Vec<SegmentInfo> {
        self.parts
            .iter()
            .map(|p| SegmentInfo {
                name: p.name.clone(),
                docs: p.segment.doc_count(),
                deleted: p.deleted.len() as u32,
                bytes: p.segment.byte_len() as u64,
            })
            .collect()
    }

    /// Mémoire du vocabulaire mis à plat (0 tant qu'aucune recherche
    /// approchée ne l'a construit).
    pub fn vocabulary_bytes(&self) -> usize {
        match self.vocabulary.get() {
            Some(Ok(v)) => v.bytes(),
            _ => 0,
        }
    }

    /// Taille totale des segments.
    pub fn segment_bytes(&self) -> u64 {
        self.parts.iter().map(|p| p.segment.byte_len() as u64).sum()
    }

    pub(crate) fn parts(&self) -> &[Arc<Part>] {
        &self.parts
    }

    /// Le manifeste qui décrit cet instantané.
    pub(crate) fn manifest(&self) -> Manifest {
        Manifest {
            generation: self.generation,
            roots: Some(self.roots.clone()),
            ocr: self.ocr,
            extraction: self.extraction,
            segments: self
                .parts
                .iter()
                .map(|p| super::manifest::SegmentRef {
                    name: p.name.clone(),
                    deleted: p.deleted.clone(),
                })
                .collect(),
            failures: self.failures.clone(),
        }
    }

    /// Nombre de termes distincts encore vivants (fusion des vocabulaires).
    pub fn term_count(&self) -> Result<usize, StoreError> {
        if let [part] = self.parts.as_slice()
            && part.deleted.is_empty()
        {
            return Ok(part.segment.term_count());
        }
        let mut count = 0;
        self.for_each_live_term(&mut |_, _| count += 1)?;
        Ok(count)
    }

    /// Nombre de clés sans accents distinctes.
    pub fn unaccented_count(&self) -> Result<usize, StoreError> {
        if let [part] = self.parts.as_slice() {
            return Ok(part.segment.unaccented_count());
        }
        let tables = self
            .parts
            .iter()
            .map(|p| p.segment.unaccented())
            .collect::<Result<Vec<_>, _>>()?;
        let mut count = 0;
        merge_tables(&tables, |_, _| {
            count += 1;
            Ok(())
        })?;
        Ok(count)
    }

    /// Un identifiant du terme (déjà analysé), s'il existe et est vivant.
    pub fn term_id(&self, term: &str) -> Result<Option<TermId>, StoreError> {
        for (i, part) in self.parts.iter().enumerate() {
            if let Some((ordinal, payload)) = part.segment.terms()?.get(term.as_bytes())?
                && part.payload_alive(payload)?
            {
                return Ok(Some(self.term_bases[i] + ordinal));
            }
        }
        Ok(None)
    }

    /// Chaque terme vivant, une fois, dans l'ordre alphabétique, avec ses
    /// identifiants dans les segments qui le contiennent.
    fn for_each_live_term(&self, f: &mut dyn FnMut(&[u8], &[TermId])) -> Result<(), StoreError> {
        let tables = self
            .parts
            .iter()
            .map(|p| p.segment.terms())
            .collect::<Result<Vec<_>, _>>()?;
        let mut ids = Vec::new();
        merge_tables(&tables, |key, group| {
            ids.clear();
            for &(i, ordinal, _) in group {
                if self.parts[i].term_alive(ordinal)? {
                    ids.push(self.term_bases[i] + ordinal);
                }
            }
            if !ids.is_empty() {
                f(key, &ids);
            }
            Ok(())
        })
    }

    /// Le segment et l'ordinal local d'un identifiant de terme global.
    fn locate_term(&self, term: TermId) -> Result<(usize, TermPostings<'_>), StoreError> {
        let i = self
            .term_bases
            .partition_point(|&b| b <= term)
            .checked_sub(1)
            .ok_or_else(|| corrupt("identifiant de terme inconnu"))?;
        let ordinal = term - self.term_bases[i];
        Ok((i, self.parts[i].segment.term_postings(ordinal)?))
    }

    /// Les documents de `docs` (globaux, triés) qui sont dans le segment `i` :
    /// leur place dans `docs`, et leurs numéros locaux (triés aussi).
    fn local_targets(&self, i: usize, docs: &[DocId]) -> (std::ops::Range<usize>, Vec<u32>) {
        let base = self.doc_bases[i];
        let part = &self.parts[i];
        let start = docs.partition_point(|&d| d < base);
        let end = docs.partition_point(|&d| d < base + part.live_count());
        let locals = docs[start..end]
            .iter()
            .map(|&d| part.live[(d - base) as usize])
            .collect();
        (start..end, locals)
    }
}

impl IndexRead for DiskIndex {
    fn doc_count(&self) -> u32 {
        self.doc_count
    }

    fn doc(&self, doc: DocId) -> &DocMeta {
        assert!(doc < self.doc_count, "document {doc} inexistant");
        let i = self.doc_bases.partition_point(|&b| b <= doc) - 1;
        let part = &self.parts[i];
        &part.segment.docs()[part.live[(doc - self.doc_bases[i]) as usize] as usize]
    }

    /// Les termes d'un token. On rassemble d'abord les **chaînes** (racines,
    /// plus les termes associés aux clés sans accents dans *n'importe quel*
    /// segment), puis on cherche chacune dans *tous* les segments : un segment
    /// peut contenir le terme sans y avoir rencontré la forme sans accents.
    fn resolve(&self, token: &QueryToken) -> Result<Vec<TermId>, StoreError> {
        let mut strings: Vec<Vec<u8>> = token.stems.iter().map(|s| s.as_bytes().to_vec()).collect();
        for part in &self.parts {
            let terms = part.segment.terms()?;
            let unaccented = part.segment.unaccented()?;
            for key in &token.unaccented {
                if let Some((_, payload)) = unaccented.get(key.as_bytes())? {
                    for ordinal in segment::decode_ordinals(payload, part.segment.term_count())? {
                        strings.push(terms.nth(ordinal)?.0);
                    }
                }
            }
        }
        strings.sort_unstable();
        strings.dedup();
        let mut ids = Vec::new();
        for (i, part) in self.parts.iter().enumerate() {
            let terms = part.segment.terms()?;
            for s in &strings {
                if let Some((ordinal, payload)) = terms.get(s)?
                    && part.payload_alive(payload)?
                {
                    ids.push(self.term_bases[i] + ordinal);
                }
            }
        }
        ids.sort_unstable();
        ids.dedup();
        Ok(ids)
    }

    fn doc_ids(&self, term: TermId) -> Result<Vec<DocId>, StoreError> {
        let (i, postings) = self.locate_term(term)?;
        let part = &self.parts[i];
        let base = self.doc_bases[i];
        Ok(postings
            .doc_ids(part.segment.doc_count())?
            .into_iter()
            .filter(|&local| part.is_live(local))
            .map(|local| base + part.rank[local as usize])
            .collect())
    }

    fn first_positions(&self, term: TermId, docs: &[DocId]) -> Result<Vec<Option<u32>>, StoreError> {
        let (i, postings) = self.locate_term(term)?;
        let (range, locals) = self.local_targets(i, docs);
        let mut out = vec![None; docs.len()];
        out[range].copy_from_slice(&postings.first_positions(self.parts[i].segment.doc_count(), &locals)?);
        Ok(out)
    }

    fn tfs(&self, term: TermId, docs: &[DocId]) -> Result<Vec<u32>, StoreError> {
        let (i, postings) = self.locate_term(term)?;
        let (range, locals) = self.local_targets(i, docs);
        let mut out = vec![0; docs.len()];
        out[range].copy_from_slice(&postings.tfs(self.parts[i].segment.doc_count(), &locals)?);
        Ok(out)
    }

    fn positions_in(&self, term: TermId, docs: &[DocId]) -> Result<Vec<Vec<u32>>, StoreError> {
        let (i, postings) = self.locate_term(term)?;
        let (range, locals) = self.local_targets(i, docs);
        let mut out = vec![Vec::new(); docs.len()];
        for (slot, list) in out[range]
            .iter_mut()
            .zip(postings.positions_in(self.parts[i].segment.doc_count(), &locals)?)
        {
            *slot = list;
        }
        Ok(out)
    }

    /// Parcours dans l'ordre alphabétique, chaque terme une seule fois (même
    /// s'il est présent dans plusieurs segments) : deux termes voisins
    /// partagent souvent leur début, ce dont profite l'automate de
    /// Levenshtein. Un terme qui ne serait pas de l'UTF-8 valide (fichier
    /// abîmé) est ignoré.
    ///
    /// Le premier appel met le vocabulaire à plat ([`Vocabulary`]) ; les
    /// suivants le parcourent directement.
    fn for_each_term(&self, f: &mut dyn FnMut(&str, &[TermId])) -> Result<(), StoreError> {
        let vocabulary = self.vocabulary.get_or_init(|| {
            let mut v = Vocabulary::default();
            let built = self.for_each_live_term(&mut |key, ids| {
                if let Ok(term) = std::str::from_utf8(key) {
                    v.text.push_str(term);
                    v.ends.push(v.text.len() as u32);
                    v.ids.extend_from_slice(ids);
                    v.id_ends.push(v.ids.len() as u32);
                }
            });
            built.map(|()| v).map_err(|e| e.to_string())
        });
        match vocabulary {
            Ok(v) => {
                v.for_each(f);
                Ok(())
            }
            Err(why) => Err(StoreError::Corrupt(why.clone())),
        }
    }

    fn avg_doc_len(&self) -> f64 {
        self.avg_doc_len
    }

    fn path_ranks(&self) -> Option<&[u32]> {
        Some(self.path_ranks.get_or_init(|| crate::index::ranks_by_path(self)))
    }
}

fn read_manifest(dir: &Path) -> Result<Manifest, StoreError> {
    match with_retry(|| std::fs::read(dir.join(MANIFEST))) {
        Ok(bytes) => Manifest::decode(&bytes),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Err(StoreError::NotFound(dir.to_path_buf())),
        Err(e) => Err(e.into()),
    }
}

enum LoadError {
    /// Un segment a disparu (remplacé par une indexation en cours ?).
    Missing,
    Store(StoreError),
}

/// Lit les segments du manifeste.
fn load_segments(dir: &Path, manifest: &Manifest) -> Result<Vec<Arc<Segment>>, LoadError> {
    manifest
        .segments
        .iter()
        .map(|s| match Segment::open(&dir.join(&s.name)) {
            Ok(segment) => Ok(Arc::new(segment)),
            Err(StoreError::Io(e)) if e.kind() == std::io::ErrorKind::NotFound => Err(LoadError::Missing),
            Err(e) => Err(LoadError::Store(e)),
        })
        .collect()
}

/// Fusionne plusieurs tables triées : pour chaque clé distincte, dans
/// l'ordre, `f(clé, [(n° de table, ordinal, charge utile)…])`.
///
/// Fusion à k voies classique : on garde l'entrée courante de chaque table,
/// on prend la plus petite clé, on avance les tables qui l'avaient. Il y a
/// peu de segments (une poignée), une recherche linéaire du minimum suffit.
/// L'entrée courante d'une table pendant la fusion : (ordinal, clé copiée, charge utile).
type Head<'a> = (u32, Vec<u8>, &'a [u8]);

pub(crate) fn merge_tables<'a>(
    tables: &[Table<'a>],
    mut f: impl FnMut(&[u8], &[(usize, u32, &'a [u8])]) -> Result<(), StoreError>,
) -> Result<(), StoreError> {
    let mut group: Vec<(usize, u32, &'a [u8])> = Vec::new();
    if let [table] = tables {
        // Un seul segment : pas de copie des clés.
        let mut iter = table.iter()?;
        while let Some((ordinal, key, payload)) = iter.next_entry()? {
            group.clear();
            group.push((0, ordinal, payload));
            f(key, &group)?;
        }
        return Ok(());
    }
    let mut iters: Vec<Iter<'a>> = tables.iter().map(Table::iter).collect::<Result<_, _>>()?;
    let mut heads: Vec<Option<Head<'a>>> = Vec::with_capacity(iters.len());
    for iter in &mut iters {
        heads.push(iter.next_entry()?.map(|(o, k, p)| (o, k.to_vec(), p)));
    }
    let mut key = Vec::new();
    loop {
        let Some(min) = heads.iter().flatten().map(|(_, k, _)| k.as_slice()).min() else {
            return Ok(());
        };
        key.clear();
        key.extend_from_slice(min);
        group.clear();
        for i in 0..heads.len() {
            let Some((ordinal, k, payload)) = &heads[i] else {
                continue;
            };
            if *k != key {
                continue;
            }
            group.push((i, *ordinal, payload));
            match iters[i].next_entry()? {
                Some((o, k, p)) => {
                    let head = heads[i].as_mut().unwrap();
                    if k <= head.1.as_slice() {
                        return Err(corrupt("table non triée"));
                    }
                    head.0 = o;
                    head.1.clear();
                    head.1.extend_from_slice(k);
                    head.2 = p;
                }
                None => heads[i] = None,
            }
        }
        f(&key, &group)?;
    }
}
