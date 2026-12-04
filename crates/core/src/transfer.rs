//! Copier et déplacer des fichiers et des dossiers (jalon 11), pour
//! l'explorateur : coller, glisser-déposer.
//!
//! Trois règles, dans cet ordre :
//!
//! 1. **Jamais d'écrasement.** Un nom déjà pris dans la destination devient
//!    `rapport (2).pdf`. Et ce n'est pas qu'une vérification préalable : la
//!    copie de chaque fichier (`CopyFileExW` avec `COPY_FILE_FAIL_IF_EXISTS`)
//!    et chaque déplacement (`MoveFileExW` sans remplacement) **échouent** si
//!    la cible existe, c'est le système qui le garantit au moment d'écrire.
//! 2. **Rien de perdu.** Un déplacement vers un autre volume est une copie
//!    puis une suppression de la source, et la source n'est supprimée que si
//!    **tout** son contenu a été copié (rien d'ignoré, rien d'échoué). Sinon
//!    elle reste en place, et le rapport le dit.
//! 3. **Interruptible.** L'annulation est vue entre deux fichiers et pendant
//!    la copie d'un gros fichier (Windows supprime alors le fichier commencé) ;
//!    ce qui est fini reste fini, la source de l'élément en cours est intacte.
//!
//! Les liens vers des dossiers (jonctions) ne sont pas suivis dans une copie :
//! ils sont ignorés et comptés (copier `C:\Users\moi` suivrait sinon
//! `Application Data` à l'infini).

use std::io;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};

use crate::browse::{move_no_replace, unique_child};
use crate::index::FileStamp;
use crate::walk;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    Copy,
    Move,
}

/// Où en est un transfert.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Progress {
    pub done_bytes: u64,
    pub total_bytes: u64,
    pub done_files: u64,
    pub total_files: u64,
    /// Le fichier en cours.
    pub current: PathBuf,
}

/// Ce qu'il est advenu d'un élément demandé.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ItemReport {
    pub source: PathBuf,
    /// Le chemin créé dans la destination (peut-être renommé `x (2)`).
    pub target: Option<PathBuf>,
    /// Rien à faire (déplacer dans son propre dossier).
    pub unchanged: bool,
    /// Pourquoi l'élément n'a pas été (entièrement) transféré.
    pub error: Option<String>,
    /// Déplacement : la source a été gardée (copie incomplète, ou modifiée
    /// pendant la copie).
    pub source_kept: bool,
    /// Les données ont été copiées (copie, ou déplacement vers un autre volume) ;
    /// faux pour un déplacement sur le même volume (un simple renommage).
    pub via_copy: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Report {
    pub items: Vec<ItemReport>,
    pub cancelled: bool,
    pub bytes: u64,
    pub files: u64,
    /// Liens vers des dossiers rencontrés et non copiés.
    pub links_skipped: u64,
}

impl Report {
    pub fn failed(&self) -> usize {
        self.items.iter().filter(|i| i.error.is_some()).count()
    }
}

/// Ce qu'il y a à copier sous `path` : (octets, fichiers). Les liens vers des
/// dossiers ne sont pas suivis.
fn measure(path: &Path) -> (u64, u64) {
    let Ok(meta) = std::fs::symlink_metadata(path) else {
        return (0, 0);
    };
    if !meta.is_dir() {
        return (meta.len(), 1);
    }
    walkdir::WalkDir::new(path)
        .follow_links(false)
        .into_iter()
        .flatten()
        .filter(|e| e.file_type().is_file())
        .fold((0, 0), |(bytes, files), e| {
            (bytes + e.metadata().map_or(0, |m| m.len()), files + 1)
        })
}

/// Transfère `sources` dans le dossier `dest`. `progress` est appelée au
/// fil de l'eau (souvent : à chaque morceau d'un gros fichier) ; `cancel`
/// l'interrompt.
pub fn transfer(
    sources: &[PathBuf],
    dest: &Path,
    mode: Mode,
    cancel: &AtomicBool,
    progress: &mut dyn FnMut(&Progress),
) -> Report {
    let mut report = Report::default();
    let mut state = Progress {
        done_bytes: 0,
        total_bytes: 0,
        done_files: 0,
        total_files: 0,
        current: PathBuf::new(),
    };
    if !dest.is_dir() {
        report.items = sources
            .iter()
            .map(|s| failed(s, format!("destination introuvable : {}", dest.display())))
            .collect();
        return report;
    }
    // Le total d'abord (un déplacement sur le même volume ne copie rien, mais
    // on ne le sait qu'en essayant : le total est alors une borne haute).
    for source in sources {
        let (bytes, files) = measure(source);
        state.total_bytes += bytes;
        state.total_files += files;
    }
    progress(&state);
    for source in sources {
        if cancel.load(Ordering::SeqCst) {
            report.cancelled = true;
            break;
        }
        let item = transfer_one(source, dest, mode, cancel, &mut state, &mut report, progress);
        report.items.push(item);
    }
    report.cancelled |= cancel.load(Ordering::SeqCst);
    report.bytes = state.done_bytes;
    report.files = state.done_files;
    report
}

