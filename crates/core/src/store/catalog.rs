//! Le catalogue des noms **sur le disque** (jalon 21) : `noms.ixn`.
//!
//! Le [`Catalog`] (jalon 17) vit dans la mémoire de l'application : un autre
//! programme ne peut pas le lire. Norl-Launc, le lanceur de l'auteur, veut
//! pourtant retrouver tous les fichiers et dossiers par leur nom, comme la
//! fenêtre de recherche d'IndexFiles. L'application écrit donc son catalogue
//! dans le dossier d'index ([`Catalog::save`]), et ce module fournit le
//! lecteur ([`CatalogFile`]), qui donne **les mêmes résultats** que
//! [`Catalog::search`].
//!
//! # Une forme compacte
//!
//! Le catalogue en mémoire coûte environ 200 octets par entrée (un `PathBuf`
//! complet, une clé, l'en-tête des allocations). Le lecteur garde un
//! **arbre** en colonnes, sans une allocation par entrée :
//!
//! | colonne     | par entrée | contenu                                              |
//! |-------------|-----------:|------------------------------------------------------|
//! | `parents`   | 4 octets   | dossier parent (une entrée ou une base), bit dossier |
//! | `name_ends` | 4 octets   | fin du nom dans `names` (un seul tampon UTF-8)       |
//! | `sizes`     | 8 octets   | taille                                               |
//! | `mtimes`    | 8 octets   | date de modification (ns depuis 1970)                |
//!
//! soit 24 octets plus le nom. La clé de recherche (minuscules sans accents)
//! n'est gardée que pour les noms **non ASCII** (une table à part, triée par
//! entrée) : celle d'un nom ASCII est ce nom en minuscules, refait à la
//! volée dans un tampon réutilisé. Le chemin complet n'est reconstruit que
//! pour les résultats (et pour les filtres qui en ont besoin : `dans:`, ou
//! une recherche limitée à un dossier).
//!
//! Les **bases** sont les dossiers dont le contenu est dans le catalogue sans
//! qu'ils y soient eux-mêmes : les dossiers indexés, et (rarement) le parent
//! d'une entrée ajoutée par le watcher avant son dossier.
//!
//! Un nom qui n'est pas de l'Unicode valide (UTF-16 mal formé, possible sous
//! Windows) est gardé en plus sous sa forme native (table `raw`), pour que
//! le chemin reconstruit soit exactement celui du disque.
//!
//! # Mêmes résultats que le catalogue en mémoire
//!
//! Les entrées sont écrites dans l'ordre du [`Catalog`] : trié par chemin,
//! donc un dossier avant son contenu, et départager deux résultats par leur
//! chemin revient à les départager par leur numéro. Le rang vient de la même
//! fonction ([`NameQuery::rank`]) sur la même clé, et les filtres, la portée
//! (`in_scope`, et « pas le dossier lui-même ») sont évalués par le même code
//! sur le chemin reconstruit. Un test compare les deux recherches.
//!
//! # Format (version [`VERSION`])
//!
//! Petit-boutiste. En-tête de [`HEADER_LEN`] octets :
//!
//! ```text
//!  0  magie        8 o   "IFNOMS\0\x1a"
//!  8  version      u32   VERSION
//! 12  drapeaux     u32   bit 0 : parcours complet ; bit 1 : noms natifs en UTF-16
//! 16  génération   u64   +1 à chaque écriture
//! 24  écrit le     u64   ns depuis 1970
//! 32  entrées      u32
//! 36  racines      u32   les premières bases sont les dossiers indexés
//! 40  bases        u32
//! 44  octets des bases          u32
//! 48  octets des noms           u32
//! 52  clés (noms non ASCII)     u32
//! 56  octets des clés           u32
//! 60  noms natifs               u32
//! 64  octets des noms natifs    u32
//! 68  réservé                   u32
//! ```
//!
//! puis, dans l'ordre : les bases (longueur u32 et chemin natif, chacune),
//! `parents`, `name_ends`, `sizes`, `mtimes` (une valeur par entrée),
//! `names`, les clés (numéros d'entrée, fins, texte), les noms natifs
//! (numéros, fins, octets), et enfin le CRC-32 de tout ce qui précède.
//!
//! `parents` : bit 31 = l'entrée est un dossier ; bit 30 = le parent est une
//! base ; bits 0 à 29 = numéro de la base ou de l'entrée parente (toujours
//! **plus petit** que celui de l'entrée : vérifié à l'ouverture).
//!
//! # Écriture et lecture concurrentes
//!
//! Comme les segments : le fichier est écrit sous un nom temporaire, forcé
//! sur le disque (`fsync`), puis **renommé** par-dessus l'ancien. Un lecteur
//! voit l'ancien fichier ou le nouveau, jamais un mélange. Le lecteur ouvre
//! le fichier en partage complet (suppression comprise), le **lit en entier
//! et le referme** aussitôt (pas de `mmap`) : il n'empêche jamais
//! IndexFiles de le remplacer. Le CRC est vérifié à chaque ouverture.
//!
//! Pour savoir s'il faut relire, [`read_generation`] ne lit que l'en-tête.
//! La génération recommence à 1 si le fichier a disparu ou changé de
//! format : comparer avec `!=`, pas `>`.

use std::borrow::Cow;
use std::collections::HashMap;
use std::ffi::{OsStr, OsString};
use std::fs::{self, File};
use std::io::{BufReader, Read};
use std::ops::Range;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use super::crc32::Crc32;
use super::{StoreError, corrupt, crc32, with_retry, write_durably};
use crate::index::FileStamp;
use crate::query::in_scope;
use crate::query::names::{Catalog, NameQuery, Named, fold_name};

/// Le fichier du catalogue, dans le dossier d'index.
pub const FILE: &str = "noms.ixn";
/// Le fichier temporaire, renommé en [`FILE`] une fois complet.
pub const TMP: &str = "noms.ixn.tmp";
/// Version du format : à changer à chaque modification du format.
pub const VERSION: u32 = 1;
/// Longueur de l'en-tête.
pub const HEADER_LEN: usize = 72;

const MAGIC: &[u8; 8] = b"IFNOMS\0\x1a";
const FLAG_COMPLETE: u32 = 1;
const FLAG_UTF16: u32 = 2;
/// Le drapeau de la forme native de ce système.
const NATIVE_FLAG: u32 = if cfg!(windows) { FLAG_UTF16 } else { 0 };

const DIR: u32 = 1 << 31;
const BASE: u32 = 1 << 30;
const INDEX: u32 = BASE - 1;

/// Le chemin du catalogue dans le dossier d'index `index_dir` (celui que
/// donne [`super::default_index_dir`], ou `--index-dir`).
pub fn file_path(index_dir: &Path) -> PathBuf {
    index_dir.join(FILE)
}

/// Un nom ou un chemin sous sa forme native : UTF-16LE sous Windows, octets
/// bruts ailleurs.
#[cfg(windows)]
fn native(os: &OsStr) -> Vec<u8> {
    use std::os::windows::ffi::OsStrExt;
    os.encode_wide().flat_map(u16::to_le_bytes).collect()
}

#[cfg(windows)]
fn from_native(bytes: &[u8]) -> Option<OsString> {
    use std::os::windows::ffi::OsStringExt;
    let (units, rest) = bytes.as_chunks::<2>();
    if !rest.is_empty() {
        return None;
    }
    let wide: Vec<u16> = units.iter().map(|&pair| u16::from_le_bytes(pair)).collect();
    Some(OsString::from_wide(&wide))
}

