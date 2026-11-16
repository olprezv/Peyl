//! Écriture incrémentale de l'index (jalon 5).
//!
//! [`Index`] est le seul point d'écriture d'un dossier d'index. Il garde :
//! - l'**instantané courant**, un `Arc<DiskIndex>` : une recherche le clone
//!   (une incrémentation de compteur) et travaille ensuite sans aucun verrou,
//!   même si une écriture valide un nouvel instantané pendant ce temps ;
//! - l'**état de l'écrivain** (sous un `Mutex`) : le dernier manifeste validé
//!   et, pour chaque fichier indexé, le segment et le numéro local de sa
//!   version vivante.
//!
//! # Cycle d'une écriture
//!
//! ```text
//! stage(lot)   : encode le lot en segment → seg_N.ixf.tmp → fsync → seg_N.ixf
//!                (nom réservé : le ménage n'y touche pas ; personne ne le lit)
//! commit(...)  : suppressions (fichiers disparus, anciennes versions)
//!                → MANIFEST.tmp → fsync → renommé sur MANIFEST   ◄── validation
//!                → nouvel instantané échangé → ménage
//! ```
//!
//! Un crash avant la validation laisse des segments orphelins, que l'ouverture
//! suivante supprime : l'index reste celui de la validation précédente. Après
//! la validation, tout est là. Il n'y a jamais d'état intermédiaire.
//!
//! # Un seul écrivain
//!
//! Le fichier `LOCK` du dossier d'index est verrouillé tant que l'[`Index`]
//! existe (`File::try_lock`). Un deuxième indexeur (un `index` lancé pendant
//! un `watch`) est refusé au lieu d'écrire en même temps. Le verrou disparaît
//! avec le processus, même s'il plante. Les lecteurs (`search`) ne prennent
//! aucun verrou.

use std::collections::{HashMap, HashSet};
use std::fs::{self, File, OpenOptions};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard, RwLock, TryLockError};

use super::manifest::{Failure, Manifest, SegmentRef};
use super::merge::{self, GONE, SegmentSize};
use super::reader::{DiskIndex, Part};
use super::segment::{self, FileSink, Segment, SegmentWriter};
use super::{
    MANIFEST, MANIFEST_TMP, StoreError, cleanup, segment_generation, segment_name, with_retry, write_durably,
};
use crate::index::{FileStamp, InMemoryIndex};

const LOCK: &str = "LOCK";

/// Où se trouve la version vivante d'un fichier.
#[derive(Debug, Clone, PartialEq, Eq)]
struct DocLoc {
    segment: Arc<str>,
    local: u32,
}

#[derive(Debug)]
struct State {
    manifest: Manifest,
    /// Dans l'ordre du manifeste.
    parts: Vec<Arc<Part>>,
    by_path: HashMap<PathBuf, DocLoc>,
    /// Prochain numéro libre (segments et générations).
    next_number: u64,
    /// Segments écrits mais pas encore validés : le ménage les épargne.
    reserved: HashSet<String>,
    /// Les dossiers indexés (jalon 18) : ceux donnés à l'ouverture, écrits
    /// dans le manifeste à la validation suivante.
    roots: Vec<PathBuf>,
    ocr: bool,
    /// La prochaine validation remplace tout l'index.
    rebuild: bool,
}

/// Pourquoi l'index existant sera remplacé en entier.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Rebuild {
    /// Demandé (`index --full`).
    Requested,
    /// L'OCR a été activé ou désactivé depuis.
    OcrChanged,
    /// Le code d'extraction a changé depuis (jalon 19) : un fichier inchangé
    /// donnerait un autre texte. Comme `OcrChanged`, remplacé d'un seul coup.
    ExtractionChanged { found: u32 },
    /// L'index existant n'a pas pu être lu (erreur d'entrée-sortie, peut-être
    /// passagère) : il est remplacé d'un seul coup, à la fin, et rien n'est
    /// supprimé d'ici là.
    Unreadable(String),
    /// L'index existant est d'un format précédent, ou abîmé : il n'y a rien à
    /// protéger. Il est reconstruit **au fil de l'eau**, comme une première
    /// indexation : une interruption reprend où elle en était.
    Obsolete(String),
}

