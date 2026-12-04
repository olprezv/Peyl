//! Recherche par **nom** de fichier.
//!
//! Jalon 10 : l'explorateur montre, à côté des passages trouvés dans le
//! contenu, les documents dont le nom contient les mots tapés (`td3` trouve
//! `TD3_correction.pdf`) : [`by_name`], qui parcourt les chemins de l'index.
//!
//! Jalon 17 : l'index ne garde que les fichiers dont il sait lire le texte.
//! Une photo (sans OCR), un ZIP, un classeur Excel, une vidéo ou un **dossier**
//! n'y sont pas, donc restaient introuvables par leur nom. Le [`Catalog`] est
//! la liste, **en mémoire seulement**, de tous les fichiers et dossiers d'un
//! dossier (les exclusions mises à part), avec leur taille et leur date. Il
//! est fait d'un parcours, puis tenu à jour par les chemins que donne le
//! watcher ([`Catalog::collect`] puis [`Catalog::apply`]).
//!
//! Jalon 21 : le catalogue est aussi **écrit sur le disque**, sous une forme
//! compacte, pour qu'un autre programme (Norl-Launc) puisse chercher par nom
//! sans parcourir les dossiers : [`crate::store::catalog`]. Le format de
//! l'index (segments, `MANIFEST`) ne change pas.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

use walkdir::WalkDir;

use crate::analysis::normalize::{fold_accents, lowercase, lowercase_into};
use crate::index::{DocId, FileStamp, IndexRead};
use crate::store::catalog::{Builder, CatalogImage, Compact, top};
use crate::walk;

use super::filter::{self, Filters};
use super::in_scope;

/// Les mots d'une requête, pour la recherche par nom : minuscules sans
/// accents. La syntaxe de la recherche plein texte est ignorée : guillemets
/// et `~` retirés, `OR`/`AND` sautés, mots exclus (`-brouillon`) sautés.
pub fn words(input: &str) -> Vec<String> {
    input
        .split_whitespace()
        .filter(|w| !matches!(*w, "OR" | "AND" | "|") && !w.starts_with('-'))
        .map(|w| fold_accents(&lowercase(&w.replace(['"', '~'], ""))))
        .filter(|w| !w.is_empty())
        .collect()
}

/// Une requête par nom : ses mots et ses filtres (`type:`, `modifié:`, qui
/// s'appliquent aussi aux noms depuis le jalon 11 ; `taille:` et `dans:`
/// depuis le jalon 18). `None` : rien à chercher
/// (pas de mot, ou un filtre mal écrit : la recherche par contenu dit
/// pourquoi).
pub(crate) struct NameQuery {
    words: Vec<String>,
    pub(crate) filters: Filters,
}

impl NameQuery {
    pub(crate) fn parse(input: &str) -> Option<NameQuery> {
        let (rest, filters) = filter::split(input).ok()?;
        let words = words(&rest);
        (!words.is_empty()).then_some(NameQuery { words, filters })
    }

    /// La clé de tri d'un nom (minuscules sans accents) qui répond, ou `None`.
    /// Les noms qui **commencent** par le premier mot d'abord, puis les plus
    /// courts (les plus proches de ce qui est tapé).
    pub(crate) fn rank(&self, key: &str) -> Option<(bool, usize)> {
        self.words
            .iter()
            .all(|w| key.contains(w.as_str()))
            .then(|| (!key.starts_with(self.words[0].as_str()), key.chars().count()))
    }
}

/// Le nom de `path`, en minuscules sans accents, dans `lower` ; un nom ASCII
/// (le cas courant) n'alloue rien.
pub(crate) fn fold_name<'a>(name: &str, lower: &'a mut String, folded: &'a mut String) -> &'a str {
    lowercase_into(name, lower);
    if lower.is_ascii() {
        lower
    } else {
        *folded = fold_accents(lower);
        folded
    }
}

/// Les documents (de `scope` et ses sous-dossiers, si donné) dont le **nom**
/// contient tous les mots de `input`, sans tenir compte de la casse ni des
/// accents. Au plus `limit`, avec le nombre total. Ordre : voir
/// [`Catalog::search`] ; à égalité, par chemin.
pub fn by_name(
    index: &impl IndexRead,
    input: &str,
    scope: Option<&Path>,
    limit: usize,
) -> (Vec<DocId>, usize) {
    let Some(query) = NameQuery::parse(input) else {
        return (Vec::new(), 0);
    };
    let mut found: Vec<(bool, usize, DocId)> = Vec::new();
    let (mut lower, mut folded) = (String::new(), String::new());
    for doc in 0..index.doc_count() {
        let path = &index.doc(doc).path;
        if scope.is_some_and(|s| !in_scope(path, s)) || !query.filters.matches(index.doc(doc)) {
            continue;
        }
        let Some(name) = path.file_name() else { continue };
        let key = fold_name(&name.to_string_lossy(), &mut lower, &mut folded);
        if let Some((late, len)) = query.rank(key) {
            found.push((late, len, doc));
        }
    }
    let total = found.len();
    found.sort_by(|a, b| {
        (a.0, a.1)
            .cmp(&(b.0, b.1))
            .then_with(|| index.doc(a.2).path.cmp(&index.doc(b.2).path))
    });
    found.truncate(limit);
    (found.into_iter().map(|(_, _, doc)| doc).collect(), total)
}