#[cfg(unix)]
fn native(os: &OsStr) -> Vec<u8> {
    use std::os::unix::ffi::OsStrExt;
    os.as_bytes().to_vec()
}

#[cfg(unix)]
fn from_native(bytes: &[u8]) -> Option<OsString> {
    use std::os::unix::ffi::OsStringExt;
    Some(OsString::from_vec(bytes.to_vec()))
}

#[cfg(not(any(windows, unix)))]
fn native(os: &OsStr) -> Vec<u8> {
    os.to_string_lossy().into_owned().into_bytes()
}

#[cfg(not(any(windows, unix)))]
fn from_native(bytes: &[u8]) -> Option<OsString> {
    String::from_utf8(bytes.to_vec()).ok().map(OsString::from)
}

fn now_ns() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| u64::try_from(d.as_nanos()).unwrap_or(u64::MAX))
}

// ---------------------------------------------------------------------------
// La forme compacte (jalon 23 : aussi celle du catalogue de l'application)
// ---------------------------------------------------------------------------

/// Le catalogue sous sa forme compacte (voir le module) : ce que lit
/// [`CatalogFile`], et, depuis le jalon 23, la base du [`Catalog`] de
/// l'application, construite directement pendant le parcours.
///
/// Les entrées sont dans l'ordre des chemins : un dossier juste avant son
/// contenu, et le contenu d'un dossier **contigu**. Comparer deux numéros
/// revient donc à comparer deux chemins, et un dossier avec tout ce qu'il
/// contient se trouve par deux recherches dichotomiques ([`Compact::subtree`]).
#[derive(Debug, Clone)]
pub struct Compact {
    roots: usize,
    bases: Vec<PathBuf>,
    parents: Vec<u32>,
    name_ends: Vec<u32>,
    sizes: Vec<u64>,
    mtimes: Vec<u64>,
    names: String,
    /// Les entrées au nom non ASCII (croissantes), et leurs clés.
    keyed: Vec<u32>,
    key_ends: Vec<u32>,
    keys: String,
    /// Les entrées au nom non Unicode (croissantes), et leur nom natif.
    raw_ids: Vec<u32>,
    raw_ends: Vec<u32>,
    raw: Vec<u8>,
    complete: bool,
}

/// Un résultat avant tri : (le nom ne commence pas par le premier mot,
/// longueur du nom, c'est un fichier, numéro). L'ordre des tuples est celui
/// de [`Catalog::search`] (le numéro suit l'ordre des chemins).
pub(crate) type Ranked = (bool, usize, bool, u32);

/// Construit un [`Compact`] à partir d'entrées données **dans l'ordre des
/// chemins** (parcours trié, ou fusion d'un catalogue et de ses changements).
pub(crate) struct Builder {
    out: Compact,
    base_ids: HashMap<PathBuf, u32>,
    /// Les dossiers ouverts, du plus haut au plus profond.
    stack: Vec<(PathBuf, u32)>,
    lower: String,
    folded: String,
}

impl Builder {
    pub(crate) fn new(roots: &[PathBuf]) -> Builder {
        let mut base_ids = HashMap::new();
        for (i, root) in roots.iter().enumerate() {
            base_ids.entry(root.clone()).or_insert(i as u32);
        }
        Builder {
            out: Compact {
                roots: roots.len(),
                bases: roots.to_vec(),
                parents: Vec::new(),
                name_ends: Vec::new(),
                sizes: Vec::new(),
                mtimes: Vec::new(),
                names: String::new(),
                keyed: Vec::new(),
                key_ends: Vec::new(),
                keys: String::new(),
                raw_ids: Vec::new(),
                raw_ends: Vec::new(),
                raw: Vec::new(),
                complete: true,
            },
            base_ids,
            stack: Vec::new(),
            lower: String::new(),
            folded: String::new(),
        }
    }

    /// Ajoute une entrée, après toutes celles dont le chemin est plus petit.
    /// `false` (rien d'ajouté) au-delà de ce que le format peut numéroter.
    pub(crate) fn push(&mut self, path: &Path, is_dir: bool, stamp: FileStamp) -> bool {
        let out = &mut self.out;
        let j = out.parents.len();
        if j >= INDEX as usize {
            return false;
        }
        while self.stack.last().is_some_and(|(top, _)| !path.starts_with(top)) {
            self.stack.pop();
        }
        let parent_path = path.parent().unwrap_or(Path::new(""));
        let mut parent = match self.stack.last() {
            Some((top, id)) if top == parent_path => *id,
            _ => {
                let next = out.bases.len() as u32;
                let id = *self.base_ids.entry(parent_path.to_path_buf()).or_insert(next);
                if id == next {
                    out.bases.push(parent_path.to_path_buf());
                }
                BASE | id
            }
        };
        if is_dir {
            parent |= DIR;
            self.stack.push((path.to_path_buf(), j as u32));
        }
        let name_os = path.file_name().unwrap_or_default();
        let name = name_os.to_string_lossy();
        if out.names.len() + name.len() > INDEX as usize {
            return false;
        }
        out.parents.push(parent);
        out.names.push_str(&name);
        out.name_ends.push(out.names.len() as u32);
        out.sizes.push(stamp.size);
        out.mtimes.push(stamp.modified_ns);
        if name_os.to_str().is_none() {
            out.raw.extend(native(name_os));
            out.raw_ids.push(j as u32);
            out.raw_ends.push(out.raw.len() as u32);
        }
        if !name.is_ascii() {
            // La même clé que celle du catalogue en mémoire (minuscules sans
            // accents) ; celle d'un nom ASCII est refaite à la lecture.
            let key = fold_name(&name, &mut self.lower, &mut self.folded);
            out.keys.push_str(key);
            out.keyed.push(j as u32);
            out.key_ends.push(out.keys.len() as u32);
        }
        true
    }

    pub(crate) fn finish(mut self, complete: bool) -> Compact {
        self.out.complete = complete;
        for column in [
            &mut self.out.parents,
            &mut self.out.name_ends,
            &mut self.out.keyed,
            &mut self.out.key_ends,
            &mut self.out.raw_ids,
            &mut self.out.raw_ends,
        ] {
            column.shrink_to_fit();
        }
        self.out.sizes.shrink_to_fit();
        self.out.mtimes.shrink_to_fit();
        self.out.names.shrink_to_fit();
        self.out.keys.shrink_to_fit();
        self.out.raw.shrink_to_fit();
        self.out
    }
}

impl Compact {
    /// Un catalogue vide de `roots`.
    pub(crate) fn empty(roots: &[PathBuf], complete: bool) -> Compact {
        Builder::new(roots).finish(complete)
    }

    /// Nombre d'entrées (fichiers et dossiers).
    pub fn len(&self) -> usize {
        self.parents.len()
    }

    pub fn is_empty(&self) -> bool {
        self.parents.is_empty()
    }

    pub fn is_complete(&self) -> bool {
        self.complete
    }

    /// Les dossiers indexés.
    pub fn roots(&self) -> &[PathBuf] {
        &self.bases[..self.roots]
    }

