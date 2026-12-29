mod audio;
mod audio_decode;
mod autostart;
mod diarization;
mod dictation;
mod dictation_policy;
mod gemini_live;
mod gemini_unary;
mod llama_worker;
mod meeting_moments;
mod meetings;
mod models;
mod paste;
mod phonetic;
mod phonetic_hook;
mod romanize;
mod secrets;
mod settings;
mod shortcuts;
mod spell_correct;
mod state;
mod updater;
mod vad;
mod whisper_worker;

use diarization::DiarizationStatus;
use dictation::{DictationController, TRAY_ID};
use llama_worker::LlamaWorkerManager;
use meeting_moments::MeetingMomentsResult;
use meetings::{MeetingAudioProbe, MeetingJobRequest, MeetingJobResult};
use models::{CustomLocalImportRequest, CustomUrlImportRequest, ModelCatalogEntry};
use phonetic_hook::PhoneticKeyboardManager;
use serde::Serialize;
use settings::{
    AppSettings, OutputStyle, TranscriptionMode, DEFAULT_DICTATION_HOTKEY, DEFAULT_PHONETIC_HOTKEY,
};
use state::{DictationState, DictationStatus};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;
use tauri::{
    menu::{CheckMenuItem, Menu, MenuItem, PredefinedMenuItem},
    tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent},
    AppHandle, Emitter, Manager, RunEvent, State, WindowEvent, Wry,
};
use tauri_plugin_global_shortcut::GlobalShortcutExt;
use updater::{UpdateCheckResult, EVENT_UPDATE_DOWNLOAD_PROGRESS};
use whisper_worker::{WhisperWorkerManager, WorkerStatusInfo};

const EVENT_MODEL_DOWNLOAD_PROGRESS: &str = "model-download-progress";
const EVENT_DIARIZATION_DOWNLOAD_PROGRESS: &str = "diarization-download-progress";
const EVENT_SETTINGS_CHANGED: &str = "settings-changed";
const EVENT_WORKER_STATUS_CHANGED: &str = "worker-status-changed";

#[derive(Default)]
struct AppQuitting(AtomicBool);

fn shutdown_app_resources(app: &AppHandle) {
    dictation::abort_dictation(app);
    app.state::<PhoneticKeyboardManager>().shutdown();
    app.state::<WhisperWorkerManager>().unload();
    app.state::<LlamaWorkerManager>().unload();
    let _ = app.global_shortcut().unregister_all();
}

pub(crate) fn toggle_phonetic_keyboard_from_shortcut(app: &AppHandle) {
    update_settings_from_tray(app, |s| {
        s.phonetic_keyboard_enabled = !s.phonetic_keyboard_enabled;
    });
}

struct TrayMenuHandles {
    toggle_dictation: MenuItem<Wry>,
    mode_auto: CheckMenuItem<Wry>,
    mode_cloud: CheckMenuItem<Wry>,
    mode_local: CheckMenuItem<Wry>,
    style_mixed: CheckMenuItem<Wry>,
    style_clean_bangla: CheckMenuItem<Wry>,
    style_romanized: CheckMenuItem<Wry>,
    phonetic_keyboard: CheckMenuItem<Wry>,
}

fn sync_tray_menu(app: &AppHandle, s: &AppSettings) {
    if let Some(handles) = app.try_state::<TrayMenuHandles>() {
        let _ = handles.toggle_dictation.set_text(format!(
            "toggle dictation ({})",
            s.hotkey.to_lowercase()
        ));
        let _ = handles.mode_auto.set_checked(s.mode == TranscriptionMode::Auto);
        let _ = handles.mode_cloud.set_checked(s.mode == TranscriptionMode::Cloud);
        let _ = handles.mode_local.set_checked(s.mode == TranscriptionMode::Local);
        let _ = handles
            .style_mixed
            .set_checked(s.output_style == OutputStyle::MixedScript);
        let _ = handles
            .style_clean_bangla
            .set_checked(s.output_style == OutputStyle::CleanBangla);
        let _ = handles
            .style_romanized
            .set_checked(s.output_style == OutputStyle::Romanized);
        let _ = handles
            .phonetic_keyboard
            .set_checked(s.phonetic_keyboard_enabled);
        let _ = handles.phonetic_keyboard.set_text(format!(
            "phonetic keyboard ({})",
            s.phonetic_hotkey.to_lowercase()
        ));
    }
}