/// Un fichier ou un dossier du catalogue.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Named {
    pub path: PathBuf,
    pub is_dir: bool,
    /// Taille (0 pour un dossier) et date de modification, telles que les
    /// donne la liste du dossier (sans relire chaque fichier).
    pub stamp: FileStamp,
}

#[derive(Debug, Clone)]
struct Item {
    named: Named,
    /// Le nom en minuscules sans accents, calculé une fois : une recherche ne
    /// fait plus que des `contains`.
    key: Box<str>,
}

impl Item {
    fn new(named: Named) -> Item {
        let (mut lower, mut folded) = (String::new(), String::new());
        let name = named
            .path
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default();
        let key = fold_name(&name, &mut lower, &mut folded).into();
        Item { named, key }
    }
}

/// Les bornes d'un parcours : au plus `max_items` entrées, et (si donné) pas
/// au-delà de `budget`. Un parcours borné donne un catalogue **incomplet**.
#[derive(Debug, Clone, Copy)]
pub struct ScanLimits {
    pub max_items: usize,
    pub budget: Option<Duration>,
}

impl Default for ScanLimits {
    /// Le catalogue du dossier indexé : sans limite de temps ; deux millions
    /// d'entrées au plus (environ 100 Mo depuis le jalon 23), pour qu'un
    /// dossier démesuré ne prenne pas toute la mémoire.
    fn default() -> ScanLimits {
        ScanLimits {
            max_items: 2_000_000,
            budget: None,
        }
    }
}

/// Les changements à porter au catalogue, préparés **hors du verrou** (ils
/// lisent le disque) par [`Catalog::collect`], appliqués par
/// [`Catalog::apply`].
#[derive(Debug, Default, Clone)]
pub struct Patch {
    /// Chemins retirés, avec tout ce qu'ils contenaient.
    removed: Vec<PathBuf>,
    /// Entrées (re)lues sur le disque.
    added: Vec<Item>,
}

impl Patch {
    fn is_empty(&self) -> bool {
        self.removed.is_empty() && self.added.is_empty()
    }
}

/// Tous les fichiers et dossiers des dossiers indexés.
///
/// Jalon 23 : la **base** est la forme compacte de `noms.ixn`
/// ([`Compact`], environ 45 octets par entrée au lieu de 300), construite
/// pendant le parcours. Les changements vus par le watcher restent à part :
///
/// - `hidden` : les entrées de la base retirées (ou relues), une marque par
///   entrée ;
/// - `added` : les entrées relues sur le disque depuis, triées par chemin.
///
/// Une recherche lit les deux et fusionne les résultats. Les changements
/// rejoignent la base à chaque écriture de `noms.ixn` ([`Catalog::rebase`],
/// au plus une fois par minute dans l'application), ou d'eux-mêmes s'ils
/// deviennent nombreux (lecture seule : pas d'écriture).
#[derive(Debug, Clone)]
pub struct Catalog {
    /// Les dossiers parcourus (jalon 18 : tous les dossiers indexés).
    roots: Vec<PathBuf>,
    base: Arc<Compact>,
    /// Un numéro propre à cette base (voir [`Catalog::rebase`]).
    base_id: u64,
    /// Une marque par entrée de la base (vide tant que rien n'est retiré).
    hidden: Vec<u64>,
    hidden_count: usize,
    /// Triées par chemin, sans doublon.
    added: Vec<Item>,
    /// Les changements appliqués depuis la base, dans l'ordre : rejoués
    /// sur une nouvelle base faite avant les derniers d'entre eux.
    log: Vec<Patch>,
}

/// Le chemin est-il à garder sous `root` (ni la racine elle-même, ni dans un
/// dossier exclu) ?
fn relevant(root: &Path, path: &Path, excludes: &[String]) -> bool {
    path.strip_prefix(root).is_ok_and(|rel| {
        rel.components().next().is_some()
            && !rel
                .components()
                .any(|c| walk::is_excluded(&c.as_os_str().to_string_lossy(), excludes))
    })
}

