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
use std::time::{Duration, Instant};

use walkdir::WalkDir;

use crate::analysis::normalize::{fold_accents, lowercase, lowercase_into};
use crate::index::{DocId, FileStamp, IndexRead};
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
fn fold_name<'a>(name: &str, lower: &'a mut String, folded: &'a mut String) -> &'a str {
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
    /// d'entrées au plus (environ 400 Mo), pour qu'un dossier démesuré ne
    /// prenne pas toute la mémoire.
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
#[derive(Debug, Default)]
pub struct Patch {
    /// Chemins retirés, avec tout ce qu'ils contenaient.
    removed: Vec<PathBuf>,
    /// Entrées (re)lues sur le disque.
    added: Vec<Item>,
}

/// Tous les fichiers et dossiers sous une racine, triés par chemin.
#[derive(Debug, Clone)]
pub struct Catalog {
    /// Les dossiers parcourus (jalon 18 : tous les dossiers indexés).
    roots: Vec<PathBuf>,
    /// Triés par chemin (ordre des composants : le contenu d'un dossier suit
    /// immédiatement le dossier).
    items: Vec<Item>,
    complete: bool,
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

/// Parcourt `dir` (compris si `with_self`) : entrées ajoutées à `out`.
/// Renvoie `false` si une borne a été atteinte.
fn walk_into(
    dir: &Path,
    with_self: bool,
    excludes: &[String],
    limits: ScanLimits,
    start: Instant,
    out: &mut Vec<Item>,
) -> bool {
    let walker = WalkDir::new(dir)
        .min_depth(usize::from(!with_self))
        .into_iter()
        .filter_entry(|e| e.depth() == 0 || !walk::is_excluded(&e.file_name().to_string_lossy(), excludes));
    for entry in walker {
        // Un dossier illisible (accès refusé) est sauté, pas le parcours.
        let Ok(entry) = entry else { continue };
        if out.len() >= limits.max_items || limits.budget.is_some_and(|b| start.elapsed() > b) {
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
        out.push(Item::new(Named {
            path: entry.into_path(),
            is_dir,
            stamp,
        }));
    }
    true
}

impl Catalog {
    /// Un catalogue vide de `root` (en attendant le parcours).
    pub fn empty(roots: &[PathBuf]) -> Catalog {
        Catalog {
            roots: roots.to_vec(),
            items: Vec::new(),
            complete: false,
        }
    }

    /// Parcourt `root` (sans la racine elle-même), sans entrer dans les
    /// dossiers exclus. Les liens symboliques ne sont pas suivis.
    pub fn scan(root: &Path, excludes: &[String], limits: ScanLimits) -> Catalog {
        Catalog::scan_roots(std::slice::from_ref(&root.to_path_buf()), excludes, limits)
    }

    /// Comme [`Catalog::scan`], pour plusieurs dossiers (jalon 18 : les
    /// dossiers indexés, jamais l'un dans l'autre). Les bornes valent pour
    /// l'ensemble.
    pub fn scan_roots(roots: &[PathBuf], excludes: &[String], limits: ScanLimits) -> Catalog {
        let mut items = Vec::new();
        let start = Instant::now();
        let complete = roots
            .iter()
            .all(|root| walk_into(root, false, excludes, limits, start, &mut items));
        items.sort_by(|a, b| a.named.path.cmp(&b.named.path));
        Catalog {
            roots: roots.to_vec(),
            items,
            complete,
        }
    }

    pub fn roots(&self) -> &[PathBuf] {
        &self.roots
    }

    /// Les entrées dans l'ordre des chemins, avec leur clé de recherche
    /// (minuscules sans accents) : ce qu'écrit [`crate::store::catalog`].
    pub(crate) fn entries(&self) -> impl ExactSizeIterator<Item = (&Named, &str)> {
        self.items.iter().map(|item| (&item.named, &*item.key))
    }

    /// Un catalogue fait d'entrées données (tests : sans parcours du disque).
    #[cfg(test)]
    pub(crate) fn from_named(roots: &[PathBuf], named: Vec<Named>, complete: bool) -> Catalog {
        let mut items: Vec<Item> = named.into_iter().map(Item::new).collect();
        items.sort_by(|a, b| a.named.path.cmp(&b.named.path));
        items.dedup_by(|a, b| a.named.path == b.named.path);
        Catalog {
            roots: roots.to_vec(),
            items,
            complete,
        }
    }

    pub fn len(&self) -> usize {
        self.items.len()
    }

    pub fn is_empty(&self) -> bool {
        self.items.is_empty()
    }

    /// `path` (casse du disque) est-il dans le catalogue ?
    pub fn contains(&self, path: &Path) -> bool {
        self.items
            .binary_search_by(|item| item.named.path.as_path().cmp(path))
            .is_ok()
    }

    /// Faux si le parcours a été arrêté par une borne.
    pub fn is_complete(&self) -> bool {
        self.complete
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
                        &mut patch.added,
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
        if patch.removed.is_empty() && patch.added.is_empty() {
            return;
        }
        let mut gone = vec![false; self.items.len()];
        for path in &patch.removed {
            // Le chemin, puis son contenu, sont contigus dans l'ordre trié.
            let mut i = self.items.partition_point(|item| item.named.path < *path);
            while i < self.items.len() && self.items[i].named.path.starts_with(path) {
                gone[i] = true;
                i += 1;
            }
        }
        let mut i = 0;
        self.items.retain(|_| {
            i += 1;
            !gone[i - 1]
        });
        self.items.extend(patch.added);
        // `sort_by` est stable : en cas de doublon, la dernière lecture est
        // gardée (le `dedup` garde la première, d'où l'ordre inversé).
        self.items.reverse();
        self.items.sort_by(|a, b| a.named.path.cmp(&b.named.path));
        self.items.dedup_by(|a, b| a.named.path == b.named.path);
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
        // Le contenu d'un dossier est contigu : on ne parcourt que lui.
        let range = match scope {
            Some(scope) if self.roots.len() != 1 || scope != self.roots[0] => {
                let start = self
                    .items
                    .partition_point(|item| item.named.path.as_path() < scope);
                let len = self.items[start..]
                    .iter()
                    .position(|item| !in_scope(&item.named.path, scope))
                    .unwrap_or(self.items.len() - start);
                // Rien à cet endroit : peut-être une autre casse que celle du
                // disque (`in_scope` l'ignore) ; on parcourt alors tout.
                if len == 0 {
                    0..self.items.len()
                } else {
                    start..start + len
                }
            }
            _ => 0..self.items.len(),
        };
        let files_only = query.filters.files_only();
        let mut found: Vec<(bool, usize, bool, &Item)> = self.items[range]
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
        let total = found.len();
        found.sort_by(|a, b| {
            (a.0, a.1, a.2)
                .cmp(&(b.0, b.1, b.2))
                .then_with(|| a.3.named.path.cmp(&b.3.named.path))
        });
        found.truncate(limit);
        (found.into_iter().map(|f| f.3.named.clone()).collect(), total)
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
