//! L'explorateur de fichiers (jalon 10) : lister un dossier, trier, renommer,
//! créer un dossier, envoyer à la Corbeille, lister les lecteurs et les
//! dossiers connus, et dire ce que l'index sait de chaque fichier.
//!
//! Rien ici ne dépend d'une interface : l'application Tauri s'en sert, un
//! autre programme le pourrait. Les appels à l'API Windows (lecteurs,
//! Corbeille, dossiers connus) sont dans `watch/win32.rs`, le seul fichier du
//! projet où le code `unsafe` est permis.
//!
//! **Jamais de suppression définitive.** [`recycle`] refuse tout ce qui ne
//! peut pas aller à la Corbeille (lecteur réseau ou amovible, chemin trop
//! long) au lieu de le supprimer, et demande à Windows de prévenir s'il
//! devait quand même le faire (élément trop gros pour la Corbeille).

use std::cmp::Ordering;
use std::collections::HashMap;
use std::fmt;
use std::io;
use std::path::{Component, Path, PathBuf};
use std::time::UNIX_EPOCH;

use crate::analysis::normalize::{fold_accents, lowercase};
use crate::extract::{FileKind, file_kind};
use crate::store::DiskIndex;
use crate::walk;

/// Fichier ou dossier.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum EntryKind {
    Dir,
    File,
}

/// Une entrée d'un dossier.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Entry {
    /// Le nom, tel que le disque l'écrit. Un nom qui n'est pas de l'Unicode
    /// valide (rare : UTF-16 mal formé) est montré avec des `�`, et
    /// `valid_name` vaut faux : on ne peut pas le retrouver depuis ce texte.
    pub name: String,
    pub valid_name: bool,
    pub path: PathBuf,
    pub kind: EntryKind,
    /// Taille en octets (0 pour un dossier).
    pub size: u64,
    /// Nanosecondes depuis 1970, 0 si inconnue.
    pub modified_ns: u64,
    /// Création sur ce disque, en nanosecondes depuis 1970, 0 si inconnue.
    /// Pour un fichier téléchargé, copié ou extrait, c'est le moment de son
    /// arrivée (la date de modification, elle, peut venir d'ailleurs).
    pub created_ns: u64,
    /// Attribut « caché » de Windows (ailleurs : le nom commence par `.`).
    pub hidden: bool,
    /// Attribut « système » de Windows (`pagefile.sys`, `$Recycle.Bin`).
    pub system: bool,
    /// Lien symbolique ou jonction : on peut le suivre, mais l'index ne le
    /// suit pas.
    pub link: bool,
}

impl Entry {
    /// L'extension en minuscules, vide pour un dossier.
    pub fn ext(&self) -> String {
        match self.kind {
            EntryKind::Dir => String::new(),
            EntryKind::File => self
                .path
                .extension()
                .map(|e| e.to_string_lossy().to_lowercase())
                .unwrap_or_default(),
        }
    }
}

/// Le contenu d'un dossier.
#[derive(Debug, Clone)]
pub struct Listing {
    pub dir: PathBuf,
    pub entries: Vec<Entry>,
    /// Entrées dont on n'a pas pu lire les informations (supprimées pendant
    /// la lecture, accès refusé).
    pub unreadable: usize,
}

const FILE_ATTRIBUTE_HIDDEN: u32 = 0x0002;
const FILE_ATTRIBUTE_SYSTEM: u32 = 0x0004;
const FILE_ATTRIBUTE_DIRECTORY: u32 = 0x0010;
const FILE_ATTRIBUTE_REPARSE_POINT: u32 = 0x0400;

/// Lit le dossier `dir`, dans l'ordre du disque (voir [`sort_entries`]).
///
/// Sous Windows, les informations de chaque entrée viennent de la lecture du
/// dossier elle-même (`FindNextFileW`) : aucun accès de plus par fichier,
/// d'où des dossiers de 10 000 fichiers lus en quelques dizaines de
/// millisecondes. Les liens ne sont pas suivis.
pub fn list_dir(dir: &Path) -> io::Result<Listing> {
    let mut entries = Vec::new();
    let mut unreadable = 0;
    for item in std::fs::read_dir(dir)? {
        let Ok(item) = item else {
            unreadable += 1;
            continue;
        };
        let Ok(meta) = item.metadata() else {
            unreadable += 1;
            continue;
        };
        let os_name = item.file_name();
        let name = os_name.to_string_lossy().into_owned();
        let valid_name = os_name.to_str().is_some();
        let (kind, hidden, system, link) = describe(&meta, &name);
        entries.push(Entry {
            name,
            valid_name,
            path: item.path(),
            kind,
            size: if kind == EntryKind::File { meta.len() } else { 0 },
            modified_ns: nanos(meta.modified()),
            created_ns: nanos(meta.created()),
            hidden,
            system,
            link,
        });
    }
    Ok(Listing {
        dir: dir.to_path_buf(),
        entries,
        unreadable,
    })
}

/// Les informations d'une seule entrée (après un renommage, une création).
pub fn entry(path: &Path) -> io::Result<Entry> {
    let meta = std::fs::symlink_metadata(path)?;
    let os_name = path.file_name().unwrap_or(path.as_os_str());
    let name = os_name.to_string_lossy().into_owned();
    let (kind, hidden, system, link) = describe(&meta, &name);
    Ok(Entry {
        valid_name: os_name.to_str().is_some(),
        name,
        path: path.to_path_buf(),
        kind,
        size: if kind == EntryKind::File { meta.len() } else { 0 },
        modified_ns: nanos(meta.modified()),
        created_ns: nanos(meta.created()),
        hidden,
        system,
        link,
    })
}

fn nanos(time: io::Result<std::time::SystemTime>) -> u64 {
    time.ok()
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .map_or(0, |d| u64::try_from(d.as_nanos()).unwrap_or(u64::MAX))
}