fn apply_phonetic_enabled(app: &AppHandle, enabled: bool) {
    let mgr = app.state::<PhoneticKeyboardManager>();
    if mgr.is_enabled() != enabled {
        if let Err(err) = mgr.set_enabled(enabled) {
            eprintln!("Warning: could not update phonetic keyboard hook: {err}");
        }
    }
}

fn update_settings_from_tray(app: &AppHandle, mutate: impl FnOnce(&mut AppSettings)) {
    let Ok(config_dir) = app.path().app_config_dir() else {
        return;
    };
    let mut current = settings::load_settings(&config_dir).unwrap_or_default();
    mutate(&mut current);
    let clean = current.sanitized();

    let phonetic_mgr = app.state::<PhoneticKeyboardManager>();
    let prev_phonetic = phonetic_mgr.is_enabled();
    if prev_phonetic != clean.phonetic_keyboard_enabled {
        if let Err(err) = phonetic_mgr.set_enabled(clean.phonetic_keyboard_enabled) {
            eprintln!("Warning: could not update phonetic keyboard hook: {err}");
            return;
        }
    }

    match settings::save_settings(&config_dir, clean) {
        Ok(saved) => {
            sync_tray_menu(app, &saved);
            let _ = app.emit(EVENT_SETTINGS_CHANGED, &saved);
        }
        Err(err) => {
            eprintln!("Warning: could not persist tray settings: {err}");
            if prev_phonetic != phonetic_mgr.is_enabled() {
                let _ = phonetic_mgr.set_enabled(prev_phonetic);
            }
        }
    }
}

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
    let raw_hotkey = new_settings.hotkey.clone();
    let raw_phonetic_hotkey = new_settings.phonetic_hotkey.clone();
    let clean = new_settings.sanitized();

    let shortcut_rollback = shortcuts::apply_shortcut_update(
        &app,
        &raw_hotkey,
        &raw_phonetic_hotkey,
        &clean.hotkey,
        &clean.phonetic_hotkey,
    )?;

    let phonetic_mgr = app.state::<PhoneticKeyboardManager>();
    let (prev_pause_in_code, prev_bangla_digits) = phonetic_mgr.current_config();
    let prev_phonetic_enabled = phonetic_mgr.is_enabled();
    let phonetic_changed = prev_phonetic_enabled != clean.phonetic_keyboard_enabled;

    let launch_changed = prev
        .as_ref()
        .is_none_or(|p| p.launch_on_login != clean.launch_on_login);
    let prev_launch_on_login = prev.as_ref().map(|p| p.launch_on_login).unwrap_or(false);

    phonetic_mgr.sync_config(clean.phonetic_pause_in_code, clean.phonetic_bangla_digits);
    if phonetic_changed {
        if let Err(err) = phonetic_mgr.set_enabled(clean.phonetic_keyboard_enabled) {
            phonetic_mgr.sync_config(prev_pause_in_code, prev_bangla_digits);
            shortcut_rollback.rollback(&app);
            return Err(err);
        }
    }

    if launch_changed {
        if let Err(err) = autostart::set_launch_on_login(clean.launch_on_login) {
            if phonetic_changed {
                let _ = phonetic_mgr.set_enabled(prev_phonetic_enabled);
            }
            phonetic_mgr.sync_config(prev_pause_in_code, prev_bangla_digits);
            shortcut_rollback.rollback(&app);
            return Err(err);
        }
    }

    let saved = match settings::save_settings(&config_dir, clean) {
        Ok(s) => s,
        Err(err) => {
            if launch_changed {
                let _ = autostart::set_launch_on_login(prev_launch_on_login);
            }
            if phonetic_changed {
                let _ = phonetic_mgr.set_enabled(prev_phonetic_enabled);
            }
            phonetic_mgr.sync_config(prev_pause_in_code, prev_bangla_digits);
            shortcut_rollback.rollback(&app);
            return Err(err);
        }
    };

    if prev
        .as_ref()
        .is_some_and(|p| p.gpu_backend != saved.gpu_backend)
    {
        app.state::<LlamaWorkerManager>().unload();
        let status = combined_worker_status(
            app.state::<WhisperWorkerManager>().inner(),
            app.state::<LlamaWorkerManager>().inner(),
        );
        let _ = app.emit(EVENT_WORKER_STATUS_CHANGED, status);
    }

    sync_tray_menu(&app, &saved);
    let _ = app.emit(EVENT_SETTINGS_CHANGED, &saved);
    Ok(saved)
}

