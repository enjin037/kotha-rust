//! Thin Tauri shell and production OS/network adapters for `DictationPipeline`.

use crate::audio::AudioRecorder;
use crate::dictation_pipeline::{
    AudioCaptureAdapter, AudioCaptureHandle, CloudDictationAdapter, DictationCompletedPayload,
    DictationEnvAdapter, DictationPipeline, DictationStatus, DictationUiAdapter, PipelineAdapters,
    PipelineFuture,
};
use crate::dictation_policy::{self, ActiveWindowInfo, CursorAppCategory, PowerStatus};
use crate::gemini_gateway::GeminiGateway;
use crate::gemini_live;
use crate::models::{self, ResolvedLocalModel};
use crate::paste;
use crate::secrets;
use crate::settings::{GpuBackend, OutputStyle};
use crate::settings_coordinator::SettingsCoordinator;
use crate::worker_runtime::LocalWorkerRuntime;
use serde::Serialize;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;
use tauri::{AppHandle, Emitter, Manager, PhysicalPosition};
use tauri_plugin_global_shortcut::{Code, GlobalShortcutExt, Shortcut, ShortcutState};
use tokio::sync::mpsc::{UnboundedReceiver, UnboundedSender};

pub const TRAY_ID: &str = "kotha-tray";
pub const HUD_WINDOW_LABEL: &str = "hud";
pub const EVENT_DICTATION_STATE: &str = "dictation-state-changed";
pub const EVENT_DICTATION_INTERIM: &str = "dictation-interim";
pub const EVENT_DICTATION_AUDIO_LEVEL: &str = "dictation-audio-level";
pub const EVENT_DICTATION_COMPLETED: &str = "dictation-completed";
pub const EVENT_DICTATION_ERROR: &str = "dictation-error";

const LIVE_FINALIZE_TIMEOUT: Duration = Duration::from_millis(3_500);
const HUD_BOTTOM_MARGIN_LOGICAL: f64 = 56.0;

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
struct DictationStatePayload {
    status: DictationStatus,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
struct DictationInterimPayload {
    text: String,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
struct DictationAudioLevelPayload {
    level: f32,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
struct DictationErrorPayload {
    message: String,
}

struct CpalAudioHandle(AudioRecorder);

impl AudioCaptureHandle for CpalAudioHandle {
    fn signal_stop_and_close_channels(&self) {
        self.0.signal_stop_and_close_channels();
    }

    fn stop(self: Box<Self>) -> Vec<f32> {
        self.0.stop()
    }
}

struct CpalAudioCaptureAdapter;

impl AudioCaptureAdapter for CpalAudioCaptureAdapter {
    fn start(
        &self,
        preferred_device: Option<&str>,
        pcm_tx: Option<UnboundedSender<Vec<u8>>>,
        f32_tx: Option<UnboundedSender<Vec<f32>>>,
        level_cb: Arc<dyn Fn(f32) + Send + Sync>,
    ) -> Result<Box<dyn AudioCaptureHandle>, String> {
        AudioRecorder::start_with_device(preferred_device, pcm_tx, f32_tx, Some(level_cb))
            .map(|rec| Box::new(CpalAudioHandle(rec)) as Box<dyn AudioCaptureHandle>)
    }
}

struct TauriCloudDictationAdapter;

impl CloudDictationAdapter for TauriCloudDictationAdapter {
    fn run_live_session(
        &self,
        api_key: String,
        merged_vocabulary: Vec<String>,
        pcm_rx: UnboundedReceiver<Vec<u8>>,
        on_interim: Arc<dyn Fn(String) + Send + Sync>,
    ) -> PipelineFuture<'static, Result<String, String>> {
        Box::pin(gemini_live::run_live_session(
            api_key,
            merged_vocabulary,
            pcm_rx,
            move |interim_text| on_interim(interim_text),
        ))
    }

    fn transcribe_wav_unary<'a>(
        &'a self,
        api_key: &'a str,
        wav_bytes: &'a [u8],
        custom_vocabulary: &'a [String],
        output_style: OutputStyle,
    ) -> PipelineFuture<'a, Result<String, String>> {
        Box::pin(GeminiGateway::shared().transcribe_wav_unary(
            api_key,
            wav_bytes,
            custom_vocabulary,
            output_style,
        ))
    }

