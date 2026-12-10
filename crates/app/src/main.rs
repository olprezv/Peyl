//! IndexFiles, l'application (jalon 6) : une fenêtre de recherche type
//! Spotlight, ouverte par un raccourci global, qui appelle `indexfiles-core`
//! directement (pas de sous-processus, pas de serveur).
//!
//! Ce fichier ne fait que relier le moteur ([`engine`], sans Tauri) à la
//! fenêtre : commandes appelées par l'interface, raccourci, icône de la zone
//! de notification. Aucun accès réseau : l'interface est servie par le
//! protocole interne de Tauri (`tauri://`), jamais par un serveur local.

// Pas de console en version publiée.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]
#![deny(unsafe_code)]

mod document;
mod engine;
mod explorer;
mod favorites;
mod home;
mod json_file;
mod media;
mod norl_progress;
mod settings;
mod shell;
mod thumbs;
mod trash;
mod window_place;

use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use serde::Serialize;
use tauri::menu::{Menu, MenuItem};
use tauri::tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent};
use tauri::{
    AppHandle, Emitter, Manager, State, WebviewUrl, WebviewWindow, WebviewWindowBuilder, WindowEvent,
};
use tauri_plugin_autostart::ManagerExt as _;
use tauri_plugin_dialog::DialogExt;
use tauri_plugin_global_shortcut::{GlobalShortcutExt, ShortcutState};

use engine::{Engine, SearchResponse, Slot, SnippetView, Status};
use explorer::{
    Crumb, FolderWatch, IconView, Icons, ListOptions, ListingView, PlacesView, PreviewView, TransferMode,
    Transfers,
};
use settings::{Paths, Settings};

/// Argument passé par le lancement au démarrage de Windows : ne pas ouvrir
/// la fenêtre.
const HIDDEN_ARG: &str = "--hidden";
/// Ouvrir l'explorateur (jalon 10), éventuellement sur le chemin qui suit :
/// `indexfiles-app.exe --explorer C:Cours`. Avec `--hidden`, la fenêtre est
/// créée sans être montrée (essais).
const EXPLORER_ARG: &str = "--explorer";
/// Avec `--explorer` : l'accueil (onglet Accueil activé, ou ouvert s'il n'y en
/// a pas). Il l'emporte sur un chemin donné en même temps.
const HOME_ARG: &str = "--home";

/// Ce que l'explorateur doit montrer à sa création ou quand il est rappelé.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(tag = "kind", content = "path", rename_all = "lowercase")]
enum ExploreTarget {
    /// L'accueil (`--explorer --home`).
    Home,
    /// Un dossier, ou un fichier à sélectionner dans son dossier.
    Path(String),
}

/// `Some(cible éventuelle)` si les arguments demandent l'explorateur.
fn explorer_arg(args: &[String]) -> Option<Option<ExploreTarget>> {
    let i = args.iter().position(|a| a == EXPLORER_ARG)?;
    if args.iter().any(|a| a == HOME_ARG) {
        return Some(Some(ExploreTarget::Home));
    }
    Some(
        args.get(i + 1)
            .filter(|a| !a.starts_with("--"))
            .map(|p| ExploreTarget::Path(p.clone())),
    )
}