    /// La mémoire occupée (ses tampons), en octets.
    pub fn memory_bytes(&self) -> usize {
        self.bases
            .iter()
            .map(|b| b.as_os_str().len() + size_of::<PathBuf>())
            .sum::<usize>()
            + 4 * (self.parents.capacity()
                + self.name_ends.capacity()
                + self.keyed.capacity()
                + self.key_ends.capacity()
                + self.raw_ids.capacity()
                + self.raw_ends.capacity())
            + 8 * (self.sizes.capacity() + self.mtimes.capacity())
            + self.names.capacity()
            + self.keys.capacity()
            + self.raw.capacity()
    }

    /// Les octets des noms seuls (UTF-8).
    pub fn name_bytes(&self) -> usize {
        self.names.len()
    }

    fn name(&self, j: usize) -> &str {
        let start = if j == 0 { 0 } else { self.name_ends[j - 1] as usize };
        &self.names[start..self.name_ends[j] as usize]
    }

    fn key(&self, k: usize) -> &str {
        let start = if k == 0 { 0 } else { self.key_ends[k - 1] as usize };
        &self.keys[start..self.key_ends[k] as usize]
    }

    /// Le nom exact (natif) de l'entrée `j`.
    fn name_os(&self, j: usize) -> Cow<'_, OsStr> {
        if let Ok(k) = self.raw_ids.binary_search(&(j as u32)) {
            let start = if k == 0 { 0 } else { self.raw_ends[k - 1] as usize };
            if let Some(os) = from_native(&self.raw[start..self.raw_ends[k] as usize]) {
                return Cow::Owned(os);
            }
        }
        Cow::Borrowed(OsStr::new(self.name(j)))
    }

    pub(crate) fn is_dir(&self, j: usize) -> bool {
        self.parents[j] & DIR != 0
    }

    pub(crate) fn stamp(&self, j: usize) -> FileStamp {
        FileStamp {
            size: self.sizes[j],
            modified_ns: self.mtimes[j],
        }
    }

    /// Reconstruit le chemin de l'entrée `j` dans `out` (tampons réutilisés).
    pub(crate) fn path_into(&self, j: usize, out: &mut PathBuf, chain: &mut Vec<usize>) {
        chain.clear();
        let mut cur = j;
        let base = loop {
            chain.push(cur);
            let p = self.parents[cur];
            if p & BASE != 0 {
                break (p & INDEX) as usize;
            }
            // Vérifié à l'ouverture (ou vrai par construction) : le parent
            // est avant l'entrée.
            cur = (p & INDEX) as usize;
        };
        out.clone_from(&self.bases[base]);
        for &e in chain.iter().rev() {
            out.push(self.name_os(e));
        }
    }

    /// Le chemin complet de l'entrée `j`.
    pub(crate) fn path(&self, j: usize) -> PathBuf {
        let mut out = PathBuf::new();
        self.path_into(j, &mut out, &mut Vec::new());
        out
    }

    /// L'entrée `j` sous la forme d'un résultat.
    pub(crate) fn named(&self, j: usize) -> Named {
        Named {
            path: self.path(j),
            is_dir: self.is_dir(j),
            stamp: self.stamp(j),
        }
    }

    /// Le premier numéro de `range` pour lequel `pred` (vrai puis faux le
    /// long de `range`, sur le chemin reconstruit) est faux.
    fn partition(&self, range: Range<usize>, mut pred: impl FnMut(&Path) -> bool) -> usize {
        let (mut lo, mut hi) = (range.start, range.end);
        let (mut path, mut chain) = (PathBuf::new(), Vec::new());
        while lo < hi {
            let mid = lo + (hi - lo) / 2;
            self.path_into(mid, &mut path, &mut chain);
            if pred(&path) {
                lo = mid + 1;
            } else {
                hi = mid;
            }
        }
        lo
    }

    /// Les entrées de `dir` lui-même (s'il est dans le catalogue) et de tout
    /// ce qu'il contient, à la casse du disque : une plage contiguë, trouvée
    /// en reconstruisant O(log n) chemins.
    pub(crate) fn subtree(&self, dir: &Path) -> Range<usize> {
        let start = self.partition(0..self.len(), |p| p < dir);
        let end = self.partition(start..self.len(), |p| p.starts_with(dir));
        start..end
    }

    /// Le numéro de l'entrée `path` (casse du disque), s'il y est.
    pub(crate) fn find(&self, path: &Path) -> Option<usize> {
        let j = self.partition(0..self.len(), |p| p < path);
        (j < self.len() && self.path(j) == path).then_some(j)
    }

    /// La clé de recherche (minuscules sans accents) de l'entrée `j`, avec
    /// `next_key` qui avance dans la table des clés le long d'un parcours
    /// croissant, et `lower`, tampon pour un nom ASCII.
    fn key_at<'a>(&'a self, j: usize, next_key: &mut usize, lower: &'a mut String) -> &'a str {
        while self.keyed.get(*next_key).is_some_and(|&k| (k as usize) < j) {
            *next_key += 1;
        }
        if self.keyed.get(*next_key) == Some(&(j as u32)) {
            self.key(*next_key)
        } else {
            lower.clear();
            lower.push_str(self.name(j));
            lower.make_ascii_lowercase();
            lower
        }
    }

    /// Les entrées qui répondent à `query` (de `scope` et ses sous-dossiers,
    /// sans `scope` lui-même, si donné), sauf celles que `skip` écarte. Non
    /// triées. Voir [`Catalog::search`].
    pub(crate) fn ranked(
        &self,
        query: &NameQuery,
        scope: Option<&Path>,
        skip: impl Fn(usize) -> bool,
    ) -> Vec<Ranked> {
        let files_only = query.filters.files_only();
        let folders = !query.filters.within.is_empty() || !query.filters.not_within.is_empty();
        // Le contenu d'un dossier est contigu : on ne parcourt que lui. Rien à
        // cet endroit : peut-être une autre casse que celle du disque
        // (`in_scope` l'ignore) ; on parcourt alors tout, chemin par chemin.
        let (range, scope_checked, scope_at) = match scope {
            Some(s) => {
                let range = self.subtree(s);
                if range.is_empty() {
                    (0..self.len(), false, None)
                } else {
                    // `scope` lui-même, s'il est dans le catalogue : la
                    // première entrée de sa plage.
                    let at = (self.path(range.start) == s).then_some(range.start);
                    (range, true, at)
                }
            }
            None => (0..self.len(), true, None),
        };
        let need_path = folders || !scope_checked;
        let (mut lower, mut path, mut chain) = (String::new(), PathBuf::new(), Vec::new());
        let mut next_key = 0;
        let mut found = Vec::new();
        for j in range {
            if skip(j) {
                continue;
            }
            let is_dir = self.is_dir(j);
            if files_only && is_dir {
                continue;
            }
            let key = self.key_at(j, &mut next_key, &mut lower);
            let Some((late, len)) = query.rank(key) else {
                continue;
            };
            let stamp = self.stamp(j);
            let keep = if need_path {
                self.path_into(j, &mut path, &mut chain);
                scope.is_none_or(|s| in_scope(&path, s) && path != s)
                    && query.filters.matches_file(&path, &stamp)
            } else {
                // Dans la plage de `scope` : tout est dessous ; seul `scope`
                // lui-même (la première entrée, s'il y est) est écarté. Sans
                // `dans:`, les filtres ne lisent que l'extension du nom, la
                // taille et la date.
                scope_at != Some(j) && query.filters.matches_file(Path::new(self.name(j)), &stamp)
            };
            if keep {
                found.push((late, len, !is_dir, j as u32));
            }
        }
        found
    }

    /// Comme [`Catalog::search`], sur cette forme seule.
    pub fn search(&self, input: &str, scope: Option<&Path>, limit: usize) -> (Vec<Named>, usize) {
        let Some(query) = NameQuery::parse(input) else {
            return (Vec::new(), 0);
        };
        let mut found = self.ranked(&query, scope, |_| false);
        let total = found.len();
        top(&mut found, limit, |a, b| a.cmp(b));
        (
            found.iter().map(|&(_, _, _, j)| self.named(j as usize)).collect(),
            total,
        )
    }

    /// Les entrées dans l'ordre (chemin, dossier ?, date et taille), pour
    /// fusionner ce catalogue avec ses changements.
    pub(crate) fn for_each(&self, mut f: impl FnMut(usize, &Path, bool, FileStamp)) {
        let (mut path, mut chain) = (PathBuf::new(), Vec::new());
        for j in 0..self.len() {
            self.path_into(j, &mut path, &mut chain);
            f(j, &path, self.is_dir(j), self.stamp(j));
        }
    }

    /// Encode dans le format de `noms.ixn`, sans le CRC (ajouté à l'écriture,
    /// une fois la génération connue).
    fn encode(&self, written_ns: u64) -> Result<Vec<u8>, StoreError> {
        let n = self.len();
        let mut base_bytes = Vec::new();
        for base in &self.bases {
            let bytes = native(base.as_os_str());
            put_u32(&mut base_bytes, fit(bytes.len(), u32::MAX)?);
            base_bytes.extend(bytes);
        }
        let mut out = Vec::with_capacity(
            HEADER_LEN + base_bytes.len() + n * 24 + self.names.len() + self.keys.len() + self.raw.len() + 4,
        );
        out.extend_from_slice(MAGIC);
        put_u32(&mut out, VERSION);
        put_u32(
            &mut out,
            NATIVE_FLAG | if self.complete { FLAG_COMPLETE } else { 0 },
        );
        put_u64(&mut out, 0); // génération : fixée à l'écriture
        put_u64(&mut out, written_ns);
        put_u32(&mut out, fit(n, INDEX)?);
        put_u32(&mut out, fit(self.roots, INDEX)?);
        put_u32(&mut out, fit(self.bases.len(), INDEX)?);
        put_u32(&mut out, fit(base_bytes.len(), u32::MAX)?);
        put_u32(&mut out, fit(self.names.len(), u32::MAX)?);
        put_u32(&mut out, self.keyed.len() as u32);
        put_u32(&mut out, fit(self.keys.len(), u32::MAX)?);
        put_u32(&mut out, self.raw_ids.len() as u32);
        put_u32(&mut out, fit(self.raw.len(), u32::MAX)?);
        put_u32(&mut out, 0);
        debug_assert_eq!(out.len(), HEADER_LEN);
        out.extend(base_bytes);
        for column in [&self.parents, &self.name_ends] {
            for &v in column {
                put_u32(&mut out, v);
            }
        }
        for column in [&self.sizes, &self.mtimes] {
            for &v in column {
                put_u64(&mut out, v);
            }
        }
        out.extend_from_slice(self.names.as_bytes());
        for column in [&self.keyed, &self.key_ends] {
            for &v in column {
                put_u32(&mut out, v);
            }
        }
        out.extend_from_slice(self.keys.as_bytes());
        for column in [&self.raw_ids, &self.raw_ends] {
            for &v in column {
                put_u32(&mut out, v);
            }
        }
        out.extend_from_slice(&self.raw);
        Ok(out)
    }
}