/// Un segment écrit, pas encore validé.
pub struct Staged {
    name: String,
    segment: Arc<Segment>,
}

impl Staged {
    pub fn name(&self) -> &str {
        &self.name
    }

    pub fn doc_count(&self) -> u32 {
        self.segment.doc_count()
    }
}

/// Ce qu'une validation change.
#[derive(Default)]
pub struct Commit {
    /// Nouveaux segments. Un fichier déjà indexé qui y figure voit son
    /// ancienne version supprimée, dans la même validation.
    pub staged: Vec<Staged>,
    /// Fichiers à retirer de l'index.
    pub removed: Vec<PathBuf>,
    /// Fichiers illisibles à noter (remplace une note précédente).
    pub failures: Vec<Failure>,
    /// Notes d'échec à oublier (fichier redevenu lisible, ou disparu).
    pub forget_failures: Vec<PathBuf>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CommitReport {
    pub generation: u64,
    /// Faux si la validation ne changeait rien (aucun manifeste écrit).
    pub changed: bool,
    pub removed: usize,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MergeReport {
    pub generation: u64,
    /// Nombre de segments fusionnés.
    pub inputs: usize,
    pub docs: u32,
    /// Documents supprimés effacés pour de bon.
    pub purged: u32,
    pub bytes: u64,
}

/// Ce que l'index sait des fichiers d'un dossier (voir [`Index::known`]).
#[derive(Debug, Default)]
pub struct Known {
    pub files: HashMap<PathBuf, FileStamp>,
    pub failures: HashMap<PathBuf, Failure>,
}

/// Le point d'écriture d'un dossier d'index. Partageable entre threads
/// (`Arc<Index>`) : une fusion peut tourner en tâche de fond pendant que
/// d'autres modifications sont validées.
#[derive(Debug)]
pub struct Index {
    dir: PathBuf,
    _lock: File,
    state: Mutex<State>,
    current: RwLock<Arc<DiskIndex>>,
    /// Une seule fusion à la fois.
    merging: Mutex<()>,
    rebuild_reason: Option<Rebuild>,
    /// Les dossiers indexés, fixés à l'ouverture : lus sans verrou (l'interface
    /// les demande à chaque navigation, pendant qu'une validation tient l'état).
    roots: Vec<PathBuf>,
}

impl Index {
    /// Ouvre (ou crée) l'index du seul dossier `root` dans `dir` : comme
    /// [`Index::open_roots`] avec une racine. Les documents des autres racines
    /// d'un index existant ne sont retirés que par une passe complète
    /// ([`crate::sync::sync_all`]) ; un simple [`crate::sync::sync`] ne les voit
    /// pas.
    pub fn open(dir: &Path, root: &Path, ocr: bool) -> Result<Index, StoreError> {
        Index::open_roots(dir, &[root.to_path_buf()], ocr)
    }

    /// Ouvre (ou crée) l'index des dossiers `roots` dans `dir` (jalon 18).
    ///
    /// Les racines remplacent celles de l'index existant : une racine
    /// nouvelle est parcourue par la prochaine passe, et les documents d'une
    /// racine qui n'y est plus sont retirés par la prochaine passe complète
    /// (voir [`crate::sync::sync_all`]). Rien n'est reconstruit pour autant.
    /// Aucune racine ne doit être dans une autre ([`super::check_roots`]).
    ///
    /// Si l'index existant a été construit avec une autre option d'OCR, ou
    /// est illisible, il sera **remplacé en entier** à la première validation
    /// (voir [`Index::rebuild_reason`]). D'ici là, il reste lisible tel quel.
    pub fn open_roots(dir: &Path, roots: &[PathBuf], ocr: bool) -> Result<Index, StoreError> {
        super::check_roots(roots)
            .map_err(|why| StoreError::Io(std::io::Error::new(std::io::ErrorKind::InvalidInput, why)))?;
        fs::create_dir_all(dir)?;
        let lock = OpenOptions::new()
            .create(true)
            .truncate(false)
            .read(true)
            .write(true)
            .open(dir.join(LOCK))?;
        match lock.try_lock() {
            Ok(()) => {}
            Err(fs::TryLockError::WouldBlock) => return Err(StoreError::Locked(dir.to_path_buf())),
            Err(fs::TryLockError::Error(e)) => return Err(e.into()),
        }

        let empty = || {
            let manifest = Manifest {
                generation: 0,
                roots: Some(roots.to_vec()),
                ocr,
                extraction: crate::extract::VERSION,
                segments: Vec::new(),
                failures: Vec::new(),
            };
            DiskIndex::assemble(dir, &manifest, Vec::new()).expect("index vide")
        };
        let (snapshot, reason) = match DiskIndex::open(dir) {
            Ok(snap) if snap.ocr() != ocr => (snap, Some(Rebuild::OcrChanged)),
            Ok(snap) if snap.extraction() != crate::extract::VERSION => {
                let found = snap.extraction();
                (snap, Some(Rebuild::ExtractionChanged { found }))
            }
            Ok(snap) => (snap, None),
            Err(StoreError::NotFound(_)) => (empty(), None),
            // Écrit par une version plus récente du programme : on n'y touche pas.
            Err(e @ StoreError::UnsupportedVersion { found, expected, .. }) if found > expected => {
                return Err(e);
            }
            Err(StoreError::UnsupportedVersion {
                what,
                found,
                expected,
                ..
            }) => (
                empty(),
                Some(Rebuild::Obsolete(format!(
                    "{what} au format {found}, le format actuel est {expected}"
                ))),
            ),
            Err(StoreError::Corrupt(why)) => (empty(), Some(Rebuild::Obsolete(format!("abîmé : {why}")))),
            Err(e) => (empty(), Some(Rebuild::Unreadable(e.to_string()))),
        };
        // Reconstruction d'un seul coup à la fin, sauf pour un index obsolète.
        let atomic = reason.is_some() && !matches!(reason, Some(Rebuild::Obsolete(_)));

        let manifest = snapshot.manifest();
        // Plus grand numéro déjà employé : celui du manifeste ou d'un segment
        // présent, même orphelin, pour ne jamais réutiliser un nom.
        let mut last = manifest.generation;
        for entry in fs::read_dir(dir)?.flatten() {
            if let Some(n) = entry.file_name().to_str().and_then(segment_generation) {
                last = last.max(n);
            }
        }
        let parts = snapshot.parts().to_vec();
        let state = State {
            by_path: if atomic { HashMap::new() } else { paths_of(&parts) },
            parts,
            next_number: last + 1,
            reserved: HashSet::new(),
            roots: roots.to_vec(),
            ocr,
            rebuild: atomic,
            manifest,
        };
        // Nous tenons le verrou : les fichiers temporaires et les segments
        // non référencés viennent d'un écrivain précédent, interrompu.
        // Sauf si l'index n'a pas pu être lu : ses segments ne sont alors pas
        // dans `keep`, et une erreur passagère, suivie d'une reconstruction
        // interrompue, détruirait un index valable. La première validation
        // fera le ménage. (Un index obsolète, lui, ne sert plus à rien.)
        if !matches!(reason, Some(Rebuild::Unreadable(_))) {
            cleanup(dir, &state.keep());
        }
        Ok(Index {
            dir: dir.to_path_buf(),
            _lock: lock,
            state: Mutex::new(state),
            current: RwLock::new(Arc::new(snapshot)),
            merging: Mutex::new(()),
            rebuild_reason: reason,
            roots: roots.to_vec(),
        })
    }

    pub fn dir(&self) -> &Path {
        &self.dir
    }

    /// Les dossiers indexés (jalon 18), dans l'ordre des réglages.
    pub fn roots(&self) -> &[PathBuf] {
        &self.roots
    }

    /// Le dossier indexé qui contient `path`.
    pub fn root_of(&self, path: &Path) -> Option<PathBuf> {
        super::root_of(&self.roots, path).map(Path::to_path_buf)
    }

    /// Pourquoi l'index sera reconstruit en entier, le cas échéant.
    pub fn rebuild_reason(&self) -> Option<&Rebuild> {
        self.rebuild_reason.as_ref()
    }

    /// Demande la reconstruction complète : la prochaine validation
    /// remplacera tout l'index.
    pub fn rebuild(&self) {
        let mut state = self.lock();
        state.rebuild = true;
        state.by_path.clear();
    }

    pub fn is_rebuilding(&self) -> bool {
        self.lock().rebuild
    }

    /// L'instantané courant. Il ne changera jamais : on peut chercher dedans
    /// aussi longtemps qu'on veut, sans bloquer les écritures.
    pub fn snapshot(&self) -> Arc<DiskIndex> {
        self.current.read().unwrap_or_else(|e| e.into_inner()).clone()
    }

    fn lock(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Les fichiers indexés (et les échecs notés) sous l'un des chemins de
    /// `scopes`. Vide si l'index va être reconstruit.
    ///
    /// Sous Windows, la comparaison ignore la casse, comme le système de
    /// fichiers : après le renommage de `Notes.txt` en `notes.txt`, les deux
    /// noms désignent le même fichier, et l'ancienne version doit être
    /// trouvée pour être remplacée.
    pub fn known(&self, scopes: &[PathBuf]) -> Known {
        let under = |path: &Path| scopes.iter().any(|s| crate::walk::starts_with_fs(path, s));
        let state = self.lock();
        let mut known = Known::default();
        if state.rebuild {
            return known;
        }
        for part in &state.parts {
            for &local in part.live() {
                let doc = &part.segment.docs()[local as usize];
                if under(&doc.path) {
                    known.files.insert(doc.path.clone(), doc.stamp);
                }
            }
        }
        for failure in &state.manifest.failures {
            if under(&failure.path) {
                known.failures.insert(failure.path.clone(), failure.clone());
            }
        }
        known
    }

    /// Les fichiers indexés et les échecs notés **hors de tous** les dossiers
    /// indexés (jalon 18 : un dossier retiré des réglages). Vides si l'index va
    /// être reconstruit.
    pub fn outside_roots(&self) -> (Vec<PathBuf>, Vec<PathBuf>) {
        let state = self.lock();
        if state.rebuild {
            return (Vec::new(), Vec::new());
        }
        let outside = |path: &Path| super::root_of(&state.roots, path).is_none();
        let mut docs: Vec<PathBuf> = state.by_path.keys().filter(|p| outside(p)).cloned().collect();
        docs.sort();
        let failures = state
            .manifest
            .failures
            .iter()
            .filter(|f| outside(&f.path))
            .map(|f| f.path.clone())
            .collect();
        (docs, failures)
    }

    /// Écrit un lot de documents en segment, sans le valider.
    pub fn stage(&self, batch: &InMemoryIndex) -> Result<Staged, StoreError> {
        let name = self.lock().allocate();
        // Racine vide : le segment prend le dossier commun à ses documents
        // (jalon 18, voir `segment::encode_docs`).
        let staged = self.write_segment(&name, |writer| {
            Ok(segment::encode_into(batch, Path::new(""), writer)?)
        });
        if staged.is_err() {
            self.lock().reserved.remove(&name);
        }
        staged
    }

    /// Écrit le segment `name` : `fill` y met les termes (les postings partent
    /// dans le fichier au fur et à mesure, jalon 8) et renvoie la section DOCS.
    /// Le fichier est écrit sous un nom temporaire, forcé sur le disque, puis
    /// renommé.
    fn write_segment(
        &self,
        name: &str,
        fill: impl FnOnce(&mut SegmentWriter<FileSink>) -> Result<Vec<u8>, StoreError>,
    ) -> Result<Staged, StoreError> {
        let tmp = self.dir.join(format!("{name}.tmp"));
        let written = (|| {
            let mut writer = SegmentWriter::create(&tmp)?;
            let docs = fill(&mut writer)?;
            writer.finish(docs)?;
            Ok::<(), StoreError>(())
        })();
        if let Err(e) = written {
            let _ = fs::remove_file(&tmp);
            return Err(e);
        }
        let path = self.dir.join(name);
        with_retry(|| fs::rename(&tmp, &path))?;
        // On relit le fichier écrit : les postings restent sur le disque
        // (jalon 7), et l'on vérifie au passage ce qui a vraiment été écrit.
        Ok(Staged {
            name: name.to_string(),
            segment: Arc::new(Segment::open(&path)?),
        })
    }

    /// Valide des changements, d'un seul coup.
    pub fn commit(&self, commit: Commit) -> Result<CommitReport, StoreError> {
        let mut state = self.lock();
        let rebuild = state.rebuild;
        let mut by_path = std::mem::take(&mut state.by_path);
        let result = self.commit_locked(&mut state, &mut by_path, commit);
        match result {
            Ok(report) => {
                state.by_path = by_path;
                Ok(report)
            }
            Err(e) => {
                // Rien n'a été validé : on repart du dernier état validé.
                state.by_path = if rebuild {
                    HashMap::new()
                } else {
                    paths_of(&state.parts)
                };
                Err(e)
            }
        }
    }

    fn commit_locked(
        &self,
        state: &mut State,
        by_path: &mut HashMap<PathBuf, DocLoc>,
        commit: Commit,
    ) -> Result<CommitReport, StoreError> {
        let rebuild = state.rebuild;
        // Des racines changées (jalon 18) suffisent à écrire un manifeste.
        let mut changed = rebuild || state.manifest.roots.as_deref() != Some(state.roots.as_slice());
        let mut segments: Vec<Pending> = if rebuild {
            Vec::new()
        } else {
            state.parts.iter().map(Pending::from_part).collect()
        };
        let find = |segments: &[Pending], name: &str| segments.iter().position(|s| &*s.name == name);

        let mut removed = 0;
        for path in &commit.removed {
            if let Some(old) = by_path.remove(path) {
                let i = find(&segments, &old.segment).expect("segment connu");
                segments[i].deleted.push(old.local);
                removed += 1;
                changed = true;
            }
        }
        let staged_names: Vec<String> = commit.staged.iter().map(|s| s.name.clone()).collect();
        for staged in commit.staged {
            let name: Arc<str> = staged.name.into();
            for (local, doc) in staged.segment.docs().iter().enumerate() {
                let loc = DocLoc {
                    segment: name.clone(),
                    local: local as u32,
                };
                // Un fichier modifié : son ancienne version est supprimée
                // dans cette même validation.
                if let Some(old) = by_path.insert(doc.path.clone(), loc) {
                    let i = find(&segments, &old.segment).expect("segment connu");
                    segments[i].deleted.push(old.local);
                }
            }
            changed |= staged.segment.doc_count() > 0;
            segments.push(Pending {
                name,
                segment: staged.segment,
                deleted: Vec::new(),
                old: None,
            });
        }

        // Notes d'échec.
        let mut failures: Vec<Failure> = if rebuild {
            Vec::new()
        } else {
            state.manifest.failures.clone()
        };
        let before = failures.len();
        let forget: HashSet<&Path> = commit
            .forget_failures
            .iter()
            .map(PathBuf::as_path)
            .chain(commit.failures.iter().map(|f| f.path.as_path()))
            .collect();
        failures.retain(|f| !forget.contains(f.path.as_path()));
        changed |= failures.len() != before || !commit.failures.is_empty();
        failures.extend(commit.failures);
        failures.sort_by(|a, b| a.path.cmp(&b.path));

        if !changed {
            for name in &staged_names {
                state.reserved.remove(name);
            }
            return Ok(CommitReport {
                generation: state.manifest.generation,
                changed: false,
                removed: 0,
            });
        }
        let report = self.publish(state, segments, failures)?;
        for name in &staged_names {
            state.reserved.remove(name);
        }
        state.rebuild = false;
        cleanup(&self.dir, &state.keep());
        Ok(CommitReport {
            generation: report,
            changed: true,
            removed,
        })
    }

    /// Écrit le manifeste de `segments`, puis échange l'instantané.
    fn publish(
        &self,
        state: &mut State,
        segments: Vec<Pending>,
        failures: Vec<Failure>,
    ) -> Result<u64, StoreError> {
        let mut parts = Vec::with_capacity(segments.len());
        for mut pending in segments {
            pending.deleted.sort_unstable();
            pending.deleted.dedup();
            // Un segment dont tout est supprimé disparaît.
            if pending.deleted.len() as u32 >= pending.segment.doc_count() {
                continue;
            }
            parts.push(match pending.old {
                Some(old) if old.deleted == pending.deleted => old,
                _ => Arc::new(Part::new(
                    pending.name.to_string(),
                    pending.segment,
                    pending.deleted,
                )?),
            });
        }
        let generation = (state.manifest.generation + 1).max(state.next_number - 1);
        let manifest = Manifest {
            generation,
            roots: Some(state.roots.clone()),
            ocr: state.ocr,
            extraction: crate::extract::VERSION,
            segments: parts
                .iter()
                .map(|p| SegmentRef {
                    name: p.name.clone(),
                    deleted: p.deleted.clone(),
                })
                .collect(),
            failures,
        };
        let snapshot = DiskIndex::assemble(&self.dir, &manifest, parts.clone())?;
        write_durably(&self.dir.join(MANIFEST_TMP), &manifest.encode())?;
        with_retry(|| fs::rename(self.dir.join(MANIFEST_TMP), self.dir.join(MANIFEST)))?;
        // Validé.
        state.next_number = generation + 1;
        state.manifest = manifest;
        state.parts = parts;
        *self.current.write().unwrap_or_else(|e| e.into_inner()) = Arc::new(snapshot);
        Ok(generation)
    }

    /// Une fusion, si la politique de fusion en demande une
    /// ([`merge::plan`]). Renvoie `None` s'il n'y a rien à faire, ou si une
    /// autre fusion est en cours.
    ///
    /// Les segments sont fusionnés **sans verrou** : pendant ce temps,
    /// d'autres changements peuvent être validés, et les recherches
    /// continuent sur l'instantané courant.
    pub fn maybe_merge(&self) -> Result<Option<MergeReport>, StoreError> {
        self.merge_with(merge::plan)
    }

    /// Fusionne tout en un seul segment sans suppression (s'il y a quelque
    /// chose à gagner).
    pub fn compact(&self) -> Result<Option<MergeReport>, StoreError> {
        self.merge_with(|sizes| {
            (sizes.len() > 1 || sizes.iter().any(|s| s.deleted > 0)).then(|| (0..sizes.len()).collect())
        })
    }

    fn merge_with(
        &self,
        choose: impl Fn(&[SegmentSize]) -> Option<Vec<usize>>,
    ) -> Result<Option<MergeReport>, StoreError> {
        let _merging = match self.merging.try_lock() {
            Ok(guard) => guard,
            Err(TryLockError::WouldBlock) => return Ok(None),
            Err(TryLockError::Poisoned(e)) => e.into_inner(),
        };
        let (inputs, name) = {
            let mut state = self.lock();
            if state.rebuild {
                return Ok(None);
            }
            let sizes: Vec<SegmentSize> = state
                .parts
                .iter()
                .map(|p| SegmentSize {
                    bytes: p.segment.byte_len() as u64,
                    docs: p.segment.doc_count(),
                    deleted: p.deleted.len() as u32,
                })
                .collect();
            let Some(chosen) = choose(&sizes) else {
                return Ok(None);
            };
            let inputs: Vec<Arc<Part>> = chosen.iter().map(|&i| state.parts[i].clone()).collect();
            (inputs, state.allocate())
        };
        let result = (|| {
            let refs: Vec<&Part> = inputs.iter().map(Arc::as_ref).collect();
            let mut remap = Vec::new();
            let staged = self.write_segment(&name, |writer| {
                let merged = merge::merge(&refs, Path::new(""), writer)?;
                remap = merged.remap;
                Ok(merged.docs)
            })?;
            self.commit_merge(&inputs, staged, &remap)
        })();
        let mut state = self.lock();
        state.reserved.remove(&name);
        if !matches!(result, Ok(Some(_))) {
            // Fusion abandonnée : le segment écrit n'est référencé nulle part.
            cleanup(&self.dir, &state.keep());
        }
        result
    }

    /// Remplace les segments fusionnés par le résultat, en reportant les
    /// suppressions survenues pendant la fusion.
    fn commit_merge(
        &self,
        inputs: &[Arc<Part>],
        staged: Staged,
        remap: &[Vec<u32>],
    ) -> Result<Option<MergeReport>, StoreError> {
        let mut state = self.lock();
        if state.rebuild {
            return Ok(None);
        }
        let mut positions = Vec::with_capacity(inputs.len());
        for input in inputs {
            match state.parts.iter().position(|p| p.name == input.name) {
                Some(i) => positions.push(i),
                // Le segment a disparu entre-temps (tout supprimé) : on
                // abandonne, la politique recommencera avec l'état actuel.
                None => return Ok(None),
            }
        }
        let name: Arc<str> = staged.name.as_str().into();
        let mut deleted = Vec::new();
        for ((input, &i), map) in inputs.iter().zip(&positions).zip(remap) {
            for &d in &state.parts[i].deleted {
                if input.deleted.binary_search(&d).is_err() {
                    deleted.push(map[d as usize]);
                }
            }
        }
        debug_assert!(!deleted.contains(&GONE));
        let purged: u32 = inputs.iter().map(|p| p.deleted.len() as u32).sum();

        let mut segments: Vec<Pending> = Vec::with_capacity(state.parts.len());
        for (i, part) in state.parts.iter().enumerate() {
            if i == positions[0] {
                segments.push(Pending {
                    name: name.clone(),
                    segment: staged.segment.clone(),
                    deleted: deleted.clone(),
                    old: None,
                });
            } else if !positions.contains(&i) {
                segments.push(Pending::from_part(part));
            }
        }
        let failures = state.manifest.failures.clone();
        let generation = self.publish(&mut state, segments, failures)?;
        for (input, map) in inputs.iter().zip(remap) {
            for &local in input.live() {
                let path = &input.segment.docs()[local as usize].path;
                if let Some(loc) = state.by_path.get_mut(path)
                    && *loc.segment == *input.name
                    && loc.local == local
                {
                    *loc = DocLoc {
                        segment: name.clone(),
                        local: map[local as usize],
                    };
                }
            }
        }
        state.reserved.remove(&staged.name);
        cleanup(&self.dir, &state.keep());
        Ok(Some(MergeReport {
            generation,
            inputs: inputs.len(),
            docs: staged.segment.doc_count(),
            purged,
            bytes: staged.segment.byte_len() as u64,
        }))
    }
}

impl State {
    /// Réserve un nouveau nom de segment.
    fn allocate(&mut self) -> String {
        let name = segment_name(self.next_number);
        self.next_number += 1;
        self.reserved.insert(name.clone());
        name
    }

    /// Les fichiers que le ménage doit garder.
    fn keep(&self) -> HashSet<String> {
        self.manifest
            .segments
            .iter()
            .map(|s| s.name.clone())
            .chain(self.reserved.iter().cloned())
            .collect()
    }
}

/// Un segment de la prochaine validation.
struct Pending {
    name: Arc<str>,
    segment: Arc<Segment>,
    deleted: Vec<u32>,
    /// La version actuelle, réutilisée si ses suppressions ne changent pas.
    old: Option<Arc<Part>>,
}

impl Pending {
    fn from_part(part: &Arc<Part>) -> Pending {
        Pending {
            name: part.name.as_str().into(),
            segment: part.segment.clone(),
            deleted: part.deleted.clone(),
            old: Some(part.clone()),
        }
    }
}

fn paths_of(parts: &[Arc<Part>]) -> HashMap<PathBuf, DocLoc> {
    let mut map = HashMap::new();
    for part in parts {
        let name: Arc<str> = part.name.as_str().into();
        for &local in part.live() {
            map.insert(
                part.segment.docs()[local as usize].path.clone(),
                DocLoc {
                    segment: name.clone(),
                    local,
                },
            );
        }
    }
    map
}