/// Parcourt `dir` (compris si `with_self`), en passant chaque entrée à
/// `emit` ; `sorted` : dans l'ordre des chemins (chaque dossier trié par nom).
/// Renvoie `false` si une borne a été atteinte (`count` entrées déjà vues).
#[allow(clippy::too_many_arguments)]
fn walk_into(
    dir: &Path,
    with_self: bool,
    excludes: &[String],
    limits: ScanLimits,
    start: Instant,
    sorted: bool,
    count: &mut usize,
    emit: &mut dyn FnMut(Named) -> bool,
) -> bool {
    let mut walker = WalkDir::new(dir).min_depth(usize::from(!with_self));
    if sorted {
        // L'ordre de `Path` compare les composants un à un : un parcours en
        // profondeur, chaque dossier trié par nom, le donne exactement.
        walker = walker.sort_by(|a, b| a.file_name().cmp(b.file_name()));
    }
    let walker = walker
        .into_iter()
        .filter_entry(|e| e.depth() == 0 || !walk::is_excluded(&e.file_name().to_string_lossy(), excludes));
    for entry in walker {
        // Un dossier illisible (accès refusé) est sauté, pas le parcours.
        let Ok(entry) = entry else { continue };
        if *count >= limits.max_items || limits.budget.is_some_and(|b| start.elapsed() > b) {
            return false;
        }
        let file_type = entry.file_type();
        let is_dir = file_type.is_dir();
        if !is_dir && !file_type.is_file() {
            continue;
        }
        // Sous Windows, la valeur gardée par le parcours, sans appel système.
        let stamp = entry.metadata().map_or_else(
            |_| FileStamp::default(),
            |m| FileStamp {
                size: if is_dir { 0 } else { m.len() },
                ..FileStamp::from_metadata(&m)
            },
        );
        if !emit(Named {
            path: entry.into_path(),
            is_dir,
            stamp,
        }) {
            return false;
        }
        *count += 1;
    }
    true
}

/// Un numéro pour chaque base de catalogue créée dans ce processus.
fn next_base_id() -> u64 {
    static NEXT: AtomicU64 = AtomicU64::new(1);
    NEXT.fetch_add(1, Ordering::Relaxed)
}

/// Au-delà de ce nombre de changements gardés à part, ils rejoignent la base
/// d'eux-mêmes (sans attendre une écriture de `noms.ixn`).
fn rebase_threshold(base_len: usize) -> usize {
    (base_len / 16).max(4096)
}

impl Catalog {
    fn with_base(roots: &[PathBuf], base: Compact) -> Catalog {
        Catalog {
            roots: roots.to_vec(),
            base: Arc::new(base),
            base_id: next_base_id(),
            hidden: Vec::new(),
            hidden_count: 0,
            added: Vec::new(),
            log: Vec::new(),
        }
    }

    /// Un catalogue vide de `root` (en attendant le parcours).
    pub fn empty(roots: &[PathBuf]) -> Catalog {
        Catalog::with_base(roots, Compact::empty(roots, false))
    }

    /// Parcourt `root` (sans la racine elle-même), sans entrer dans les
    /// dossiers exclus. Les liens symboliques ne sont pas suivis.
    pub fn scan(root: &Path, excludes: &[String], limits: ScanLimits) -> Catalog {
        Catalog::scan_roots(std::slice::from_ref(&root.to_path_buf()), excludes, limits)
    }

    /// Comme [`Catalog::scan`], pour plusieurs dossiers (jalon 18 : les
    /// dossiers indexés, jamais l'un dans l'autre). Les bornes valent pour
    /// l'ensemble.
    ///
    /// Jalon 23 : le parcours est trié, et chaque entrée va directement dans
    /// la forme compacte, sans liste intermédiaire de chemins complets.
    pub fn scan_roots(roots: &[PathBuf], excludes: &[String], limits: ScanLimits) -> Catalog {
        let mut ordered: Vec<&PathBuf> = roots.iter().collect();
        ordered.sort();
        let mut builder = Builder::new(roots);
        let start = Instant::now();
        let mut count = 0;
        let mut emit = |named: Named| builder.push(&named.path, named.is_dir, named.stamp);
        let complete = ordered
            .into_iter()
            .all(|root| walk_into(root, false, excludes, limits, start, true, &mut count, &mut emit));
        Catalog::with_base(roots, builder.finish(complete))
    }

    pub fn roots(&self) -> &[PathBuf] {
        &self.roots
    }

    /// Un catalogue fait d'entrées données (tests : sans parcours du disque).
    #[cfg(test)]
    pub(crate) fn from_named(roots: &[PathBuf], mut named: Vec<Named>, complete: bool) -> Catalog {
        named.sort_by(|a, b| a.path.cmp(&b.path));
        named.dedup_by(|a, b| a.path == b.path);
        let mut builder = Builder::new(roots);
        for n in &named {
            assert!(builder.push(&n.path, n.is_dir, n.stamp));
        }
        Catalog::with_base(roots, builder.finish(complete))
    }

