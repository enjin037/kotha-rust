use crate::audio::{encode_wav_pcm16_mono, AudioRecorder, TARGET_SAMPLE_RATE};
use crate::gemini_live::{self, DEFAULT_LIVE_MODEL};
use crate::gemini_unary::{self, DEFAULT_UNARY_MODEL};
use crate::paste;
use crate::secrets;
use crate::settings::{self, AppSettings, TranscriptionMode};
use crate::state::{DictationState, DictationStatus};
use serde::Serialize;
use std::sync::Mutex;
use std::time::{Duration, Instant};
use tauri::{AppHandle, Emitter, Manager};
use tokio::sync::mpsc::{self, UnboundedSender};

pub const TRAY_ID: &str = "kotha-tray";
pub const EVENT_DICTATION_STATE: &str = "dictation-state-changed";
pub const EVENT_DICTATION_INTERIM: &str = "dictation-interim";
pub const EVENT_DICTATION_COMPLETED: &str = "dictation-completed";
pub const EVENT_DICTATION_ERROR: &str = "dictation-error";

const MIN_AUDIO_SAMPLES: usize = 1_600; // 100 ms at 16 kHz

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
struct DictationCompletedPayload {
    text: String,
    backend: String,
    latency_ms: u64,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
struct DictationErrorPayload {
    message: String,
}

struct ActiveSession {
    recorder: AudioRecorder,
    pcm_tx: Option<UnboundedSender<Vec<u8>>>,
    live_task: Option<tauri::async_runtime::JoinHandle<Result<String, String>>>,
    settings: AppSettings,
    api_key: String,
}

#[derive(Default)]
pub struct DictationController {
    active: Mutex<Option<ActiveSession>>,
}

fn set_status_and_notify(app: &AppHandle, next: DictationStatus) -> DictationStatus {
    let state = app.state::<DictationState>();
    state.set(next);

    if let Some(tray) = app.tray_by_id(TRAY_ID) {
        let _ = tray.set_tooltip(Some(next.tray_tooltip()));
    }

    let _ = app.emit(EVENT_DICTATION_STATE, DictationStatePayload { status: next });
    next
}

fn emit_error(app: &AppHandle, message: impl Into<String>) {
    let msg = message.into();
    eprintln!("[Kotha Dictation] {msg}");
    let _ = app.emit(EVENT_DICTATION_ERROR, DictationErrorPayload { message: msg });
}

fn load_current_settings(app: &AppHandle) -> Result<AppSettings, String> {
    let config_dir = app
        .path()
        .app_config_dir()
        .map_err(|err| format!("Failed to resolve app config dir: {err}"))?;
    settings::load_settings(&config_dir)
}

pub fn toggle_dictation(app: &AppHandle) -> DictationStatus {
    let current = app.state::<DictationState>().get();
    match current {
        DictationStatus::Idle => start_dictation(app),
        DictationStatus::Listening => stop_dictation(app),
        DictationStatus::Transcribing => DictationStatus::Transcribing,
    }
}

fn start_dictation(app: &AppHandle) -> DictationStatus {
    let app_settings = match load_current_settings(app) {
        Ok(s) => s,
        Err(err) => {
            emit_error(app, err);
            return DictationStatus::Idle;
        }
    };

    if app_settings.mode == TranscriptionMode::Local {
        emit_error(
            app,
            "Local offline Vulkan GPU worker arrives in Phase 3. Switch mode to Auto or Cloud in Settings to dictate now.",
        );
        return DictationStatus::Idle;
    }

    let api_key = match secrets::get_gemini_api_key() {
        Ok(Some(key)) => key,
        Ok(None) => {
            emit_error(
                app,
                "No Gemini API key configured. Open Settings and save your Gemini API key first.",
            );
            return DictationStatus::Idle;
        }
        Err(err) => {
            emit_error(app, err);
            return DictationStatus::Idle;
        }
    };

    let (pcm_tx, pcm_rx) = mpsc::unbounded_channel::<Vec<u8>>();
    let recorder = match AudioRecorder::start(Some(pcm_tx.clone())) {
        Ok(rec) => rec,
        Err(err) => {
            emit_error(app, err);
            return DictationStatus::Idle;
        }
    };

    let app_for_interim = app.clone();
    let live_task = tauri::async_runtime::spawn(gemini_live::run_live_session(
        api_key.clone(),
        app_settings.custom_vocabulary.clone(),
        pcm_rx,
        move |interim_text| {
            let _ = app_for_interim.emit(
                EVENT_DICTATION_INTERIM,
                DictationInterimPayload { text: interim_text },
            );
        },
    ));

    let session = ActiveSession {
        recorder,
        pcm_tx: Some(pcm_tx),
        live_task: Some(live_task),
        settings: app_settings,
        api_key,
    };

    {
        let controller = app.state::<DictationController>();
        let mut guard = controller.active.lock().expect("controller mutex poisoned");
        *guard = Some(session);
    }

    let _ = app.emit(
        EVENT_DICTATION_INTERIM,
        DictationInterimPayload {
            text: String::new(),
        },
    );
    paste::play_chime(880, 65);
    set_status_and_notify(app, DictationStatus::Listening)
}

fn stop_dictation(app: &AppHandle) -> DictationStatus {
    let session = {
        let controller = app.state::<DictationController>();
        let mut guard = controller.active.lock().expect("controller mutex poisoned");
        guard.take()
    };

    let Some(mut session) = session else {
        return set_status_and_notify(app, DictationStatus::Idle);
    };

    paste::play_chime(620, 65);
    set_status_and_notify(app, DictationStatus::Transcribing);

    let app_handle = app.clone();
    tauri::async_runtime::spawn(async move {
        let stop_started = Instant::now();

        // 1. Stop microphone capture and collect full 16 kHz mono buffer
        let recorder = session.recorder;
        let recorded = tauri::async_runtime::spawn_blocking(move || recorder.stop())
            .await
            .unwrap_or_default();

        // 2. Close PCM channel to trigger `audioStreamEnd: true` on the Live WebSocket
        drop(session.pcm_tx.take());

        if recorded.len() < MIN_AUDIO_SAMPLES {
            if let Some(handle) = session.live_task.take() {
                handle.abort();
            }
            set_status_and_notify(&app_handle, DictationStatus::Idle);
            return;
        }

        // 3. Tier 1: Await streaming result from `gemini-transcribe-live-1`
        let mut final_text = String::new();
        let mut backend_used = DEFAULT_LIVE_MODEL.to_string();
        let mut live_error: Option<String> = None;

        if let Some(live_handle) = session.live_task.take() {
            match tokio::time::timeout(Duration::from_secs(6), live_handle).await {
                Ok(Ok(Ok(text))) if !text.trim().is_empty() => {
                    final_text = text.trim().to_string();
                }
                Ok(Ok(Ok(_))) => {
                    live_error = Some("Live WebSocket returned empty transcript".to_string());
                }
                Ok(Ok(Err(err))) => {
                    live_error = Some(err);
                }
                Ok(Err(join_err)) => {
                    live_error = Some(format!("Live task panicked/cancelled: {join_err}"));
                }
                Err(_) => {
                    live_error = Some("Live WebSocket finalize timed out".to_string());
                }
            }
        }

        // 4. Tier 2 fallback: Unary `gemini-transcribe-1` (20s timeout, store=false)
        if final_text.is_empty() {
            if let Some(reason) = &live_error {
                eprintln!("[Kotha Dictation] Tier 1 Live fallback triggered: {reason}");
            }
            let wav_bytes = encode_wav_pcm16_mono(&recorded, TARGET_SAMPLE_RATE);
            match gemini_unary::transcribe_wav_unary(
                &session.api_key,
                &wav_bytes,
                &session.settings.custom_vocabulary,
            )
            .await
            {
                Ok(text) if !text.trim().is_empty() => {
                    final_text = text.trim().to_string();
                    backend_used = DEFAULT_UNARY_MODEL.to_string();
                }
                Ok(_) => {
                    // Blank/silence audio — nothing to paste
                }
                Err(unary_err) => {
                    let combined = match live_error {
                        Some(live_err) => {
                            format!("Cloud dictation failed (Live: {live_err} | Unary: {unary_err})")
                        }
                        None => unary_err,
                    };
                    emit_error(&app_handle, combined);
                }
            }
        }

        // 5. Deliver transcript via clipboard + Win32 modifier-safe Ctrl+V auto-paste
        if !final_text.is_empty() {
            let latency_ms = stop_started.elapsed().as_millis() as u64;
            let text_to_paste = final_text.clone();
            let auto_paste = session.settings.auto_paste;
            let restore_clipboard = session.settings.restore_clipboard;

            let paste_res = tauri::async_runtime::spawn_blocking(move || {
                paste::deliver_transcript(&text_to_paste, auto_paste, restore_clipboard)
            })
            .await;

            if let Ok(Err(err)) = paste_res {
                emit_error(&app_handle, format!("Transcribed, but auto-paste failed: {err}"));
            }

            let _ = app_handle.emit(
                EVENT_DICTATION_COMPLETED,
                DictationCompletedPayload {
                    text: final_text,
                    backend: backend_used,
                    latency_ms,
                },
            );
        }

        set_status_and_notify(&app_handle, DictationStatus::Idle);
    });

    DictationStatus::Transcribing
}