#[tauri::command]
fn list_input_devices() -> Vec<String> {
    audio::list_input_devices()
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
async fn import_custom_local_model(
    app: AppHandle,
    request: CustomLocalImportRequest,
) -> Result<(String, Vec<ModelCatalogEntry>), String> {
    let data_dir = app
        .path()
        .app_data_dir()
        .map_err(|err| format!("Failed to resolve app data dir: {err}"))?;
    let backend = current_gpu_backend(&app);
    let record = models::import_custom_local_model(&data_dir, request)?;
    let app_for_progress = app.clone();
    if let Err(err) =
        models::ensure_runtime_for_custom_model(&data_dir, &record, backend, move |progress| {
            let _ = app_for_progress.emit(EVENT_MODEL_DOWNLOAD_PROGRESS, progress);
        })
        .await
    {
        let _ = models::delete_model(&data_dir, &record.id);
        return Err(err);
    }
    Ok((record.id, models::list_models(&data_dir, backend)))
}

#[tauri::command]
async fn download_custom_url_model(
    app: AppHandle,
    request: CustomUrlImportRequest,
) -> Result<(String, Vec<ModelCatalogEntry>), String> {
    let data_dir = app
        .path()
        .app_data_dir()
        .map_err(|err| format!("Failed to resolve app data dir: {err}"))?;
    let backend = current_gpu_backend(&app);
    let app_for_progress = app.clone();
    let record = models::download_custom_url_model(&data_dir, request, backend, move |progress| {
        let _ = app_for_progress.emit(EVENT_MODEL_DOWNLOAD_PROGRESS, progress);
    })
    .await?;
    Ok((record.id, models::list_models(&data_dir, backend)))
}

fn combined_worker_status(
    whisper: &WhisperWorkerManager,
    llama: &LlamaWorkerManager,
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
fn get_worker_status(
    whisper: State<'_, WhisperWorkerManager>,
    llama: State<'_, LlamaWorkerManager>,
) -> WorkerStatusInfo {
    combined_worker_status(whisper.inner(), llama.inner())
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
async fn probe_meeting_audio(
    app: AppHandle,
    audio_path: String,
    cloud: bool,
    diarize: bool,
) -> Result<MeetingAudioProbe, String> {
    meetings::probe_meeting_audio(app, audio_path, cloud, diarize).await
}

#[tauri::command]
async fn transcribe_meeting(
    app: AppHandle,
    request: MeetingJobRequest,
) -> Result<MeetingJobResult, String> {
    meetings::run_meeting_job(app, request).await
}

#[tauri::command]
async fn extract_meeting_moments(markdown: String) -> Result<MeetingMomentsResult, String> {
    meeting_moments::extract_meeting_moments(&markdown).await
}

#[tauri::command]
async fn check_for_updates(app: AppHandle) -> Result<UpdateCheckResult, String> {
    let current_version = app.package_info().version.to_string();
    updater::check_for_updates(&current_version).await
}

#[tauri::command]
async fn download_and_launch_update(
    app: AppHandle,
    download_url: String,
    filename: String,
) -> Result<String, String> {
    let current_version = app.package_info().version.to_string();
    let app_for_progress = app.clone();
    let launched = updater::download_and_launch_update(
        &current_version,
        &download_url,
        &filename,
        move |progress| {
            let _ = app_for_progress.emit(EVENT_UPDATE_DOWNLOAD_PROGRESS, progress);
        },
    )
    .await?;
    Ok(launched.display().to_string())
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

            let whisper_for_status = whisper.clone();
            let llama_for_status = llama.clone();
            let unloaded_any = tauri::async_runtime::spawn_blocking(move || {
                let timeout = Duration::from_secs(idle_secs);
                let w_unloaded = whisper.unload_if_idle(timeout);
                let l_unloaded = llama.unload_if_idle(timeout);
                w_unloaded || l_unloaded
            })
            .await
            .unwrap_or(false);

            if unloaded_any {
                let status = combined_worker_status(&whisper_for_status, &llama_for_status);
                let _ = app.emit(EVENT_WORKER_STATUS_CHANGED, status);
            }
        }
    });
}