    pub fn len(&self) -> usize {
        self.base.len() - self.hidden_count + self.added.len()
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    fn is_hidden(&self, j: usize) -> bool {
        self.hidden.get(j / 64).is_some_and(|w| w & (1 << (j % 64)) != 0)
    }

    fn hide(&mut self, range: std::ops::Range<usize>) {
        if range.is_empty() {
            return;
        }
        if self.hidden.is_empty() {
            self.hidden = vec![0; self.base.len().div_ceil(64)];
        }
        for j in range {
            let (word, bit) = (j / 64, 1u64 << (j % 64));
            if self.hidden[word] & bit == 0 {
                self.hidden[word] |= bit;
                self.hidden_count += 1;
            }
        }
    }

    /// `path` (casse du disque) est-il dans le catalogue ?
    pub fn contains(&self, path: &Path) -> bool {
        self.added
            .binary_search_by(|item| item.named.path.as_path().cmp(path))
            .is_ok()
            || self.base.find(path).is_some_and(|j| !self.is_hidden(j))
    }

    /// Faux si le parcours a été arrêté par une borne.
    pub fn is_complete(&self) -> bool {
        self.base.is_complete()
    }

    /// Relit sur le disque les chemins `changed` (donnés par le watcher) :
    /// un chemin disparu sera retiré avec son contenu ; un dossier apparu (ou
    /// déplacé ici) est parcouru en entier. Ne touche pas au catalogue.
    pub fn collect(roots: &[PathBuf], excludes: &[String], changed: &[PathBuf]) -> Patch {
        let mut changed: Vec<&PathBuf> = changed
            .iter()
            .filter(|p| roots.iter().any(|root| relevant(root, p, excludes)))
            .collect();
        changed.sort();
        changed.dedup();
        let mut patch = Patch::default();
        let start = Instant::now();
        let mut count = 0;
        for path in changed {
            patch.removed.push(path.clone());
            match std::fs::symlink_metadata(path) {
                Ok(meta) if meta.is_dir() => {
                    walk_into(
                        path,
                        true,
                        excludes,
                        ScanLimits::default(),
                        start,
                        false,
                        &mut count,
                        &mut |named| {
                            patch.added.push(Item::new(named));
                            true
                        },
                    );
                }
                Ok(meta) if meta.is_file() => patch.added.push(Item::new(Named {
                    path: path.clone(),
                    is_dir: false,
                    stamp: FileStamp::from_metadata(&meta),
                })),
                _ => {}
            }
        }
        patch
    }

    /// Applique `patch` : quelques millisecondes pour 100 000 entrées.
    pub fn apply(&mut self, patch: Patch) {
        if patch.is_empty() {
            return;
        }
        self.log.push(patch.clone());
        self.apply_now(patch);
        if self.added.len() + self.hidden_count > rebase_threshold(self.base.len()) {
            self.rebase_now();
        }
    }

    fn apply_now(&mut self, patch: Patch) {
        let mut gone = vec![false; self.added.len()];
        for path in &patch.removed {
            // Le chemin, puis son contenu, sont contigus dans l'ordre trié.
            let range = self.base.subtree(path);
            self.hide(range);
            let mut i = self.added.partition_point(|item| item.named.path < *path);
            while i < self.added.len() && self.added[i].named.path.starts_with(path) {
                gone[i] = true;
                i += 1;
            }
        }
        let mut i = 0;
        self.added.retain(|_| {
            i += 1;
            !gone[i - 1]
        });
        self.added.extend(patch.added);
        // `sort_by` est stable : en cas de doublon, la dernière lecture est
        // gardée (le `dedup` garde la première, d'où l'ordre inversé).
        self.added.reverse();
        self.added.sort_by(|a, b| a.named.path.cmp(&b.named.path));
        self.added.dedup_by(|a, b| a.named.path == b.named.path);
    }

    /// La base fusionnée avec les changements : la forme compacte de l'état
    /// actuel.
    fn merged(&self) -> Compact {
        let mut builder = Builder::new(&self.roots);
        let mut next = 0;
        self.base.for_each(|j, path, is_dir, stamp| {
            if self.is_hidden(j) {
                return;
            }
            while let Some(item) = self.added.get(next)
                && item.named.path.as_path() <= path
            {
                builder.push(&item.named.path, item.named.is_dir, item.named.stamp);
                next += 1;
                if item.named.path.as_path() == path {
                    // Relue depuis : la lecture la plus récente l'emporte.
                    return;
                }
            }
            builder.push(path, is_dir, stamp);
        });
        for item in &self.added[next..] {
            builder.push(&item.named.path, item.named.is_dir, item.named.stamp);
        }
        builder.finish(self.base.is_complete())
    }

    fn has_changes(&self) -> bool {
        self.hidden_count > 0 || !self.added.is_empty()
    }

    /// Les changements rejoignent la base, tout de suite (sous le verrou en
    /// écriture : à éviter quand une écriture de `noms.ixn` va le faire).
    fn rebase_now(&mut self) {
        let merged = self.merged();
        *self = Catalog::with_base(&self.roots, merged);
    }

    /// La forme compacte de l'état actuel, et ce dont elle tient compte (la
    /// base et le nombre de changements) : voir [`Catalog::rebase`].
    pub(crate) fn snapshot(&self) -> (Arc<Compact>, (u64, usize)) {
        let compact = if self.has_changes() {
            Arc::new(self.merged())
        } else {
            self.base.clone()
        };
        (compact, (self.base_id, self.log.len()))
    }

    /// Jalon 23 : prend `image` (faite plus tôt par [`Catalog::image`], puis
    /// écrite hors du verrou) comme nouvelle base, et rejoue par-dessus les
    /// changements arrivés depuis. Sans effet si la base a changé entre-temps
    /// (catalogue refait, ou changements trop nombreux) : l'image suivante
    /// s'en chargera. Renvoie `true` si la base a été remplacée.
    pub fn rebase(&mut self, image: &CatalogImage) -> bool {
        let (base_id, applied) = image.origin;
        if base_id != self.base_id || applied > self.log.len() {
            return false;
        }
        let later = self.log.split_off(applied);
        if later.is_empty() && !self.has_changes() {
            return false;
        }
        let mut fresh = Catalog {
            roots: self.roots.clone(),
            base: image.compact.clone(),
            base_id: next_base_id(),
            hidden: Vec::new(),
            hidden_count: 0,
            added: Vec::new(),
            log: Vec::new(),
        };
        for patch in later {
            fresh.log.push(patch.clone());
            fresh.apply_now(patch);
        }
        *self = fresh;
        true
    }

    /// La mémoire occupée par le catalogue, en octets (approximative pour
    /// les changements gardés à part).
    pub fn memory_bytes(&self) -> usize {
        let item = |i: &Item| size_of::<Item>() + i.named.path.as_os_str().len() + i.key.len();
        self.base.memory_bytes()
            + 8 * self.hidden.capacity()
            + self.added.iter().map(item).sum::<usize>()
            + self
                .log
                .iter()
                .map(|p| p.added.iter().map(item).sum::<usize>() + p.removed.len() * size_of::<PathBuf>())
                .sum::<usize>()
    }

    /// Les entrées (de `scope` et ses sous-dossiers, si donné) dont le **nom**
    /// contient tous les mots de `input`, sans tenir compte de la casse ni des
    /// accents, et qui répondent aux filtres. Un filtre `type:` ou `taille:`
    /// écarte les dossiers. Au plus `limit`, avec le nombre total.
    ///
    /// Ordre : les noms qui **commencent** par le premier mot, puis les plus
    /// courts, puis les dossiers avant les fichiers, puis par chemin.
    pub fn search(&self, input: &str, scope: Option<&Path>, limit: usize) -> (Vec<Named>, usize) {
        let Some(query) = NameQuery::parse(input) else {
            return (Vec::new(), 0);
        };
        let mut from_base = self.base.ranked(&query, scope, |j| self.is_hidden(j));
        let files_only = query.filters.files_only();
        let mut from_added: Vec<(bool, usize, bool, &Item)> = self
            .added
            .iter()
            .filter(|item| {
                scope.is_none_or(|s| in_scope(&item.named.path, s) && item.named.path != s)
                    && !(files_only && item.named.is_dir)
                    && query.filters.matches_file(&item.named.path, &item.named.stamp)
            })
            .filter_map(|item| {
                query
                    .rank(&item.key)
                    .map(|(late, len)| (late, len, !item.named.is_dir, item))
            })
            .collect();
        let total = from_base.len() + from_added.len();
        top(&mut from_base, limit, |a, b| a.cmp(b));
        top(&mut from_added, limit, |a, b| {
            (a.0, a.1, a.2)
                .cmp(&(b.0, b.1, b.2))
                .then_with(|| a.3.named.path.cmp(&b.3.named.path))
        });
        // Fusion des deux listes triées ; à égalité de rang, par chemin (le
        // chemin d'une entrée de la base n'est refait que dans ce cas).
        let mut out = Vec::with_capacity(limit.min(total));
        let (mut a, mut b) = (from_base.iter().peekable(), from_added.iter().peekable());
        while out.len() < limit {
            let take_base = match (a.peek(), b.peek()) {
                (Some(x), Some(y)) => match (x.0, x.1, x.2).cmp(&(y.0, y.1, y.2)) {
                    std::cmp::Ordering::Less => true,
                    std::cmp::Ordering::Greater => false,
                    std::cmp::Ordering::Equal => self.base.path(x.3 as usize) < y.3.named.path,
                },
                (Some(_), None) => true,
                (None, Some(_)) => false,
                (None, None) => break,
            };
            if take_base {
                out.push(self.base.named(a.next().unwrap().3 as usize));
            } else {
                out.push(b.next().unwrap().3.named.clone());
            }
        }
        (out, total)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[cfg(windows)]
    use crate::extract::text::from_string;
    #[cfg(windows)]
    use crate::index::InMemoryIndex;

    #[cfg(windows)]
    fn index(paths: &[&str]) -> InMemoryIndex {
        let mut index = InMemoryIndex::new();
        for path in paths {
            index.add_document(
                PathBuf::from(path),
                FileStamp::default(),
                &from_string("texte".into()),
            );
        }
        index
    }

    #[test]
    fn mots_de_la_requete() {
        assert_eq!(
            words("TD3 \"Écoulement\" fourier~ -brouillon OR x"),
            ["td3", "ecoulement", "fourier", "x"]
        );
        assert!(words("  -a OR ").is_empty());
    }

    // Chemins Windows (lecteur, barres obliques inverses).
    #[cfg(windows)]
    #[test]
    fn par_nom_dans_un_dossier() {
        let index = index(&[
            r"C:\Cours\Maths\TD3_correction.pdf",
            r"C:\Cours\Maths\Ancien td3.pdf",
            r"C:\Cours\Physique\td3.txt",
            r"C:\Cours\Maths\Écoulement.md",
            r"C:\Cours\Maths2\td3.pdf",
        ]);
        let names = |input: &str, scope: Option<&str>| {
            let (docs, total) = by_name(&index, input, scope.map(Path::new), 10);
            let names: Vec<String> = docs
                .iter()
                .map(|&d| {
                    index
                        .doc(d)
                        .path
                        .file_name()
                        .unwrap()
                        .to_string_lossy()
                        .into_owned()
                })
                .collect();
            (names, total)
        };
        // `Maths` ne contient pas `Maths2` ; les noms qui commencent par
        // « td3 » d'abord.
        let (found, total) = names("TD3", Some(r"C:\Cours\Maths"));
        assert_eq!(found, ["TD3_correction.pdf", "Ancien td3.pdf"]);
        assert_eq!(total, 2);
        let (found, _) = names("td3", Some(r"c:\cours\"));
        assert_eq!(
            found,
            ["td3.pdf", "td3.txt", "TD3_correction.pdf", "Ancien td3.pdf"]
        );
        assert_eq!(names("ecoulement", None).0, ["Écoulement.md"]);
        assert_eq!(names("td3 correction", None).0, ["TD3_correction.pdf"]);
        assert_eq!(names("", None).1, 0);
    }

    /// Un dossier de travail vide, propre à chaque test.
    fn workspace(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("indexfiles-names-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn touch(path: &Path) {
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, b"x").unwrap();
    }

    fn found(catalog: &Catalog, input: &str, scope: Option<&Path>) -> Vec<String> {
        let root = catalog.roots()[0].clone();
        catalog
            .search(input, scope, 50)
            .0
            .iter()
            .map(|n| {
                let rel = n.path.strip_prefix(&root).unwrap().display().to_string();
                if n.is_dir { format!("{rel}/") } else { rel }
            })
            .map(|s| s.replace('\\', "/"))
            .collect()
    }

    #[test]
    fn catalogue_de_tous_les_fichiers_et_dossiers() {
        let dir = workspace("tous");
        // Des formats que l'index ne lit pas, un dossier, un dossier exclu.
        touch(&dir.join("Photos/Vacances été.JPG"));
        touch(&dir.join("Maths/notes de cours.xlsx"));
        touch(&dir.join("Maths/TD3/archive td3.zip"));
        touch(&dir.join("node_modules/td3.js"));
        let excludes: Vec<String> = walk::DEFAULT_EXCLUDES.iter().map(|s| s.to_string()).collect();
        let catalog = Catalog::scan(&dir, &excludes, ScanLimits::default());
        assert!(catalog.is_complete());
        assert_eq!(catalog.len(), 6, "3 fichiers et 3 dossiers, sans node_modules");

        assert_eq!(found(&catalog, "vacances ete", None), ["Photos/Vacances été.JPG"]);
        assert_eq!(found(&catalog, "NOTES", None), ["Maths/notes de cours.xlsx"]);
        // Le dossier d'abord (même rang, plus court), puis le fichier.
        assert_eq!(
            found(&catalog, "td3", None),
            ["Maths/TD3/", "Maths/TD3/archive td3.zip"]
        );
        // Dans un dossier : pas le dossier lui-même.
        assert_eq!(
            found(&catalog, "td3", Some(&dir.join("Maths").join("TD3"))),
            ["Maths/TD3/archive td3.zip"]
        );
        assert_eq!(
            found(&catalog, "td3", Some(&dir.join("Photos"))),
            Vec::<String>::new()
        );
        // `type:` écarte les dossiers.
        assert_eq!(
            found(&catalog, "td3 type:zip", None),
            ["Maths/TD3/archive td3.zip"]
        );
        assert!(
            found(&catalog, "td3 type:", None).is_empty(),
            "filtre mal écrit : rien"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn catalogue_tenu_a_jour_par_chemins() {
        let dir = workspace("maj");
        touch(&dir.join("Cours/a.txt"));
        touch(&dir.join("Cours/Chap1/b.pdf"));
        touch(&dir.join("Cours2/c.txt"));
        let mut catalog = Catalog::scan(&dir, &[], ScanLimits::default());
        assert_eq!(catalog.len(), 6);

        // Un dossier supprimé (avec son contenu), un dossier apparu, un
        // fichier ajouté ; « Cours2 » ne doit pas être emporté avec « Cours ».
        std::fs::remove_dir_all(dir.join("Cours/Chap1")).unwrap();
        touch(&dir.join("Nouveau/Sous/d.png"));
        touch(&dir.join("Cours/e.mp4"));
        let changed = [
            dir.join("Cours").join("Chap1"),
            dir.join("Nouveau"),
            dir.join("Cours").join("e.mp4"),
            dir.join("Cours").join("e.mp4"),
            // Hors de la racine : ignoré.
            std::env::temp_dir(),
        ];
        let patch = Catalog::collect(std::slice::from_ref(&dir), &[], &changed);
        catalog.apply(patch);
        assert_eq!(found(&catalog, "b.pdf", None), Vec::<String>::new());
        assert_eq!(found(&catalog, "d.png", None), ["Nouveau/Sous/d.png"]);
        assert_eq!(found(&catalog, "sous", None), ["Nouveau/Sous/"]);
        assert_eq!(found(&catalog, "e.mp4", None), ["Cours/e.mp4"]);
        assert_eq!(found(&catalog, "c.txt", None), ["Cours2/c.txt"]);
        // Cours, a.txt, e.mp4, Cours2, c.txt, Nouveau, Sous, d.png.
        assert_eq!(catalog.len(), 8);

        // Un fichier dont le contenu change : une seule entrée, la plus récente.
        std::fs::write(dir.join("Cours/a.txt"), b"plus long").unwrap();
        catalog.apply(Catalog::collect(
            std::slice::from_ref(&dir),
            &[],
            &[dir.join("Cours").join("a.txt")],
        ));
        let (hits, total) = catalog.search("a.txt", None, 5);
        assert_eq!(total, 1);
        assert_eq!(hits[0].stamp.size, 9);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn parcours_borne() {
        let dir = workspace("borne");
        for i in 0..20 {
            touch(&dir.join(format!("f{i:02}.txt")));
        }
        let limits = ScanLimits {
            max_items: 5,
            budget: None,
        };
        let catalog = Catalog::scan(&dir, &[], limits);
        assert_eq!(catalog.len(), 5);
        assert!(!catalog.is_complete());
        let _ = std::fs::remove_dir_all(&dir);
    }
}

/// Jalon 23 : le catalogue (base compacte, changements à part, fusion des
/// résultats) comparé à un modèle simple, la liste complète des entrées
/// cherchée comme avant le jalon 23, après des milliers de changements tirés
/// au hasard, avec des rebasages pendant et entre les changements.
#[cfg(test)]
mod overlay_tests {
    use std::collections::BTreeMap;

    use super::*;
    use crate::store::roundtrip::Rng;

    const DAY: u64 = 86_400 * 1_000_000_000;

    fn root() -> PathBuf {
        PathBuf::from(if cfg!(windows) { r"C:\Racine" } else { "/racine" })
    }

    /// La recherche d'avant le jalon 23, sur une liste triée de chemins.
    fn reference(
        model: &BTreeMap<PathBuf, Named>,
        input: &str,
        scope: Option<&Path>,
        limit: usize,
    ) -> (Vec<Named>, usize) {
        let Some(query) = NameQuery::parse(input) else {
            return (Vec::new(), 0);
        };
        let files_only = query.filters.files_only();
        let (mut lower, mut folded) = (String::new(), String::new());
        let mut found: Vec<(bool, usize, bool, &Named)> = model
            .values()
            .filter(|n| {
                scope.is_none_or(|s| in_scope(&n.path, s) && n.path != s)
                    && !(files_only && n.is_dir)
                    && query.filters.matches_file(&n.path, &n.stamp)
            })
            .filter_map(|n| {
                let name = n.path.file_name().unwrap().to_string_lossy();
                let key = fold_name(&name, &mut lower, &mut folded).to_owned();
                query.rank(&key).map(|(late, len)| (late, len, !n.is_dir, n))
            })
            .collect();
        let total = found.len();
        found.sort_by(|a, b| {
            (a.0, a.1, a.2)
                .cmp(&(b.0, b.1, b.2))
                .then_with(|| a.3.path.cmp(&b.3.path))
        });
        found.truncate(limit);
        (found.into_iter().map(|f| f.3.clone()).collect(), total)
    }

    fn name(rng: &mut Rng) -> String {
        const PIECES: &[&str] = &[
            "a", "td", "Cours", "é", "Été", "x", " ", "(2)", "rapport", "ÀB", "z", "1", "fiche", "dossier",
        ];
        let mut s: String = (0..1 + rng.below(3))
            .map(|_| PIECES[rng.below(PIECES.len() as u64) as usize])
            .collect();
        s = s.trim().to_owned();
        if s.is_empty() {
            s.push('n');
        }
        if rng.one_in(2) {
            s.push_str([".txt", ".pdf", ".md"][rng.below(3) as usize]);
        }
        s
    }

    fn entry(path: PathBuf, is_dir: bool, rng: &mut Rng) -> Named {
        Named {
            path,
            is_dir,
            stamp: FileStamp {
                size: if is_dir { 0 } else { rng.below(20) },
                modified_ns: (1 + rng.below(30)) * DAY,
            },
        }
    }

    /// Un sous-arbre tiré au hasard sous `dir` (compris si `with_self`).
    fn subtree(rng: &mut Rng, dir: &Path, with_self: bool, depth: u32, out: &mut Vec<Named>) {
        if with_self {
            out.push(entry(dir.to_path_buf(), true, rng));
        }
        for _ in 0..rng.below(if depth == 0 { 12 } else { 5 }) {
            let path = dir.join(name(rng));
            if depth < 3 && rng.one_in(3) {
                subtree(rng, &path, true, depth + 1, out);
            } else {
                out.push(entry(path, false, rng));
            }
        }
    }

    /// Un chemin du modèle, ou un chemin nouveau (parfois sous un dossier
    /// qui n'existe pas encore : le watcher peut le donner avant son parent).
    fn some_path(rng: &mut Rng, model: &BTreeMap<PathBuf, Named>) -> PathBuf {
        if !model.is_empty() && !rng.one_in(4) {
            let i = rng.below(model.len() as u64) as usize;
            return model.keys().nth(i).unwrap().clone();
        }
        let mut path = root().join(name(rng));
        if rng.one_in(3) {
            path.push(name(rng));
        }
        path
    }

    /// Un changement comme les donne `Catalog::collect`, et son effet sur le
    /// modèle.
    fn change(rng: &mut Rng, model: &mut BTreeMap<PathBuf, Named>) -> Patch {
        let path = some_path(rng, model);
        let mut added = Vec::new();
        match rng.below(3) {
            0 => {} // supprimé (avec son contenu)
            1 => added.push(entry(path.clone(), false, rng)),
            _ => subtree(rng, &path, true, 1, &mut added),
        }
        model.retain(|p, _| !p.starts_with(&path));
        for n in &added {
            model.insert(n.path.clone(), n.clone());
        }
        Patch {
            removed: vec![path],
            added: added.into_iter().map(Item::new).collect(),
        }
    }

    fn check(rng: &mut Rng, catalog: &Catalog, model: &BTreeMap<PathBuf, Named>, step: usize) {
        assert_eq!(catalog.len(), model.len(), "taille, étape {step}");
        for _ in 0..5 {
            let path = some_path(rng, model);
            assert_eq!(
                catalog.contains(&path),
                model.contains_key(&path),
                "{path:?}, étape {step}"
            );
        }
        let mut scopes: Vec<Option<PathBuf>> = vec![None, Some(root())];
        for _ in 0..3 {
            let p = some_path(rng, model);
            scopes.push(Some(p.parent().unwrap().to_path_buf()));
            scopes.push(Some(p));
        }
        let queries = [
            "a",
            "td",
            "e",
            "ete",
            "cours",
            "rapport (2)",
            "type:txt",
            "a type:pdf",
            "x taille:>9",
            "a modifié:1970-01",
            "dossier",
            "fiche td",
            "zzz",
        ];
        for scope in &scopes {
            for query in queries {
                for limit in [1, 7, 1000] {
                    assert_eq!(
                        catalog.search(query, scope.as_deref(), limit),
                        reference(model, query, scope.as_deref(), limit),
                        "{query:?} dans {scope:?}, {limit} au plus, étape {step}"
                    );
                }
            }
        }
    }

    #[test]
    fn changements_au_hasard_memes_resultats_qu_une_liste_complete() {
        let mut rng = Rng::from_env(0x23_00A1);
        for round in 0..6 {
            let mut start = Vec::new();
            subtree(&mut rng, &root(), false, 0, &mut start);
            let mut model: BTreeMap<PathBuf, Named> =
                start.iter().map(|n| (n.path.clone(), n.clone())).collect();
            let mut catalog = Catalog::from_named(&[root()], start, true);
            check(&mut rng, &catalog, &model, 0);
            let mut pending: Option<CatalogImage> = None;
            for step in 1..=150 {
                catalog.apply(change(&mut rng, &mut model));
                match rng.below(10) {
                    // Une écriture commence (image sous le verrou en lecture)…
                    0 if pending.is_none() => pending = Some(catalog.image().unwrap()),
                    // … et finit plus tard, après d'autres changements.
                    1 => {
                        if let Some(image) = pending.take() {
                            catalog.rebase(&image);
                        }
                    }
                    _ => {}
                }
                if step % 10 == 0 || round == 0 {
                    check(&mut rng, &catalog, &model, step);
                }
            }
            // L'image de l'état final, relue telle quelle.
            let image = catalog.image().unwrap();
            assert!(catalog.rebase(&image) || !catalog.has_changes());
            check(&mut rng, &catalog, &model, 999);
            assert!(!catalog.has_changes());
        }
    }

    /// Un rebasage avec une image d'une autre base (catalogue refait entre
    /// l'image et l'écriture) ne change rien.
    #[test]
    fn image_d_une_autre_base_ignoree() {
        let mut rng = Rng::from_env(0x23_00A2);
        let mut start = Vec::new();
        subtree(&mut rng, &root(), false, 0, &mut start);
        let mut model: BTreeMap<PathBuf, Named> = start.iter().map(|n| (n.path.clone(), n.clone())).collect();
        let mut catalog = Catalog::from_named(&[root()], start.clone(), true);
        let other = Catalog::from_named(&[root()], Vec::new(), true).image().unwrap();
        catalog.apply(change(&mut rng, &mut model));
        assert!(!catalog.rebase(&other));
        check(&mut rng, &catalog, &model, 1);
    }

    /// Beaucoup de changements sans écriture (lecture seule) : ils rejoignent
    /// la base d'eux-mêmes, la mémoire reste bornée.
    #[test]
    fn changements_nombreux_rebases_seuls() {
        let mut rng = Rng::from_env(0x23_00A3);
        let mut model = BTreeMap::new();
        let mut catalog = Catalog::from_named(&[root()], Vec::new(), true);
        for step in 0..3_000 {
            catalog.apply(change(&mut rng, &mut model));
            assert!(catalog.added.len() + catalog.hidden_count <= rebase_threshold(catalog.base.len()) + 100);
            if step % 500 == 0 {
                check(&mut rng, &catalog, &model, step);
            }
        }
        check(&mut rng, &catalog, &model, 3_000);
    }
}
