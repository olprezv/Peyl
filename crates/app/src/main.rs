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

mod engine;
mod settings;
mod shell;

use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use serde::Serialize;
use tauri::menu::{Menu, MenuItem};
use tauri::tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent};
use tauri::{AppHandle, Emitter, Manager, State, WebviewWindow, WindowEvent};
use tauri_plugin_autostart::ManagerExt as _;
use tauri_plugin_dialog::DialogExt;
use tauri_plugin_global_shortcut::{GlobalShortcutExt, ShortcutState};

use engine::{Engine, SearchResponse, SnippetView, Status};
use settings::{Paths, Settings};

/// Argument passé par le lancement au démarrage de Windows : ne pas ouvrir
/// la fenêtre.
const HIDDEN_ARG: &str = "--hidden";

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
}

/// Journal de diagnostic sur stderr, seulement si `INDEXFILES_TRACE` est définie.
fn trace(what: std::fmt::Arguments<'_>) {
    if std::env::var_os("INDEXFILES_TRACE").is_some() {
        eprintln!("[indexfiles] {what}");
    }
}

fn settings_view(state: &AppState) -> SettingsView {
    let settings = state.settings.lock().unwrap().clone();
    SettingsView {
        tesseract: indexfiles_core::extract::ocr::locate(settings.tesseract.as_deref())
            .map(|p| p.display().to_string()),
        settings,
        index_dir: state.paths.index().display().to_string(),
        settings_path: state.paths.settings().display().to_string(),
        shortcut_error: state.shortcut_error.lock().unwrap().clone(),
        warning: state.settings_warning.lock().unwrap().clone(),
    }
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
    if let Some(root) = &settings.root
        && !root.is_dir()
    {
        return Err(format!("« {} » n'est pas un dossier", root.display()));
    }
    settings.excludes.retain(|e| !e.trim().is_empty());
    let previous = state.settings.lock().unwrap().clone();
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

/// Boîte de dialogue « choisir un dossier ».
#[tauri::command(async)]
fn pick_folder(app: AppHandle, state: State<'_, AppState>) -> Option<String> {
    state.dialog_open.store(true, Ordering::SeqCst);
    let picked = app.dialog().file().blocking_pick_folder();
    state.dialog_open.store(false, Ordering::SeqCst);
    if let Some(window) = main_window(&app) {
        let _ = window.set_focus();
    }
    picked
        .and_then(|p| p.into_path().ok())
        .map(|p| p.display().to_string())
}

#[tauri::command(async)]
fn open_file(app: AppHandle, state: State<'_, AppState>, path: String, reveal: bool) -> Result<(), String> {
    let path = PathBuf::from(path);
    if !state.engine.is_indexed(&path) {
        return Err("ce fichier ne fait pas partie de l'index".into());
    }
    let result = if reveal {
        shell::reveal(&path)
    } else {
        shell::open(&path)
    };
    result.map_err(|e| e.to_string())?;
    hide(&app);
    Ok(())
}

#[tauri::command]
fn hide_window(app: AppHandle) {
    hide(&app);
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
    let _ = app.emit("shown", view);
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
    let open = MenuItem::with_id(app, "open", "Rechercher", true, None::<&str>)?;
    let settings = MenuItem::with_id(app, "settings", "Réglages", true, None::<&str>)?;
    let quit = MenuItem::with_id(app, "quit", "Quitter", true, None::<&str>)?;
    let menu = Menu::with_items(app, &[&open, &settings, &quit])?;
    let mut builder = TrayIconBuilder::with_id("main")
        .tooltip("IndexFiles")
        .menu(&menu)
        .show_menu_on_left_click(false)
        .on_menu_event(|app, event| match event.id().as_ref() {
            "open" => show(app, "search"),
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
                show(tray.app_handle(), "search");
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
    if let Some(state) = app.try_state::<AppState>() {
        state.engine.shutdown();
    }
    app.exit(0);
}

fn main() {
    let paths = Paths::from_env();
    let hidden = std::env::args().any(|a| a == HIDDEN_ARG);

    tauri::Builder::default()
        // En premier : une deuxième instance montre la fenêtre de la
        // première, puis s'arrête (sans toucher à l'index).
        .plugin(tauri_plugin_single_instance::init(|app, _args, _cwd| {
            show(app, "search");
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
            if settings.root.is_none()
                && let Some((root, ocr)) = Engine::existing_index(&paths.index())
            {
                settings.root = Some(root);
                settings.ocr = ocr;
                let _ = settings.save(&paths.settings());
            }
            app.manage(AppState {
                engine: engine.clone(),
                paths: paths.clone(),
                settings: Mutex::new(settings.clone()),
                dialog_open: AtomicBool::new(false),
                shortcut_error: Mutex::new(None),
                settings_warning: Mutex::new(warning),
            });
            register_shortcut(app.handle(), &settings.shortcut);
            tray(app.handle())?;
            engine.configure(&settings);

            if settings.root.is_none() {
                show(app.handle(), "settings");
            } else if !hidden {
                show(app.handle(), "search");
            }
            Ok(())
        })
        .on_window_event(|window, event| match event {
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
            pick_folder,
            open_file,
            hide_window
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
                    state.engine.shutdown();
                }
            }
        });
}