/// Garde dans `found` les `limit` plus petits selon `cmp`, triés : sans trier
/// tout le reste quand il y a beaucoup de résultats.
pub(crate) fn top<T>(found: &mut Vec<T>, limit: usize, mut cmp: impl FnMut(&T, &T) -> std::cmp::Ordering) {
    if limit == 0 {
        found.clear();
        return;
    }
    if found.len() > limit {
        found.select_nth_unstable_by(limit - 1, &mut cmp);
        found.truncate(limit);
    }
    found.sort_unstable_by(cmp);
}

/// Le catalogue encodé, prêt à écrire : fait **sous le verrou** du catalogue
/// (en lecture), écrit **hors** du verrou ([`CatalogImage::save`]).
///
/// Jalon 23 : c'est aussi la nouvelle base du catalogue de l'application
/// ([`Catalog::rebase`]), qui garde ainsi ses changements récents à part
/// pendant au plus une écriture.
#[derive(Debug, Clone)]
pub struct CatalogImage {
    pub(crate) compact: Arc<Compact>,
    written_ns: u64,
    /// La base et le nombre de changements dont l'image tient compte (voir
    /// [`Catalog::rebase`]).
    pub(crate) origin: (u64, usize),
}

/// Bilan d'une écriture.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Saved {
    pub generation: u64,
    pub entries: usize,
    pub bytes: u64,
}

fn put_u32(out: &mut Vec<u8>, v: u32) {
    out.extend_from_slice(&v.to_le_bytes());
}

fn put_u64(out: &mut Vec<u8>, v: u64) {
    out.extend_from_slice(&v.to_le_bytes());
}

/// Une longueur ou un numéro qui doit tenir sur 32 bits (30 pour un numéro
/// d'entrée) : un catalogue plus grand ne peut pas s'écrire.
fn fit(n: usize, max: u32) -> Result<u32, StoreError> {
    u32::try_from(n)
        .ok()
        .filter(|&v| v <= max)
        .ok_or_else(|| corrupt("catalogue trop grand pour être écrit"))
}

impl Catalog {
    /// L'état actuel du catalogue sous sa forme compacte (voir
    /// [`CatalogImage`]) : sa base telle quelle s'il n'a pas changé depuis,
    /// sinon la base fusionnée avec ses changements.
    pub fn image(&self) -> Result<CatalogImage, StoreError> {
        let (compact, origin) = self.snapshot();
        Ok(CatalogImage {
            compact,
            written_ns: now_ns(),
            origin,
        })
    }

    /// Écrit le catalogue dans `index_dir` ([`FILE`]), en remplaçant
    /// l'ancien d'un seul coup. Pour ne pas tenir de verrou pendant
    /// l'écriture : [`Catalog::image`], puis [`CatalogImage::save`].
    pub fn save(&self, index_dir: &Path) -> Result<Saved, StoreError> {
        self.image()?.save(index_dir)
    }
}

impl CatalogImage {
    /// Nombre d'entrées.
    pub fn len(&self) -> usize {
        self.compact.len()
    }

    pub fn is_empty(&self) -> bool {
        self.compact.is_empty()
    }