fn failed(source: &Path, why: String) -> ItemReport {
    ItemReport {
        source: source.to_path_buf(),
        target: None,
        unchanged: false,
        error: Some(why),
        source_kept: false,
        via_copy: false,
    }
}

fn transfer_one(
    source: &Path,
    dest: &Path,
    mode: Mode,
    cancel: &AtomicBool,
    state: &mut Progress,
    report: &mut Report,
    progress: &mut dyn FnMut(&Progress),
) -> ItemReport {
    let Ok(meta) = std::fs::symlink_metadata(source) else {
        return failed(source, format!("introuvable : {}", source.display()));
    };
    let Some(name) = source.file_name().map(|n| n.to_string_lossy().into_owned()) else {
        return failed(source, "on ne copie pas un lecteur entier".into());
    };
    let is_dir = meta.is_dir() || is_dir_link(&meta);
    if is_dir && walk::starts_with_fs(dest, source) {
        return failed(source, format!("« {name} » ne peut pas aller dans lui-même"));
    }
    let same_parent = source.parent().is_some_and(|p| same_path(p, dest));
    if mode == Mode::Move && same_parent {
        return ItemReport {
            source: source.to_path_buf(),
            target: Some(source.to_path_buf()),
            unchanged: true,
            error: None,
            source_kept: false,
            via_copy: false,
        };
    }
    let mut target = dest.join(unique_child(dest, &name, is_dir));

    if mode == Mode::Move {
        // Même volume : un simple renommage, atomique, sans copie. Un autre
        // programme a pris le nom entre-temps : on en reprend un libre.
        for _ in 0..8 {
            match move_no_replace(source, &target) {
                Ok(()) => {
                    let (bytes, files) = measure(&target);
                    state.done_bytes += bytes;
                    state.done_files += files;
                    progress(state);
                    return ItemReport {
                        source: source.to_path_buf(),
                        target: Some(target),
                        unchanged: false,
                        error: None,
                        source_kept: false,
                        via_copy: false,
                    };
                }
                Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {
                    target = dest.join(unique_child(dest, &name, is_dir));
                }
                Err(e) if is_cross_device(&e) => break,
                Err(e) => return failed(source, e.to_string()),
            }
        }
    }
    if is_dir_link(&meta) {
        report.links_skipped += 1;
        return failed(source, "lien vers un dossier : non copié".into());
    }

    // Copie (ou déplacement vers un autre volume : copie, puis suppression).
    let mut copied = Copied::default();
    let result = if is_dir {
        copy_tree(source, &target, cancel, state, report, progress, &mut copied)
    } else {
        copy_one(source, &target, cancel, state, progress, &mut copied)
    };
    let complete = copied.complete;
    match result {
        Ok(()) if cancel.load(Ordering::SeqCst) && is_dir => {
            // Arrêté pendant un dossier : ce qui est copié reste, la source aussi.
            ItemReport {
                source: source.to_path_buf(),
                target: Some(target),
                unchanged: false,
                error: Some("interrompu : copie partielle".into()),
                source_kept: mode == Mode::Move,
                via_copy: true,
            }
        }
        Ok(()) => {
            let mut item = ItemReport {
                source: source.to_path_buf(),
                target: Some(target),
                unchanged: false,
                error: None,
                source_kept: false,
                via_copy: true,
            };
            if mode == Mode::Move {
                if !complete {
                    item.error = Some("copie incomplète : la source est gardée".into());
                    item.source_kept = true;
                } else if let Some(kept) = copied.remove_sources() {
                    item.error = Some(kept);
                    item.source_kept = true;
                }
            } else if !complete {
                item.error = Some("copie incomplète (voir les éléments ignorés)".into());
            }
            item
        }
        Err(e) => {
            // Un fichier seul : Windows a déjà retiré le fichier commencé.
            let mut item = failed(source, e);
            item.source_kept = mode == Mode::Move;
            item.via_copy = true;
            item
        }
    }
}