/// (genre, caché, système, lien) d'après les métadonnées non suivies.
#[cfg(windows)]
fn describe(meta: &std::fs::Metadata, _name: &str) -> (EntryKind, bool, bool, bool) {
    use std::os::windows::fs::MetadataExt;
    let attributes = meta.file_attributes();
    // Un lien vers un dossier n'est pas `is_dir()` pour la bibliothèque
    // standard, mais il porte l'attribut « dossier » : on peut y entrer.
    let kind = if attributes & FILE_ATTRIBUTE_DIRECTORY != 0 {
        EntryKind::Dir
    } else {
        EntryKind::File
    };
    (
        kind,
        attributes & FILE_ATTRIBUTE_HIDDEN != 0,
        attributes & FILE_ATTRIBUTE_SYSTEM != 0,
        attributes & FILE_ATTRIBUTE_REPARSE_POINT != 0 && meta.file_type().is_symlink(),
    )
}

#[cfg(not(windows))]
fn describe(meta: &std::fs::Metadata, name: &str) -> (EntryKind, bool, bool, bool) {
    let _ = (
        FILE_ATTRIBUTE_HIDDEN,
        FILE_ATTRIBUTE_SYSTEM,
        FILE_ATTRIBUTE_DIRECTORY,
        FILE_ATTRIBUTE_REPARSE_POINT,
    );
    let link = meta.file_type().is_symlink();
    let is_dir = meta.is_dir() || (link && std::fs::metadata(name).is_ok_and(|m| m.is_dir()));
    let kind = if is_dir { EntryKind::Dir } else { EntryKind::File };
    (kind, name.starts_with('.'), false, link)
}

// ---------------------------------------------------------------------------
// Tri
// ---------------------------------------------------------------------------

/// Colonne de tri.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum SortKey {
    #[default]
    Name,
    Modified,
    Size,
    /// Par extension, puis par nom.
    Kind,
}

/// Trie les dossiers d'abord (dans les deux sens, comme l'Explorateur), puis
/// selon `key`. À valeur égale, par nom ; les noms sont comparés par
/// [`natural_cmp`].
pub fn sort_entries(entries: &mut Vec<Entry>, key: SortKey, descending: bool) {
    // Clé de nom calculée une fois par entrée, pas à chaque comparaison.
    let mut keyed: Vec<(NameKey, Entry)> = entries.drain(..).map(|e| (NameKey::new(&e.name), e)).collect();
    keyed.sort_by(|(ka, a), (kb, b)| {
        let dirs_first = (a.kind != EntryKind::Dir).cmp(&(b.kind != EntryKind::Dir));
        let by_name = || ka.cmp(kb);
        let order = match key {
            SortKey::Name => by_name(),
            SortKey::Modified => a.modified_ns.cmp(&b.modified_ns).then_with(by_name),
            SortKey::Size => a.size.cmp(&b.size).then_with(by_name),
            SortKey::Kind => natural_cmp(&a.ext(), &b.ext()).then_with(by_name),
        };
        dirs_first.then(if descending { order.reverse() } else { order })
    });
    entries.extend(keyed.into_iter().map(|(_, e)| e));
}

/// Un nom prêt à être comparé : minuscules sans accents, plus le nom
/// d'origine pour départager.
struct NameKey {
    folded: String,
    original: String,
}

impl NameKey {
    fn new(name: &str) -> NameKey {
        NameKey {
            folded: fold_accents(&lowercase(name)),
            original: name.to_string(),
        }
    }

    fn cmp(&self, other: &NameKey) -> Ordering {
        natural_folded(&self.folded, &other.folded).then_with(|| self.original.cmp(&other.original))
    }
}

/// Compare deux noms comme l'Explorateur de Windows : sans tenir compte de
/// la casse ni des accents, et les nombres par leur valeur (`cours 2` avant
/// `cours 10`). Écrit de zéro, comme le reste du moteur.
pub fn natural_cmp(a: &str, b: &str) -> Ordering {
    NameKey::new(a).cmp(&NameKey::new(b))
}

/// Comparaison naturelle de deux noms déjà en minuscules sans accents.
fn natural_folded(a: &str, b: &str) -> Ordering {
    let (a, b) = (a.as_bytes(), b.as_bytes());
    let (mut i, mut j) = (0, 0);
    while i < a.len() && j < b.len() {
        if a[i].is_ascii_digit() && b[j].is_ascii_digit() {
            let (ea, eb) = (digits_end(a, i), digits_end(b, j));
            let order = compare_numbers(&a[i..ea], &b[j..eb]);
            if order != Ordering::Equal {
                return order;
            }
            i = ea;
            j = eb;
        } else {
            // Octet par octet : l'UTF-8 garde l'ordre des caractères.
            match a[i].cmp(&b[j]) {
                Ordering::Equal => {
                    i += 1;
                    j += 1;
                }
                order => return order,
            }
        }
    }
    (a.len() - i).cmp(&(b.len() - j))
}

fn digits_end(s: &[u8], start: usize) -> usize {
    start + s[start..].iter().take_while(|c| c.is_ascii_digit()).count()
}

/// Deux suites de chiffres, par leur valeur, sans limite de longueur (pas de
/// conversion en entier : `2024123199999999999999` ne déborde pas). À valeur
/// égale, `7` avant `007`.
fn compare_numbers(a: &[u8], b: &[u8]) -> Ordering {
    let strip = |s: &[u8]| -> usize {
        s.iter()
            .take_while(|&&c| c == b'0')
            .count()
            .min(s.len().saturating_sub(1))
    };
    let (za, zb) = (strip(a), strip(b));
    let (va, vb) = (&a[za..], &b[zb..]);
    va.len()
        .cmp(&vb.len())
        .then_with(|| va.cmp(vb))
        .then_with(|| za.cmp(&zb))
}

// ---------------------------------------------------------------------------
// Chemins
// ---------------------------------------------------------------------------