struct AppState {
    engine: Arc<Engine>,
    paths: Paths,
    settings: Mutex<Settings>,
    /// Une boîte de dialogue est ouverte : la fenêtre perd le focus, mais ne
    /// doit pas se cacher pour autant.
    dialog_open: AtomicBool,
    /// Pourquoi le raccourci n'a pas pu être enregistré (déjà pris…).
    shortcut_error: Mutex<Option<String>>,
    /// Avertissement à la lecture des réglages.
    settings_warning: Mutex<Option<String>>,
    /// Le dossier affiché par l'explorateur, surveillé (jalon 10).
    folders: FolderWatch,
    /// Où ouvrir l'explorateur à sa création (lu une fois par l'interface).
    explore_target: Mutex<Option<ExploreTarget>>,
    /// Jalon 16 : texte reçu par `--search` (Norl), en attendant la fenêtre.
    pending_search: Mutex<Option<String>>,
    /// Jalon 16 : Norl, et quand il a été cherché.
    norl: Mutex<Option<(std::time::Instant, Option<PathBuf>)>>,
    /// Icônes de Windows déjà demandées (jalon 11).
    icons: Icons,
    /// Copies et déplacements, un à la fois (jalon 11).
    transfers: Transfers,
    /// Vignettes et pages de PDF (jalon 14).
    thumbs: Arc<thumbs::Thumbnails>,
    /// Les fichiers montrés tels quels par l'aperçu (jalon 16).
    media: Arc<media::MediaFiles>,
    /// L'accueil modifié par l'utilisateur ; `None` : calculé (jalon 14).
    home: Mutex<Option<home::HomeConfig>>,
    /// Jalon 18 : la place de l'explorateur, suivie au fil des déplacements et
    /// enregistrée dans `fenetre.json` à sa fermeture.
    explorer_place: Mutex<Option<window_place::WindowPlace>>,
    /// Jalon 23 : empreintes et verdicts des fichiers identiques (carte
    /// Téléchargements), gardés d'un appel à l'autre.
    duplicates: Arc<Mutex<indexfiles_core::duplicates::Finder>>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct SettingsView {
    settings: Settings,
    index_dir: String,
    settings_path: String,
    shortcut_error: Option<String>,
    tesseract: Option<String>,
    warning: Option<String>,
    /// La version compilée (numéro, commit, date), montrée en bas des réglages.
    version: String,
}

/// Journal de diagnostic sur stderr, seulement si `INDEXFILES_TRACE` est définie.
/// Le lancement de l'application, pour dater la trace (jalon 16).
static STARTED: std::sync::OnceLock<std::time::Instant> = std::sync::OnceLock::new();

pub(crate) fn trace(what: std::fmt::Arguments<'_>) {
    if std::env::var_os("INDEXFILES_TRACE").is_some() {
        let ms = STARTED.get_or_init(std::time::Instant::now).elapsed().as_millis();
        eprintln!("[indexfiles +{ms} ms] {what}");
    }
}

fn settings_view(state: &AppState) -> SettingsView {
    let settings = state.settings.lock().unwrap().clone();
    SettingsView {
        tesseract: indexfiles_core::extract::ocr::locate(settings.tesseract.as_deref())
            .map(|p| p.display().to_string()),
        settings,
        index_dir: state.engine.index_dir().display().to_string(),
        settings_path: state.paths.settings().display().to_string(),
        shortcut_error: state.shortcut_error.lock().unwrap().clone(),
        warning: state.settings_warning.lock().unwrap().clone(),
        version: version_label(
            env!("CARGO_PKG_VERSION"),
            env!("PEYL_COMMIT"),
            env!("PEYL_COMMIT_DATE"),
            !env!("PEYL_DIRTY").is_empty(),
        ),
    }
}

/// « 0.1.0 · a1b2c3d du 2026-12-09 » : le numéro seul ne change pas d'une compilation à
/// l'autre, le commit dit laquelle est installée (`build.rs`).
fn version_label(number: &str, commit: &str, date: &str, dirty: bool) -> String {
    let mut label = format!("{number} · {commit}");
    if !date.is_empty() {
        label.push_str(&format!(" du {date}"));
    }
    if dirty {
        label.push_str(" + modifications non commitées");
    }
    label
}

#[tauri::command(async)]
fn search(state: State<'_, AppState>, seq: u64, query: String) -> SearchResponse {
    let response = state.engine.search(seq, &query);
    trace(format_args!(
        "search #{seq} : {} résultat(s) en {} µs",
        response.total, response.micros
    ));
    response
}

#[tauri::command(async)]
fn snippets(state: State<'_, AppState>, seq: u64, docs: Vec<u32>) -> Vec<SnippetView> {
    let snippets = state.engine.snippets(seq, &docs);
    trace(format_args!(
        "snippets #{seq} : {} demandé(s), {} rendu(s)",
        docs.len(),
        snippets.len()
    ));
    snippets
}

#[tauri::command(async)]
fn status(state: State<'_, AppState>) -> Status {
    let status = state.engine.status();
    trace(format_args!(
        "status : {:?}, {} document(s)",
        status.phase, status.docs
    ));
    status
}

#[tauri::command]
fn get_settings(state: State<'_, AppState>) -> SettingsView {
    settings_view(&state)
}

/// Enregistre les réglages et applique ce qui a changé. Un autre dossier ou
/// une autre option OCR reconstruit l'index : l'interface demande
/// confirmation avant d'appeler.
#[tauri::command(async)]
fn save_settings(
    app: AppHandle,
    state: State<'_, AppState>,
    mut settings: Settings,
) -> Result<SettingsView, String> {
    settings = settings.normalized();
    let previous = state.settings.lock().unwrap().clone();
    // Jalon 18 : plusieurs dossiers. Un dossier nouveau doit exister ; un
    // dossier déjà indexé et introuvable (disque débranché) peut rester.
    let mut roots = Vec::with_capacity(settings.roots.len());
    for root in &settings.roots {
        if !root.is_dir() && !previous.roots.contains(root) {
            return Err(format!("« {} » n'est pas un dossier", root.display()));
        }
        let root = if root.is_dir() {
            engine::disk_path(root)
        } else {
            root.clone()
        };
        if !roots.contains(&root) {
            roots.push(root);
        }
    }
    indexfiles_core::store::check_roots(&roots)?;
    settings.roots = roots;
    settings.excludes.retain(|e| !e.trim().is_empty());
    settings
        .save(&state.paths.settings())
        .map_err(|e| e.to_string())?;
    *state.settings.lock().unwrap() = settings.clone();
    *state.settings_warning.lock().unwrap() = None;
    if previous.shortcut != settings.shortcut {
        register_shortcut(&app, &settings.shortcut);
    }
    if previous.autostart != settings.autostart {
        let autolaunch = app.autolaunch();
        let result = if settings.autostart {
            autolaunch.enable()
        } else {
            autolaunch.disable()
        };
        result.map_err(|e| format!("lancement au démarrage : {e}"))?;
    }
    if previous.index_changes(&settings) {
        state.engine.configure(&settings);
    }
    Ok(settings_view(&state))
}

/// Déplace l'index (jalon 18). `dest` : le dossier choisi ; s'il n'est pas
/// vide, l'index va dans un sous-dossier `IndexFiles` (qui doit, lui, être
/// vide ou absent). L'indexation est arrêtée pendant la copie, puis reprend.
#[tauri::command(async)]
fn move_index(state: State<'_, AppState>, dest: String) -> Result<SettingsView, String> {
    let dest = PathBuf::from(dest.trim());
    if !dest.is_absolute() {
        return Err(format!("« {} » n'est pas un chemin complet", dest.display()));
    }
    let empty = std::fs::read_dir(&dest).map_or(true, |mut e| e.next().is_none());
    let target = if empty { dest } else { dest.join("IndexFiles") };
    let moved = state.engine.move_index(&state.paths.data, &target)?;
    trace(format_args!(
        "index déplacé vers {} ({} fichiers, {} octets)",
        moved.to.display(),
        moved.files,
        moved.bytes
    ));
    let mut view = settings_view(&state);
    view.warning = moved.leftover;
    Ok(view)
}

/// Boîte de dialogue « choisir un dossier ».
#[tauri::command(async)]
fn pick_folder(app: AppHandle, window: WebviewWindow, state: State<'_, AppState>) -> Option<String> {
    state.dialog_open.store(true, Ordering::SeqCst);
    // Jalon 14 : la boîte appartient à la fenêtre qui l'a demandée (les
    // réglages, ou l'accueil de l'explorateur), qui reprend ensuite le focus.
    let picked = app.dialog().file().set_parent(&window).blocking_pick_folder();
    state.dialog_open.store(false, Ordering::SeqCst);
    let _ = window.set_focus();
    picked
        .and_then(|p| p.into_path().ok())
        .map(|p| p.display().to_string())
}

#[tauri::command(async)]
fn open_file(
    app: AppHandle,
    state: State<'_, AppState>,
    path: String,
    reveal: bool,
    at: Option<At>,
) -> Result<(), String> {
    let path = PathBuf::from(path);
    if !state.engine.is_known(&path) {
        return Err("ce fichier n'est pas dans le dossier indexé".into());
    }
    let result = if reveal {
        shell::reveal(&path)
    } else {
        shell::open_at(&path, at.and_then(At::location)).map(drop)
    };
    result.map_err(|e| e.to_string())?;
    hide(&app);
    Ok(())
}

/// Où ouvrir un document (jalon 11) : la page d'un PDF ou la ligne d'un texte,
/// telles que la recherche les a trouvées.
#[derive(serde::Deserialize)]
struct At {
    page: Option<u32>,
    line: Option<u32>,
}

impl At {
    fn location(self) -> Option<indexfiles_core::location::Location> {
        use indexfiles_core::location::Location;
        self.page.map(Location::Page).or(self.line.map(Location::Line))
    }
}

#[tauri::command]
fn hide_window(app: AppHandle) {
    hide(&app);
}

// ---------------------------------------------------------------------------
// Explorateur (jalon 10)
// ---------------------------------------------------------------------------

/// Le contenu d'un dossier. Le dossier est surveillé **avant** d'être lu :
/// un changement survenu pendant la lecture sera signalé (`dir-changed`).
#[tauri::command(async)]
fn explorer_list(
    app: AppHandle,
    state: State<'_, AppState>,
    path: String,
    options: ListOptions,
) -> Result<ListingView, String> {
    let path = explorer::parse_location(&path)?;
    // Le dossier tel que la liste l'écrira (casse de l'index) : c'est lui que
    // l'interface compare au chemin reçu avec `dir-changed`.
    let (dir, _) = explorer::resolve(&state.engine, &path);
    let handle = app.clone();
    let on_change: explorer::DirChanged = Arc::new(move |d: &std::path::Path| {
        let _ = handle.emit_to(EXPLORER, "dir-changed", d.display().to_string());
    });
    let previous = state.folders.current();
    state.folders.watch(&dir, on_change.clone());
    let listing = explorer::list(&state.engine, &path, &options);
    // Navigation impossible (accès refusé…) : l'interface garde l'ancien dossier
    // à l'écran, qui doit rester surveillé.
    if listing.is_err()
        && let Some(previous) = previous
    {
        state.folders.watch(&previous, on_change);
    }
    trace(format_args!(
        "explorer_list {} : {}",
        path.display(),
        match &listing {
            Ok(l) => format!("{} entrée(s)", l.entries.len()),
            Err(e) => e.clone(),
        }
    ));
    listing
}

/// Les téléchargements de Norl en cours (`downloads-progress.json`, lu sur le
/// disque, jamais par le réseau).
#[tauri::command(async)]
fn downloads_progress() -> Vec<norl_progress::ProgressItem> {
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0.0, |d| d.as_millis() as f64);
    norl_progress::read(now)
}

