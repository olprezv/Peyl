//! Réconciliation : mettre l'index en accord avec le disque (jalon 5).
//!
//! C'est le cœur de l'indexation incrémentale. On parcourt un dossier (tout
//! le dossier indexé, ou une partie seulement quand le watcher signale un
//! changement), et on compare chaque fichier à ce que l'index en sait :
//!
//! | sur le disque              | dans l'index           | action                        |
//! |----------------------------|------------------------|-------------------------------|
//! | même taille, même date     | indexé                 | rien (le fichier n'est pas lu) |
//! | taille ou date différente  | indexé                 | relu : nouvelle version       |
//! | présent                    | absent                 | lu : ajouté                   |
//! | absent                     | indexé                 | supprimé de l'index           |
//! | même taille, même date     | noté illisible         | rien (on ne réessaie pas)     |
//!
//! La taille et la date sont lues **avant** l'extraction : si le fichier
//! change pendant qu'on le lit, la date enregistrée est l'ancienne, et la
//! passe suivante le relira. L'inverse (date récente, contenu ancien) ferait
//! manquer la modification pour toujours.
//!
//! # Prudence avec les suppressions
//!
//! Un dossier qu'on n'a pas pu parcourir (accès refusé, disque débranché…)
//! n'est **pas** un dossier vide : les fichiers indexés qui s'y trouvent sont
//! gardés. Sans cette règle, une erreur passagère viderait l'index.
//!
//! # Mémoire bornée
//!
//! Les documents lus s'accumulent dans un index en mémoire. Dès qu'il
//! dépasse [`BuildOptions::memory_budget`], il est écrit en segment et
//! validé : la mémoire ne dépend pas de la taille du dossier, et une longue
//! première indexation interrompue (crash, arrêt) reprend là où elle en
//! était, puisque les fichiers déjà validés ont leur taille et leur date dans
//! l'index. Les petits segments ainsi créés sont ensuite fusionnés.
//!
//! En reconstruction complète ([`Index::rebuild`]), les segments sont écrits
//! au fil de l'eau mais validés **ensemble, à la fin** : jusque-là, les
//! recherches voient l'ancien index, entier.
//!
//! # Interruption
//!
//! [`BuildOptions::cancel`] arrête la passe entre deux fichiers. Ce qui n'a
//! pas été parcouru n'a pas été vu : rien n'est supprimé, et ce qui a été lu
//! est validé ([`SyncReport::interrupted`]). En reconstruction complète, rien
//! n'est validé : l'ancien index reste entier.

use std::collections::HashSet;
use std::fs;
use std::path::{Path, PathBuf};

use crate::BuildOptions;
use crate::extract::{self, ExtractError, ExtractOptions, FileKind, ocr::Ocr, ocr::OcrStats};
use crate::index::{FileStamp, InMemoryIndex};
use crate::store::{Commit, Failure, Index, Staged, StoreError};
use crate::walk;

/// Bilan d'une réconciliation.
#[derive(Debug, Default, Clone)]
pub struct SyncReport {
    pub added: usize,
    pub modified: usize,
    pub removed: usize,
    /// Fichiers indexés et inchangés : ils n'ont pas été relus.
    pub unchanged: usize,
    /// Fichiers illisibles (dont ceux déjà notés, inchangés), avec la raison.
    pub failed: Vec<(PathBuf, String)>,
    /// Fichiers momentanément inaccessibles (ouverts par un autre programme,
    /// comme Word pendant un enregistrement) : leur version indexée est
    /// gardée, il faut réessayer plus tard.
    pub retry: Vec<PathBuf>,
    pub unsupported: usize,
    pub images_skipped: usize,
    pub pages_needing_ocr: usize,
    /// Nombre de validations (nouveaux manifestes).
    pub commits: usize,
    /// Génération de l'index après la passe.
    pub generation: u64,
    pub ocr: Option<OcrStats>,
    /// La passe a été interrompue ([`BuildOptions::cancel`]) avant la fin.
    pub interrupted: bool,
}

impl SyncReport {
    /// La passe a-t-elle changé le contenu de l'index ?
    pub fn changed(&self) -> bool {
        self.added + self.modified + self.removed > 0
    }

    /// Ajoute le bilan d'une autre passe (plusieurs chemins réconciliés à la suite).
    pub fn absorb(&mut self, other: SyncReport) {
        self.added += other.added;
        self.modified += other.modified;
        self.removed += other.removed;
        self.unchanged += other.unchanged;
        self.failed.extend(other.failed);
        self.retry.extend(other.retry);
        self.unsupported += other.unsupported;
        self.images_skipped += other.images_skipped;
        self.pages_needing_ocr += other.pages_needing_ocr;
        self.commits += other.commits;
        self.generation = self.generation.max(other.generation);
        self.interrupted |= other.interrupted;
        if other.ocr.is_some() {
            self.ocr = other.ocr;
        }
    }
}