/// Les étapes d'un chemin, pour le fil d'Ariane : `C:\Cours\Maths` →
/// `[("C:", C:\), ("Cours", C:\Cours), ("Maths", C:\Cours\Maths)]`.
pub fn crumbs(path: &Path) -> Vec<(String, PathBuf)> {
    let mut out: Vec<(String, PathBuf)> = Vec::new();
    let mut current = PathBuf::new();
    for component in path.components() {
        match component {
            Component::Prefix(prefix) => {
                current.push(prefix.as_os_str());
                out.push((prefix.as_os_str().to_string_lossy().into_owned(), PathBuf::new()));
            }
            Component::RootDir => {
                current.push(component.as_os_str());
                if let Some(last) = out.last_mut() {
                    last.1 = current.clone();
                } else {
                    out.push((
                        component.as_os_str().to_string_lossy().into_owned(),
                        current.clone(),
                    ));
                }
            }
            Component::Normal(name) => {
                current.push(name);
                out.push((name.to_string_lossy().into_owned(), current.clone()));
            }
            Component::CurDir | Component::ParentDir => {}
        }
    }
    // Un préfixe sans racine (`C:` seul) désigne le dossier courant du
    // lecteur : on l'ancre à sa racine.
    for (_, path) in &mut out {
        if path.as_os_str().is_empty() {
            *path = current.clone();
        }
    }
    out
}

// ---------------------------------------------------------------------------
// Opérations sur les fichiers
// ---------------------------------------------------------------------------

/// Pourquoi une opération n'a pas été faite.
#[derive(Debug)]
pub enum OpError {
    /// Nom refusé par Windows (la raison, en français).
    InvalidName(String),
    /// Un fichier ou dossier porte déjà ce nom : on n'écrase jamais.
    Exists(PathBuf),
    NotFound(PathBuf),
    /// La Corbeille ne peut pas prendre cet élément : on ne le supprime pas.
    NoRecycleBin(String),
    /// L'utilisateur a refusé la suppression définitive proposée par Windows.
    Aborted,
    /// Code d'erreur de `SHFileOperationW`.
    RecycleFailed(i32),
    Io(io::Error),
}

impl fmt::Display for OpError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            OpError::InvalidName(why) => write!(f, "nom refusé : {why}"),
            OpError::Exists(path) => write!(
                f,
                "« {} » existe déjà",
                path.file_name().unwrap_or(path.as_os_str()).to_string_lossy()
            ),
            OpError::NotFound(path) => write!(f, "introuvable : {}", path.display()),
            OpError::NoRecycleBin(why) => {
                write!(f, "pas de Corbeille possible : {why} (rien n'a été supprimé)")
            }
            OpError::Aborted => write!(f, "annulé : rien n'a été supprimé"),
            OpError::RecycleFailed(code) => write!(f, "la Corbeille a refusé (code {code:#x})"),
            OpError::Io(e) => write!(f, "{e}"),
        }
    }
}

impl std::error::Error for OpError {}

impl From<io::Error> for OpError {
    fn from(e: io::Error) -> Self {
        OpError::Io(e)
    }
}

/// Noms réservés par Windows, avec ou sans extension (`nul.txt` aussi).
const RESERVED: &[&str] = &[
    "CON", "PRN", "AUX", "NUL", "COM1", "COM2", "COM3", "COM4", "COM5", "COM6", "COM7", "COM8", "COM9",
    "LPT1", "LPT2", "LPT3", "LPT4", "LPT5", "LPT6", "LPT7", "LPT8", "LPT9",
];

/// Un nom de fichier ou de dossier que Windows accepte, et qui ne désigne
/// pas un autre dossier (`..`, `a\b`).
pub fn validate_name(name: &str) -> Result<(), OpError> {
    let invalid = |why: &str| Err(OpError::InvalidName(why.to_string()));
    if name.trim().is_empty() {
        return invalid("le nom est vide");
    }
    if let Some(c) = name
        .chars()
        .find(|&c| matches!(c, '<' | '>' | ':' | '"' | '/' | '\\' | '|' | '?' | '*') || (c as u32) < 0x20)
    {
        return if (c as u32) < 0x20 {
            invalid("caractère de contrôle")
        } else {
            Err(OpError::InvalidName(format!("le caractère « {c} » est interdit")))
        };
    }
    if name.ends_with('.') || name.ends_with(' ') {
        return invalid("un nom ne peut pas finir par un point ou une espace");
    }
    let stem = name
        .split('.')
        .next()
        .unwrap_or(name)
        .trim_end()
        .to_ascii_uppercase();
    if RESERVED.contains(&stem.as_str()) {
        return Err(OpError::InvalidName(format!(
            "« {stem} » est un nom réservé par Windows"
        )));
    }
    if name.encode_utf16().count() > 255 {
        return invalid("plus de 255 caractères");
    }
    Ok(())
}

fn exists(path: &Path) -> bool {
    std::fs::symlink_metadata(path).is_ok()
}

/// Renomme `path` en `new_name`, dans le même dossier. Refuse d'écraser :
/// `std::fs::rename` remplacerait un fichier existant sans rien dire. Un
/// changement de casse seule (`cours.pdf` → `Cours.pdf`) est permis.
///
/// Sous Windows (jalon 11), le renommage lui-même refuse de remplacer
/// (`MoveFileExW` sans `MOVEFILE_REPLACE_EXISTING`) : un fichier créé par un
/// autre programme entre la vérification et le renommage n'est pas écrasé.
pub fn rename(path: &Path, new_name: &str) -> Result<PathBuf, OpError> {
    validate_name(new_name)?;
    let (Some(parent), Some(old_name)) = (path.parent(), path.file_name()) else {
        return Err(OpError::InvalidName("on ne renomme pas un lecteur".into()));
    };
    if !exists(path) {
        return Err(OpError::NotFound(path.to_path_buf()));
    }
    let target = parent.join(new_name);
    if old_name == new_name {
        return Ok(target);
    }
    let same_file = old_name.to_string_lossy().to_lowercase() == new_name.to_lowercase();
    if !same_file && exists(&target) {
        return Err(OpError::Exists(target));
    }
    move_no_replace(path, &target).map_err(|e| already_exists(e, &target))?;
    Ok(target)
}

