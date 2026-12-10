//! L'explorateur de fichiers (jalon 10), côté application : ce que la
//! deuxième fenêtre demande, mis en forme pour l'interface. **Sans Tauri**,
//! comme [`crate::engine`] : tout se teste avec `cargo test`.
//!
//! Le travail sur le disque est dans `indexfiles_core::browse` ; ce module
//! ajoute l'état d'index de chaque fichier ([`Engine::coverage`]), l'aperçu,
//! et la surveillance du dossier affiché ([`FolderWatch`]).

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use indexfiles_core::browse::{self, DriveKind, Entry, EntryKind, IndexState, PlaceKind, SortKey};
use indexfiles_core::clipboard;
use indexfiles_core::extract::{FileKind, file_kind};
use indexfiles_core::icons::{self, IconKey};
use indexfiles_core::location::UnitKind;
use indexfiles_core::transfer::{self, Mode, Report};
use indexfiles_core::watch::{Change, Watcher};
use serde::{Deserialize, Serialize};

use crate::engine::{Engine, disk_path};

/// Au-delà, un dossier n'est pas envoyé en entier à l'interface (WinSxS :
/// plus de 20 000 entrées). La liste affichée est virtuelle (seules les
/// lignes visibles existent), mais la sérialisation a un coût.
pub const MAX_ENTRIES: usize = 50_000;
/// Aperçu texte : au plus ce nombre de caractères.
const PREVIEW_CHARS: usize = 4_000;
/// Aperçu : on n'extrait pas un fichier plus gros (un PDF de 300 Mo).
const PREVIEW_MAX_BYTES: u64 = 30 << 20;
/// Aperçu d'image : au plus cette taille (lue par la WebView, protocole `ifmedia`).
const PREVIEW_IMAGE_BYTES: u64 = 8 << 20;

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct IndexView {
    /// `outside`, `excluded`, `unsupported`, `pending`, `indexed`, `failed`,
    /// `inside`.
    pub state: &'static str,
    pub reason: Option<String>,
}