    /// Écrit le catalogue dans `index_dir` : fichier temporaire, `fsync`,
    /// puis renommage par-dessus l'ancien (réessayé quelques instants si un
    /// lecteur l'a ouvert à ce moment-là).
    ///
    /// Deux écritures du même processus (un ancien thread qui finit pendant
    /// que le nouveau commence) se suivent : elles partagent le fichier
    /// temporaire. Un seul processus écrit (celui qui tient le verrou de
    /// l'index).
    pub fn save(&self, index_dir: &Path) -> Result<Saved, StoreError> {
        static SAVING: Mutex<()> = Mutex::new(());
        let mut bytes = self.compact.encode(self.written_ns)?;
        let _one_at_a_time = SAVING.lock().unwrap_or_else(|e| e.into_inner());
        let generation = read_generation(index_dir).map_or(1, |g| g.wrapping_add(1).max(1));
        bytes[16..24].copy_from_slice(&generation.to_le_bytes());
        let crc = crc32(&bytes);
        bytes.extend_from_slice(&crc.to_le_bytes());
        fs::create_dir_all(index_dir)?;
        let tmp = index_dir.join(TMP);
        write_durably(&tmp, &bytes)?;
        with_retry(|| fs::rename(&tmp, file_path(index_dir)))?;
        Ok(Saved {
            generation,
            entries: self.compact.len(),
            bytes: bytes.len() as u64,
        })
    }
}

/// Ouvre un fichier du catalogue en lecture, en partage complet
/// (suppression comprise) : l'écrivain peut le remplacer à tout moment.
fn open_shared(path: &Path) -> std::io::Result<File> {
    let mut options = fs::OpenOptions::new();
    options.read(true);
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        const FILE_SHARE_READ: u32 = 1;
        const FILE_SHARE_WRITE: u32 = 2;
        const FILE_SHARE_DELETE: u32 = 4;
        options.share_mode(FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE);
    }
    with_retry(|| options.open(path))
}

/// L'en-tête décodé.
#[derive(Debug, Clone, Copy)]
struct Header {
    flags: u32,
    generation: u64,
    written_ns: u64,
    entries: u32,
    roots: u32,
    bases: u32,
    base_bytes: u32,
    names_len: u32,
    keyed: u32,
    keys_len: u32,
    raw_count: u32,
    raw_len: u32,
}

impl Header {
    fn parse(bytes: &[u8; HEADER_LEN]) -> Result<Header, StoreError> {
        if &bytes[..8] != MAGIC {
            return Err(corrupt("ce n'est pas un catalogue des noms"));
        }
        let u32_at = |at: usize| u32::from_le_bytes([bytes[at], bytes[at + 1], bytes[at + 2], bytes[at + 3]]);
        let u64_at = |at: usize| u64::from(u32_at(at)) | (u64::from(u32_at(at + 4)) << 32);
        let version = u32_at(8);
        if version != VERSION {
            return Err(StoreError::UnsupportedVersion {
                what: "catalogue des noms",
                found: version,
                expected: VERSION,
            });
        }
        let header = Header {
            flags: u32_at(12),
            generation: u64_at(16),
            written_ns: u64_at(24),
            entries: u32_at(32),
            roots: u32_at(36),
            bases: u32_at(40),
            base_bytes: u32_at(44),
            names_len: u32_at(48),
            keyed: u32_at(52),
            keys_len: u32_at(56),
            raw_count: u32_at(60),
            raw_len: u32_at(64),
        };
        if header.flags & FLAG_UTF16 != NATIVE_FLAG {
            return Err(corrupt("catalogue écrit par un autre système"));
        }
        if header.entries > INDEX || header.bases > INDEX || header.roots > header.bases {
            return Err(corrupt("en-tête incohérent"));
        }
        Ok(header)
    }

    /// La longueur totale du fichier que décrit l'en-tête (CRC compris).
    fn file_len(&self) -> u64 {
        let n = u64::from(self.entries);
        HEADER_LEN as u64
            + u64::from(self.base_bytes)
            + n * 24
            + u64::from(self.names_len)
            + u64::from(self.keyed) * 8
            + u64::from(self.keys_len)
            + u64::from(self.raw_count) * 8
            + u64::from(self.raw_len)
            + 4
    }
}

/// La génération du catalogue de `index_dir`, sans le lire en entier
/// (l'en-tête seulement) : pour savoir s'il faut le rouvrir.
pub fn read_generation(index_dir: &Path) -> Result<u64, StoreError> {
    let mut file = open_shared(&file_path(index_dir))?;
    let mut header = [0u8; HEADER_LEN];
    file.read_exact(&mut header)
        .map_err(|_| corrupt("catalogue trop court"))?;
    Ok(Header::parse(&header)?.generation)
}

/// Lecture d'un fichier par morceaux, avec le CRC calculé au passage : la
/// mémoire de pointe reste celle du catalogue décodé, sans copie du fichier.
struct Input {
    reader: BufReader<File>,
    crc: Crc32,
}

impl Input {
    fn bytes(&mut self, n: usize) -> Result<Vec<u8>, StoreError> {
        let mut buf = vec![0u8; n];
        self.reader
            .read_exact(&mut buf)
            .map_err(|_| corrupt("catalogue tronqué"))?;
        self.crc.update(&buf);
        Ok(buf)
    }

    fn text(&mut self, n: usize) -> Result<String, StoreError> {
        String::from_utf8(self.bytes(n)?).map_err(|_| corrupt("nom illisible (UTF-8)"))
    }

    fn u32s(&mut self, n: usize) -> Result<Vec<u32>, StoreError> {
        let mut out = Vec::with_capacity(n);
        let mut chunk = vec![0u8; 4 * n.min(16 * 1024)];
        while out.len() < n {
            let take = (n - out.len()).min(chunk.len() / 4);
            let buf = &mut chunk[..4 * take];
            self.reader
                .read_exact(buf)
                .map_err(|_| corrupt("catalogue tronqué"))?;
            self.crc.update(buf);
            out.extend(buf.as_chunks::<4>().0.iter().map(|&b| u32::from_le_bytes(b)));
        }
        Ok(out)
    }

    fn u64s(&mut self, n: usize) -> Result<Vec<u64>, StoreError> {
        let mut out = Vec::with_capacity(n);
        let mut chunk = vec![0u8; 8 * n.min(8 * 1024)];
        while out.len() < n {
            let take = (n - out.len()).min(chunk.len() / 8);
            let buf = &mut chunk[..8 * take];
            self.reader
                .read_exact(buf)
                .map_err(|_| corrupt("catalogue tronqué"))?;
            self.crc.update(buf);
            out.extend(buf.as_chunks::<8>().0.iter().map(|&b| u64::from_le_bytes(b)));
        }
        Ok(out)
    }
}

/// Des fins de morceaux (`ends`) valides dans un tampon de `len` octets :
/// croissantes, la dernière à la fin, et (pour du texte) sur des limites de
/// caractères.
fn check_ends(ends: &[u32], len: usize, text: Option<&str>) -> Result<(), StoreError> {
    let mut previous = 0usize;
    for &end in ends {
        let end = end as usize;
        if end < previous || end > len || text.is_some_and(|t| !t.is_char_boundary(end)) {
            return Err(corrupt("table des noms incohérente"));
        }
        previous = end;
    }
    if previous != len {
        return Err(corrupt("table des noms incohérente"));
    }
    Ok(())
}

/// Des numéros d'entrée strictement croissants, tous plus petits que `n`.
fn check_ids(ids: &[u32], n: u32) -> Result<(), StoreError> {
    if ids.windows(2).any(|w| w[0] >= w[1]) || ids.last().is_some_and(|&last| last >= n) {
        return Err(corrupt("table des noms incohérente"));
    }
    Ok(())
}

/// Le catalogue des noms lu sur le disque, en lecture seule (voir le module).
#[derive(Debug, Clone)]
pub struct CatalogFile {
    compact: Compact,
    generation: u64,
    written_ns: u64,
}