    fn format_transcript<'a>(
        &'a self,
        api_key: &'a str,
        raw_text: &'a str,
        output_style: OutputStyle,
        cursor_category: CursorAppCategory,
    ) -> PipelineFuture<'a, String> {
        Box::pin(GeminiGateway::shared().format_transcript(
            api_key,
            raw_text,
            output_style,
            cursor_category,
        ))
    }
}

struct SystemPasteAdapter;

impl crate::dictation_pipeline::PasteAdapter for SystemPasteAdapter {
    fn deliver_transcript(
        &self,
        text: &str,
        auto_paste: bool,
        restore_clipboard: bool,
    ) -> Result<(), String> {
        paste::deliver_transcript(text, auto_paste, restore_clipboard)
    }

    fn play_chime(&self, freq_hz: u32, duration_ms: u32) {
        paste::play_chime(freq_hz, duration_ms);
    }
}

struct TauriDictationUiAdapter {
    app: AppHandle,
}

impl DictationUiAdapter for TauriDictationUiAdapter {
    fn on_status_changed(&self, status: DictationStatus, hotkey: &str) {
        if let Some(tray) = self.app.tray_by_id(TRAY_ID) {
            let _ = tray.set_tooltip(Some(status.tray_tooltip_with_hotkey(hotkey)));
        }
        sync_hud_visibility(&self.app, status);
        let _ = self
            .app
            .emit(EVENT_DICTATION_STATE, DictationStatePayload { status });
    }

    fn on_interim(&self, text: String) {
        let _ = self
            .app
            .emit(EVENT_DICTATION_INTERIM, DictationInterimPayload { text });
    }

    fn on_audio_level(&self, level: f32) {
        let _ = self
            .app
            .emit(EVENT_DICTATION_AUDIO_LEVEL, DictationAudioLevelPayload { level });
    }

    fn on_completed(&self, payload: DictationCompletedPayload) {
        let _ = self.app.emit(EVENT_DICTATION_COMPLETED, payload);
    }

    fn on_error(&self, message: String) {
        let _ = self
            .app
            .emit(EVENT_DICTATION_ERROR, DictationErrorPayload { message });
    }

    fn set_escape_cancel(&self, enabled: bool) {
        if enabled {
            register_escape_cancel(&self.app);
        } else {
            unregister_escape_cancel(&self.app);
        }
    }
}

struct SystemDictationEnvAdapter {
    app: AppHandle,
}

impl DictationEnvAdapter for SystemDictationEnvAdapter {
    fn api_key(&self) -> Option<String> {
        match secrets::get_gemini_api_key() {
            Ok(k) => k,
            Err(err) => {
                eprintln!("[Kotha Dictation] Credential Manager warning: {err}");
                None
            }
        }
    }

    fn foreground_window(&self) -> ActiveWindowInfo {
        dictation_policy::detect_foreground_window()
    }

    fn power_status(&self) -> PowerStatus {
        dictation_policy::detect_power_status()
    }

    fn installed_model_ids(&self, backend: GpuBackend) -> Vec<String> {
        self.app
            .path()
            .app_data_dir()
            .map(|data_dir| {
                models::list_models(&data_dir, backend)
                    .into_iter()
                    .filter(|m| m.installed)
                    .map(|m| m.id)
                    .collect()
            })
            .unwrap_or_default()
    }

    fn resolve_local_model(
        &self,
        model_id: &str,
        backend: GpuBackend,
    ) -> Result<ResolvedLocalModel, String> {
        let data_dir = self.data_dir()?;
        models::resolve_dictation_model(&data_dir, model_id, backend)
    }

    fn data_dir(&self) -> Result<PathBuf, String> {
        self.app
            .path()
            .app_data_dir()
            .map_err(|err| format!("Failed to resolve app data dir: {err}"))
    }

    fn is_key_down(&self, vk: u16) -> bool {
        win_key_is_down(vk)
    }
}

fn register_escape_cancel(app: &AppHandle) {
    let esc = Shortcut::new(None, Code::Escape);
    let _ = app.global_shortcut().unregister(esc);
    if let Err(err) = app
        .global_shortcut()
        .on_shortcut(esc, |app, _shortcut, event| {
            if event.state == ShortcutState::Pressed {
                cancel_dictation(app);
            }
        })
    {
        eprintln!("[Kotha Dictation] Warning: could not bind listening-only Esc cancel: {err}");
    }
}