/// Met l'index en accord avec le contenu de `scope` (le dossier indexé ou
/// un chemin à l'intérieur : dossier, fichier, ou chemin qui n'existe plus).
pub fn sync(index: &Index, scope: &Path, options: &BuildOptions) -> Result<SyncReport, StoreError> {
    sync_paths(index, &[scope.to_path_buf()], options)
}

/// Comme [`sync`], pour plusieurs chemins à la fois : **une seule passe et
/// une seule validation**. Le watcher s'en sert pour une rafale de
/// changements (décompresser une archive de 2 000 fichiers ne doit pas
/// produire 2 000 manifestes et 2 000 segments d'un document).
pub fn sync_paths(
    index: &Index,
    scopes: &[PathBuf],
    options: &BuildOptions,
) -> Result<SyncReport, StoreError> {
    let root = index.root();
    if !root.is_dir() {
        return Err(StoreError::Io(std::io::Error::new(
            std::io::ErrorKind::NotFound,
            format!("dossier indexé introuvable : {}", root.display()),
        )));
    }
    let mut report = SyncReport {
        generation: index.snapshot().generation(),
        ..SyncReport::default()
    };
    let index_dir = std::path::absolute(index.dir()).unwrap_or_else(|_| index.dir().to_path_buf());
    // Les chemins utiles : dans le dossier indexé, hors du dossier d'index,
    // avec la casse réelle du disque, et sans ceux qu'un autre couvre déjà.
    let mut wanted: Vec<PathBuf> = scopes
        .iter()
        .filter(|s| s.starts_with(&root) && !s.starts_with(&index_dir))
        .map(|s| walk::disk_case(&root, s))
        .collect();
    wanted.sort();
    let mut scopes: Vec<PathBuf> = Vec::with_capacity(wanted.len());
    for scope in wanted {
        if !scopes.last().is_some_and(|parent| scope.starts_with(parent)) {
            scopes.push(scope);
        }
    }
    if scopes.is_empty() {
        return Ok(report);
    }

    let mut pass = Pass {
        index,
        options,
        known: index.known(&scopes),
        rebuilding: index.is_rebuilding(),
        seen: HashSet::new(),
        incomplete: Vec::new(),
        batch: InMemoryIndex::new(),
        staged: Vec::new(),
        commit: Commit::default(),
        report: &mut report,
    };
    let cancelled = || {
        options
            .cancel
            .as_ref()
            .is_some_and(|c| c.load(std::sync::atomic::Ordering::Relaxed))
    };
    'scopes: for scope in &scopes {
        // Un chemin exclu (`.git`, `node_modules`…) n'est pas parcouru : ce
        // que l'index y aurait est retiré.
        if scope_excluded(&root, scope, &options.excludes) {
            continue;
        }
        match fs::symlink_metadata(scope) {
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(e) => {
                pass.incomplete.push(scope.clone());
                pass.report.failed.push((scope.clone(), e.to_string()));
            }
            Ok(_) => {
                for entry in walk::files(scope, &options.excludes) {
                    if cancelled() {
                        pass.report.interrupted = true;
                        break 'scopes;
                    }
                    match entry {
                        Ok(path) if path.starts_with(&index_dir) => {}
                        Ok(path) => pass.file(path)?,
                        Err(e) => {
                            let path = e.path().map_or_else(|| scope.clone(), Path::to_path_buf);
                            pass.report.failed.push((path.clone(), e.to_string()));
                            pass.incomplete.push(path);
                        }
                    }
                }
            }
        }
    }
    if pass.report.interrupted {
        if pass.rebuilding {
            // Une reconstruction ne se valide qu'en entier : on abandonne, l'ancien
            // index reste tel quel (les segments écrits deviennent des orphelins,
            // supprimés à la prochaine ouverture).
            drop(pass);
            report.ocr = options.ocr.as_ref().map(Ocr::stats);
            return Ok(report);
        }
        // Ce qui n'a pas été parcouru n'a pas été vu : on ne supprime rien, on
        // valide ce qui a été lu.
        pass.incomplete.extend(scopes.iter().cloned());
    }
    pass.finish()?;
    report.ocr = options.ocr.as_ref().map(Ocr::stats);
    Ok(report)
}

/// Un des dossiers entre la racine et `scope` est-il exclu ?
fn scope_excluded(root: &Path, scope: &Path, excludes: &[String]) -> bool {
    scope
        .strip_prefix(root)
        .map(|rel| {
            rel.components()
                .any(|c| walk::is_excluded(&c.as_os_str().to_string_lossy(), excludes))
        })
        .unwrap_or(false)
}

/// Une erreur passagère : le fichier est ouvert par un autre programme.
fn is_transient(e: &ExtractError) -> bool {
    const ERROR_SHARING_VIOLATION: i32 = 32;
    const ERROR_LOCK_VIOLATION: i32 = 33;
    matches!(e, ExtractError::Io(io) if matches!(io.raw_os_error(), Some(ERROR_SHARING_VIOLATION | ERROR_LOCK_VIOLATION)))
}