/// Déplace sans jamais remplacer, sur le même volume.
#[cfg(windows)]
pub(crate) fn move_no_replace(from: &Path, to: &Path) -> io::Result<()> {
    crate::watch::win32::move_no_replace(from, to)
}

#[cfg(not(windows))]
pub(crate) fn move_no_replace(from: &Path, to: &Path) -> io::Result<()> {
    if exists(to) {
        return Err(io::Error::from(io::ErrorKind::AlreadyExists));
    }
    std::fs::rename(from, to)
}

/// Une erreur « existe déjà » du système devient [`OpError::Exists`].
fn already_exists(e: io::Error, target: &Path) -> OpError {
    if e.kind() == io::ErrorKind::AlreadyExists {
        OpError::Exists(target.to_path_buf())
    } else {
        OpError::Io(e)
    }
}

/// Crée le dossier `parent\name`. Échoue s'il existe déjà (la création est
/// atomique : rien à vérifier avant).
pub fn create_dir(parent: &Path, name: &str) -> Result<PathBuf, OpError> {
    validate_name(name)?;
    let target = parent.join(name);
    match std::fs::create_dir(&target) {
        Ok(()) => Ok(target),
        Err(e) if e.kind() == io::ErrorKind::AlreadyExists => Err(OpError::Exists(target)),
        Err(e) => Err(e.into()),
    }
}

/// Un nom libre dans `parent` pour y copier `name` : `name`, sinon
/// `rapport (2).pdf`, `rapport (3).pdf`… (le numéro avant l'extension d'un
/// fichier ; un dossier garde son nom entier).
pub fn unique_child(parent: &Path, name: &str, is_dir: bool) -> String {
    if !exists(&parent.join(name)) {
        return name.to_string();
    }
    let (stem, ext) = match name.rfind('.') {
        Some(i) if !is_dir && i > 0 => (&name[..i], &name[i..]),
        _ => (name, ""),
    };
    (2..)
        .map(|n| format!("{stem} ({n}){ext}"))
        .find(|candidate| !exists(&parent.join(candidate)))
        .expect("un nom libre finit par exister")
}

/// Un nom libre dans `parent` : `base`, sinon `base (2)`, `base (3)`…
pub fn unique_name(parent: &Path, base: &str) -> String {
    if !exists(&parent.join(base)) {
        return base.to_string();
    }
    (2..)
        .map(|n| format!("{base} ({n})"))
        .find(|name| !exists(&parent.join(name)))
        .expect("un nom libre finit par exister")
}

/// Envoie `paths` à la Corbeille. Tout est vérifié avant : si un seul
/// élément ne peut pas y aller, **rien** n'est fait.
///
/// Refusés : chemin relatif ou verbatim (`\\?\`), racine de lecteur, chemin
/// de 260 caractères ou plus (`SHFileOperationW` ne les gère pas), joker
/// (`*`, `?` : l'API les développerait), lecteur qui n'est pas un disque fixe
/// (réseau, clé USB : souvent sans Corbeille, Windows supprimerait pour de
/// bon).
pub fn recycle(paths: &[PathBuf]) -> Result<(), OpError> {
    for path in paths {
        check_recyclable(path)?;
    }
    recycle_checked(paths)
}

fn check_recyclable(path: &Path) -> Result<(), OpError> {
    let refuse = |why: &str| Err(OpError::NoRecycleBin(format!("{why} ({})", path.display())));
    if !path.is_absolute() {
        return refuse("chemin relatif");
    }
    let text = path.as_os_str().to_string_lossy();
    if text.starts_with(r"\\?\") || text.starts_with(r"\\.\") {
        return refuse("chemin verbatim");
    }
    if text.contains(['*', '?']) {
        return refuse("caractère joker");
    }
    if path.parent().is_none() || path.file_name().is_none() {
        return refuse("racine de lecteur");
    }
    if path.as_os_str().len() >= 260 {
        return refuse("chemin de 260 caractères ou plus");
    }
    if !exists(path) {
        return Err(OpError::NotFound(path.to_path_buf()));
    }
    if !on_fixed_drive(path) {
        return refuse("lecteur réseau ou amovible");
    }
    Ok(())
}

#[cfg(windows)]
fn on_fixed_drive(path: &Path) -> bool {
    use crate::watch::win32;
    let Some(Component::Prefix(prefix)) = path.components().next() else {
        return false;
    };
    if !matches!(prefix.kind(), std::path::Prefix::Disk(_)) {
        return false;
    }
    let root = PathBuf::from(format!("{}\\", prefix.as_os_str().to_string_lossy()));
    win32::drive_type(&root) == win32::DRIVE_FIXED
}

#[cfg(not(windows))]
fn on_fixed_drive(_path: &Path) -> bool {
    false
}

#[cfg(windows)]
fn recycle_checked(paths: &[PathBuf]) -> Result<(), OpError> {
    use crate::watch::win32::{self, RecycleOutcome};
    let refs: Vec<&Path> = paths.iter().map(PathBuf::as_path).collect();
    match win32::recycle(&refs) {
        RecycleOutcome::Done => Ok(()),
        RecycleOutcome::Aborted => Err(OpError::Aborted),
        RecycleOutcome::Failed(code) => Err(OpError::RecycleFailed(code)),
    }
}

#[cfg(not(windows))]
fn recycle_checked(_paths: &[PathBuf]) -> Result<(), OpError> {
    Err(OpError::NoRecycleBin(
        "Corbeille gérée sous Windows seulement".into(),
    ))
}