impl CatalogFile {
    /// Lit le catalogue de `index_dir`. Erreurs : `Io` (`NotFound` si
    /// IndexFiles ne l'a pas encore écrit), `UnsupportedVersion` (écrit par
    /// une autre version), `Corrupt`. Jamais de panique.
    pub fn open(index_dir: &Path) -> Result<CatalogFile, StoreError> {
        CatalogFile::open_file(&file_path(index_dir))
    }

    /// Le catalogue du dossier d'index par défaut
    /// ([`super::default_index_dir`] : `%LOCALAPPDATA%\IndexFiles\index`, ou
    /// l'emplacement où l'index a été déplacé).
    pub fn open_default() -> Result<CatalogFile, StoreError> {
        CatalogFile::open(&super::default_index_dir())
    }

    fn open_file(path: &Path) -> Result<CatalogFile, StoreError> {
        let file = open_shared(path)?;
        let len = file.metadata()?.len();
        let mut input = Input {
            reader: BufReader::with_capacity(64 * 1024, file),
            crc: Crc32::new(),
        };
        if len < HEADER_LEN as u64 + 4 {
            return Err(corrupt("catalogue trop court"));
        }
        let mut header = [0u8; HEADER_LEN];
        input
            .reader
            .read_exact(&mut header)
            .map_err(|_| corrupt("catalogue trop court"))?;
        input.crc.update(&header);
        let h = Header::parse(&header)?;
        // Les longueurs de l'en-tête sont vérifiées avant toute allocation.
        if h.file_len() != len {
            return Err(corrupt("taille du catalogue incohérente"));
        }
        let n = h.entries as usize;

        let base_bytes = input.bytes(h.base_bytes as usize)?;
        let mut bases = Vec::with_capacity(h.bases as usize);
        let mut rest = base_bytes.as_slice();
        for _ in 0..h.bases {
            let Some((size, tail)) = rest.split_first_chunk::<4>() else {
                return Err(corrupt("bases incohérentes"));
            };
            let size = u32::from_le_bytes(*size) as usize;
            if size > tail.len() {
                return Err(corrupt("bases incohérentes"));
            }
            let os = from_native(&tail[..size]).ok_or_else(|| corrupt("bases incohérentes"))?;
            bases.push(PathBuf::from(os));
            rest = &tail[size..];
        }
        if !rest.is_empty() {
            return Err(corrupt("bases incohérentes"));
        }

        let parents = input.u32s(n)?;
        let name_ends = input.u32s(n)?;
        let sizes = input.u64s(n)?;
        let mtimes = input.u64s(n)?;
        let names = input.text(h.names_len as usize)?;
        let keyed = input.u32s(h.keyed as usize)?;
        let key_ends = input.u32s(h.keyed as usize)?;
        let keys = input.text(h.keys_len as usize)?;
        let raw_ids = input.u32s(h.raw_count as usize)?;
        let raw_ends = input.u32s(h.raw_count as usize)?;
        let raw = input.bytes(h.raw_len as usize)?;
        let mut footer = [0u8; 4];
        input
            .reader
            .read_exact(&mut footer)
            .map_err(|_| corrupt("catalogue tronqué"))?;
        if input.crc.finish() != u32::from_le_bytes(footer) {
            return Err(corrupt("catalogue abîmé (CRC)"));
        }

        // Un CRC juste ne prouve pas que l'écrivain était correct : tout ce
        // dont dépend la lecture est vérifié, pour ne jamais paniquer.
        for (j, &p) in parents.iter().enumerate() {
            let id = p & INDEX;
            let ok = if p & BASE != 0 {
                id < h.bases
            } else {
                (id as usize) < j && parents[id as usize] & DIR != 0
            };
            if !ok {
                return Err(corrupt("arbre des dossiers incohérent"));
            }
        }
        check_ends(&name_ends, names.len(), Some(&names))?;
        check_ids(&keyed, h.entries)?;
        check_ends(&key_ends, keys.len(), Some(&keys))?;
        check_ids(&raw_ids, h.entries)?;
        check_ends(&raw_ends, raw.len(), None)?;

        Ok(CatalogFile {
            compact: Compact {
                roots: h.roots as usize,
                bases,
                parents,
                name_ends,
                sizes,
                mtimes,
                names,
                keyed,
                key_ends,
                keys,
                raw_ids,
                raw_ends,
                raw,
                complete: h.flags & FLAG_COMPLETE != 0,
            },
            generation: h.generation,
            written_ns: h.written_ns,
        })
    }

    /// Nombre d'entrées (fichiers et dossiers).
    pub fn len(&self) -> usize {
        self.compact.len()
    }

    pub fn is_empty(&self) -> bool {
        self.compact.is_empty()
    }

    /// Faux si le parcours a été arrêté par une borne (voir
    /// [`crate::query::names::ScanLimits`]).
    pub fn is_complete(&self) -> bool {
        self.compact.is_complete()
    }

    /// Le numéro de cette écriture ; [`read_generation`] donne celui du
    /// fichier actuel.
    pub fn generation(&self) -> u64 {
        self.generation
    }

    /// Le moment où IndexFiles a fait cet instantané. Quand l'application
    /// est fermée, le fichier garde le dernier état connu.
    pub fn written_at(&self) -> SystemTime {
        UNIX_EPOCH + Duration::from_nanos(self.written_ns)
    }

    /// Les dossiers indexés.
    pub fn roots(&self) -> &[PathBuf] {
        self.compact.roots()
    }

    /// Les octets des noms seuls (UTF-8) : `memory_bytes` moins ceci donne
    /// le prix de la forme compacte, hors noms.
    pub fn name_bytes(&self) -> usize {
        self.compact.name_bytes()
    }

    /// La mémoire occupée par le lecteur (ses tampons), en octets.
    pub fn memory_bytes(&self) -> usize {
        self.compact.memory_bytes()
    }