fn same_path(a: &Path, b: &Path) -> bool {
    walk::starts_with_fs(a, b) && walk::starts_with_fs(b, a)
}

#[cfg(windows)]
fn is_dir_link(meta: &std::fs::Metadata) -> bool {
    use std::os::windows::fs::MetadataExt;
    meta.file_type().is_symlink() && meta.file_attributes() & 0x10 != 0
}

#[cfg(not(windows))]
fn is_dir_link(meta: &std::fs::Metadata) -> bool {
    meta.file_type().is_symlink()
}

fn is_cross_device(e: &io::Error) -> bool {
    #[cfg(windows)]
    {
        e.raw_os_error() == Some(crate::watch::win32::ERROR_NOT_SAME_DEVICE)
    }
    #[cfg(not(windows))]
    {
        e.kind() == io::ErrorKind::CrossesDevices
    }
}

/// Ce qu'une copie a vraiment copié, pour ne retirer **que cela** de la source
/// d'un déplacement entre volumes.
struct Copied {
    /// Chaque fichier copié, avec sa taille et sa date **avant** la copie.
    files: Vec<(PathBuf, FileStamp)>,
    /// Les dossiers parcourus, les plus profonds d'abord.
    dirs: Vec<PathBuf>,
    /// Rien d'ignoré, rien d'échoué, pas d'interruption.
    complete: bool,
}

impl Default for Copied {
    fn default() -> Self {
        Copied {
            files: Vec::new(),
            dirs: Vec::new(),
            complete: true,
        }
    }
}

impl Copied {
    /// Retire de la source ce qui a été copié. Un fichier changé depuis sa
    /// copie (taille ou date) est **gardé**, comme tout ce qui a été ajouté
    /// pendant la copie : un dossier n'est retiré que s'il est vide
    /// (`remove_dir`, jamais `remove_dir_all`). Rend la raison si quelque chose
    /// est resté.
    fn remove_sources(&self) -> Option<String> {
        let mut kept = 0usize;
        for (path, stamp) in &self.files {
            let now = std::fs::symlink_metadata(path).map(|m| FileStamp::from_metadata(&m));
            if now.ok() != Some(*stamp) || std::fs::remove_file(path).is_err() {
                kept += 1;
            }
        }
        for dir in &self.dirs {
            if std::fs::remove_dir(dir).is_err() {
                kept += 1;
            }
        }
        (kept > 0).then(|| {
            format!("copié ; {kept} élément(s) de la source gardé(s) (modifiés ou ajoutés pendant la copie)")
        })
    }
}

/// Copie un fichier, sans écraser, en tenant `state` à jour.
fn copy_one(
    source: &Path,
    target: &Path,
    cancel: &AtomicBool,
    state: &mut Progress,
    progress: &mut dyn FnMut(&Progress),
    copied: &mut Copied,
) -> Result<(), String> {
    state.current = source.to_path_buf();
    // La taille et la date d'avant : un fichier modifié pendant sa copie ne
    // sera pas retiré de la source.
    let stamp = std::fs::metadata(source).map(|m| FileStamp::from_metadata(&m));
    let before = state.done_bytes;
    let mut on_bytes = |copied: u64| {
        state.done_bytes = before + copied;
        progress(state);
    };
    let result = copy_file(source, target, cancel, &mut on_bytes);
    if result.is_err() {
        copied.complete = false;
    }
    match result {
        Ok(()) => {
            state.done_files += 1;
            match stamp {
                Ok(stamp) => copied.files.push((source.to_path_buf(), stamp)),
                Err(_) => copied.complete = false,
            }
            Ok(())
        }
        Err(e) if cancel.load(Ordering::SeqCst) => {
            state.done_bytes = before;
            Err(format!("interrompu ({e})"))
        }
        Err(e) if e.kind() == io::ErrorKind::AlreadyExists => Err(format!(
            "« {} » existe déjà : rien n'a été écrasé",
            target.display()
        )),
        Err(e) => Err(format!("{} : {e}", source.display())),
    }
}

#[cfg(windows)]
fn copy_file(from: &Path, to: &Path, cancel: &AtomicBool, on_bytes: &mut dyn FnMut(u64)) -> io::Result<()> {
    crate::watch::win32::copy_file(from, to, cancel, on_bytes)
}

#[cfg(not(windows))]
fn copy_file(from: &Path, to: &Path, cancel: &AtomicBool, on_bytes: &mut dyn FnMut(u64)) -> io::Result<()> {
    if cancel.load(Ordering::SeqCst) {
        return Err(io::Error::from(io::ErrorKind::Interrupted));
    }
    // `create_new` : jamais d'écrasement, comme COPY_FILE_FAIL_IF_EXISTS.
    let mut out = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(to)?;
    let mut input = std::fs::File::open(from)?;
    let n = io::copy(&mut input, &mut out)?;
    on_bytes(n);
    Ok(())
}