// ---------------------------------------------------------------------------
// Lecteurs et dossiers connus
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DriveKind {
    Fixed,
    Removable,
    Network,
    CdRom,
    RamDisk,
    Unknown,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Drive {
    /// `C:\`
    pub root: PathBuf,
    pub kind: DriveKind,
    pub label: Option<String>,
    /// Place libre et totale, en octets ; pas demandée aux lecteurs réseau
    /// et CD (lents à répondre, voire bloquants).
    pub free: Option<u64>,
    pub total: Option<u64>,
}

/// Les lecteurs présents.
#[cfg(windows)]
pub fn drives() -> Vec<Drive> {
    use crate::watch::win32;
    win32::logical_drives()
        .into_iter()
        .map(|letter| {
            let root = PathBuf::from(format!("{letter}:\\"));
            let kind = match win32::drive_type(&root) {
                win32::DRIVE_FIXED => DriveKind::Fixed,
                win32::DRIVE_REMOVABLE => DriveKind::Removable,
                win32::DRIVE_REMOTE => DriveKind::Network,
                win32::DRIVE_CDROM => DriveKind::CdRom,
                win32::DRIVE_RAMDISK => DriveKind::RamDisk,
                _ => DriveKind::Unknown,
            };
            let local = matches!(kind, DriveKind::Fixed | DriveKind::Removable | DriveKind::RamDisk);
            let space = local.then(|| win32::disk_space(&root)).flatten();
            Drive {
                label: local.then(|| win32::volume_label(&root)).flatten(),
                free: space.map(|s| s.0),
                total: space.map(|s| s.1),
                root,
                kind,
            }
        })
        .collect()
}

#[cfg(not(windows))]
pub fn drives() -> Vec<Drive> {
    vec![Drive {
        root: PathBuf::from("/"),
        kind: DriveKind::Fixed,
        label: None,
        free: None,
        total: None,
    }]
}

/// Un dossier connu de l'utilisateur.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PlaceKind {
    Home,
    Desktop,
    Documents,
    Downloads,
    Pictures,
    Music,
    Videos,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Place {
    pub kind: PlaceKind,
    pub path: PathBuf,
}

/// Le dossier personnel, le Bureau, les Documents… ceux qui existent, là où
/// le système les a mis (redirections OneDrive comprises).
#[cfg(windows)]
pub fn places() -> Vec<Place> {
    use crate::watch::win32;
    [
        (PlaceKind::Home, &win32::FOLDERID_PROFILE),
        (PlaceKind::Desktop, &win32::FOLDERID_DESKTOP),
        (PlaceKind::Documents, &win32::FOLDERID_DOCUMENTS),
        (PlaceKind::Downloads, &win32::FOLDERID_DOWNLOADS),
        (PlaceKind::Pictures, &win32::FOLDERID_PICTURES),
        (PlaceKind::Music, &win32::FOLDERID_MUSIC),
        (PlaceKind::Videos, &win32::FOLDERID_VIDEOS),
    ]
    .into_iter()
    .filter_map(|(kind, id)| {
        let path = win32::known_folder(id)?;
        path.is_dir().then_some(Place { kind, path })
    })
    .collect()
}

#[cfg(not(windows))]
pub fn places() -> Vec<Place> {
    std::env::var_os("HOME")
        .map(PathBuf::from)
        .filter(|p| p.is_dir())
        .map(|path| Place {
            kind: PlaceKind::Home,
            path,
        })
        .into_iter()
        .collect()
}

// ---------------------------------------------------------------------------
// Ce que l'index sait d'un dossier
// ---------------------------------------------------------------------------

/// L'état d'une entrée vis-à-vis de l'index.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum IndexState {
    /// Hors du dossier indexé.
    Outside,
    /// Dans le dossier indexé, mais exclu (`node_modules`, motif des réglages).
    Excluded,
    /// Format non lu (ou image sans OCR).
    Unsupported,
    /// Lisible, pas encore dans l'index (indexation en cours, ou trop récent).
    Pending,
    /// Dans l'index : cherchable.
    Indexed,
    /// Lecture tentée, échouée (la raison).
    Failed(String),
    /// Un dossier à l'intérieur du dossier indexé.
    Inside,
}

/// Ce que l'index sait des fichiers **d'un** dossier : calculé une fois par
/// listing (un passage sur les documents de l'index), puis interrogé entrée
/// par entrée.
pub struct Coverage {
    /// Le dossier est dans le dossier indexé.
    inside: bool,
    /// Le dossier lui-même, ou un de ses parents, est exclu.
    excluded: bool,
    ocr: bool,
    excludes: Vec<String>,
    /// Noms (en minuscules) des documents indexés de ce dossier.
    indexed: std::collections::HashSet<String>,
    failed: HashMap<String, String>,
}

impl Coverage {
    /// `dir` doit avoir la casse du disque (voir [`walk::disk_case`]), comme
    /// les chemins de l'index. `excludes` : les motifs de l'indexation
    /// (ceux par défaut compris).
    pub fn new(index: Option<&DiskIndex>, dir: &Path, excludes: &[String]) -> Coverage {
        let mut coverage = Coverage {
            inside: false,
            excluded: false,
            ocr: false,
            excludes: excludes.to_vec(),
            indexed: Default::default(),
            failed: HashMap::new(),
        };
        let Some(index) = index else { return coverage };
        // Jalon 18 : le dossier indexé qui contient `dir`, s'il y en a un.
        let Some(root) = index.root_of(dir) else {
            return coverage;
        };
        coverage.inside = true;
        coverage.ocr = index.ocr();
        let relative: Vec<String> = dir
            .components()
            .skip(root.components().count())
            .map(|c| c.as_os_str().to_string_lossy().into_owned())
            .collect();
        coverage.excluded = relative.iter().any(|name| walk::is_excluded(name, excludes));
        if coverage.excluded {
            return coverage;
        }
        let key = |path: &Path| path.file_name().map(|n| n.to_string_lossy().to_lowercase());
        // Comparaison exacte du parent : rapide, et juste puisque les deux
        // chemins ont la casse du disque.
        for doc in index.docs() {
            if doc.path.parent() == Some(dir)
                && let Some(name) = key(&doc.path)
            {
                coverage.indexed.insert(name);
            }
        }
        for failure in index.failures() {
            if failure.path.parent() == Some(dir)
                && let Some(name) = key(&failure.path)
            {
                coverage.failed.insert(name, failure.reason.clone());
            }
        }
        coverage
    }