    /// Comme [`Catalog::search`], et avec les mêmes résultats : les entrées
    /// (de `scope` et ses sous-dossiers, si donné) dont le nom contient tous
    /// les mots de `input`, sans casse ni accents, et qui répondent aux
    /// filtres (`type:`, `taille:`, `modifié:`, `dans:`). Au plus `limit`,
    /// avec le nombre total.
    pub fn search(&self, input: &str, scope: Option<&Path>, limit: usize) -> (Vec<Named>, usize) {
        self.compact.search(input, scope, limit)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::query::names::ScanLimits;

    fn workspace(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("indexfiles-catalog-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    /// Un lecteur de disque fictif : `C:\` sous Windows, `/` ailleurs.
    fn drive() -> PathBuf {
        PathBuf::from(if cfg!(windows) { r"C:\" } else { "/" })
    }

    const DAY: u64 = 86_400 * 1_000_000_000;

    fn named(path: PathBuf, is_dir: bool, size: u64, day: u64) -> Named {
        Named {
            path,
            is_dir,
            stamp: FileStamp {
                size: if is_dir { 0 } else { size },
                // Entre 2024 et 2026, pour les filtres `modifié:`.
                modified_ns: 19_700 * DAY + day * DAY + 12_345,
            },
        }
    }

    /// `root` suivi de `rel` (composants séparés par `/`), avec le séparateur
    /// du système.
    fn under(root: &Path, rel: &str) -> PathBuf {
        rel.split('/').fold(root.to_path_buf(), |p, c| p.join(c))
    }

    /// Un catalogue varié : deux racines, casse, accents (composés et
    /// décomposés), égalités de rang, un dossier et un fichier de même nom,
    /// une entrée orpheline (son dossier n'est pas dans le catalogue).
    fn sample() -> Catalog {
        let a = drive().join("Cours");
        let b = drive().join("Projets");
        let roots = vec![a.clone(), b.clone()];
        let mut list = Vec::new();
        let dirs = [
            "Maths",
            "Maths/TD3",
            "Maths/Écoulement",
            "Physique",
            "Physique/Cours ÉTÉ",
            "Physique/Cours ÉTÉ/td3",
            "Maths2",
            "Archives",
            "Archives/Maths",
        ];
        let files = [
            "Maths/TD3_correction.pdf",
            "Maths/Ancien td3.pdf",
            "Maths/TD3/archive td3.zip",
            "Maths/TD3/td3.PDF",
            "Maths/Écoulement/notes.md",
            "Maths/Écoulement/ecoulement.txt",
            "Maths/E\u{301}coulement 2.txt",
            "Physique/td3.txt",
            "Physique/Cours ÉTÉ/résumé.docx",
            "Physique/Cours ÉTÉ/td3/énoncé td3.pdf",
            "Maths2/td3.pdf",
            "Archives/Maths/td3 vieux.pdf",
            "Archives/.gitignore",
            "Archives/sans extension",
            "Archives/point.",
            "notes.md",
        ];
        let mut day = 0;
        for d in dirs {
            for root in [&a, &b] {
                day += 37;
                list.push(named(under(root, d), true, 0, day % 900));
            }
        }
        for (i, f) in files.iter().enumerate() {
            for root in [&a, &b] {
                day += 53;
                let size = [0, 10, 2_000_000, 30_000_000, 512][i % 5] + i as u64;
                list.push(named(under(root, f), false, size, day % 900));
            }
        }
        // Le dossier « Notes » et le fichier « notes » : même rang.
        list.push(named(b.join("notes"), false, 5, 3));
        list.push(named(b.join("Notes"), true, 0, 3));
        // Orpheline : son dossier « Nouveau » manque (ajout du watcher).
        list.push(named(a.join("Nouveau").join("td3 neuf.txt"), false, 7, 899));
        Catalog::from_named(&roots, list, true)
    }

    fn queries() -> Vec<&'static str> {
        vec![
            "td3",
            "TD3",
            "td3 correction",
            "ecoulement",
            "Écoulement",
            "écoulement 2",
            "ete",
            "cours",
            "notes",
            "maths",
            "e",
            "pdf",
            ".",
            "td3 type:pdf",
            "td3 -type:pdf",
            "td3 type:zip OR",
            "type:md notes",
            "td3 taille:>1mo",
            "td3 taille:<1ko",
            "td3 -taille:<1ko",
            "td3 modifié:2025",
            "td3 modifié:2024-03",
            "td3 dans:maths",
            "td3 -dans:archives",
            "td3 dans:\"cours ete\"",
            "td3 dans:projets -dans:maths2",
            "maths dans:archives",
            "td3 type:",
            "",
            "-td3",
            "introuvable",
        ]
    }

    fn scopes() -> Vec<Option<PathBuf>> {
        let a = drive().join("Cours");
        let mut scopes = vec![
            None,
            Some(a.clone()),
            Some(drive().join("Projets")),
            Some(a.join("Maths")),
            Some(a.join("Maths").join("TD3")),
            Some(a.join("Maths").join("TD3_correction.pdf")),
            Some(a.join("Nouveau")),
            Some(a.join("Inexistant")),
            Some(drive()),
            Some(drive().join("Ailleurs")),
        ];
        if cfg!(windows) {
            scopes.push(Some(PathBuf::from(r"c:\cours\maths")));
            scopes.push(Some(PathBuf::from(r"C:\Cours\Maths\")));
            scopes.push(Some(PathBuf::from(r"C:\Cours\Physique\Cours ÉTÉ")));
        }
        scopes
    }

    /// Les deux recherches, sur toutes les requêtes et toutes les portées.
    fn assert_same(catalog: &Catalog, file: &CatalogFile) {
        assert_eq!(file.len(), catalog.len());
        for query in queries() {
            for scope in scopes() {
                for limit in [3, 1000] {
                    let expected = catalog.search(query, scope.as_deref(), limit);
                    let got = file.search(query, scope.as_deref(), limit);
                    assert_eq!(
                        got, expected,
                        "requête {query:?}, portée {scope:?}, limite {limit}"
                    );
                }
            }
        }
    }

    #[test]
    fn memes_resultats_que_le_catalogue_en_memoire() {
        let dir = workspace("memes");
        let catalog = sample();
        let saved = catalog.save(&dir).unwrap();
        assert_eq!(saved.generation, 1);
        let file = CatalogFile::open(&dir).unwrap();
        assert!(file.is_complete());
        assert_eq!(file.roots(), catalog.roots());
        assert_same(&catalog, &file);
        // Quelques résultats vérifiés à la main, pour que le test ne passe
        // pas sur deux recherches également fausses.
        let (hits, total) = file.search("td3", Some(&drive().join("Cours").join("Maths")), 10);
        assert_eq!(total, 5, "Ancien td3, TD3, ses deux fichiers, TD3_correction");
        assert_eq!(hits[0].path, drive().join("Cours").join("Maths").join("TD3"));
        assert!(hits[0].is_dir);
        let (hits, _) = file.search("ecoulement", None, 10);
        assert!(hits.iter().any(|h| h.path.ends_with("E\u{301}coulement 2.txt")));
        let (hits, _) = file.search("neuf", None, 10);
        assert_eq!(
            hits[0].path,
            drive().join("Cours").join("Nouveau").join("td3 neuf.txt")
        );
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn memes_resultats_sur_un_vrai_dossier_tenu_a_jour() {
        let dir = workspace("disque");
        let root = dir.join("racine");
        let index_dir = dir.join("index");
        for f in [
            "Cours/a td3.txt",
            "Cours/Chap1/b.pdf",
            "Cours2/c TD3.txt",
            "Été/d.png",
        ] {
            let path = root.join(f);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(&path, b"x").unwrap();
        }
        let mut catalog = Catalog::scan(&root, &[], ScanLimits::default());
        // Un fichier ajouté dans un dossier nouveau, sans le dossier : entrée
        // orpheline après `apply`.
        fs::create_dir_all(root.join("Nouveau")).unwrap();
        fs::write(root.join("Nouveau").join("e td3.md"), b"xy").unwrap();
        fs::remove_dir_all(root.join("Cours").join("Chap1")).unwrap();
        let changed = [
            root.join("Nouveau").join("e td3.md"),
            root.join("Cours").join("Chap1"),
        ];
        catalog.apply(Catalog::collect(std::slice::from_ref(&root), &[], &changed));
        catalog.save(&index_dir).unwrap();
        let file = CatalogFile::open(&index_dir).unwrap();
        for query in ["td3", "ete", "b.pdf", "td3 dans:nouveau", "e"] {
            for scope in [
                None,
                Some(root.clone()),
                Some(root.join("Cours")),
                Some(root.join("Nouveau")),
            ] {
                assert_eq!(
                    file.search(query, scope.as_deref(), 50),
                    catalog.search(query, scope.as_deref(), 50),
                    "{query:?} {scope:?}"
                );
            }
        }
        assert_eq!(file.search("td3", None, 50).1, 3);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn generations_et_remplacement() {
        let dir = workspace("generations");
        let catalog = sample();
        assert!(
            matches!(read_generation(&dir), Err(StoreError::Io(e)) if e.kind() == std::io::ErrorKind::NotFound)
        );
        assert!(
            matches!(CatalogFile::open(&dir), Err(StoreError::Io(e)) if e.kind() == std::io::ErrorKind::NotFound)
        );
        assert_eq!(catalog.save(&dir).unwrap().generation, 1);
        let first = CatalogFile::open(&dir).unwrap();
        assert_eq!(catalog.save(&dir).unwrap().generation, 2);
        assert_eq!(read_generation(&dir).unwrap(), 2);
        assert_ne!(first.generation(), read_generation(&dir).unwrap());
        assert!(!dir.join(TMP).exists());
        let age = SystemTime::now().duration_since(first.written_at()).unwrap();
        assert!(age < Duration::from_secs(60));
        // Un catalogue incomplet le dit.
        Catalog::from_named(&[drive()], Vec::new(), false)
            .save(&dir)
            .unwrap();
        let empty = CatalogFile::open(&dir).unwrap();
        assert!(!empty.is_complete() && empty.is_empty());
        assert_eq!(empty.search("x", None, 5), (Vec::new(), 0));
        let _ = fs::remove_dir_all(&dir);
    }

    /// Un lecteur qui tient le fichier ouvert (en partage, comme
    /// `open_shared`) n'empêche pas de le remplacer.
    #[test]
    fn remplacement_pendant_une_lecture() {
        let dir = workspace("ouvert");
        let catalog = sample();
        catalog.save(&dir).unwrap();
        let held = open_shared(&file_path(&dir)).unwrap();
        assert_eq!(catalog.save(&dir).unwrap().generation, 2);
        drop(held);
        assert_eq!(CatalogFile::open(&dir).unwrap().generation(), 2);

        // Des lectures pendant des écritures : jamais d'erreur, jamais un
        // fichier à moitié écrit.
        let writer = {
            let dir = dir.clone();
            std::thread::spawn(move || {
                for _ in 0..30 {
                    sample().save(&dir).unwrap();
                }
            })
        };
        let mut reads = 0;
        while !writer.is_finished() || reads < 30 {
            let file = CatalogFile::open(&dir).unwrap();
            assert_eq!(file.len(), catalog.len());
            reads += 1;
        }
        writer.join().unwrap();
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn fichier_abime_refuse_sans_panique() {
        let dir = workspace("abime");
        sample().save(&dir).unwrap();
        let path = file_path(&dir);
        let good = fs::read(&path).unwrap();

        // Un octet changé n'importe où : refusé (CRC, ou en-tête).
        for at in [
            0,
            9,
            20,
            33,
            HEADER_LEN + 3,
            good.len() / 2,
            good.len() - 10,
            good.len() - 1,
        ] {
            let mut bad = good.clone();
            bad[at] ^= 0x41;
            fs::write(&path, &bad).unwrap();
            assert!(CatalogFile::open(&dir).is_err(), "octet {at}");
        }
        // Tronqué, vide, ou trop long.
        for bad in [&good[..good.len() - 1], &good[..HEADER_LEN], &good[..3], &[][..]] {
            fs::write(&path, bad).unwrap();
            assert!(matches!(CatalogFile::open(&dir), Err(StoreError::Corrupt(_))));
        }
        let mut longer = good.clone();
        longer.push(0);
        fs::write(&path, &longer).unwrap();
        assert!(matches!(CatalogFile::open(&dir), Err(StoreError::Corrupt(_))));

        // Une autre version : refus net, avec le numéro.
        let mut newer = good.clone();
        newer[8..12].copy_from_slice(&(VERSION + 1).to_le_bytes());
        fs::write(&path, &newer).unwrap();
        match CatalogFile::open(&dir) {
            Err(e @ StoreError::UnsupportedVersion { found, .. }) => {
                assert_eq!(found, VERSION + 1);
                assert!(e.to_string().contains("catalogue des noms"), "{e}");
            }
            other => panic!("{other:?}"),
        }
        assert!(read_generation(&dir).is_err());

        // Un CRC recalculé sur un arbre faux (parent après l'entrée) : refusé.
        let mut tree = good.clone();
        let base_bytes = u32::from_le_bytes(tree[44..48].try_into().unwrap()) as usize;
        let first_parent = HEADER_LEN + base_bytes;
        tree[first_parent..first_parent + 4].copy_from_slice(&5u32.to_le_bytes());
        let end = tree.len() - 4;
        let crc = crc32(&tree[..end]);
        tree[end..].copy_from_slice(&crc.to_le_bytes());
        fs::write(&path, &tree).unwrap();
        assert!(matches!(CatalogFile::open(&dir), Err(StoreError::Corrupt(_))));
        let _ = fs::remove_dir_all(&dir);
    }

    /// Un nom qui n'est pas de l'Unicode valide garde son chemin exact.
    #[cfg(windows)]
    #[test]
    fn nom_non_unicode() {
        use std::os::windows::ffi::OsStringExt;
        let dir = workspace("unicode");
        let root = drive().join("Cours");
        let odd = OsString::from_wide(&[0x74, 0x64, 0xD800, 0x33, 0x2E, 0x74, 0x78, 0x74]);
        let path = root.join(&odd);
        let catalog = Catalog::from_named(
            std::slice::from_ref(&root),
            vec![
                named(path.clone(), false, 1, 1),
                named(root.join("td.txt"), false, 1, 1),
            ],
            true,
        );
        catalog.save(&dir).unwrap();
        let file = CatalogFile::open(&dir).unwrap();
        let (hits, total) = file.search("td", Some(&root), 10);
        assert_eq!(total, 2);
        assert!(hits.iter().any(|h| h.path == path));
        assert_eq!(
            file.search("td", Some(&root), 10),
            catalog.search("td", Some(&root), 10)
        );
        let _ = fs::remove_dir_all(&dir);
    }

    /// La forme compacte tient l'objectif de Norl-Launc : au plus 30 octets
    /// par entrée en plus du nom.
    #[test]
    fn memoire_par_entree() {
        let dir = workspace("memoire");
        let root = drive().join("Racine");
        let mut list = Vec::new();
        for d in 0..200 {
            list.push(named(root.join(format!("Dossier {d}")), true, 0, 1));
            for f in 0..50 {
                list.push(named(
                    root.join(format!("Dossier {d}")).join(format!("Fichier {f}.txt")),
                    false,
                    9,
                    2,
                ));
            }
        }
        let catalog = Catalog::from_named(&[root], list, true);
        catalog.save(&dir).unwrap();
        let file = CatalogFile::open(&dir).unwrap();
        let per_entry = (file.memory_bytes() - file.name_bytes()) as f64 / file.len() as f64;
        assert!(per_entry <= 30.0, "{per_entry:.1} octets par entrée");
        // Jalon 23 : le catalogue de l'application a la même forme.
        assert_eq!(catalog.memory_bytes(), file.memory_bytes());
        let _ = fs::remove_dir_all(&dir);
    }
}