fn setup_tray(app: &tauri::App) -> tauri::Result<()> {
    let initial = app
        .path()
        .app_config_dir()
        .ok()
        .and_then(|dir| settings::load_settings(&dir).ok())
        .unwrap_or_default();

    let show_item = MenuItem::with_id(app, "show_hide", "show / hide kotha", true, None::<&str>)?;
    let toggle_item = MenuItem::with_id(
        app,
        "toggle_dictation",
        format!("toggle dictation ({})", initial.hotkey.to_lowercase()),
        true,
        None::<&str>,
    )?;
    let sep_actions = PredefinedMenuItem::separator(app)?;

    let mode_auto = CheckMenuItem::with_id(
        app,
        "mode_auto",
        "mode: auto",
        true,
        initial.mode == TranscriptionMode::Auto,
        None::<&str>,
    )?;
    let mode_cloud = CheckMenuItem::with_id(
        app,
        "mode_cloud",
        "mode: cloud",
        true,
        initial.mode == TranscriptionMode::Cloud,
        None::<&str>,
    )?;
    let mode_local = CheckMenuItem::with_id(
        app,
        "mode_local",
        "mode: local gpu",
        true,
        initial.mode == TranscriptionMode::Local,
        None::<&str>,
    )?;
    let sep_modes = PredefinedMenuItem::separator(app)?;

    let style_mixed = CheckMenuItem::with_id(
        app,
        "style_mixed",
        "style: mixed script",
        true,
        initial.output_style == OutputStyle::MixedScript,
        None::<&str>,
    )?;
    let style_clean_bangla = CheckMenuItem::with_id(
        app,
        "style_clean_bangla",
        "style: clean bangla",
        true,
        initial.output_style == OutputStyle::CleanBangla,
        None::<&str>,
    )?;
    let style_romanized = CheckMenuItem::with_id(
        app,
        "style_romanized",
        "style: romanized",
        true,
        initial.output_style == OutputStyle::Romanized,
        None::<&str>,
    )?;
    let sep_styles = PredefinedMenuItem::separator(app)?;

    let phonetic_keyboard = CheckMenuItem::with_id(
        app,
        "phonetic_keyboard",
        format!("phonetic keyboard ({})", initial.phonetic_hotkey.to_lowercase()),
        true,
        initial.phonetic_keyboard_enabled,
        None::<&str>,
    )?;
    let unload_item = MenuItem::with_id(
        app,
        "unload_worker",
        "unload local gpu worker (0 mb vram)",
        true,
        None::<&str>,
    )?;
    let sep_quit = PredefinedMenuItem::separator(app)?;
    let quit_item = MenuItem::with_id(app, "quit", "quit kotha", true, None::<&str>)?;

    let menu = Menu::with_items(
        app,
        &[
            &show_item,
            &toggle_item,
            &sep_actions,
            &mode_auto,
            &mode_cloud,
            &mode_local,
            &sep_modes,
            &style_mixed,
            &style_clean_bangla,
            &style_romanized,
            &sep_styles,
            &phonetic_keyboard,
            &unload_item,
            &sep_quit,
            &quit_item,
        ],
    )?;

    app.manage(TrayMenuHandles {
        toggle_dictation: toggle_item,
        mode_auto,
        mode_cloud,
        mode_local,
        style_mixed,
        style_clean_bangla,
        style_romanized,
        phonetic_keyboard,
    });

    let mut builder = TrayIconBuilder::with_id(TRAY_ID)
        .menu(&menu)
        .tooltip(DictationStatus::Idle.tray_tooltip())
        .show_menu_on_left_click(false)
        .on_menu_event(|app, event| match event.id.as_ref() {
            "show_hide" => toggle_main_window(app),
            "toggle_dictation" => {
                dictation::toggle_dictation(app);
            }
            "mode_auto" => {
                update_settings_from_tray(app, |s| s.mode = TranscriptionMode::Auto);
            }
            "mode_cloud" => {
                update_settings_from_tray(app, |s| s.mode = TranscriptionMode::Cloud);
            }
            "mode_local" => {
                update_settings_from_tray(app, |s| s.mode = TranscriptionMode::Local);
            }
            "style_mixed" => {
                update_settings_from_tray(app, |s| s.output_style = OutputStyle::MixedScript);
            }
            "style_clean_bangla" => {
                update_settings_from_tray(app, |s| s.output_style = OutputStyle::CleanBangla);
            }
            "style_romanized" => {
                update_settings_from_tray(app, |s| s.output_style = OutputStyle::Romanized);
            }
            "phonetic_keyboard" => {
                update_settings_from_tray(app, |s| {
                    s.phonetic_keyboard_enabled = !s.phonetic_keyboard_enabled;
                });
            }
            "unload_worker" => {
                app.state::<WhisperWorkerManager>().unload();
                app.state::<LlamaWorkerManager>().unload();
                let _ = app.emit(
                    EVENT_WORKER_STATUS_CHANGED,
                    WorkerStatusInfo {
                        running: false,
                        device: None,
                        model_path: None,
                    },
                );
            }
            "quit" => {
                app.state::<AppQuitting>().0.store(true, Ordering::Release);
                shutdown_app_resources(app);
                let _ = app.remove_tray_by_id(TRAY_ID);
                for window in app.webview_windows().values() {
                    let _ = window.destroy();
                }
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
        .manage(PhoneticKeyboardManager::default())
        .manage(shortcuts::ActiveShortcuts::default())
        .manage(AppQuitting::default())
        .plugin(tauri_plugin_global_shortcut::Builder::new().build())
        .plugin(tauri_plugin_dialog::init())
        .setup(|app| {
            let initial_settings = app
                .path()
                .app_config_dir()
                .ok()
                .and_then(|dir| settings::load_settings(&dir).ok())
                .unwrap_or_default();

            let args: Vec<String> = std::env::args().collect();
            if autostart::should_start_minimized(&args) {
                if let Some(window) = app.get_webview_window("main") {
                    let _ = window.hide();
                }
            }

            dictation::position_hud_window(app.handle());
            setup_tray(app)?;
            if let Err(err) =
                shortcuts::register_dictation_hotkey(app.handle(), &initial_settings.hotkey)
            {
                eprintln!(
                    "Warning: could not register dictation shortcut {}: {err}",
                    initial_settings.hotkey
                );
                if initial_settings.hotkey != DEFAULT_DICTATION_HOTKEY {
                    let _ = shortcuts::register_dictation_hotkey(
                        app.handle(),
                        DEFAULT_DICTATION_HOTKEY,
                    );
                }
            }
            if let Err(err) =
                shortcuts::register_phonetic_hotkey(app.handle(), &initial_settings.phonetic_hotkey)
            {
                eprintln!(
                    "Warning: could not register phonetic shortcut {}: {err}",
                    initial_settings.phonetic_hotkey
                );
                if initial_settings.phonetic_hotkey != DEFAULT_PHONETIC_HOTKEY {
                    let _ = shortcuts::register_phonetic_hotkey(
                        app.handle(),
                        DEFAULT_PHONETIC_HOTKEY,
                    );
                }
            }
            app.state::<PhoneticKeyboardManager>().sync_config(
                initial_settings.phonetic_pause_in_code,
                initial_settings.phonetic_bangla_digits,
            );
            if initial_settings.phonetic_keyboard_enabled {
                apply_phonetic_enabled(app.handle(), true);
            }
            spawn_worker_idle_watchdog(app.handle().clone());
            Ok(())
        })
        .on_window_event(|window, event| {
            if let WindowEvent::CloseRequested { api, .. } = event {
                let quitting = window
                    .app_handle()
                    .state::<AppQuitting>()
                    .0
                    .load(Ordering::Acquire);
                if !quitting {
                    api.prevent_close();
                    let _ = window.hide();
                }
            }
        })
        .invoke_handler(tauri::generate_handler![
            get_dictation_state,
            toggle_dictation,
            get_settings,
            save_settings,
            list_input_devices,
            has_api_key,
            set_api_key,
            clear_api_key,
            list_models,
            download_model,
            delete_model,
            import_custom_local_model,
            download_custom_url_model,
            get_worker_status,
            unload_local_worker,
            get_diarization_status,
            download_diarization_models,
            probe_meeting_audio,
            transcribe_meeting,
            extract_meeting_moments,
            check_for_updates,
            download_and_launch_update,
        ])
        .build(tauri::generate_context!())
        .expect("error while building Kotha")
        .run(|app, event| {
            if matches!(event, RunEvent::Exit) {
                shutdown_app_resources(app);
            }
        });
}