    /// Le dossier affiché est-il dans le dossier indexé (et pas exclu) ?
    pub fn searchable(&self) -> bool {
        self.inside && !self.excluded
    }

    pub fn state(&self, entry: &Entry) -> IndexState {
        if !self.inside {
            return IndexState::Outside;
        }
        if self.excluded || walk::is_excluded(&entry.name, &self.excludes) {
            return IndexState::Excluded;
        }
        if entry.kind == EntryKind::Dir {
            return if entry.link {
                // L'indexation ne suit pas les liens.
                IndexState::Excluded
            } else {
                IndexState::Inside
            };
        }
        let name = entry.name.to_lowercase();
        if self.indexed.contains(&name) {
            return IndexState::Indexed;
        }
        if let Some(reason) = self.failed.get(&name) {
            return IndexState::Failed(reason.clone());
        }
        match file_kind(&entry.path) {
            None => IndexState::Unsupported,
            Some(FileKind::Image) if !self.ocr => IndexState::Unsupported,
            Some(_) if entry.link => IndexState::Excluded,
            Some(_) => IndexState::Pending,
        }
    }
}

// ---------------------------------------------------------------------------
// Jalon 14 : le résumé d'un dossier, pour les cartes de l'accueil.
// ---------------------------------------------------------------------------

/// Ce qu'une carte de l'accueil montre d'un dossier.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FolderSummary {
    /// Fichiers trouvés (sous-dossiers compris).
    pub files: usize,
    /// Le parcours s'est arrêté avant la fin (budget atteint) : `files` est
    /// un minimum.
    pub truncated: bool,
    /// Les fichiers les plus récemment modifiés, du plus récent au plus ancien.
    pub recent: Vec<Entry>,
}

/// Parcourt `dir` en largeur, sans dépasser `budget` entrées lues : un
/// dossier épinglé peut être `C:\`. Les dossiers cachés, système, les liens
/// et les exclusions habituelles (`.git`, `node_modules`…) sont sautés ;
/// les fichiers cachés ne comptent pas.
pub fn summarize(dir: &Path, recent: usize, budget: usize) -> io::Result<FolderSummary> {
    let excludes: Vec<String> = walk::DEFAULT_EXCLUDES.iter().map(|s| s.to_string()).collect();
    let mut queue = std::collections::VecDeque::from([dir.to_path_buf()]);
    let mut seen = 0usize;
    let mut files = 0usize;
    let mut newest: Vec<Entry> = Vec::new();
    let mut first = true;
    while let Some(current) = queue.pop_front() {
        let listing = match list_dir(&current) {
            Ok(listing) => listing,
            // Le dossier demandé lui-même est illisible : c'est une erreur ;
            // un sous-dossier illisible est seulement sauté.
            Err(e) if first => return Err(e),
            Err(_) => continue,
        };
        first = false;
        for entry in listing.entries {
            seen += 1;
            if seen > budget {
                newest.sort_by_key(|e| std::cmp::Reverse(e.modified_ns));
                return Ok(FolderSummary {
                    files,
                    truncated: true,
                    recent: newest,
                });
            }
            if entry.hidden || entry.system {
                continue;
            }
            match entry.kind {
                EntryKind::Dir => {
                    if !entry.link && !walk::is_excluded(&entry.name, &excludes) {
                        queue.push_back(entry.path);
                    }
                }
                EntryKind::File => {
                    if walk::is_excluded(&entry.name, &excludes) {
                        continue;
                    }
                    files += 1;
                    // Garder les `recent` plus récents, sans tout trier.
                    if newest.len() < recent {
                        newest.push(entry);
                    } else if let Some((i, oldest)) =
                        newest.iter().enumerate().min_by_key(|(_, e)| e.modified_ns)
                        && entry.modified_ns > oldest.modified_ns
                    {
                        newest[i] = entry;
                    }
                }
            }
        }
    }
    newest.sort_by_key(|e| std::cmp::Reverse(e.modified_ns));
    Ok(FolderSummary {
        files,
        truncated: false,
        recent: newest,
    })
}

#[cfg(test)]
mod summary_tests {
    use super::*;