/// Copie un dossier et son contenu. `copied.complete` passe à faux si quelque
/// chose est ignoré ou échoue (un déplacement garde alors la source).
fn copy_tree(
    source: &Path,
    target: &Path,
    cancel: &AtomicBool,
    state: &mut Progress,
    report: &mut Report,
    progress: &mut dyn FnMut(&Progress),
    copied: &mut Copied,
) -> Result<(), String> {
    // `create_dir` (pas `create_dir_all`) : échoue si le dossier existe déjà.
    std::fs::create_dir(target).map_err(|e| format!("{} : {e}", target.display()))?;
    let entries = std::fs::read_dir(source).map_err(|e| format!("{} : {e}", source.display()))?;
    for entry in entries {
        if cancel.load(Ordering::SeqCst) {
            copied.complete = false;
            return Ok(());
        }
        let Ok(entry) = entry else {
            copied.complete = false;
            continue;
        };
        let path = entry.path();
        let Ok(meta) = std::fs::symlink_metadata(&path) else {
            copied.complete = false;
            continue;
        };
        let to = target.join(entry.file_name());
        if is_dir_link(&meta) {
            report.links_skipped += 1;
            copied.complete = false;
        } else if meta.is_dir() {
            if let Err(e) = copy_tree(&path, &to, cancel, state, report, progress, copied) {
                copied.complete = false;
                report.items.push(failed(&path, e));
            }
        } else if let Err(e) = copy_one(&path, &to, cancel, state, progress, copied) {
            copied.complete = false;
            if !cancel.load(Ordering::SeqCst) {
                report.items.push(failed(&path, e));
            }
        }
    }
    // Après ses enfants : la liste des dossiers va du plus profond au moins
    // profond, l'ordre où les retirer.
    copied.dirs.push(source.to_path_buf());
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp(name: &str) -> PathBuf {
        let dir = std::env::temp_dir()
            .join("indexfiles-core-tests")
            .join("transfer")
            .join(name);
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn run(sources: &[PathBuf], dest: &Path, mode: Mode) -> Report {
        let cancel = AtomicBool::new(false);
        transfer(sources, dest, mode, &cancel, &mut |_| {})
    }

    #[test]
    fn copier_sans_jamais_ecraser() {
        let base = temp("copier");
        let (src, dst) = (base.join("src"), base.join("dst"));
        std::fs::create_dir_all(src.join("TD").join("sous")).unwrap();
        std::fs::create_dir_all(&dst).unwrap();
        std::fs::write(src.join("rapport.pdf"), "nouveau").unwrap();
        std::fs::write(src.join("TD").join("a.txt"), "a").unwrap();
        std::fs::write(src.join("TD").join("sous").join("b.txt"), "bb").unwrap();
        std::fs::write(dst.join("rapport.pdf"), "ancien").unwrap();

        let mut seen = Vec::new();
        let cancel = AtomicBool::new(false);
        let report = transfer(
            &[src.join("rapport.pdf"), src.join("TD")],
            &dst,
            Mode::Copy,
            &cancel,
            &mut |p| seen.push(p.clone()),
        );
        assert_eq!(report.failed(), 0, "{report:?}");
        assert_eq!((report.files, report.bytes), (3, 10));
        // Le fichier existant est intact ; la copie a pris un autre nom.
        assert_eq!(
            std::fs::read_to_string(dst.join("rapport.pdf")).unwrap(),
            "ancien"
        );
        assert_eq!(
            std::fs::read_to_string(dst.join("rapport (2).pdf")).unwrap(),
            "nouveau"
        );
        assert_eq!(
            std::fs::read_to_string(dst.join("TD").join("sous").join("b.txt")).unwrap(),
            "bb"
        );
        assert!(src.join("rapport.pdf").exists(), "une copie garde la source");
        let last = seen.last().unwrap();
        assert_eq!((last.done_bytes, last.total_bytes, last.total_files), (10, 10, 3));

        // Deuxième copie du dossier : « TD (2) », pas de fusion.
        let again = run(&[src.join("TD")], &dst, Mode::Copy);
        assert_eq!(
            again.items[0].target.as_deref(),
            Some(dst.join("TD (2)").as_path())
        );
        // Copier dans son propre dossier : un nouveau nom, comme l'Explorateur.
        let here = run(&[src.join("rapport.pdf")], &src, Mode::Copy);
        assert!(
            here.items[0]
                .target
                .as_ref()
                .unwrap()
                .ends_with("rapport (2).pdf")
        );
    }

    #[test]
    fn deplacer_et_refus() {
        let base = temp("deplacer");
        let (src, dst) = (base.join("src"), base.join("dst"));
        std::fs::create_dir_all(src.join("TD")).unwrap();
        std::fs::create_dir_all(&dst).unwrap();
        std::fs::write(src.join("a.txt"), "a").unwrap();
        std::fs::write(src.join("TD").join("b.txt"), "b").unwrap();
        std::fs::write(dst.join("a.txt"), "garde").unwrap();

        let report = run(&[src.join("a.txt"), src.join("TD")], &dst, Mode::Move);
        assert_eq!(report.failed(), 0, "{report:?}");
        assert!(!src.join("a.txt").exists() && !src.join("TD").exists());
        assert_eq!(std::fs::read_to_string(dst.join("a.txt")).unwrap(), "garde");
        assert_eq!(std::fs::read_to_string(dst.join("a (2).txt")).unwrap(), "a");
        assert!(dst.join("TD").join("b.txt").exists());

        // Dans son propre dossier : rien à faire.
        let same = run(&[dst.join("TD")], &dst, Mode::Move);
        assert!(same.items[0].unchanged && dst.join("TD").exists());
        // Dans lui-même, ou vers une destination absente : refusé, rien ne bouge.
        let inside = run(&[dst.join("TD")], &dst.join("TD"), Mode::Move);
        assert!(inside.items[0].error.is_some());
        let inside_copy = run(&[dst.join("TD")], &dst.join("TD"), Mode::Copy);
        assert!(
            inside_copy.items[0].error.is_some(),
            "pas de copie récursive infinie"
        );
        let nowhere = run(&[dst.join("a.txt")], &base.join("absent"), Mode::Move);
        assert!(nowhere.items[0].error.is_some() && dst.join("a.txt").exists());
        let missing = run(&[src.join("fantome.txt")], &dst, Mode::Copy);
        assert!(missing.items[0].error.is_some());
    }

    #[test]
    fn annulation() {
        let base = temp("annulation");
        let (src, dst) = (base.join("src"), base.join("dst"));
        std::fs::create_dir_all(&src).unwrap();
        std::fs::create_dir_all(&dst).unwrap();
        // 8 Mo : plusieurs appels de progression pendant la copie.
        std::fs::write(src.join("gros.bin"), vec![7u8; 8 << 20]).unwrap();
        std::fs::write(src.join("petit.txt"), "p").unwrap();
        let cancel = AtomicBool::new(false);
        let report = transfer(
            &[src.join("gros.bin"), src.join("petit.txt")],
            &dst,
            Mode::Move,
            &cancel,
            &mut |p| {
                if p.done_bytes > 0 {
                    cancel.store(true, Ordering::SeqCst);
                }
            },
        );
        assert!(report.cancelled);
        // Même volume : le premier déplacement est un renommage, fini avant que
        // l'annulation soit vue ; le second élément n'est pas touché.
        assert_eq!(
            std::fs::metadata(dst.join("gros.bin")).unwrap().len(),
            8 << 20,
            "rien de tronqué"
        );
        assert!(!src.join("gros.bin").exists());
        assert!(src.join("petit.txt").exists() && !dst.join("petit.txt").exists());
        assert_eq!(report.items.len(), 1);
    }

    // Annulation par la progression de CopyFileExW (ailleurs : std::fs::copy, sans progression).
    #[cfg(windows)]
    #[test]
    fn annulation_d_une_copie() {
        let base = temp("annulation-copie");
        let (src, dst) = (base.join("src"), base.join("dst"));
        std::fs::create_dir_all(&src).unwrap();
        std::fs::create_dir_all(&dst).unwrap();
        std::fs::write(src.join("gros.bin"), vec![7u8; 16 << 20]).unwrap();
        let cancel = AtomicBool::new(false);
        let report = transfer(&[src.join("gros.bin")], &dst, Mode::Copy, &cancel, &mut |p| {
            if p.done_bytes > 0 {
                cancel.store(true, Ordering::SeqCst);
            }
        });
        assert!(report.cancelled);
        assert!(report.items[0].error.is_some());
        assert!(!dst.join("gros.bin").exists(), "le fichier commencé est retiré");
        assert_eq!(std::fs::metadata(src.join("gros.bin")).unwrap().len(), 16 << 20);
    }
}
