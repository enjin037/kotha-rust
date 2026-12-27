mod secrets;
mod settings;
mod state;

use serde::Serialize;
use settings::AppSettings;
use state::{DictationState, DictationStatus};
use tauri::{
    menu::{Menu, MenuItem, PredefinedMenuItem},
    tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent},
    AppHandle, Emitter, Manager, State, WindowEvent,
};
use tauri_plugin_global_shortcut::{Code, GlobalShortcutExt, Modifiers, Shortcut, ShortcutState};

const TRAY_ID: &str = "kotha-tray";
const EVENT_DICTATION_STATE: &str = "dictation-state-changed";

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
struct DictationEventPayload {
    status: DictationStatus,
}

fn toggle_main_window(app: &AppHandle) {
    if let Some(window) = app.get_webview_window("main") {
        let is_visible = window.is_visible().unwrap_or(false);
        if is_visible {
            let _ = window.hide();
        } else {
            let _ = window.unminimize();
            let _ = window.show();
            let _ = window.set_focus();
        }
    }
}

fn show_main_window(app: &AppHandle) {
    if let Some(window) = app.get_webview_window("main") {
        let _ = window.unminimize();
        let _ = window.show();
        let _ = window.set_focus();
    }
}

fn toggle_dictation_inner(app: &AppHandle) -> DictationStatus {
    let state = app.state::<DictationState>();
    let next = state.toggle();

    if let Some(tray) = app.tray_by_id(TRAY_ID) {
        let _ = tray.set_tooltip(Some(next.tray_tooltip()));
    }

    let _ = app.emit(EVENT_DICTATION_STATE, DictationEventPayload { status: next });
    next
}

#[tauri::command]
fn get_dictation_state(state: State<'_, DictationState>) -> DictationStatus {
    state.get()
}

#[tauri::command]
fn toggle_dictation(app: AppHandle) -> DictationStatus {
    toggle_dictation_inner(&app)
}

#[tauri::command]
fn get_settings(app: AppHandle) -> Result<AppSettings, String> {
    let config_dir = app
        .path()
        .app_config_dir()
        .map_err(|err| format!("Failed to resolve app config dir: {err}"))?;
    settings::load_settings(&config_dir)
}

#[tauri::command]
fn save_settings(app: AppHandle, new_settings: AppSettings) -> Result<AppSettings, String> {
    let config_dir = app
        .path()
        .app_config_dir()
        .map_err(|err| format!("Failed to resolve app config dir: {err}"))?;
    settings::save_settings(&config_dir, new_settings)
}

#[tauri::command]
fn has_api_key() -> Result<bool, String> {
    secrets::has_gemini_api_key()
}

#[tauri::command]
fn set_api_key(api_key: String) -> Result<(), String> {
    secrets::set_gemini_api_key(&api_key)
}

#[tauri::command]
fn clear_api_key() -> Result<(), String> {
    secrets::clear_gemini_api_key()
}

fn setup_tray(app: &tauri::App) -> tauri::Result<()> {
    let show_item = MenuItem::with_id(app, "show_hide", "Show / Hide Kotha", true, None::<&str>)?;
    let toggle_item = MenuItem::with_id(
        app,
        "toggle_dictation",
        "Toggle Dictation (Ctrl+Alt+Space)",
        true,
        None::<&str>,
    )?;
    let separator = PredefinedMenuItem::separator(app)?;
    let quit_item = MenuItem::with_id(app, "quit", "Quit Kotha", true, None::<&str>)?;

    let menu = Menu::with_items(app, &[&show_item, &toggle_item, &separator, &quit_item])?;

    let mut builder = TrayIconBuilder::with_id(TRAY_ID)
        .menu(&menu)
        .tooltip(DictationStatus::Idle.tray_tooltip())
        .show_menu_on_left_click(false)
        .on_menu_event(|app, event| match event.id.as_ref() {
            "show_hide" => toggle_main_window(app),
            "toggle_dictation" => {
                toggle_dictation_inner(app);
            }
            "quit" => {
                app.exit(0);
            }
            _ => {}
        })
        .on_tray_icon_event(|tray, event| {
            if let TrayIconEvent::Click {
                button: MouseButton::Left,
                button_state: MouseButtonState::Up,
                ..
            } = event
            {
                show_main_window(tray.app_handle());
            }
        });

    if let Some(icon) = app.default_window_icon().cloned() {
        builder = builder.icon(icon);
    }

    builder.build(app)?;
    Ok(())
}

fn setup_global_hotkey(app: &tauri::App) -> Result<(), Box<dyn std::error::Error>> {
    let shortcut = Shortcut::new(Some(Modifiers::CONTROL | Modifiers::ALT), Code::Space);
    app.global_shortcut().on_shortcut(shortcut, |app, _shortcut, event| {
        if event.state == ShortcutState::Pressed {
            toggle_dictation_inner(app);
        }
    })?;
    Ok(())
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    tauri::Builder::default()
        .manage(DictationState::default())
        .plugin(tauri_plugin_global_shortcut::Builder::new().build())
        .setup(|app| {
            setup_tray(app)?;
            if let Err(err) = setup_global_hotkey(app) {
                eprintln!("Warning: could not register global shortcut Ctrl+Alt+Space: {err}");
            }
            Ok(())
        })
        .on_window_event(|window, event| {
            if let WindowEvent::CloseRequested { api, .. } = event {
                api.prevent_close();
                let _ = window.hide();
            }
        })
        .invoke_handler(tauri::generate_handler![
            get_dictation_state,
            toggle_dictation,
            get_settings,
            save_settings,
            has_api_key,
            set_api_key,
            clear_api_key,
        ])
        .run(tauri::generate_context!())
        .expect("error while running Kotha");
}