fn index_view(state: IndexState) -> IndexView {
    let (state, reason) = match state {
        IndexState::Outside => ("outside", None),
        IndexState::Excluded => ("excluded", None),
        IndexState::Unsupported => ("unsupported", None),
        IndexState::Pending => ("pending", None),
        IndexState::Indexed => ("indexed", None),
        IndexState::Failed(why) => ("failed", Some(why)),
        IndexState::Inside => ("inside", None),
    };
    IndexView { state, reason }
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct EntryView {
    pub name: String,
    pub path: String,
    pub dir: bool,
    pub size: u64,
    /// Millisecondes depuis 1970 (ce qu'attend `Date` en JavaScript), 0 si
    /// inconnue.
    pub modified: f64,
    /// Jalon 22 : création sur ce disque (arrivée du fichier), millisecondes
    /// depuis 1970, 0 si inconnue.
    pub created: f64,
    pub ext: String,
    pub hidden: bool,
    pub system: bool,
    pub link: bool,
    /// Faux pour un nom en UTF-16 mal formé : affiché, mais inutilisable.
    pub valid: bool,
    pub index: IndexView,
    /// La clé de son icône de Windows (jalon 11) : `dir`, `.pdf`, ou le chemin
    /// (`.exe`, `.lnk`), à demander à [`Icons::get`].
    pub icon: String,
}

fn entry_view(entry: &Entry, state: IndexState) -> EntryView {
    EntryView {
        name: entry.name.clone(),
        path: entry.path.display().to_string(),
        dir: entry.kind == EntryKind::Dir,
        size: entry.size,
        modified: (entry.modified_ns / 1_000_000) as f64,
        created: (entry.created_ns / 1_000_000) as f64,
        ext: entry.ext(),
        hidden: entry.hidden,
        system: entry.system,
        link: entry.link,
        valid: entry.valid_name,
        index: index_view(state),
        icon: IconKey::of(&entry.path, entry.kind == EntryKind::Dir).as_text(),
    }
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Crumb {
    pub name: String,
    pub path: String,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ListingView {
    /// Le dossier, casse du disque.
    pub dir: String,
    pub parent: Option<String>,
    pub crumbs: Vec<Crumb>,
    pub entries: Vec<EntryView>,
    /// Entrées cachées ou système, non envoyées (option « fichiers cachés »).
    pub hidden: usize,
    pub unreadable: usize,
    /// Entrées au-delà de [`MAX_ENTRIES`], non envoyées.
    pub truncated: usize,
    /// Le dossier est dans le dossier indexé : la recherche y porte.
    pub searchable: bool,
    /// Un fichier à sélectionner : le chemin demandé était celui d'un fichier.
    pub select: Option<String>,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum SortBy {
    #[default]
    Name,
    Modified,
    Size,
    Kind,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ListOptions {
    #[serde(default)]
    pub show_hidden: bool,
    #[serde(default)]
    pub sort: SortBy,
    #[serde(default)]
    pub descending: bool,
}

/// Un chemin tapé ou reçu de l'interface : guillemets retirés (copier un
/// chemin depuis l'Explorateur les ajoute), variables `%USERPROFILE%`
/// développées, rendu absolu.
pub fn parse_location(input: &str) -> Result<PathBuf, String> {
    let text = input.trim().trim_matches('"').trim();
    if text.is_empty() {
        return Err("chemin vide".into());
    }
    let text = expand_vars(text);
    let path = PathBuf::from(&text);
    // `C:` seul désigne le dossier courant du lecteur pour Windows : on veut
    // sa racine.
    let path = if text.len() == 2 && text.ends_with(':') {
        PathBuf::from(format!("{text}\\"))
    } else {
        path
    };
    if !path.is_absolute() {
        return Err(format!(
            "« {text} » n'est pas un chemin complet (exemple : C:\\Cours)"
        ));
    }
    std::path::absolute(&path).map_err(|e| e.to_string())
}

/// `%NOM%` → la variable d'environnement, si elle existe.
fn expand_vars(text: &str) -> String {
    let mut out = String::new();
    let mut rest = text;
    while let Some(start) = rest.find('%') {
        let after = &rest[start + 1..];
        let Some(end) = after.find('%') else { break };
        let name = &after[..end];
        match std::env::var(name) {
            Ok(value) if !name.is_empty() => {
                out.push_str(&rest[..start]);
                out.push_str(&value);
            }
            _ => out.push_str(&rest[..start + end + 2]),
        }
        rest = &after[end + 1..];
    }
    out.push_str(rest);
    out
}

/// Le chemin tel que l'index l'écrirait. Seulement dans le dossier indexé :
/// retrouver la casse lit chaque dossier du chemin, inutile ailleurs.
fn canonical(engine: &Engine, path: &Path) -> PathBuf {
    let path = uppercase_drive(path);
    match engine.root_of(&path) {
        Some(_) => disk_path(&path),
        _ => path,
    }
}

/// `c:\cours` → `C:\cours`.
fn uppercase_drive(path: &Path) -> PathBuf {
    let text = path.as_os_str().to_string_lossy();
    let bytes = text.as_bytes();
    if bytes.len() >= 2 && bytes[1] == b':' && bytes[0].is_ascii_lowercase() {
        let mut fixed = text.into_owned();
        fixed[..1].make_ascii_uppercase();
        return PathBuf::from(fixed);
    }
    path.to_path_buf()
}

/// Le contenu d'un dossier pour l'interface. Si `path` est un fichier : son
/// dossier, avec le fichier à sélectionner.
/// Le dossier à afficher pour `path`, avec la casse de l'index, et le fichier à
/// sélectionner si `path` est un fichier.
pub fn resolve(engine: &Engine, path: &Path) -> (PathBuf, Option<String>) {
    let path = canonical(engine, path);
    match path.parent() {
        Some(parent) if path.is_file() => (parent.to_path_buf(), Some(path.display().to_string())),
        _ => (path, None),
    }
}

pub fn list(engine: &Engine, path: &Path, options: &ListOptions) -> Result<ListingView, String> {
    let (dir, select) = resolve(engine, path);
    let listing = browse::list_dir(&dir).map_err(|e| describe_io(&dir, &e))?;
    let coverage = engine.coverage(&dir);
    let mut entries = listing.entries;
    let before = entries.len();
    if !options.show_hidden {
        entries.retain(|e| !e.hidden && !e.system);
    }
    let hidden = before - entries.len();
    let key = match options.sort {
        SortBy::Name => SortKey::Name,
        SortBy::Modified => SortKey::Modified,
        SortBy::Size => SortKey::Size,
        SortBy::Kind => SortKey::Kind,
    };
    browse::sort_entries(&mut entries, key, options.descending);
    let truncated = entries.len().saturating_sub(MAX_ENTRIES);
    entries.truncate(MAX_ENTRIES);
    Ok(ListingView {
        dir: dir.display().to_string(),
        parent: dir.parent().map(|p| p.display().to_string()),
        crumbs: browse::crumbs(&dir)
            .into_iter()
            .map(|(name, path)| Crumb {
                name,
                path: path.display().to_string(),
            })
            .collect(),
        entries: entries.iter().map(|e| entry_view(e, coverage.state(e))).collect(),
        hidden,
        unreadable: listing.unreadable,
        truncated,
        searchable: coverage.searchable(),
        select,
    })
}

fn describe_io(path: &Path, e: &std::io::Error) -> String {
    match e.kind() {
        std::io::ErrorKind::NotFound => format!("dossier introuvable : {}", path.display()),
        std::io::ErrorKind::PermissionDenied => format!("accès refusé : {}", path.display()),
        _ => format!("{} : {e}", path.display()),
    }
}

/// Le dossier de la recherche : le dossier affiché, s'il est dans le
/// dossier indexé (sinon `None` : rien à y chercher).
pub fn search_scope(engine: &Engine, dir: &Path) -> Option<PathBuf> {
    let dir = canonical(engine, dir);
    engine.coverage(&dir).searchable().then_some(dir)
}

// ---------------------------------------------------------------------------
// Lecteurs et dossiers connus
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PlaceView {
    /// `home`, `desktop`, `documents`, `downloads`, `pictures`, `music`,
    /// `videos`, `indexed`, ou le genre du lecteur (`fixed`, `removable`,
    /// `network`, `cdrom`, `ram`, `unknown`).
    pub kind: &'static str,
    pub name: String,
    pub path: String,
    pub free: Option<u64>,
    pub total: Option<u64>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PlacesView {
    pub places: Vec<PlaceView>,
    pub drives: Vec<PlaceView>,
}

pub fn places(engine: &Engine) -> PlacesView {
    let mut places = Vec::new();
    for root in engine.roots() {
        places.push(PlaceView {
            kind: "indexed",
            name: root.file_name().map_or_else(
                || root.display().to_string(),
                |n| n.to_string_lossy().into_owned(),
            ),
            path: root.display().to_string(),
            free: None,
            total: None,
        });
    }
    for place in browse::places() {
        let (kind, name) = match place.kind {
            PlaceKind::Home => ("home", "Dossier personnel"),
            PlaceKind::Desktop => ("desktop", "Bureau"),
            PlaceKind::Documents => ("documents", "Documents"),
            PlaceKind::Downloads => ("downloads", "Téléchargements"),
            PlaceKind::Pictures => ("pictures", "Images"),
            PlaceKind::Music => ("music", "Musique"),
            PlaceKind::Videos => ("videos", "Vidéos"),
        };
        places.push(PlaceView {
            kind,
            name: name.into(),
            path: place.path.display().to_string(),
            free: None,
            total: None,
        });
    }
    let drives = browse::drives()
        .into_iter()
        .map(|d| {
            let letter = d.root.display().to_string().trim_end_matches('\\').to_string();
            let (kind, fallback) = match d.kind {
                DriveKind::Fixed => ("fixed", "Disque local"),
                DriveKind::Removable => ("removable", "Disque amovible"),
                DriveKind::Network => ("network", "Lecteur réseau"),
                DriveKind::CdRom => ("cdrom", "Lecteur CD"),
                DriveKind::RamDisk => ("ram", "Disque en mémoire"),
                DriveKind::Unknown => ("unknown", "Lecteur"),
            };
            PlaceView {
                kind,
                name: format!("{} ({letter})", d.label.as_deref().unwrap_or(fallback)),
                path: d.root.display().to_string(),
                free: d.free,
                total: d.total,
            }
        })
        .collect();
    PlacesView { places, drives }
}

// ---------------------------------------------------------------------------
// Opérations
// ---------------------------------------------------------------------------

/// Renomme ; renvoie le nouveau chemin.
pub fn rename(path: &Path, new_name: &str) -> Result<String, String> {
    browse::rename(path, new_name.trim())
        .map(|p| p.display().to_string())
        .map_err(|e| e.to_string())
}

/// Crée « Nouveau dossier » (ou « Nouveau dossier (2) »…) dans `parent` ;
/// l'interface propose aussitôt de le renommer.
pub fn create_folder(parent: &Path) -> Result<String, String> {
    if !parent.is_dir() {
        return Err(format!("dossier introuvable : {}", parent.display()));
    }
    let name = browse::unique_name(parent, "Nouveau dossier");
    browse::create_dir(parent, &name)
        .map(|p| p.display().to_string())
        .map_err(|e| e.to_string())
}

pub fn recycle(paths: &[PathBuf]) -> Result<(), String> {
    if paths.is_empty() {
        return Ok(());
    }
    browse::recycle(paths).map_err(|e| e.to_string())
}

// ---------------------------------------------------------------------------
// Aperçu
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PreviewView {
    pub seq: u64,
    pub path: String,
    /// `folder`, `text`, `image`, `none`.
    pub kind: &'static str,
    pub text: Option<String>,
    /// Le texte continue au-delà de l'aperçu.
    pub truncated: bool,
    /// `pages`, `slides`, `paragraphs`, `lines` : l'unité du document.
    pub units: Option<&'static str>,
    pub unit_count: usize,
    /// Image : son adresse `http://ifmedia.localhost/…` (jalon 16).
    pub image: Option<String>,
    /// Dossier : nombre d'entrées (au plus 10 000 comptées).
    pub children: Option<usize>,
    pub note: Option<String>,
}

fn image_mime(ext: &str) -> Option<&'static str> {
    Some(match ext {
        "png" => "image/png",
        "jpg" | "jpeg" | "jfif" => "image/jpeg",
        "gif" => "image/gif",
        "webp" => "image/webp",
        "bmp" => "image/bmp",
        // Pas de SVG : du XML qui peut charger d'autres ressources.
        _ => return None,
    })
}

pub fn preview(engine: &Engine, media: &crate::media::MediaFiles, seq: u64, path: &Path) -> PreviewView {
    let mut view = PreviewView {
        seq,
        path: path.display().to_string(),
        kind: "none",
        text: None,
        truncated: false,
        units: None,
        unit_count: 0,
        image: None,
        children: None,
        note: None,
    };
    let meta = match std::fs::metadata(path) {
        Ok(meta) => meta,
        Err(e) => {
            view.note = Some(describe_io(path, &e));
            return view;
        }
    };
    if meta.is_dir() {
        view.kind = "folder";
        view.children = std::fs::read_dir(path).ok().map(|d| d.take(10_000).count());
        return view;
    }
    let ext = path
        .extension()
        .map(|e| e.to_string_lossy().to_lowercase())
        .unwrap_or_default();
    if image_mime(&ext).is_some() {
        if meta.len() > PREVIEW_IMAGE_BYTES {
            view.note = Some("image trop grande pour l'aperçu".into());
            return view;
        }
        // Jalon 16 : l'adresse du fichier (protocole `ifmedia`), plus l'image
        // entière en base64 dans la réponse.
        match media.url(path) {
            Some(url) => {
                view.kind = "image";
                view.image = Some(url);
            }
            None => view.note = Some("image illisible (ou dans le nuage)".into()),
        }
        return view;
    }
    match file_kind(path) {
        Some(FileKind::Image) | None => {
            view.note = Some("pas d'aperçu pour ce type de fichier".into());
        }
        Some(_) if meta.len() > PREVIEW_MAX_BYTES => {
            view.note = Some("fichier trop gros pour l'aperçu".into());
        }
        Some(_) => match engine.extract_for_preview(path, PREVIEW_MAX_BYTES) {
            Ok(extracted) => {
                let text = extracted.text.trim_start();
                let cut = text
                    .char_indices()
                    .nth(PREVIEW_CHARS)
                    .map_or(text.len(), |(i, _)| i);
                view.kind = "text";
                view.truncated = cut < text.len();
                view.text = Some(text[..cut].to_string());
                view.unit_count = extracted.unit_ranges().len();
                view.units = Some(match extracted.kind {
                    UnitKind::Page => "pages",
                    UnitKind::Slide => "slides",
                    UnitKind::Paragraph => "paragraphs",
                    UnitKind::Line => "lines",
                });
                if text.is_empty() {
                    view.note = Some("aucun texte (document scanné ?)".into());
                }
            }
            Err(e) => view.note = Some(e.to_string()),
        },
    }
    view
}

/// Base64 standard (RFC 4648, avec `=`), pour les aperçus d'images.
pub fn base64(bytes: &[u8]) -> String {
    const ALPHABET: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for chunk in bytes.chunks(3) {
        let b = [chunk[0], *chunk.get(1).unwrap_or(&0), *chunk.get(2).unwrap_or(&0)];
        let n = (u32::from(b[0]) << 16) | (u32::from(b[1]) << 8) | u32::from(b[2]);
        for i in 0..4 {
            if i <= chunk.len() {
                out.push(char::from(ALPHABET[(n >> (18 - 6 * i)) as usize & 63]));
            } else {
                out.push('=');
            }
        }
    }
    out
}

// ---------------------------------------------------------------------------
// Surveillance du dossier affiché
// ---------------------------------------------------------------------------

/// Appelée quand le dossier affiché a changé (depuis un autre thread).
pub type DirChanged = Arc<dyn Fn(&Path) + Send + Sync>;

/// Calme à attendre après un changement avant de prévenir l'interface : une
/// copie de 200 fichiers ne relit pas le dossier 200 fois.
const QUIET: Duration = Duration::from_millis(150);
/// Pendant une longue rafale, on prévient quand même à ce rythme.
const MAX_WAIT: Duration = Duration::from_secs(1);

/// Surveille **un** dossier à la fois (sans ses sous-dossiers) : celui que
/// l'explorateur affiche. Changer de dossier arrête l'ancienne surveillance.
#[derive(Default)]
pub struct FolderWatch {
    current: Mutex<Option<(PathBuf, Arc<AtomicBool>)>>,
}

impl FolderWatch {
    /// Surveille `dir` ; `on_change` est appelée après chaque rafale de
    /// changements. Sans effet si `dir` est déjà surveillé.
    ///
    /// Windows ne note les changements qu'à partir du premier appel du
    /// thread de surveillance : l'interface demande la surveillance **avant**
    /// de lire le dossier, ce qui réduit (sans l'annuler) la fenêtre où un
    /// changement passerait inaperçu.
    pub fn watch(&self, dir: &Path, on_change: DirChanged) {
        let mut current = self.current.lock().unwrap_or_else(|e| e.into_inner());
        // Le même dossier, encore surveillé : rien à faire. Si son thread
        // s'est arrêté seul (dossier supprimé puis recréé, partage coupé),
        // on en relance un.
        if current
            .as_ref()
            .is_some_and(|(d, stop)| d == dir && !stop.load(Ordering::SeqCst))
        {
            return;
        }
        if let Some((_, stop)) = current.take() {
            stop.store(true, Ordering::SeqCst);
        }
        let stop = Arc::new(AtomicBool::new(false));
        let flag = stop.clone();
        let target = dir.to_path_buf();
        let spawned = std::thread::Builder::new()
            .name("indexfiles-folder".into())
            .spawn(move || watch_loop(&target, &flag, &on_change));
        if spawned.is_ok() {
            *current = Some((dir.to_path_buf(), stop));
        }
    }

    /// Arrête la surveillance (fenêtre fermée). Le thread s'arrête de
    /// lui-même au plus tard 200 ms après.
    pub fn stop(&self) {
        if let Some((_, stop)) = self.current.lock().unwrap_or_else(|e| e.into_inner()).take() {
            stop.store(true, Ordering::SeqCst);
        }
    }

    pub fn current(&self) -> Option<PathBuf> {
        self.current
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .as_ref()
            .map(|(d, _)| d.clone())
    }
}

impl Drop for FolderWatch {
    fn drop(&mut self) {
        self.stop();
    }
}

fn watch_loop(dir: &Path, stop: &AtomicBool, on_change: &DirChanged) {
    // Un dossier qu'on ne peut pas surveiller (réseau, droits) : pas de mise
    // à jour en direct, F5 reste possible.
    // Le drapeau d'arrêt levé ici dit à `FolderWatch::watch` que ce thread
    // est fini : le prochain affichage du dossier en relance un.
    let Ok(watcher) = Watcher::shallow(dir) else {
        stop.store(true, Ordering::SeqCst);
        return;
    };
    let mut first: Option<Instant> = None;
    let mut last = Instant::now();
    while !stop.load(Ordering::SeqCst) {
        match watcher.recv_timeout(Duration::from_millis(100)) {
            Some(Change::Path(_) | Change::Rescan) => {
                last = Instant::now();
                first.get_or_insert(last);
            }
            Some(Change::Failed(_)) => {
                // Dossier supprimé ou renommé : l'interface le découvrira en
                // le relisant. D'abord le drapeau : la relecture redemande la
                // surveillance, qui doit voir ce thread fini.
                stop.store(true, Ordering::SeqCst);
                on_change(dir);
                return;
            }
            None => {}
        }
        if let Some(start) = first
            && (last.elapsed() >= QUIET || start.elapsed() >= MAX_WAIT)
            && !stop.load(Ordering::SeqCst)
        {
            on_change(dir);
            first = None;
        }
    }
}

// ---------------------------------------------------------------------------
// Jalon 11 : arbre des dossiers
// ---------------------------------------------------------------------------

/// Les sous-dossiers de `dir`, triés comme la liste, pour le volet d'arbre.
/// Les liens ne sont pas listés : l'arbre ne doit pas boucler.
pub fn subdirs(dir: &Path, show_hidden: bool) -> Result<Vec<Crumb>, String> {
    let listing = browse::list_dir(dir).map_err(|e| describe_io(dir, &e))?;
    let mut dirs: Vec<Entry> = listing
        .entries
        .into_iter()
        .filter(|e| e.kind == EntryKind::Dir && !e.link && e.valid_name)
        .filter(|e| show_hidden || (!e.hidden && !e.system))
        .collect();
    browse::sort_entries(&mut dirs, SortKey::Name, false);
    Ok(dirs
        .into_iter()
        .map(|e| Crumb {
            name: e.name,
            path: e.path.display().to_string(),
        })
        .collect())
}

// ---------------------------------------------------------------------------
// Jalon 11 : icônes de Windows
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct IconView {
    pub key: String,
    /// `data:image/png;base64,…`, ou `None` si Windows n'en donne pas.
    pub image: Option<String>,
    /// Le type dans la langue de Windows (« Document texte »).
    pub type_name: Option<String>,
}

/// Au-delà, le cache est vidé (des milliers de `.exe` différents).
const ICON_CACHE: usize = 4_000;

/// Les icônes déjà demandées : une par extension, une par fichier à icône
/// propre. Une icône PNG de 32×32 pèse 1 à 3 Ko.
#[derive(Default)]
pub struct Icons {
    cache: Mutex<std::collections::HashMap<String, IconView>>,
}

impl Icons {
    pub fn get(&self, keys: &[String]) -> Vec<IconView> {
        keys.iter()
            .map(|key| {
                if let Some(hit) = self.cache.lock().unwrap_or_else(|e| e.into_inner()).get(key) {
                    return hit.clone();
                }
                let icon = icons::icon(&IconKey::from_text(key));
                let view = IconView {
                    key: key.clone(),
                    image: icon
                        .as_ref()
                        .map(|i| format!("data:image/png;base64,{}", base64(&i.png))),
                    type_name: icon.map(|i| i.type_name).filter(|t| !t.is_empty()),
                };
                let mut cache = self.cache.lock().unwrap_or_else(|e| e.into_inner());
                if cache.len() >= ICON_CACHE {
                    cache.clear();
                }
                cache.insert(key.clone(), view.clone());
                view
            })
            .collect()
    }
}

// ---------------------------------------------------------------------------
// Jalon 11 : copier, déplacer
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum TransferMode {
    Copy,
    Move,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Failure {
    pub path: String,
    pub reason: String,
}

/// L'état d'un transfert, envoyé à l'interface (événement `transfer`).
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TransferView {
    pub id: u64,
    pub mode: TransferMode,
    /// `queued`, `running`, `done`.
    pub state: &'static str,
    pub dest: String,
    pub items: usize,
    pub done_bytes: u64,
    pub total_bytes: u64,
    pub done_files: u64,
    pub total_files: u64,
    pub current: Option<String>,
    // Le bilan, une fois fini.
    pub cancelled: bool,
    pub failures: Vec<Failure>,
    pub links_skipped: u64,
    /// Éléments déjà dans la destination (déplacer dans son propre dossier) :
    /// rien à faire.
    pub unchanged: usize,
    /// Les chemins créés dans la destination, pour les sélectionner.
    pub targets: Vec<String>,
}

pub type TransferNotify = Arc<dyn Fn(&TransferView) + Send + Sync>;

/// Au plus un événement de progression par intervalle : une copie de
/// 10 000 petits fichiers n'en envoie pas 10 000.
const PROGRESS_EVERY: Duration = Duration::from_millis(100);

/// La file des transferts : **un à la fois**, dans l'ordre (deux copies en
/// même temps sur le même disque iraient moins vite qu'une après l'autre).
/// Un transfert en attente.
struct Job {
    sources: Vec<PathBuf>,
    dest: PathBuf,
    mode: TransferMode,
    cancel: Arc<AtomicBool>,
    notify: TransferNotify,
    view: TransferView,
}

#[derive(Default)]
pub struct Transfers {
    next: std::sync::atomic::AtomicU64,
    /// La file : un seul thread la vide, dans l'ordre d'arrivée. Créé à la
    /// première demande.
    queue: Mutex<Option<std::sync::mpsc::Sender<Box<Job>>>>,
    /// Un transfert est en cours (le thread de la file y travaille).
    busy: Arc<AtomicBool>,
    cancels: Cancels,
}

impl Transfers {
    /// Met en file le transfert de `sources` vers `dest` ; renvoie son
    /// numéro. `notify` reçoit chaque étape.
    pub fn start(
        &self,
        sources: Vec<PathBuf>,
        dest: PathBuf,
        mode: TransferMode,
        notify: TransferNotify,
    ) -> u64 {
        let id = self.next.fetch_add(1, Ordering::SeqCst) + 1;
        let cancel = Arc::new(AtomicBool::new(false));
        self.cancels
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .insert(id, cancel.clone());
        let view = TransferView {
            id,
            mode,
            state: "queued",
            dest: dest.display().to_string(),
            items: sources.len(),
            done_bytes: 0,
            total_bytes: 0,
            done_files: 0,
            total_files: 0,
            current: None,
            cancelled: false,
            failures: Vec::new(),
            links_skipped: 0,
            unchanged: 0,
            targets: Vec::new(),
        };
        notify(&view);
        let mut job = Box::new(Job {
            sources,
            dest,
            mode,
            cancel,
            notify,
            view,
        });
        let mut queue = self.queue.lock().unwrap_or_else(|e| e.into_inner());
        // Deux essais : le thread de la file a pu s'arrêter (panique).
        for _ in 0..2 {
            if queue.is_none() {
                *queue = spawn_worker(self.cancels.clone(), self.busy.clone());
            }
            match queue.as_ref().map(|q| q.send(job)) {
                Some(Ok(())) => return id,
                Some(Err(std::sync::mpsc::SendError(back))) => {
                    job = back;
                    *queue = None;
                }
                None => break,
            }
        }
        self.cancels.lock().unwrap_or_else(|e| e.into_inner()).remove(&id);
        id
    }

    /// Demande l'arrêt du transfert `id` (en file ou en cours).
    pub fn cancel(&self, id: u64) -> bool {
        match self.cancels.lock().unwrap_or_else(|e| e.into_inner()).get(&id) {
            Some(flag) => {
                flag.store(true, Ordering::SeqCst);
                true
            }
            None => false,
        }
    }

    /// Arrête tout (l'application se ferme).
    pub fn cancel_all(&self) {
        for flag in self.cancels.lock().unwrap_or_else(|e| e.into_inner()).values() {
            flag.store(true, Ordering::SeqCst);
        }
    }

    /// L'application se ferme : tout est annulé, la file est fermée, et on
    /// attend (au plus `timeout`) que la copie en cours s'arrête. Windows
    /// retire alors le fichier commencé ; un processus tué au milieu de
    /// `CopyFileExW` pourrait laisser un fichier partiel. Rend vrai si tout
    /// s'est arrêté à temps.
    pub fn shutdown(&self, timeout: Duration) -> bool {
        self.cancel_all();
        self.queue.lock().unwrap_or_else(|e| e.into_inner()).take();
        let deadline = Instant::now() + timeout;
        while self.busy.load(Ordering::SeqCst) {
            if Instant::now() >= deadline {
                return false;
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        true
    }
}

type Cancels = Arc<Mutex<std::collections::HashMap<u64, Arc<AtomicBool>>>>;

/// Le thread qui vide la file, un transfert après l'autre.
fn spawn_worker(cancels: Cancels, busy: Arc<AtomicBool>) -> Option<std::sync::mpsc::Sender<Box<Job>>> {
    let (tx, rx) = std::sync::mpsc::channel::<Box<Job>>();
    std::thread::Builder::new()
        .name("indexfiles-transfer".into())
        .spawn(move || {
            for mut job in rx {
                busy.store(true, Ordering::SeqCst);
                job.view.state = "running";
                (job.notify)(&job.view);
                let mode = match job.mode {
                    TransferMode::Copy => Mode::Copy,
                    TransferMode::Move => Mode::Move,
                };
                let mut last = Instant::now();
                let view = &mut job.view;
                let notify = &job.notify;
                let report = transfer::transfer(&job.sources, &job.dest, mode, &job.cancel, &mut |p| {
                    if last.elapsed() >= PROGRESS_EVERY {
                        last = Instant::now();
                        view.done_bytes = p.done_bytes;
                        view.total_bytes = p.total_bytes;
                        view.done_files = p.done_files;
                        view.total_files = p.total_files;
                        view.current = Some(p.current.display().to_string());
                        notify(view);
                    }
                });
                finish(view, &report);
                notify(view);
                cancels.lock().unwrap_or_else(|e| e.into_inner()).remove(&view.id);
                busy.store(false, Ordering::SeqCst);
            }
        })
        .ok()
        .map(|_| tx)
}

fn finish(view: &mut TransferView, report: &Report) {
    view.state = "done";
    view.current = None;
    view.done_bytes = report.bytes;
    view.done_files = report.files;
    view.cancelled = report.cancelled;
    view.links_skipped = report.links_skipped;
    view.unchanged = report.items.iter().filter(|i| i.unchanged).count();
    view.failures = report
        .items
        .iter()
        .filter_map(|i| {
            i.error.as_ref().map(|reason| Failure {
                path: i.source.display().to_string(),
                reason: reason.clone(),
            })
        })
        .collect();
    view.targets = report
        .items
        .iter()
        .filter(|i| !i.unchanged)
        .filter_map(|i| i.target.as_ref().map(|t| t.display().to_string()))
        .collect();
}

// ---------------------------------------------------------------------------
// Jalon 18 : le presse-papiers de Windows pour les fichiers. Les octets sont
// dans `indexfiles_core::clipboard` ; ici, la forme montrée à l'interface.
// ---------------------------------------------------------------------------

/// Le presse-papiers de Windows, vu par l'interface.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ClipboardView {
    /// Numéro de version (`GetClipboardSequenceNumber`) : il change dès que
    /// n'importe quel programme y écrit.
    pub seq: u32,
    /// Il contient des fichiers (`CF_HDROP`).
    pub has_files: bool,
    /// Les fichiers (vide sans lecture, ou sans fichiers).
    pub paths: Vec<String>,
    pub mode: TransferMode,
}

fn core_mode(mode: TransferMode) -> Mode {
    match mode {
        TransferMode::Copy => Mode::Copy,
        TransferMode::Move => Mode::Move,
    }
}

/// Version et présence de fichiers, sans ouvrir le presse-papiers.
pub fn clipboard_state() -> ClipboardView {
    ClipboardView {
        seq: clipboard::sequence(),
        has_files: clipboard::has_files(),
        paths: Vec::new(),
        mode: TransferMode::Copy,
    }
}

/// Les fichiers du presse-papiers de Windows (copiés ou coupés ailleurs).
pub fn clipboard_read() -> Result<ClipboardView, String> {
    let (seq, files) = clipboard::read_files().map_err(|e| e.to_string())?;
    Ok(match files {
        Some(files) => ClipboardView {
            seq,
            has_files: true,
            paths: files.paths.iter().map(|p| p.display().to_string()).collect(),
            mode: match files.mode {
                Mode::Copy => TransferMode::Copy,
                Mode::Move => TransferMode::Move,
            },
        },
        None => ClipboardView {
            seq,
            has_files: false,
            paths: Vec::new(),
            mode: TransferMode::Copy,
        },
    })
}

/// Copier / Couper : les fichiers vont aussi dans le presse-papiers de
/// Windows. Rend le numéro de version qui suit l'écriture.
pub fn clipboard_write(owner: Option<isize>, paths: &[String], mode: TransferMode) -> Result<u32, String> {
    let paths = paths
        .iter()
        .map(|p| parse_location(p))
        .collect::<Result<Vec<_>, _>>()?;
    clipboard::write_files(owner, &paths, core_mode(mode)).map_err(|e| e.to_string())
}

/// Après avoir collé des fichiers coupés : vider le presse-papiers, s'il
/// n'a pas changé depuis la version `seq`.
pub fn clipboard_clear(seq: u32) -> Result<bool, String> {
    clipboard::clear_if(seq).map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::engine::{Notify, Phase, Slot, Status};
    use crate::settings::Settings;

    #[test]
    fn base64_rfc4648() {
        // Vecteurs de test de la RFC 4648, section 10.
        for (input, output) in [
            ("", ""),
            ("f", "Zg=="),
            ("fo", "Zm8="),
            ("foo", "Zm9v"),
            ("foob", "Zm9vYg=="),
            ("fooba", "Zm9vYmE="),
            ("foobar", "Zm9vYmFy"),
        ] {
            assert_eq!(base64(input.as_bytes()), output);
        }
        assert_eq!(base64(&[0xFF, 0xFE, 0xFD]), "//79");
    }

    #[test]
    fn chemins_tapes() {
        assert!(parse_location("").is_err());
        assert!(parse_location("relatif\\dossier").is_err());
        if cfg!(windows) {
            assert_eq!(
                parse_location("\"C:\\Windows\"").unwrap(),
                PathBuf::from(r"C:\Windows")
            );
            assert_eq!(parse_location("C:").unwrap(), PathBuf::from(r"C:\"));
            assert_eq!(parse_location(r"C:\a\..\b").unwrap(), PathBuf::from(r"C:\b"));
            let home = std::env::var("USERPROFILE").unwrap();
            assert_eq!(
                parse_location("%USERPROFILE%\\x").unwrap(),
                PathBuf::from(format!("{home}\\x"))
            );
            assert_eq!(
                parse_location(r"C:\%PAS_DE_VARIABLE_ICI%\y").unwrap(),
                PathBuf::from(r"C:\%PAS_DE_VARIABLE_ICI%\y")
            );
            assert_eq!(uppercase_drive(Path::new(r"c:\x")), PathBuf::from(r"C:\x"));
        }
    }

    fn workspace(name: &str) -> (PathBuf, PathBuf) {
        // Le chemin long : le dossier temporaire de la CI est un nom court 8.3
        // (`RUNNER~1`), qu'aucune liste de dossier ne donne (la casse ne peut
        // pas y être retrouvée).
        let temp = std::fs::canonicalize(std::env::temp_dir()).unwrap();
        let temp = temp
            .to_str()
            .and_then(|s| s.strip_prefix(r"\\?\"))
            .map_or(temp.clone(), PathBuf::from);
        let base = temp.join("indexfiles-app-tests").join("explorer").join(name);
        let _ = std::fs::remove_dir_all(&base);
        let work = base.join("Cours");
        std::fs::create_dir_all(work.join("Maths").join("node_modules")).unwrap();
        std::fs::write(
            work.join("Maths").join("fourier.txt"),
            "La transformée de Fourier",
        )
        .unwrap();
        std::fs::write(work.join("Maths").join("TD3 fourier.md"), "Exercices").unwrap();
        std::fs::write(work.join("Maths").join("image.png"), b"\x89PNG").unwrap();
        std::fs::write(work.join("Physique.txt"), "Fourier en optique").unwrap();
        (work, base.join("index"))
    }

    fn engine(index_dir: &Path, root: &Path) -> Engine {
        let notify: Notify = Arc::new(|_: &Status| {});
        let engine = Engine::new(index_dir.to_path_buf(), notify);
        engine.configure(&Settings {
            roots: vec![root.to_path_buf()],
            ..Settings::default()
        });
        let deadline = Instant::now() + Duration::from_secs(30);
        while engine.status().phase != Phase::Watching {
            assert!(Instant::now() < deadline, "indexation trop longue");
            std::thread::sleep(Duration::from_millis(50));
        }
        engine
    }

    #[test]
    fn lister_chercher_dans_le_dossier() {
        let (work, dir) = workspace("lister");
        let engine = engine(&dir, &work);
        let maths = work.join("Maths");

        // Casse différente de celle du disque : retrouvée.
        let typed = PathBuf::from(maths.display().to_string().to_lowercase());
        let listing = list(&engine, &typed, &ListOptions::default()).unwrap();
        assert_eq!(listing.dir, maths.display().to_string());
        assert!(listing.searchable);
        let names: Vec<&str> = listing.entries.iter().map(|e| e.name.as_str()).collect();
        assert_eq!(
            names,
            ["node_modules", "fourier.txt", "image.png", "TD3 fourier.md"]
        );
        let state = |name: &str| {
            listing
                .entries
                .iter()
                .find(|e| e.name == name)
                .unwrap()
                .index
                .state
        };
        assert_eq!(state("node_modules"), "excluded");
        assert_eq!(state("fourier.txt"), "indexed");
        assert_eq!(state("image.png"), "unsupported");
        assert_eq!(listing.crumbs.last().unwrap().name, "Maths");
        assert_eq!(
            listing.parent.as_deref(),
            Some(work.display().to_string().as_str())
        );

        // Un fichier : son dossier, fichier sélectionné.
        let file = list(&engine, &maths.join("fourier.txt"), &ListOptions::default()).unwrap();
        assert_eq!(file.dir, listing.dir);
        assert_eq!(file.select, Some(maths.join("fourier.txt").display().to_string()));

        // Tri par taille décroissante : dossiers d'abord, puis le plus gros.
        let by_size = list(
            &engine,
            &maths,
            &ListOptions {
                sort: SortBy::Size,
                descending: true,
                ..ListOptions::default()
            },
        )
        .unwrap();
        assert_eq!(by_size.entries[1].name, "fourier.txt");

        // Recherche limitée au dossier affiché : contenu et noms.
        let scope = search_scope(&engine, &typed).unwrap();
        let r = engine.search_in(Slot::Explorer, 1, "fourier", Some(&scope), None);
        assert_eq!(r.total, 1, "Physique.txt est hors du dossier");
        assert_eq!(r.names_total, 2);
        assert_eq!(r.names[0].name, "fourier.txt");
        assert!(!r.names_partial);
        let all = engine.search_in(
            Slot::Explorer,
            2,
            "fourier",
            search_scope(&engine, &work).as_deref(),
            None,
        );
        assert_eq!(all.total, 2);
        // Jalon 17 : un fichier que l'index ne lit pas, et un dossier, se
        // trouvent par leur nom.
        let image = engine.search_in(Slot::Explorer, 4, "IMAGE", Some(&scope), None);
        assert_eq!((image.total, image.names_total), (0, 1));
        assert_eq!(image.names[0].name, "image.png");
        assert!(engine.is_known(Path::new(&image.names[0].path)));
        assert!(!engine.is_indexed(Path::new(&image.names[0].path)));
        let folder = engine.search_in(
            Slot::Explorer,
            5,
            "maths",
            search_scope(&engine, &work).as_deref(),
            None,
        );
        assert_eq!(folder.names.len(), 1);
        assert!(folder.names[0].is_dir);
        assert_eq!(folder.names[0].ext, "");
        // Les dossiers exclus n'y sont pas.
        assert_eq!(
            engine
                .search_in(Slot::Explorer, 6, "node", None, None)
                .names_total,
            0
        );
        // Les deux fenêtres gardent chacune leurs extraits ; la fenêtre de
        // recherche reçoit aussi les noms (jalon 17).
        let spotlight = engine.search(3, "fourier");
        assert_eq!(spotlight.total, 2);
        let names: Vec<&str> = spotlight.names.iter().map(|n| n.name.as_str()).collect();
        assert_eq!(names, ["fourier.txt", "TD3 fourier.md"]);
        let again = engine.search_in(Slot::Explorer, 10, "fourier", None, None);
        assert_eq!(again.hits.len(), all.hits.len());
        assert!(
            !engine
                .snippets_in(Slot::Explorer, 10, &[again.hits[0].doc])
                .is_empty()
        );
        assert!(!engine.snippets(3, &[spotlight.hits[0].doc]).is_empty());
        // Hors du dossier indexé : pas de recherche dans le contenu, mais les
        // noms du dossier affiché, par un parcours du disque (jalon 17).
        let outside = work.parent().unwrap();
        assert!(search_scope(&engine, outside).is_none());
        let walked = engine.search_in(Slot::Explorer, 7, "image", None, Some(outside));
        assert_eq!(walked.names_total, 1);
        assert_eq!(
            walked.names[0].folder,
            format!("Cours{}Maths", std::path::MAIN_SEPARATOR)
        );
        assert!(!engine.is_known(outside));

        // Le watcher tient le catalogue à jour : un classeur ajouté (format
        // que l'index ne lit pas) est trouvé par son nom, puis plus du tout.
        let sheet = maths.join("Planche notes.xlsx");
        std::fs::write(&sheet, b"PK").unwrap();
        let count = |seq| {
            engine
                .search_in(Slot::Explorer, seq, "planche", None, None)
                .names_total
        };
        let deadline = Instant::now() + Duration::from_secs(20);
        while count(8) != 1 {
            assert!(Instant::now() < deadline, "classeur ajouté non vu");
            std::thread::sleep(Duration::from_millis(50));
        }
        std::fs::remove_file(&sheet).unwrap();
        while count(9) != 0 {
            assert!(Instant::now() < deadline, "classeur supprimé encore là");
            std::thread::sleep(Duration::from_millis(50));
        }
        engine.shutdown();
    }

    #[test]
    fn apercus() {
        let (work, dir) = workspace("apercu");
        let engine = engine(&dir, &work);
        let media = crate::media::MediaFiles::new();
        let maths = work.join("Maths");
        let text = preview(&engine, &media, 4, &maths.join("fourier.txt"));
        assert_eq!((text.seq, text.kind), (4, "text"));
        assert_eq!(text.text.as_deref(), Some("La transformée de Fourier"));
        assert_eq!((text.units, text.unit_count), (Some("lines"), 1));
        let folder = preview(&engine, &media, 5, &maths);
        assert_eq!((folder.kind, folder.children), ("folder", Some(4)));
        let image = preview(&engine, &media, 6, &maths.join("image.png"));
        assert_eq!(image.kind, "image");
        let url = image.image.clone().unwrap();
        assert!(url.starts_with("http://ifmedia.localhost/"), "{url}");
        assert_eq!(
            media.path(url.trim_start_matches(crate::media::MEDIA_ORIGIN)),
            Some(maths.join("image.png"))
        );
        let missing = preview(&engine, &media, 7, &maths.join("absent.txt"));
        assert_eq!(missing.kind, "none");
        assert!(missing.note.is_some());
        engine.shutdown();
    }

    #[test]
    fn operations_et_surveillance() {
        let (work, dir) = workspace("operations");
        let engine = engine(&dir, &work);
        let maths = work.join("Maths");

        let seen: Arc<Mutex<Vec<PathBuf>>> = Arc::default();
        let sink = seen.clone();
        let watch = FolderWatch::default();
        watch.watch(
            &maths,
            Arc::new(move |d: &Path| sink.lock().unwrap().push(d.to_path_buf())),
        );
        assert_eq!(watch.current(), Some(maths.clone()));
        std::thread::sleep(Duration::from_millis(300));

        let created = create_folder(&maths).unwrap();
        assert!(created.ends_with("Nouveau dossier"));
        let renamed = rename(Path::new(&created), "  Chapitre 1 ").unwrap();
        assert!(renamed.ends_with("Chapitre 1"), "espaces retirés : {renamed}");
        assert!(
            rename(Path::new(&renamed), "fourier.txt").is_err(),
            "jamais d'écrasement"
        );
        assert!(create_folder(&maths.join("absent")).is_err());

        let deadline = Instant::now() + Duration::from_secs(10);
        while seen.lock().unwrap().is_empty() {
            assert!(Instant::now() < deadline, "changement non signalé");
            std::thread::sleep(Duration::from_millis(50));
        }
        assert_eq!(seen.lock().unwrap()[0], maths);
        watch.stop();
        assert_eq!(watch.current(), None);
        engine.shutdown();
    }

    #[test]
    fn surveillance_relancee_apres_un_arret() {
        let (work, _) = workspace("surveillance-relancee");
        let later = work.join("Plus tard");
        let seen: Arc<Mutex<Vec<PathBuf>>> = Arc::default();
        let sink = seen.clone();
        let on_change: DirChanged = Arc::new(move |d: &Path| sink.lock().unwrap().push(d.to_path_buf()));
        let watch = FolderWatch::default();
        // Dossier absent : le thread s'arrête aussitôt.
        watch.watch(&later, on_change.clone());
        std::thread::sleep(Duration::from_millis(200));
        // Recréé puis réaffiché : une nouvelle surveillance, pas un « déjà fait ».
        std::fs::create_dir_all(&later).unwrap();
        watch.watch(&later, on_change);
        std::thread::sleep(Duration::from_millis(300));
        std::fs::write(later.join("note.txt"), "x").unwrap();
        let deadline = Instant::now() + Duration::from_secs(10);
        while seen.lock().unwrap().is_empty() {
            assert!(Instant::now() < deadline, "changement non signalé après relance");
            std::thread::sleep(Duration::from_millis(50));
        }
        watch.stop();
    }

    #[test]
    fn arbre_et_icones() {
        let (work, _) = workspace("arbre");
        std::fs::create_dir_all(work.join("Maths").join("TD 10")).unwrap();
        std::fs::create_dir_all(work.join("Maths").join("TD 2")).unwrap();
        let dirs = subdirs(&work.join("Maths"), false).unwrap();
        let names: Vec<&str> = dirs.iter().map(|d| d.name.as_str()).collect();
        assert_eq!(
            names,
            ["node_modules", "TD 2", "TD 10"],
            "dossiers seuls, tri naturel"
        );
        assert!(subdirs(&work.join("absent"), false).is_err());

        let listing = browse::list_dir(&work.join("Maths")).unwrap();
        let txt = listing.entries.iter().find(|e| e.name == "fourier.txt").unwrap();
        assert_eq!(IconKey::of(&txt.path, false).as_text(), ".txt");
        if cfg!(windows) {
            let icons = Icons::default();
            let keys = vec!["dir".to_string(), ".txt".to_string()];
            let first = icons.get(&keys);
            assert!(first.iter().all(|i| {
                i.image
                    .as_deref()
                    .is_some_and(|d| d.starts_with("data:image/png;base64,"))
            }));
            assert!(first[1].type_name.is_some());
            // Deuxième demande : depuis le cache, identique.
            assert_eq!(icons.get(&keys)[1].image, first[1].image);
        }
    }

    #[test]
    fn transferts_en_file() {
        let (work, _) = workspace("transferts");
        let dest = work.join("Copie");
        std::fs::create_dir_all(&dest).unwrap();
        std::fs::write(dest.join("Physique.txt"), "déjà là").unwrap();

        let (tx, rx) = std::sync::mpsc::channel::<TransferView>();
        let tx = Mutex::new(tx);
        let notify: TransferNotify = Arc::new(move |v: &TransferView| {
            let _ = tx.lock().unwrap().send(v.clone());
        });
        let transfers = Transfers::default();
        let a = transfers.start(
            vec![work.join("Physique.txt"), work.join("Maths")],
            dest.clone(),
            TransferMode::Copy,
            notify.clone(),
        );
        let b = transfers.start(
            vec![dest.join("Physique.txt")],
            work.join("Maths"),
            TransferMode::Move,
            notify,
        );
        assert_ne!(a, b);
        let mut done = Vec::new();
        while done.len() < 2 {
            let v = rx
                .recv_timeout(Duration::from_secs(20))
                .expect("fin du transfert");
            if v.state == "done" {
                done.push(v);
            }
        }
        let first = done.iter().find(|v| v.id == a).unwrap();
        assert!(first.failures.is_empty(), "{:?}", first.failures);
        assert!(first.targets.iter().any(|t| t.ends_with("Physique (2).txt")));
        assert_eq!(
            std::fs::read_to_string(dest.join("Physique.txt")).unwrap_or_default(),
            "",
            "déplacé par b"
        );
        assert!(dest.join("Maths").join("fourier.txt").exists());
        let second = done.iter().find(|v| v.id == b).unwrap();
        assert!(second.failures.is_empty());
        assert_eq!(
            std::fs::read_to_string(work.join("Maths").join("Physique.txt")).unwrap(),
            "déjà là",
            "le fichier existant a été déplacé, rien n'a été écrasé"
        );
        assert!(!transfers.cancel(a), "fini : plus rien à annuler");
    }

    #[test]
    fn fermeture_pendant_une_copie() {
        let (work, _) = workspace("fermeture");
        let dest = work.join("Copie");
        std::fs::create_dir_all(&dest).unwrap();
        std::fs::write(work.join("gros.bin"), vec![1u8; 64 << 20]).unwrap();
        let (tx, rx) = std::sync::mpsc::channel::<TransferView>();
        let tx = Mutex::new(tx);
        let notify: TransferNotify = Arc::new(move |v: &TransferView| {
            let _ = tx.lock().unwrap().send(v.clone());
        });
        let transfers = Transfers::default();
        transfers.start(
            vec![work.join("gros.bin")],
            dest.clone(),
            TransferMode::Copy,
            notify,
        );
        // Attendre que la copie ait commencé, puis fermer.
        while rx.recv_timeout(Duration::from_secs(10)).expect("début").state != "running" {}
        assert!(transfers.shutdown(Duration::from_secs(5)), "arrêt à temps");
        let left = std::fs::metadata(dest.join("gros.bin")).map(|m| m.len());
        assert!(
            left.is_err() || left.as_ref().is_ok_and(|&n| n == 64 << 20),
            "pas de fichier partiel : {left:?}"
        );
        assert!(work.join("gros.bin").exists());
    }
}
