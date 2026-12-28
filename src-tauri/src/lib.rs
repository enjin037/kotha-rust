mod audio;
mod audio_decode;
mod diarization;
mod dictation;
mod gemini_live;
mod gemini_unary;
mod llama_worker;
mod meetings;
mod models;
mod paste;
mod secrets;
mod settings;
mod state;
mod whisper_worker;

use diarization::DiarizationStatus;
use dictation::{DictationController, TRAY_ID};
use llama_worker::LlamaWorkerManager;
use meetings::{MeetingJobRequest, MeetingJobResult};
use models::ModelCatalogEntry;
use serde::Serialize;
use settings::AppSettings;
use state::{DictationState, DictationStatus};
use std::time::Duration;
use tauri::{
    menu::{Menu, MenuItem, PredefinedMenuItem},
    tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent},
    AppHandle, Emitter, Manager, State, WindowEvent,
};
use tauri_plugin_global_shortcut::{Code, GlobalShortcutExt, Modifiers, Shortcut, ShortcutState};
use whisper_worker::{WhisperWorkerManager, WorkerStatusInfo};

const EVENT_MODEL_DOWNLOAD_PROGRESS: &str = "model-download-progress";
const EVENT_DIARIZATION_DOWNLOAD_PROGRESS: &str = "diarization-download-progress";

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
struct DiarizationDownloadPayload {
    label: String,
    percent: u8,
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

#[tauri::command]
fn get_dictation_state(state: State<'_, DictationState>) -> DictationStatus {
    state.get()
}

#[tauri::command]
fn toggle_dictation(app: AppHandle) -> DictationStatus {
    dictation::toggle_dictation(&app)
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
    let prev = settings::load_settings(&config_dir).ok();
    let saved = settings::save_settings(&config_dir, new_settings)?;
    if prev.is_some_and(|p| p.gpu_backend != saved.gpu_backend) {
        app.state::<LlamaWorkerManager>().unload();
    }
    Ok(saved)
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

fn current_gpu_backend(app: &AppHandle) -> settings::GpuBackend {
    app.path()
        .app_config_dir()
        .ok()
        .and_then(|dir| settings::load_settings(&dir).ok())
        .map(|s| s.gpu_backend)
        .unwrap_or_default()
}

#[tauri::command]
fn list_models(app: AppHandle) -> Result<Vec<ModelCatalogEntry>, String> {
    let data_dir = app
        .path()
        .app_data_dir()
        .map_err(|err| format!("Failed to resolve app data dir: {err}"))?;
    Ok(models::list_models(&data_dir, current_gpu_backend(&app)))
}

#[tauri::command]
async fn download_model(app: AppHandle, model_id: String) -> Result<Vec<ModelCatalogEntry>, String> {
    let data_dir = app
        .path()
        .app_data_dir()
        .map_err(|err| format!("Failed to resolve app data dir: {err}"))?;
    let backend = current_gpu_backend(&app);
    let app_for_progress = app.clone();
    models::download_model(&data_dir, &model_id, backend, move |progress| {
        let _ = app_for_progress.emit(EVENT_MODEL_DOWNLOAD_PROGRESS, progress);
    })
    .await?;
    Ok(models::list_models(&data_dir, backend))
}

#[tauri::command]
fn delete_model(app: AppHandle, model_id: String) -> Result<Vec<ModelCatalogEntry>, String> {
    let data_dir = app
        .path()
        .app_data_dir()
        .map_err(|err| format!("Failed to resolve app data dir: {err}"))?;
    models::delete_model(&data_dir, &model_id)?;
    Ok(models::list_models(&data_dir, current_gpu_backend(&app)))
}

#[tauri::command]
fn get_worker_status(
    whisper: State<'_, WhisperWorkerManager>,
    llama: State<'_, LlamaWorkerManager>,
) -> WorkerStatusInfo {
    let w = whisper.status();
    let l = llama.status();
    match (w.running, l.running) {
        (true, true) => WorkerStatusInfo {
            running: true,
            device: Some("vulkan · whisper + llama".to_string()),
            model_path: l.model_path.or(w.model_path),
        },
        (true, false) => w,
        (false, true) => l,
        (false, false) => WorkerStatusInfo {
            running: false,
            device: None,
            model_path: None,
        },
    }
}

#[tauri::command]
fn unload_local_worker(
    whisper: State<'_, WhisperWorkerManager>,
    llama: State<'_, LlamaWorkerManager>,
) -> WorkerStatusInfo {
    whisper.unload();
    llama.unload();
    WorkerStatusInfo {
        running: false,
        device: None,
        model_path: None,
    }
}

#[tauri::command]
fn get_diarization_status(app: AppHandle) -> Result<DiarizationStatus, String> {
    let data_dir = app
        .path()
        .app_data_dir()
        .map_err(|err| format!("Failed to resolve app data dir: {err}"))?;
    Ok(diarization::diarization_status(&data_dir))
}

#[tauri::command]
async fn download_diarization_models(app: AppHandle) -> Result<DiarizationStatus, String> {
    let data_dir = app
        .path()
        .app_data_dir()
        .map_err(|err| format!("Failed to resolve app data dir: {err}"))?;
    let app_for_progress = app.clone();
    diarization::download_diarization_models(&data_dir, move |label, percent| {
        let _ = app_for_progress.emit(
            EVENT_DIARIZATION_DOWNLOAD_PROGRESS,
            DiarizationDownloadPayload {
                label: label.to_string(),
                percent,
            },
        );
    })
    .await?;
    Ok(diarization::diarization_status(&data_dir))
}

#[tauri::command]
async fn transcribe_meeting(
    app: AppHandle,
    request: MeetingJobRequest,
) -> Result<MeetingJobResult, String> {
    meetings::run_meeting_job(app, request).await
}

fn spawn_worker_idle_watchdog(app: AppHandle) {
    tauri::async_runtime::spawn(async move {
        let mut interval = tokio::time::interval(Duration::from_secs(15));
        loop {
            interval.tick().await;
            let whisper = app.state::<WhisperWorkerManager>().inner().clone();
            let llama = app.state::<LlamaWorkerManager>().inner().clone();
            // Zero disk I/O and zero blocking-thread spawns while both local GPU workers are already unloaded.
            if !whisper.status().running && !llama.status().running {
                continue;
            }

            let idle_secs = app
                .path()
                .app_config_dir()
                .ok()
                .and_then(|dir| settings::load_settings(&dir).ok())
                .map(|s| s.worker_idle_unload_secs)
                .unwrap_or(300);

            let _ = tauri::async_runtime::spawn_blocking(move || {
                let timeout = Duration::from_secs(idle_secs);
                whisper.unload_if_idle(timeout);
                llama.unload_if_idle(timeout);
            })
            .await;
        }
    });
}

fn setup_tray(app: &tauri::App) -> tauri::Result<()> {
    let show_item = MenuItem::with_id(app, "show_hide", "show / hide kotha", true, None::<&str>)?;
    let toggle_item = MenuItem::with_id(
        app,
        "toggle_dictation",
        "toggle dictation (ctrl+alt+space)",
        true,
        None::<&str>,
    )?;
    let unload_item = MenuItem::with_id(
        app,
        "unload_worker",
        "unload local gpu worker (0 mb vram)",
        true,
        None::<&str>,
    )?;
    let separator = PredefinedMenuItem::separator(app)?;
    let quit_item = MenuItem::with_id(app, "quit", "quit kotha", true, None::<&str>)?;

    let menu = Menu::with_items(
        app,
        &[&show_item, &toggle_item, &unload_item, &separator, &quit_item],
    )?;

    let mut builder = TrayIconBuilder::with_id(TRAY_ID)
        .menu(&menu)
        .tooltip(DictationStatus::Idle.tray_tooltip())
        .show_menu_on_left_click(false)
        .on_menu_event(|app, event| match event.id.as_ref() {
            "show_hide" => toggle_main_window(app),
            "toggle_dictation" => {
                dictation::toggle_dictation(app);
            }
            "unload_worker" => {
                app.state::<WhisperWorkerManager>().unload();
                app.state::<LlamaWorkerManager>().unload();
            }
            "quit" => {
                app.state::<WhisperWorkerManager>().unload();
                app.state::<LlamaWorkerManager>().unload();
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
            dictation::toggle_dictation(app);
        }
    })?;
    Ok(())
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    tauri::Builder::default()
        .plugin(tauri_plugin_single_instance::init(|app, _args, _cwd| {
            show_main_window(app);
        }))
        .manage(DictationState::default())
        .manage(DictationController::default())
        .manage(WhisperWorkerManager::new())
        .manage(LlamaWorkerManager::new())
        .plugin(tauri_plugin_global_shortcut::Builder::new().build())
        .plugin(tauri_plugin_dialog::init())
        .setup(|app| {
            dictation::position_hud_window(app.handle());
            setup_tray(app)?;
            if let Err(err) = setup_global_hotkey(app) {
                eprintln!("Warning: could not register global shortcut Ctrl+Alt+Space: {err}");
            }
            spawn_worker_idle_watchdog(app.handle().clone());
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
            list_models,
            download_model,
            delete_model,
            get_worker_status,
            unload_local_worker,
            get_diarization_status,
            download_diarization_models,
            transcribe_meeting,
        ])
        .run(tauri::generate_context!())
        .expect("error while running Kotha");
}