fn unregister_escape_cancel(app: &AppHandle) {
    let esc = Shortcut::new(None, Code::Escape);
    let _ = app.global_shortcut().unregister(esc);
}

#[cfg(windows)]
fn win_key_is_down(vk: u16) -> bool {
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::GetAsyncKeyState;
    unsafe { (GetAsyncKeyState(vk as i32) as u16 & 0x8000) != 0 }
}

#[cfg(not(windows))]
fn win_key_is_down(_vk: u16) -> bool {
    false
}

pub fn position_hud_window(app: &AppHandle) {
    let Some(hud) = app.get_webview_window(HUD_WINDOW_LABEL) else {
        return;
    };
    let _ = hud.set_ignore_cursor_events(true);

    let Ok(Some(monitor)) = hud.primary_monitor() else {
        return;
    };
    let scale = monitor.scale_factor();
    let monitor_pos = monitor.position();
    let monitor_size = monitor.size();

    let hud_size = hud
        .outer_size()
        .unwrap_or(tauri::PhysicalSize::new((460.0 * scale) as u32, (116.0 * scale) as u32));

    let x = monitor_pos.x + ((monitor_size.width as i32) - (hud_size.width as i32)) / 2;
    let margin_px = (HUD_BOTTOM_MARGIN_LOGICAL * scale).round() as i32;
    let y = monitor_pos.y + (monitor_size.height as i32) - (hud_size.height as i32) - margin_px;

    let _ = hud.set_position(PhysicalPosition::new(x, y));
}

fn sync_hud_visibility(app: &AppHandle, status: DictationStatus) {
    let Some(hud) = app.get_webview_window(HUD_WINDOW_LABEL) else {
        return;
    };
    match status {
        DictationStatus::Listening => {
            position_hud_window(app);
            // `hud` is configured with `focusable: false`, so `show()` never steals focus.
            let _ = hud.show();
        }
        DictationStatus::Transcribing => {
            let _ = app.emit(
                EVENT_DICTATION_AUDIO_LEVEL,
                DictationAudioLevelPayload { level: 0.0 },
            );
            let _ = hud.show();
        }
        DictationStatus::Idle => {
            let _ = app.emit(
                EVENT_DICTATION_AUDIO_LEVEL,
                DictationAudioLevelPayload { level: 0.0 },
            );
            let _ = hud.hide();
        }
    }
}

pub fn build_pipeline(
    app: AppHandle,
    settings: SettingsCoordinator,
    worker_runtime: LocalWorkerRuntime,
) -> DictationPipeline {
    let runtime_handle = tauri::async_runtime::handle().inner().clone();
    DictationPipeline::new(
        settings,
        worker_runtime,
        PipelineAdapters {
            audio: Arc::new(CpalAudioCaptureAdapter),
            cloud: Arc::new(TauriCloudDictationAdapter),
            paste: Arc::new(SystemPasteAdapter),
            ui: Arc::new(TauriDictationUiAdapter { app: app.clone() }),
            env: Arc::new(SystemDictationEnvAdapter { app }),
        },
        runtime_handle,
        LIVE_FINALIZE_TIMEOUT,
    )
}

/// Immediately abort any in-flight dictation capture, releasing the Windows microphone
/// handle and hiding the floating HUD (used on tray quit and app exit).
pub fn abort_dictation(app: &AppHandle) {
    app.state::<DictationPipeline>().abort();
}

/// Cancel an active listening session cleanly without pasting anything (bound to `Esc` while listening).
pub fn cancel_dictation(app: &AppHandle) -> DictationStatus {
    app.state::<DictationPipeline>().cancel()
}

pub fn toggle_dictation(app: &AppHandle) -> DictationStatus {
    app.state::<DictationPipeline>().toggle()
}

pub fn handle_dictation_shortcut_pressed(
    app: &AppHandle,
    trigger_vk: Option<u16>,
) -> DictationStatus {
    app.state::<DictationPipeline>()
        .handle_shortcut_pressed(trigger_vk)
}