    #[test]
    fn resume_borne_et_recents() {
        let dir = std::env::temp_dir().join("indexfiles-summary");
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("TD/ex")).unwrap();
        std::fs::create_dir_all(dir.join("node_modules")).unwrap();
        std::fs::write(dir.join("node_modules/ignore.js"), "x").unwrap();
        for (i, name) in ["a.pdf", "TD/b.pdf", "TD/ex/c.md", "d.txt"].iter().enumerate() {
            let path = dir.join(name);
            std::fs::write(&path, "x").unwrap();
            let when = std::time::SystemTime::UNIX_EPOCH
                + std::time::Duration::from_secs(1_700_000_000 + i as u64 * 60);
            std::fs::File::options()
                .write(true)
                .open(&path)
                .unwrap()
                .set_modified(when)
                .unwrap();
        }
        let s = summarize(&dir, 2, 1000).unwrap();
        assert_eq!(s.files, 4, "node_modules sauté");
        assert!(!s.truncated);
        let names: Vec<&str> = s.recent.iter().map(|e| e.name.as_str()).collect();
        assert_eq!(names, ["d.txt", "c.md"]);
        // Budget minuscule : on s'arrête, en le disant.
        let s = summarize(&dir, 2, 3).unwrap();
        assert!(s.truncated);
        assert!(summarize(&dir.join("absent"), 2, 10).is_err());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp(name: &str) -> PathBuf {
        let dir = std::env::temp_dir()
            .join("indexfiles-core-tests")
            .join("browse")
            .join(name);
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn names(entries: &[Entry]) -> Vec<&str> {
        entries.iter().map(|e| e.name.as_str()).collect()
    }

    #[test]
    fn tri_naturel() {
        let mut names = vec![
            "cours 10.pdf",
            "Cours 2.pdf",
            "cours 1.pdf",
            "école",
            "Ecole",
            "zèbre",
            "abc",
            "TD007",
            "TD7",
            "TD08",
            "a",
            "",
            "9999999999999999999999 grand",
            "10 petit",
        ];
        names.sort_by(|a, b| natural_cmp(a, b));
        assert_eq!(
            names,
            vec![
                "",
                "10 petit",
                "9999999999999999999999 grand",
                "a",
                "abc",
                "cours 1.pdf",
                "Cours 2.pdf",
                "cours 10.pdf",
                // Même nom une fois plié : départagés par le nom d'origine.
                "Ecole",
                "école",
                "TD7",
                "TD007",
                "TD08",
                "zèbre",
            ]
        );
        assert_eq!(natural_cmp("x", "x"), Ordering::Equal);
    }

    fn sample(name: &str, kind: EntryKind, size: u64, modified_ns: u64) -> Entry {
        Entry {
            name: name.into(),
            valid_name: true,
            path: PathBuf::from(name),
            kind,
            size,
            modified_ns,
            created_ns: modified_ns,
            hidden: false,
            system: false,
            link: false,
        }
    }

    #[test]
    fn tri_par_colonne_dossiers_d_abord() {
        let entries = vec![
            sample("b.txt", EntryKind::File, 30, 1),
            sample("a.pdf", EntryKind::File, 10, 3),
            sample("Zeta", EntryKind::Dir, 0, 2),
            sample("c.pdf", EntryKind::File, 20, 2),
            sample("alpha", EntryKind::Dir, 0, 1),
        ];
        let sorted = |key, descending| {
            let mut e = entries.clone();
            sort_entries(&mut e, key, descending);
            names(&e).into_iter().map(String::from).collect::<Vec<_>>()
        };
        assert_eq!(
            sorted(SortKey::Name, false),
            ["alpha", "Zeta", "a.pdf", "b.txt", "c.pdf"]
        );
        assert_eq!(
            sorted(SortKey::Name, true),
            ["Zeta", "alpha", "c.pdf", "b.txt", "a.pdf"]
        );
        assert_eq!(
            sorted(SortKey::Size, false),
            ["alpha", "Zeta", "a.pdf", "c.pdf", "b.txt"]
        );
        assert_eq!(
            sorted(SortKey::Modified, true),
            ["Zeta", "alpha", "a.pdf", "c.pdf", "b.txt"]
        );
        assert_eq!(
            sorted(SortKey::Kind, false),
            ["alpha", "Zeta", "a.pdf", "c.pdf", "b.txt"]
        );
    }

    #[test]
    fn noms_refuses() {
        for bad in [
            "",
            "   ",
            "a/b",
            r"a\b",
            "a:b",
            "a*",
            "a?",
            "<a>",
            "a|b",
            "\"a\"",
            "fin.",
            "fin ",
            ".",
            "..",
            "CON",
            "nul.txt",
            "Com1",
            "lpt9.tar.gz",
            "a\u{1}b",
        ] {
            assert!(validate_name(bad).is_err(), "« {bad} » aurait dû être refusé");
        }
        assert!(validate_name(&"x".repeat(256)).is_err());
        for good in [
            "cours.pdf",
            ".gitignore",
            "CONSOLE.txt",
            "com10",
            "Été 2024 (copie)",
            " a",
            &"x".repeat(255),
        ] {
            assert!(validate_name(good).is_ok(), "« {good} » aurait dû être accepté");
        }
    }

    #[test]
    fn lister_un_dossier() {
        let dir = temp("lister");
        std::fs::write(dir.join("notes.txt"), "abc").unwrap();
        std::fs::create_dir(dir.join("TD")).unwrap();
        let listing = list_dir(&dir).unwrap();
        assert_eq!(listing.unreadable, 0);
        let mut entries = listing.entries;
        sort_entries(&mut entries, SortKey::Name, false);
        assert_eq!(names(&entries), ["TD", "notes.txt"]);
        assert_eq!(entries[0].kind, EntryKind::Dir);
        assert_eq!((entries[1].kind, entries[1].size), (EntryKind::File, 3));
        assert!(entries[1].modified_ns > 0);
        assert!(entries[1].created_ns > 0);
        assert_eq!(entries[1].ext(), "txt");
        assert!(!entries[1].hidden && !entries[1].link && entries[1].valid_name);
        assert_eq!(entry(&dir.join("notes.txt")).unwrap(), entries[1]);
        assert!(list_dir(&dir.join("absent")).is_err());
    }

    #[cfg(windows)]
    #[test]
    fn fichier_cache() {
        use std::os::windows::fs::OpenOptionsExt;
        let dir = temp("cache");
        std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .attributes(FILE_ATTRIBUTE_HIDDEN)
            .open(dir.join("secret.txt"))
            .unwrap();
        let listing = list_dir(&dir).unwrap();
        assert!(listing.entries[0].hidden);
        // Pour que le ménage du prochain lancement fonctionne.
        let _ = std::process::Command::new("attrib")
            .arg("-h")
            .arg(dir.join("secret.txt"))
            .status();
    }

    #[test]
    fn renommer_sans_jamais_ecraser() {
        let dir = temp("renommer");
        std::fs::write(dir.join("a.txt"), "a").unwrap();
        std::fs::write(dir.join("b.txt"), "b").unwrap();
        // Écraser b.txt : refusé, et b.txt intact.
        assert!(matches!(
            rename(&dir.join("a.txt"), "b.txt"),
            Err(OpError::Exists(_))
        ));
        assert_eq!(std::fs::read_to_string(dir.join("b.txt")).unwrap(), "b");
        // Nom invalide, fichier absent.
        assert!(matches!(
            rename(&dir.join("a.txt"), "x/y"),
            Err(OpError::InvalidName(_))
        ));
        assert!(matches!(
            rename(&dir.join("absent.txt"), "z.txt"),
            Err(OpError::NotFound(_))
        ));
        // Renommage simple, puis changement de casse seule.
        let c = rename(&dir.join("a.txt"), "c.txt").unwrap();
        assert_eq!(c, dir.join("c.txt"));
        assert!(!dir.join("a.txt").exists());
        let upper = rename(&c, "C.txt").unwrap();
        let listed = list_dir(&dir).unwrap();
        assert!(
            listed.entries.iter().any(|e| e.name == "C.txt"),
            "casse changée sur le disque"
        );
        assert_eq!(std::fs::read_to_string(upper).unwrap(), "a");
        // Même nom : rien à faire.
        assert!(rename(&dir.join("b.txt"), "b.txt").is_ok());
        // Un dossier se renomme aussi.
        std::fs::create_dir(dir.join("TD")).unwrap();
        assert!(rename(&dir.join("TD"), "TP").unwrap().is_dir());
    }

    #[test]
    fn nouveau_dossier_et_nom_libre() {
        let dir = temp("nouveau");
        assert_eq!(unique_name(&dir, "Nouveau dossier"), "Nouveau dossier");
        let first = create_dir(&dir, "Nouveau dossier").unwrap();
        assert!(first.is_dir());
        assert!(matches!(
            create_dir(&dir, "Nouveau dossier"),
            Err(OpError::Exists(_))
        ));
        assert_eq!(unique_name(&dir, "Nouveau dossier"), "Nouveau dossier (2)");
        create_dir(&dir, "Nouveau dossier (2)").unwrap();
        assert_eq!(unique_name(&dir, "Nouveau dossier"), "Nouveau dossier (3)");
        assert!(matches!(create_dir(&dir, "aux"), Err(OpError::InvalidName(_))));
    }

    // Corbeille de Windows (ailleurs : refusée).
    #[cfg(windows)]
    #[test]
    fn corbeille_refuse_avant_d_agir() {
        let dir = temp("corbeille-refus");
        let ok = dir.join("garde.txt");
        std::fs::write(&ok, "x").unwrap();
        // Un seul élément refusé : rien n'est fait, même pour les autres.
        for bad in [
            PathBuf::from("relatif.txt"),
            PathBuf::from(r"\\?\C:\x.txt"),
            dir.join("*.txt"),
            PathBuf::from(r"C:\"),
            dir.join("x".repeat(260)),
            dir.join("absent.txt"),
        ] {
            assert!(
                recycle(&[ok.clone(), bad.clone()]).is_err(),
                "{} aurait dû être refusé",
                bad.display()
            );
            assert!(ok.exists(), "rien ne doit être supprimé");
        }
        assert!(recycle(&[]).is_ok());
    }

    /// Met un vrai fichier dans la Corbeille de l'utilisateur : lancé à la
    /// main seulement (`cargo test -p indexfiles-core corbeille -- --ignored`).
    #[cfg(windows)]
    #[test]
    #[ignore]
    fn corbeille_vraie() {
        let dir = temp("corbeille");
        let a = dir.join("indexfiles-test-corbeille-a.txt");
        let b = dir.join("indexfiles-test-corbeille b.txt");
        std::fs::write(&a, "a").unwrap();
        std::fs::write(&b, "b").unwrap();
        // Le dossier temporaire est sur C: (disque fixe) sur cette machine.
        recycle(&[a.clone(), b.clone()]).unwrap();
        assert!(!a.exists() && !b.exists());
    }

    #[test]
    fn fil_d_ariane() {
        if cfg!(windows) {
            let c = crumbs(Path::new(r"C:\Cours\Maths"));
            assert_eq!(
                c,
                vec![
                    ("C:".to_string(), PathBuf::from(r"C:\")),
                    ("Cours".to_string(), PathBuf::from(r"C:\Cours")),
                    ("Maths".to_string(), PathBuf::from(r"C:\Cours\Maths")),
                ]
            );
            assert_eq!(
                crumbs(Path::new(r"D:\")),
                vec![("D:".to_string(), PathBuf::from(r"D:\"))]
            );
            let unc = crumbs(Path::new(r"\\serveur\partage\a"));
            assert_eq!(unc.len(), 2);
            assert_eq!(unc[1].1, PathBuf::from(r"\\serveur\partage\a"));
        } else {
            let c = crumbs(Path::new("/home/a"));
            assert_eq!(c.last().unwrap().1, PathBuf::from("/home/a"));
        }
    }

    #[cfg(windows)]
    #[test]
    fn lecteurs_et_dossiers_connus() {
        let drives = drives();
        let system = std::env::var("SystemDrive").unwrap_or_else(|_| "C:".into());
        let c = drives
            .iter()
            .find(|d| d.root.as_os_str() == format!("{system}\\").as_str())
            .expect("le lecteur système");
        assert_eq!(c.kind, DriveKind::Fixed);
        assert!(c.total.unwrap() > 0 && c.free.unwrap() <= c.total.unwrap());

        // Le GUID du dossier personnel est juste si le système rend le même
        // chemin que la variable d'environnement.
        let places = places();
        let home = places
            .iter()
            .find(|p| p.kind == PlaceKind::Home)
            .expect("dossier personnel");
        assert_eq!(home.path, PathBuf::from(std::env::var_os("USERPROFILE").unwrap()));
        for place in &places {
            assert!(place.path.is_dir());
        }
        assert!(places.iter().any(|p| p.kind == PlaceKind::Documents));
    }
}