struct Pass<'a> {
    index: &'a Index,
    options: &'a BuildOptions,
    known: crate::store::Known,
    rebuilding: bool,
    /// Fichiers vus sur le disque (indexables).
    seen: HashSet<PathBuf>,
    /// Chemins qu'on n'a pas pu parcourir : on n'y supprime rien.
    incomplete: Vec<PathBuf>,
    batch: InMemoryIndex,
    /// Segments écrits, pas encore validés (reconstruction complète).
    staged: Vec<Staged>,
    /// Ce que la validation finale changera.
    commit: Commit,
    report: &'a mut SyncReport,
}

impl Pass<'_> {
    fn file(&mut self, path: PathBuf) -> Result<(), StoreError> {
        match extract::file_kind(&path) {
            None => {
                self.report.unsupported += 1;
                return Ok(());
            }
            Some(FileKind::Image) if self.options.ocr.is_none() => {
                self.report.images_skipped += 1;
                return Ok(());
            }
            Some(_) => {}
        }
        let meta = match fs::metadata(&path) {
            Ok(meta) => meta,
            // Disparu depuis le parcours : il sera traité comme supprimé.
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(()),
            Err(_) => {
                self.seen.insert(path.clone());
                self.report.retry.push(path);
                return Ok(());
            }
        };
        self.seen.insert(path.clone());
        let stamp = FileStamp::from_metadata(&meta);
        if self.known.files.get(&path) == Some(&stamp) {
            self.report.unchanged += 1;
            return Ok(());
        }
        if let Some(failure) = self.known.failures.get(&path)
            && failure.stamp == stamp
        {
            self.report.failed.push((path, failure.reason.clone()));
            return Ok(());
        }

        let was_indexed = self.known.files.contains_key(&path);
        let had_failed = self.known.failures.contains_key(&path);
        let extract_options = ExtractOptions {
            max_bytes: self.options.max_file_bytes,
            ocr: self.options.ocr.as_ref(),
        };
        match extract::extract_file(&path, &extract_options) {
            Ok(extracted) => {
                self.report.pages_needing_ocr += extracted.pages_needing_ocr as usize;
                if had_failed {
                    self.commit.forget_failures.push(path.clone());
                }
                self.batch.add_document(path, stamp, &extracted);
                if was_indexed {
                    self.report.modified += 1;
                } else {
                    self.report.added += 1;
                }
            }
            Err(e) if is_transient(&e) => self.report.retry.push(path),
            Err(ExtractError::Unsupported) => {
                self.report.unsupported += 1;
                if had_failed {
                    self.commit.forget_failures.push(path.clone());
                }
                self.remove(path, was_indexed);
            }
            Err(e) => {
                let reason = e.to_string();
                self.report.failed.push((path.clone(), reason.clone()));
                self.commit.failures.push(Failure {
                    path: path.clone(),
                    stamp,
                    reason,
                });
                // L'ancienne version ne correspond plus au fichier.
                self.remove(path, was_indexed);
            }
        }
        if self.batch.approx_bytes() >= self.options.memory_budget {
            self.flush()?;
        }
        Ok(())
    }

    fn remove(&mut self, path: PathBuf, was_indexed: bool) {
        if was_indexed {
            self.commit.removed.push(path);
            self.report.removed += 1;
        }
    }

    /// Écrit le lot courant en segment ; le valide tout de suite, sauf en
    /// reconstruction complète.
    fn flush(&mut self) -> Result<(), StoreError> {
        if self.batch.docs().is_empty() {
            return Ok(());
        }
        let staged = self.index.stage(&std::mem::take(&mut self.batch))?;
        if self.rebuilding {
            self.staged.push(staged);
        } else {
            let report = self.index.commit(Commit {
                staged: vec![staged],
                ..Commit::default()
            })?;
            self.report.commits += 1;
            self.report.generation = report.generation;
        }
        Ok(())
    }

    fn finish(mut self) -> Result<(), StoreError> {
        let under_incomplete =
            |path: &Path, incomplete: &[PathBuf]| incomplete.iter().any(|p| walk::starts_with_fs(path, p));
        let mut gone: Vec<PathBuf> = self
            .known
            .files
            .keys()
            .filter(|p| !self.seen.contains(*p) && !under_incomplete(p, &self.incomplete))
            .cloned()
            .collect();
        gone.sort();
        self.report.removed += gone.len();
        self.commit.removed.extend(gone);
        for path in self.known.failures.keys() {
            if !self.seen.contains(path) && !under_incomplete(path, &self.incomplete) {
                self.commit.forget_failures.push(path.clone());
            }
        }

        let mut staged = std::mem::take(&mut self.staged);
        if !self.batch.docs().is_empty() {
            staged.push(self.index.stage(&std::mem::take(&mut self.batch))?);
        }
        self.commit.staged = staged;
        let report = self.index.commit(self.commit)?;
        if report.changed {
            self.report.commits += 1;
            self.report.generation = report.generation;
        }
        Ok(())
    }
}