/// Jalon 23 : des fichiers au contenu identique dans un dossier
/// (Téléchargements), comparés octet par octet.
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct DuplicatesView {
    groups: Vec<DuplicateGroup>,
    /// La lecture n'est pas finie (budget atteint) : redemander plus tard.
    partial: bool,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct DuplicateGroup {
    keep: String,
    copies: Vec<String>,
    size: u64,
}

/// La lecture se fait dans un thread à part, en priorité basse (CPU et
/// disque) : la carte d'accueil ne doit pas gêner le reste de la machine.
#[tauri::command(async)]
fn downloads_duplicates(state: State<'_, AppState>, path: String) -> Result<DuplicatesView, String> {
    use indexfiles_core::duplicates;
    let dir = explorer::parse_location(&path)?;
    let finder = Arc::clone(&state.duplicates);
    let started = std::time::Instant::now();
    let found = std::thread::Builder::new()
        .name("doublons".into())
        .spawn(move || {
            let _ = indexfiles_core::watch::background_thread();
            let now = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map_or(0, |d| d.as_nanos() as u64);
            let candidates = duplicates::candidates_in(&dir, now).map_err(|e| e.to_string())?;
            let mut finder = finder.lock().unwrap_or_else(|e| e.into_inner());
            Ok::<_, String>(finder.find(&candidates, duplicates::Limits::default()))
        })
        .map_err(|e| e.to_string())?
        .join()
        .map_err(|_| "la recherche de doublons a échoué".to_string())??;
    trace(format_args!(
        "doublons : {} groupe(s){} en {:?}",
        found.groups.len(),
        if found.partial { ", lecture à finir" } else { "" },
        started.elapsed()
    ));
    let text = |p: &std::path::Path| p.to_string_lossy().into_owned();
    Ok(DuplicatesView {
        groups: found
            .groups
            .iter()
            .map(|g| DuplicateGroup {
                keep: text(&g.keep),
                copies: g.copies.iter().map(|c| text(c)).collect(),
                size: g.size,
            })
            .collect(),
        partial: found.partial,
    })
}

/// Jalon 22 : le contenu d'un dossier, **sans** le surveiller ni changer le
/// dossier surveillé (la carte Téléchargements de l'accueil).
#[tauri::command(async)]
fn explorer_peek(
    state: State<'_, AppState>,
    path: String,
    options: ListOptions,
) -> Result<ListingView, String> {
    let path = explorer::parse_location(&path)?;
    explorer::list(&state.engine, &path, &options)
}

#[tauri::command(async)]
fn explorer_places(state: State<'_, AppState>) -> PlacesView {
    explorer::places(&state.engine)
}

/// La recherche de l'explorateur : dans le dossier affiché s'il est indexé,
/// sinon dans tout l'index (`scope` le dit à l'interface).
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct ExplorerSearch {
    scope: Option<String>,
    #[serde(flatten)]
    response: SearchResponse,
}

#[tauri::command(async)]
fn explorer_search(state: State<'_, AppState>, seq: u64, query: String, dir: String) -> ExplorerSearch {
    let shown = explorer::parse_location(&dir).ok().filter(|d| d.is_dir());
    let scope = shown
        .as_deref()
        .and_then(|d| explorer::search_scope(&state.engine, d));
    // Jalon 17 : un dossier hors de l'index est parcouru pour ses noms.
    let shown = shown.map(|d| engine::disk_path(&d));
    let response = state
        .engine
        .search_in(Slot::Explorer, seq, &query, scope.as_deref(), shown.as_deref());
    trace(format_args!(
        "explorer_search #{seq} : {} + {} par nom en {} µs",
        response.total, response.names_total, response.micros
    ));
    ExplorerSearch {
        scope: scope.map(|s| s.display().to_string()),
        response,
    }
}

#[tauri::command(async)]
fn explorer_snippets(state: State<'_, AppState>, seq: u64, docs: Vec<u32>) -> Vec<SnippetView> {
    state.engine.snippets_in(Slot::Explorer, seq, &docs)
}

#[tauri::command(async)]
fn explorer_preview(state: State<'_, AppState>, seq: u64, path: String) -> PreviewView {
    explorer::preview(&state.engine, &state.media, seq, std::path::Path::new(&path))
}

#[tauri::command(async)]
fn explorer_rename(path: String, name: String) -> Result<String, String> {
    explorer::rename(std::path::Path::new(&path), &name)
}

#[tauri::command(async)]
fn explorer_new_folder(dir: String) -> Result<String, String> {
    explorer::create_folder(std::path::Path::new(&dir))
}

/// Envoie à la Corbeille, après confirmation dans l'interface. Jamais de
/// suppression définitive : voir `indexfiles_core::browse::recycle`.
/// Jalon 17 : ouvre la Corbeille de Windows. Jalon 18 : IndexFiles la montre
/// lui-même (`trash.rs`) ; ce bouton reste, pour celle de Windows.
#[tauri::command(async)]
fn explorer_recycle_bin() -> Result<(), String> {
    shell::recycle_bin().map_err(|e| format!("Corbeille introuvable : {e}"))
}

#[tauri::command(async)]
fn explorer_recycle(state: State<'_, AppState>, paths: Vec<String>) -> Result<(), String> {
    let paths: Vec<PathBuf> = paths.into_iter().map(PathBuf::from).collect();
    let result = explorer::recycle(&paths);
    // Jalon 16 : leurs vignettes ne restent pas dans le cache (sur le disque,
    // un parcours des en-têtes : en arrière-plan).
    if result.is_ok() {
        let gone: Vec<PathBuf> = paths.iter().filter(|p| !p.exists()).cloned().collect();
        if !gone.is_empty() {
            let thumbs = state.thumbs.clone();
            std::thread::spawn(move || thumbs.forget_files(&gone));
        }
    }
    trace(format_args!(
        "explorer_recycle {} élément(s) : {result:?}",
        paths.len()
    ));
    result
}

/// Ouvre un fichier ou un dossier comme un double-clic, ou le montre dans
/// l'Explorateur de Windows (`reveal`). Contrairement à `open_file`, aucun
/// lien avec l'index : l'explorateur ouvre ce qu'il affiche.
#[tauri::command(async)]
fn open_path(path: String, reveal: bool, at: Option<At>) -> Result<(), String> {
    let path = explorer::parse_location(&path)?;
    let result = match at.and_then(At::location) {
        _ if reveal => shell::reveal(&path),
        Some(at) if path.is_file() => shell::open_at(&path, Some(at)).map(drop),
        _ => shell::launch(&path),
    };
    result.map_err(|e| e.to_string())
}

/// Les icônes de Windows de ces clés (`dir`, `.pdf`, chemin d'un `.exe`).
#[tauri::command(async)]
fn explorer_icons(state: State<'_, AppState>, keys: Vec<String>) -> Vec<IconView> {
    let icons = state.icons.get(&keys);
    trace(format_args!(
        "explorer_icons : {} demandée(s), {} image(s)",
        keys.len(),
        icons.iter().filter(|i| i.image.is_some()).count()
    ));
    icons
}

/// Jalon 14 : les vignettes de ces fichiers (Windows, ou le moteur PDF de
/// Windows), dans un carré de `size` pixels. `generation` : une plus récente
/// périme les demandes encore en file.
#[tauri::command(async)]
fn explorer_thumbnails(
    state: State<'_, AppState>,
    generation: u64,
    paths: Vec<String>,
    size: u32,
) -> Vec<thumbs::ThumbView> {
    let started = std::time::Instant::now();
    let views = state.thumbs.thumbnails(generation, &paths, size);
    trace(format_args!(
        "explorer_thumbnails #{generation} : {} demandée(s), {} image(s), {} ms",
        paths.len(),
        views.iter().filter(|v| v.image.is_some()).count(),
        started.elapsed().as_millis()
    ));
    views
}

/// Jalon 14 : une page de PDF, pour l'aperçu en grand.
#[tauri::command(async)]
fn explorer_pdf_page(state: State<'_, AppState>, path: String, page: u32, size: u32) -> thumbs::PageView {
    state.thumbs.pdf_page(&path, page, size)
}

// ---------------------------------------------------------------------------
// Jalon 16 : le lien avec Norl, le navigateur de l'auteur.
// ---------------------------------------------------------------------------

/// `indexfiles-app --search "texte"` : la fenêtre de recherche, déjà remplie
/// (lancé par Norl, mot-clé `!f`).
const SEARCH_ARG: &str = "--search";

fn search_arg(args: &[String]) -> Option<String> {
    let i = args.iter().position(|a| a == SEARCH_ARG)?;
    let text: String = args
        .get(i + 1)?
        .chars()
        .filter(|c| !c.is_control())
        .take(500)
        .collect();
    (!text.trim().is_empty()).then_some(text)
}

/// Montre la fenêtre de recherche avec ce texte.
fn show_search(app: &AppHandle, text: String) {
    if let Some(state) = app.try_state::<AppState>() {
        *state.pending_search.lock().unwrap() = Some(text.clone());
    }
    show(app, "search");
    let _ = app.emit_to("main", "search-text", text);
}

/// Le texte de recherche reçu au lancement (la fenêtre n'était pas prête).
#[tauri::command]
fn take_search(state: State<'_, AppState>) -> Option<String> {
    state.pending_search.lock().unwrap().take()
}

/// Norl, s'il est installé (relu au plus toutes les 30 secondes).
fn norl(state: &AppState) -> Option<PathBuf> {
    let mut cached = state.norl.lock().unwrap();
    if let Some((when, path)) = cached.as_ref()
        && when.elapsed() < std::time::Duration::from_secs(30)
    {
        return path.clone();
    }
    let path = indexfiles_core::web::norl();
    *cached = Some((std::time::Instant::now(), path.clone()));
    path
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct OriginView {
    host: Option<String>,
    page_url: Option<String>,
    file_url: Option<String>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct WebInfo {
    /// Norl est installé.
    norl: bool,
    /// Norl sait ouvrir ce fichier (`.html`, raccourci `.url`).
    opens: bool,
    /// La page d'où le fichier a été téléchargé, si Windows l'a gardée.
    origin: Option<OriginView>,
}

/// Ce que le navigateur peut faire de ce fichier.
#[tauri::command(async)]
fn web_info(state: State<'_, AppState>, path: String) -> WebInfo {
    let path = PathBuf::from(path);
    WebInfo {
        norl: norl(&state).is_some(),
        opens: indexfiles_core::web::target_for(&path).is_some(),
        origin: indexfiles_core::web::download_origin(&path).map(|o| OriginView {
            host: o.host(),
            page_url: o.page_url,
            file_url: o.file_url,
        }),
    }
}

/// Ouvre une adresse web (`url`) ou un fichier que Norl sait ouvrir (`path`)
/// dans Norl ; sans Norl, une adresse s'ouvre dans le navigateur par défaut.
#[tauri::command(async)]
fn open_web(state: State<'_, AppState>, path: Option<String>, url: Option<String>) -> Result<(), String> {
    use indexfiles_core::web::{self, Target};
    let target = match (url, path) {
        (Some(url), _) if web::is_web_url(&url) => Target::Url(url),
        (Some(_), _) => return Err("adresse refusée (seulement http et https)".into()),
        (None, Some(path)) => {
            web::target_for(std::path::Path::new(&path)).ok_or("Norl ne sait pas ouvrir ce fichier")?
        }
        (None, None) => return Err("rien à ouvrir".into()),
    };
    let result = match norl(&state) {
        Some(exe) => web::command(&exe, &target)
            .ok_or_else(|| "adresse refusée".to_string())?
            .spawn()
            .map(|_| ()),
        // Sans Norl : le navigateur par défaut de Windows (une adresse
        // vérifiée, passée seule à l'Explorateur), ou le programme associé.
        None => match &target {
            Target::Url(url) => std::process::Command::new("explorer.exe")
                .arg(url)
                .spawn()
                .map(|_| ()),
            Target::Html(path) => {
                return open_path(path.display().to_string(), false, None);
            }
        },
    };
    trace(format_args!("open_web {target:?} : {result:?}"));
    result.map_err(|e| e.to_string())
}

/// Jalon 16 : l'aperçu Office maison (DOCX, PPTX, XLSX lus sans Office).
#[tauri::command(async)]
fn explorer_document(state: State<'_, AppState>, path: String) -> Result<document::DocumentView, String> {
    let started = std::time::Instant::now();
    let view = document::view(std::path::Path::new(&path), &state.media);
    trace(format_args!(
        "explorer_document {path} : {} en {} ms",
        match &view {
            Ok(v) => format!("{} section(s)", v.sections.len()),
            Err(e) => e.clone(),
        },
        started.elapsed().as_millis()
    ));
    view
}

/// Jalon 16 : l'adresse d'une photo, d'une vidéo ou d'un son pour l'aperçu en
/// grand (protocole `ifmedia`), ou `None`.
#[tauri::command(async)]
fn media_url(state: State<'_, AppState>, path: String) -> Option<String> {
    state.media.url(std::path::Path::new(&path))
}

/// Jalon 16 : les mesures de l'interface sont-elles demandées ? (`INDEXFILES_TRACE`,
/// et `INDEXFILES_PERF=defile` pour un défilement automatique.) Jalon 17 :
/// `INDEXFILES_PERF` est une liste séparée par des virgules ; `vue=large` (ou
/// `small`, `compact`, `list`) impose la vue de l'explorateur pendant l'essai,
/// sans l'enregistrer : le profil WebView2 (et son `localStorage`) est celui de
/// l'application installée, quel que soit `INDEXFILES_DATA_DIR`.
#[derive(Serialize, Debug, PartialEq)]
struct PerfMode {
    trace: bool,
    scroll: bool,
    view: Option<String>,
}

fn parse_perf(trace: bool, perf: &str) -> PerfMode {
    let mut mode = PerfMode {
        trace,
        scroll: false,
        view: None,
    };
    for token in perf.split(',').map(str::trim) {
        if token == "defile" {
            mode.scroll = true;
        } else if let Some(view) = token.strip_prefix("vue=")
            && ["large", "small", "compact", "list"].contains(&view)
        {
            mode.view = Some(view.to_string());
        }
    }
    mode
}

#[tauri::command]
fn perf_mode() -> PerfMode {
    parse_perf(
        std::env::var_os("INDEXFILES_TRACE").is_some(),
        &std::env::var("INDEXFILES_PERF").unwrap_or_default(),
    )
}

#[cfg(test)]
mod version_tests {
    use super::version_label;

    #[test]
    fn numero_commit_et_date() {
        assert_eq!(
            version_label("0.1.0", "a1b2c3d", "2026-12-09", false),
            "0.1.0 · a1b2c3d du 2026-12-09"
        );
    }

    #[test]
    fn modifications_non_commitees_signalees() {
        assert_eq!(
            version_label("0.1.0", "a1b2c3d", "2026-12-09", true),
            "0.1.0 · a1b2c3d du 2026-12-09 + modifications non commitées"
        );
    }

    #[test]
    fn sans_git() {
        assert_eq!(version_label("0.1.0", "inconnu", "", false), "0.1.0 · inconnu");
    }

    #[test]
    fn la_compilation_a_bien_recu_le_commit() {
        assert!(!env!("PEYL_COMMIT").is_empty());
    }
}

#[cfg(test)]
mod perf_tests {
    use super::parse_perf;

    #[test]
    fn liste_de_mesures() {
        let m = parse_perf(true, "defile,vue=large");
        assert!(m.trace && m.scroll);
        assert_eq!(m.view.as_deref(), Some("large"));
        let m = parse_perf(false, "vue=grille");
        assert!(!m.scroll && m.view.is_none());
        assert!(!parse_perf(false, "").scroll);
    }
}

/// Jalon 16 : une mesure de l'interface, dans la trace.
#[tauri::command]
fn perf_log(message: String) {
    trace(format_args!(
        "ui : {}",
        message.chars().take(300).collect::<String>()
    ));
}

/// Jalon 15 : le cache des vignettes sur le disque (nombre d'images, octets).
#[tauri::command(async)]
fn thumbs_cache_info(state: State<'_, AppState>) -> (u64, u64) {
    state.thumbs.disk_usage()
}

/// Jalon 15 : vide le cache des vignettes (mémoire et disque).
#[tauri::command(async)]
fn thumbs_cache_clear(state: State<'_, AppState>) -> Result<(u64, u64), String> {
    state.thumbs.clear().map_err(|e| e.to_string())?;
    Ok(state.thumbs.disk_usage())
}

/// Jalon 14 : l'accueil (dossiers d'accès direct, dossiers de cours, lecteurs).
#[tauri::command(async)]
fn home_get(state: State<'_, AppState>) -> home::HomeView {
    home_view(&state)
}

fn home_view(state: &AppState) -> home::HomeView {
    let saved = state.home.lock().unwrap().clone();
    let customized = saved.is_some();
    let config = saved
        .unwrap_or_else(|| home::HomeConfig::defaults(state.engine.roots().first().map(PathBuf::as_path)));
    home::view(&config, customized, explorer::places(&state.engine).drives)
}

/// Jalon 14 : enregistre l'accueil modifié par l'utilisateur.
#[tauri::command(async)]
fn home_save(state: State<'_, AppState>, config: home::HomeConfig) -> Result<home::HomeView, String> {
    let config = config.cleaned();
    config.save(&state.paths.home()).map_err(|e| e.to_string())?;
    *state.home.lock().unwrap() = Some(config);
    Ok(home_view(&state))
}

/// Jalon 14 : revient à l'accueil calculé (le fichier est retiré).
#[tauri::command(async)]
fn home_reset(state: State<'_, AppState>) -> Result<home::HomeView, String> {
    match std::fs::remove_file(state.paths.home()) {
        Ok(()) => {}
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
        Err(e) => return Err(e.to_string()),
    }
    *state.home.lock().unwrap() = None;
    Ok(home_view(&state))
}

/// Jalon 25 : les favoris de l'explorateur, dans l'ordre choisi.
#[tauri::command(async)]
fn favorites_get(state: State<'_, AppState>) -> Vec<favorites::FavoriteView> {
    favorites::view(&favorites::Favorites::load(&state.paths.favorites()))
}

/// Jalon 25 : enregistre la liste entière (ajout, retrait, nouvel ordre).
#[tauri::command(async)]
fn favorites_save(
    state: State<'_, AppState>,
    paths: Vec<PathBuf>,
) -> Result<Vec<favorites::FavoriteView>, String> {
    let favorites = favorites::Favorites { paths }.cleaned();
    favorites
        .save(&state.paths.favorites())
        .map_err(|e| e.to_string())?;
    Ok(favorites::view(&favorites))
}

/// Jalon 14 : la carte d'un dossier de l'accueil (nombre de fichiers, récents).
#[tauri::command(async)]
fn home_card(path: String, recent: usize) -> home::CardView {
    home::card(std::path::Path::new(&path), recent)
}

/// Les sous-dossiers, pour le volet d'arbre.
#[tauri::command(async)]
fn explorer_subdirs(path: String, show_hidden: bool) -> Result<Vec<Crumb>, String> {
    let dirs = explorer::subdirs(&explorer::parse_location(&path)?, show_hidden);
    trace(format_args!(
        "explorer_subdirs {path} : {}",
        dirs.as_ref()
            .map_or_else(Clone::clone, |d| format!("{} dossier(s)", d.len()))
    ));
    dirs
}

/// Copier ou déplacer (coller, glisser-déposer) : mis en file, la
/// progression arrive par l'événement `transfer`. Jamais d'écrasement.
#[tauri::command(async)]
fn explorer_transfer(
    app: AppHandle,
    state: State<'_, AppState>,
    sources: Vec<String>,
    dest: String,
    mode: TransferMode,
) -> Result<u64, String> {
    let dest = explorer::parse_location(&dest)?;
    let sources = sources
        .iter()
        .map(|s| explorer::parse_location(s))
        .collect::<Result<Vec<_>, _>>()?;
    let notify: explorer::TransferNotify = Arc::new(move |view| {
        let _ = app.emit_to(EXPLORER, "transfer", view);
    });
    let id = state.transfers.start(sources, dest, mode, notify);
    trace(format_args!("explorer_transfer #{id} ({mode:?})"));
    Ok(id)
}

#[tauri::command]
fn explorer_cancel_transfer(state: State<'_, AppState>, id: u64) -> bool {
    state.transfers.cancel(id)
}

// --- Jalon 18 : le presse-papiers de Windows pour les fichiers. `async` :
// l'ouverture du presse-papiers peut attendre un autre programme.

#[tauri::command(async)]
fn explorer_clipboard_state() -> explorer::ClipboardView {
    explorer::clipboard_state()
}

#[tauri::command(async)]
fn explorer_clipboard_read() -> Result<explorer::ClipboardView, String> {
    let view = explorer::clipboard_read();
    trace(format_args!(
        "explorer_clipboard_read : {}",
        view.as_ref().map_or_else(Clone::clone, |v| format!(
            "{} fichier(s), {:?}",
            v.paths.len(),
            v.mode
        ))
    ));
    view
}

#[tauri::command(async)]
fn explorer_clipboard_write(app: AppHandle, paths: Vec<String>, mode: TransferMode) -> Result<u32, String> {
    // La fenêtre de l'explorateur devient propriétaire du presse-papiers.
    #[cfg(windows)]
    let owner = app
        .get_webview_window(EXPLORER)
        .and_then(|w| w.hwnd().ok())
        .map(|h| h.0 as isize);
    #[cfg(not(windows))]
    let owner = {
        let _ = &app;
        None
    };
    let seq = explorer::clipboard_write(owner, &paths, mode);
    trace(format_args!(
        "explorer_clipboard_write {} fichier(s) ({mode:?}) : {seq:?}",
        paths.len()
    ));
    seq
}

#[tauri::command(async)]
fn explorer_clipboard_clear(seq: u32) -> Result<bool, String> {
    explorer::clipboard_clear(seq)
}

/// Depuis la fenêtre de recherche : ouvre l'explorateur sur ce fichier (son
/// dossier, fichier sélectionné), ou sur le dossier indexé.
#[tauri::command(async)]
fn open_explorer(app: AppHandle, path: Option<String>) -> Result<(), String> {
    hide(&app);
    show_explorer(&app, path.map(ExploreTarget::Path), true).map_err(|e| e.to_string())
}

/// Depuis l'explorateur (jalon 12) : les réglages, dans la petite fenêtre
/// (dossier indexé, OCR, raccourci, lancement au démarrage).
#[tauri::command]
fn open_settings(app: AppHandle) {
    show(&app, "settings");
}

/// Ce qu'il faut ouvrir au démarrage de l'explorateur (une seule fois) :
/// `{ kind: "path", path }` ou `{ kind: "home" }`.
#[tauri::command]
fn explorer_target(state: State<'_, AppState>) -> Option<ExploreTarget> {
    state.explore_target.lock().unwrap().take()
}

const EXPLORER: &str = "explorer";

/// Comme [`show_explorer`], depuis un gestionnaire d'événement (menu de la zone de
/// notification, deuxième instance) : sous Windows, créer une fenêtre **dans** un
/// gestionnaire d'événement bloque l'application (documentation de
/// `WebviewWindowBuilder::new`, « Known issues »). On la crée donc dans un thread à part.
fn spawn_explorer(app: &AppHandle, path: Option<ExploreTarget>, visible: bool) {
    let app = app.clone();
    let spawned = std::thread::Builder::new()
        .name("indexfiles-explorer".into())
        .spawn(move || {
            if let Err(e) = show_explorer(&app, path, visible) {
                trace(format_args!("explorateur : {e}"));
            }
        });
    if let Err(e) = spawned {
        trace(format_args!("explorateur : {e}"));
    }
}

/// Montre l'explorateur, créé à la première demande. Fermé, il est détruit
/// (pas seulement caché) : sa page ne reste pas en mémoire.
fn show_explorer(app: &AppHandle, path: Option<ExploreTarget>, visible: bool) -> tauri::Result<()> {
    trace(format_args!("explorateur demandé"));
    if let Some(window) = app.get_webview_window(EXPLORER) {
        // `explore` garde sa charge d'avant (un chemin) ; l'accueil a son
        // propre événement, sans charge.
        match path {
            Some(ExploreTarget::Path(path)) => {
                let _ = app.emit_to(EXPLORER, "explore", path);
            }
            Some(ExploreTarget::Home) => {
                let _ = app.emit_to(EXPLORER, "explore-home", ());
            }
            None => {}
        }
        if visible {
            let _ = window.unminimize();
            let _ = window.show();
            let _ = window.set_focus();
        }
        return Ok(());
    }
    if let Some(state) = app.try_state::<AppState>() {
        *state.explore_target.lock().unwrap() = path;
    }
    // Mêmes arguments que la fenêtre principale, obligatoirement : WebView2
    // refuse deux jeux d'arguments pour un même dossier de données, et ce
    // sont eux qui coupent le réseau (voir docs/jalon6.md).
    let args = app
        .config()
        .app
        .windows
        .iter()
        .find(|w| w.label == "main")
        .and_then(|w| w.additional_browser_args.clone());
    // Jalon 18 : la place retenue, si elle retombe sur un écran branché.
    let place = remembered_place(app);
    let mut builder = WebviewWindowBuilder::new(app, EXPLORER, WebviewUrl::App("index.html".into()))
        .title("Peyl")
        .inner_size(1120.0, 720.0)
        .min_inner_size(640.0, 400.0)
        // Le glisser-déposer HTML de la page (jalon 11) : sans cette option, Tauri
        // intercepte les dépôts pour ses propres événements.
        .disable_drag_drop_handler();
    builder = match place {
        // Créée cachée, placée en pixels physiques, puis montrée : le
        // constructeur ne prend que des pixels logiques, dont la conversion
        // dépend de l'écran d'arrivée.
        Some(_) => builder.visible(false).focused(false),
        None => builder.center().visible(visible).focused(visible),
    };
    if let Some(args) = &args {
        builder = builder.additional_browser_args(args);
    }
    let window = builder.build()?;
    if let Some(place) = place {
        // La position d'abord : arrivée sur un écran d'une autre échelle,
        // Windows redimensionne la fenêtre ; la taille vient ensuite.
        let _ = window.set_position(tauri::PhysicalPosition::new(place.x, place.y));
        let _ = window.set_size(tauri::PhysicalSize::new(place.width, place.height));
        if visible {
            if place.maximized {
                let _ = window.maximize();
            }
            let _ = window.show();
            let _ = window.set_focus();
        }
    }
    trace(format_args!("explorateur créé"));
    Ok(())
}

/// La place enregistrée de l'explorateur, si sa barre de titre retombe sur l'un
/// des écrans branchés (zones de travail, sans la barre des tâches).
fn remembered_place(app: &AppHandle) -> Option<window_place::WindowPlace> {
    let place = (*app.try_state::<AppState>()?.explorer_place.lock().unwrap())?;
    let screens = screens(app);
    let fits = place.fits(&screens);
    trace(format_args!(
        "explorateur : place retenue {place:?}, à l'écran : {fits}"
    ));
    fits.then(|| place.clamped(&screens))
}

/// Les zones de travail des écrans branchés (sans la barre des tâches).
fn screens(app: &AppHandle) -> Vec<window_place::Rect> {
    app.available_monitors()
        .unwrap_or_default()
        .iter()
        .map(|m| {
            let area = m.work_area();
            window_place::Rect {
                x: area.position.x,
                y: area.position.y,
                width: area.size.width,
                height: area.size.height,
            }
        })
        .collect()
}

/// Suit la place de l'explorateur à chaque déplacement ou redimensionnement.
/// Agrandie, on garde la dernière place normale (celle que la restauration
/// retrouvera) ; réduite, rien ne change.
fn track_place(window: &tauri::Window) {
    if window.is_minimized().unwrap_or(true) {
        return;
    }
    let Some(state) = window.app_handle().try_state::<AppState>() else {
        return;
    };
    let maximized = window.is_maximized().unwrap_or(false);
    let mut place = state.explorer_place.lock().unwrap();
    if maximized {
        if let Some(p) = place.as_mut() {
            p.maximized = true;
        }
        return;
    }
    let (Ok(pos), Ok(size)) = (window.outer_position(), window.inner_size()) else {
        return;
    };
    let next = window_place::WindowPlace {
        x: pos.x,
        y: pos.y,
        width: size.width,
        height: size.height,
        maximized: false,
    };
    // Le `Moved` d'un agrandissement arrive avant que la fenêtre soit notée
    // agrandie : un rectangle qui couvre l'écran n'est pas une place normale.
    let kept = next.sane() && !next.covers_screen(&screens(window.app_handle()));
    trace(format_args!("explorateur : place {next:?}, retenue : {kept}"));
    if kept {
        *place = Some(next);
    }
}

/// Écrit `fenetre.json` (à la fermeture de l'explorateur, et en quittant).
fn save_place(app: &AppHandle) {
    let Some(state) = app.try_state::<AppState>() else {
        return;
    };
    let place = *state.explorer_place.lock().unwrap();
    if let Some(Err(e)) = place.map(|p| p.save(&state.paths.window_place())) {
        trace(format_args!("fenetre.json : {e}"));
    }
}

fn main_window(app: &AppHandle) -> Option<WebviewWindow> {
    app.get_webview_window("main")
}

fn hide(app: &AppHandle) {
    if let Some(window) = main_window(app) {
        let _ = window.hide();
    }
}

/// Montre la fenêtre, au premier plan, et prévient l'interface (qui met le
/// curseur dans le champ de recherche).
fn show(app: &AppHandle, view: &str) {
    let Some(window) = main_window(app) else { return };
    if let Some(state) = app.try_state::<AppState>() {
        state.engine.retry_writer();
    }
    let _ = window.center();
    let _ = window.show();
    let _ = window.unminimize();
    let _ = window.set_focus();
    let _ = app.emit_to("main", "shown", view);
}

fn toggle(app: &AppHandle) {
    let visible =
        main_window(app).is_some_and(|w| w.is_visible().unwrap_or(false) && w.is_focused().unwrap_or(false));
    if visible {
        hide(app);
    } else {
        show(app, "search");
    }
}

/// (Ré)enregistre le raccourci global. Un raccourci invalide ou déjà pris par
/// un autre programme n'empêche pas l'application de démarrer : l'erreur est
/// montrée dans les réglages, et l'icône de la zone de notification reste.
fn register_shortcut(app: &AppHandle, shortcut: &str) {
    let shortcuts = app.global_shortcut();
    let _ = shortcuts.unregister_all();
    let result = shortcuts.on_shortcut(shortcut, |app, _shortcut, event| {
        if event.state == ShortcutState::Pressed {
            toggle(app);
        }
    });
    if let Some(state) = app.try_state::<AppState>() {
        *state.shortcut_error.lock().unwrap() =
            result.err().map(|e| format!("raccourci « {shortcut} » : {e}"));
    }
}

fn tray(app: &AppHandle) -> tauri::Result<()> {
    let explore = MenuItem::with_id(app, "explore", "Explorateur", true, None::<&str>)?;
    let open = MenuItem::with_id(app, "open", "Rechercher", true, None::<&str>)?;
    let settings = MenuItem::with_id(app, "settings", "Réglages", true, None::<&str>)?;
    let quit = MenuItem::with_id(app, "quit", "Quitter", true, None::<&str>)?;
    let menu = Menu::with_items(app, &[&explore, &open, &settings, &quit])?;
    let mut builder = TrayIconBuilder::with_id("main")
        .tooltip("Peyl")
        .menu(&menu)
        .show_menu_on_left_click(false)
        .on_menu_event(|app, event| match event.id().as_ref() {
            "open" => show(app, "search"),
            "explore" => spawn_explorer(app, None, true),
            "settings" => show(app, "settings"),
            "quit" => quit_app(app),
            _ => {}
        })
        .on_tray_icon_event(|tray, event| {
            if let TrayIconEvent::Click {
                button: MouseButton::Left,
                button_state: MouseButtonState::Up,
                ..
            } = event
            {
                // Un gestionnaire d'événement : la fenêtre est créée dans un thread.
                spawn_explorer(tray.app_handle(), None, true);
            }
        });
    if let Some(icon) = app.default_window_icon() {
        builder = builder.icon(icon.clone());
    }
    builder.build(app)?;
    Ok(())
}

/// Arrête proprement la surveillance (dernière validation finie, verrou
/// libéré), puis quitte.
fn quit_app(app: &AppHandle) {
    // `exit` ne détruit pas forcément les fenêtres une à une avant la fin.
    if let Some(explorer) = app.get_webview_window(EXPLORER) {
        track_place(&explorer.as_ref().window());
    }
    save_place(app);
    if let Some(state) = app.try_state::<AppState>() {
        // Une copie en cours s'arrête proprement (Windows retire le fichier
        // commencé) ; ce qui est fini reste.
        state.transfers.shutdown(std::time::Duration::from_secs(5));
        state.engine.shutdown();
    }
    app.exit(0);
}

fn main() {
    STARTED.get_or_init(std::time::Instant::now);
    let paths = Paths::from_env();
    let args: Vec<String> = std::env::args().collect();
    let hidden = args.iter().any(|a| a == HIDDEN_ARG);
    let explore = explorer_arg(&args);
    let launch_search = search_arg(&args);

    tauri::Builder::default()
        // Jalon 16 : les vignettes et pages de PDF, servies à la page par leur
        // adresse (`http://ifimg.localhost/<id>.png`), sans réseau : WebView2
        // intercepte ce protocole dans le processus. Seules les images déjà
        // faites sont servies (identifiant de 16 chiffres hexadécimaux).
        // Jalon 16 : les photos, vidéos et sons de l'aperçu en grand, par morceaux
        // (`Range`), seulement ceux dont l'interface a demandé l'adresse.
        .register_asynchronous_uri_scheme_protocol("ifmedia", |ctx, request, responder| {
            let app = ctx.app_handle().clone();
            let path = request.uri().path().to_string();
            let range = request
                .headers()
                .get("range")
                .and_then(|v| v.to_str().ok())
                .map(str::to_string);
            tauri::async_runtime::spawn_blocking(move || {
                let state = app.try_state::<AppState>();
                let blob = state.as_ref().and_then(|s| s.media.blob(&path));
                let file = state.as_ref().and_then(|s| s.media.path(&path));
                let reply = match (blob, file) {
                    // Une image tirée d'un document (aperçu Office).
                    (Some((mime, bytes)), _) => media::Reply {
                        status: 200,
                        // Comme les fichiers (`media::respond`) : une image tirée
                        // d'un document n'a rien à faire dans le cache de WebView2.
                        headers: vec![
                            ("Content-Type", mime.to_string()),
                            ("Cache-Control", "no-store".to_string()),
                        ],
                        body: bytes.as_ref().clone(),
                    },
                    (None, Some(file)) => media::respond(&file, range.as_deref()),
                    (None, None) => media::Reply {
                        status: 404,
                        headers: Vec::new(),
                        body: Vec::new(),
                    },
                };
                let mut builder = tauri::http::Response::builder().status(reply.status);
                for (name, value) in reply.headers {
                    builder = builder.header(name, value);
                }
                if let Ok(response) = builder.body(reply.body) {
                    responder.respond(response);
                }
            });
        })
        .register_asynchronous_uri_scheme_protocol("ifimg", |ctx, request, responder| {
            let app = ctx.app_handle().clone();
            let id = request.uri().path().trim_start_matches('/').to_string();
            tauri::async_runtime::spawn_blocking(move || {
                let png = app.try_state::<AppState>().and_then(|s| s.thumbs.image(&id));
                trace(format_args!(
                    "ifimg {id} : {}",
                    png.as_ref()
                        .map_or("absente".to_string(), |p| format!("{} octets", p.len()))
                ));
                let response = match png {
                    Some(png) => tauri::http::Response::builder()
                        .header("Content-Type", "image/png")
                        // Pas dans le cache de la WebView : « Vider » et la Corbeille
                        // doivent tout retirer. Le Rust la garde en mémoire (24 Mo).
                        .header("Cache-Control", "no-store")
                        .body(png.as_ref().clone()),
                    None => tauri::http::Response::builder().status(404).body(Vec::new()),
                };
                if let Ok(response) = response {
                    responder.respond(response);
                }
            });
        })
        // En premier : une deuxième instance montre la fenêtre de la
        // première, puis s'arrête (sans toucher à l'index).
        .plugin(tauri_plugin_single_instance::init(|app, args, _cwd| {
            // Jalon 16 : `--search` (Norl) : la fenêtre de recherche, remplie.
            if let Some(text) = search_arg(&args) {
                show_search(app, text);
                return;
            }
            match explorer_arg(&args) {
                // `--hidden` aussi : pour les essais, sans rien montrer.
                Some(path) => spawn_explorer(app, path, !args.iter().any(|a| a == HIDDEN_ARG)),
                // Relancer l'application (double-clic, menu Démarrer) : l'explorateur.
                None => spawn_explorer(app, None, true),
            }
        }))
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_global_shortcut::Builder::new().build())
        .plugin(tauri_plugin_autostart::init(
            tauri_plugin_autostart::MacosLauncher::LaunchAgent,
            Some(vec![HIDDEN_ARG]),
        ))
        .setup(move |app| {
            let handle = app.handle().clone();
            let notify: engine::Notify = Arc::new(move |status: &Status| {
                let _ = handle.emit("status", status);
            });
            let engine = Arc::new(Engine::new(paths.index(), notify));

            let (mut settings, warning) = Settings::load(&paths.settings());
            // Premier lancement après le CLI : on reprend son index (même
            // dossier, même option OCR) au lieu de le reconstruire.
            if settings.roots.is_empty()
                && let Some((roots, ocr)) = Engine::existing_index(&paths.index())
            {
                settings.roots = roots;
                settings.ocr = ocr;
                let _ = settings.save(&paths.settings());
            }
            // Jalon 24 : le lancement au démarrage est rangé sous le nom du
            // produit (« Peyl », avant « IndexFiles », retiré par l'ancien
            // désinstalleur) : on le réinscrit s'il manque.
            if settings.autostart {
                let autolaunch = app.autolaunch();
                if !autolaunch.is_enabled().unwrap_or(true) {
                    let _ = autolaunch.enable();
                }
            }
            app.manage(AppState {
                engine: engine.clone(),
                paths: paths.clone(),
                settings: Mutex::new(settings.clone()),
                dialog_open: AtomicBool::new(false),
                shortcut_error: Mutex::new(None),
                settings_warning: Mutex::new(warning),
                folders: FolderWatch::default(),
                explore_target: Mutex::new(None),
                pending_search: Mutex::new(launch_search.clone()),
                norl: Mutex::new(None),
                icons: Icons::default(),
                thumbs: Arc::new(thumbs::Thumbnails::new(Some(paths.thumbs()))),
                media: Arc::new(media::MediaFiles::new()),
                duplicates: Arc::default(),
                home: Mutex::new(home::HomeConfig::load(&paths.home())),
                explorer_place: Mutex::new(window_place::WindowPlace::load(&paths.window_place())),
                transfers: Transfers::default(),
            });
            register_shortcut(app.handle(), &settings.shortcut);
            tray(app.handle())?;
            engine.configure(&settings);

            // Jalon 12 : l'explorateur est la fenêtre principale. Un double-clic
            // sur l'application l'ouvre ; le lancement au démarrage de Windows
            // (`--hidden`) ne montre rien. Sans dossier indexé, l'explorateur le dit
            // et propose les réglages : il parcourt les lecteurs sans index.
            if launch_search.is_some() {
                show(app.handle(), "search");
            } else if !hidden || explore.is_some() {
                show_explorer(app.handle(), explore.flatten(), !hidden)?;
            }
            Ok(())
        })
        .on_window_event(|window, event| match event {
            // L'explorateur (jalon 10) est une fenêtre ordinaire : il ne se
            // cache pas au clic ailleurs, et se ferme pour de bon. Il ne reste
            // qu'à arrêter la surveillance de son dossier.
            WindowEvent::Destroyed if window.label() == EXPLORER => {
                save_place(window.app_handle());
                if let Some(state) = window.app_handle().try_state::<AppState>() {
                    state.folders.stop();
                }
            }
            // Une fenêtre cachée n'envoie ni `Moved` ni `Resized` : la place est
            // aussi relue à la demande de fermeture, fenêtre encore là.
            WindowEvent::Moved(_) | WindowEvent::Resized(_) | WindowEvent::CloseRequested { .. }
                if window.label() == EXPLORER =>
            {
                track_place(window);
            }
            _ if window.label() != "main" => {}
            // Comme Spotlight : un clic ailleurs referme la fenêtre.
            WindowEvent::Focused(false) => {
                let app = window.app_handle();
                let dialog = app
                    .try_state::<AppState>()
                    .is_some_and(|s| s.dialog_open.load(Ordering::SeqCst));
                if !dialog {
                    let _ = window.hide();
                }
            }
            // Fermer la fenêtre la cache : l'application reste dans la zone de
            // notification (« Quitter » l'arrête).
            WindowEvent::CloseRequested { api, .. } => {
                api.prevent_close();
                let _ = window.hide();
            }
            _ => {}
        })
        .invoke_handler(tauri::generate_handler![
            search,
            snippets,
            status,
            get_settings,
            save_settings,
            move_index,
            pick_folder,
            open_file,
            hide_window,
            explorer_list,
            explorer_peek,
            downloads_progress,
            downloads_duplicates,
            explorer_places,
            explorer_search,
            explorer_snippets,
            explorer_preview,
            explorer_rename,
            explorer_new_folder,
            explorer_recycle,
            explorer_recycle_bin,
            trash::recycle_bin_list,
            trash::recycle_bin_restore,
            explorer_target,
            open_path,
            open_explorer,
            explorer_icons,
            explorer_subdirs,
            explorer_transfer,
            explorer_cancel_transfer,
            explorer_clipboard_state,
            explorer_clipboard_read,
            explorer_clipboard_write,
            explorer_clipboard_clear,
            open_settings,
            explorer_thumbnails,
            explorer_pdf_page,
            home_get,
            home_save,
            home_reset,
            favorites_get,
            favorites_save,
            home_card,
            thumbs_cache_info,
            thumbs_cache_clear,
            perf_mode,
            perf_log,
            media_url,
            explorer_document,
            take_search,
            web_info,
            open_web
        ])
        .build(tauri::generate_context!())
        .expect("impossible de démarrer l'interface")
        .run(|app, event| {
            if let tauri::RunEvent::ExitRequested { api, code, .. } = event {
                // La dernière fenêtre cachée ne doit pas arrêter l'application ;
                // seul « Quitter » (code explicite) le fait.
                if code.is_none() {
                    api.prevent_exit();
                } else if let Some(state) = app.try_state::<AppState>() {
                    state.transfers.shutdown(std::time::Duration::from_secs(5));
                    state.engine.shutdown();
                }
            }
        });
}

#[cfg(test)]
mod tests {
    use super::*;

    fn args(list: &[&str]) -> Vec<String> {
        std::iter::once("indexfiles-app.exe")
            .chain(list.iter().copied())
            .map(String::from)
            .collect()
    }

    #[test]
    fn explorer_arg_without_home_is_unchanged() {
        assert_eq!(explorer_arg(&args(&[])), None);
        assert_eq!(explorer_arg(&args(&["--hidden"])), None);
        assert_eq!(explorer_arg(&args(&["--explorer"])), Some(None));
        assert_eq!(
            explorer_arg(&args(&["--explorer", r"C:\Cours"])),
            Some(Some(ExploreTarget::Path(r"C:\Cours".into())))
        );
        assert_eq!(explorer_arg(&args(&["--explorer", "--hidden"])), Some(None));
    }

    #[test]
    fn explorer_arg_home() {
        let home = Some(Some(ExploreTarget::Home));
        assert_eq!(explorer_arg(&args(&["--explorer", "--home"])), home);
        assert_eq!(explorer_arg(&args(&["--home", "--explorer"])), home);
        assert_eq!(explorer_arg(&args(&["--hidden", "--explorer", "--home"])), home);
        // L'accueil l'emporte sur un chemin donné en même temps.
        assert_eq!(explorer_arg(&args(&["--explorer", r"C:\Cours", "--home"])), home);
        // Sans `--explorer`, `--home` seul ne demande rien.
        assert_eq!(explorer_arg(&args(&["--home"])), None);
    }

    #[test]
    fn explore_target_json() {
        assert_eq!(
            serde_json::to_value(ExploreTarget::Home).unwrap(),
            serde_json::json!({ "kind": "home" })
        );
        assert_eq!(
            serde_json::to_value(ExploreTarget::Path(r"C:\x".into())).unwrap(),
            serde_json::json!({ "kind": "path", "path": r"C:\x" })
        );
    }
}
