use crate::audio::{encode_wav_pcm16_mono, AudioRecorder, TARGET_SAMPLE_RATE};
use crate::gemini_live::{self, DEFAULT_LIVE_MODEL};
use crate::gemini_unary::{self, DEFAULT_UNARY_MODEL};
use crate::llama_worker::LlamaWorkerManager;
use crate::models::{self, ModelEngine, ResolvedLocalModel};
use crate::paste;
use crate::secrets;
use crate::settings::{self, AppSettings, GpuBackend, TranscriptionMode};
use crate::state::{DictationState, DictationStatus};
use crate::whisper_worker::WhisperWorkerManager;
use serde::Serialize;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tauri::{AppHandle, Emitter, Manager, PhysicalPosition};
use tokio::sync::mpsc::{self, UnboundedSender};

pub const TRAY_ID: &str = "kotha-tray";
pub const HUD_WINDOW_LABEL: &str = "hud";
pub const EVENT_DICTATION_STATE: &str = "dictation-state-changed";
pub const EVENT_DICTATION_INTERIM: &str = "dictation-interim";
pub const EVENT_DICTATION_AUDIO_LEVEL: &str = "dictation-audio-level";
pub const EVENT_DICTATION_COMPLETED: &str = "dictation-completed";
pub const EVENT_DICTATION_ERROR: &str = "dictation-error";

const MIN_AUDIO_SAMPLES: usize = 1_600; // 100 ms at 16 kHz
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

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum EngineKind {
    Cloud,
    Vulkan,
    Cuda,
    Cpu,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
struct DictationCompletedPayload {
    text: String,
    backend: String,
    latency_ms: u64,
    engine_kind: EngineKind,
    fallback_used: bool,
}

fn classify_local_engine(device: &str, configured: GpuBackend) -> EngineKind {
    let lower = device.to_ascii_lowercase();
    if lower.contains("cuda") {
        EngineKind::Cuda
    } else if lower.contains("cpu") {
        EngineKind::Cpu
    } else if lower.contains("vulkan") {
        EngineKind::Vulkan
    } else {
        match configured {
            GpuBackend::Cuda => EngineKind::Cuda,
            GpuBackend::Vulkan => EngineKind::Vulkan,
        }
    }
}

fn compute_fallback_used(
    mode: TranscriptionMode,
    cloud_attempted: bool,
    live_failed: bool,
    engine_kind: EngineKind,
) -> bool {
    match engine_kind {
        EngineKind::Cloud => mode == TranscriptionMode::Auto && live_failed,
        EngineKind::Cpu => true,
        EngineKind::Vulkan | EngineKind::Cuda => mode == TranscriptionMode::Auto && cloud_attempted,
    }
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
    api_key: Option<String>,
    local_model: Option<ResolvedLocalModel>,
}

#[derive(Default)]
pub struct DictationController {
    active: Mutex<Option<ActiveSession>>,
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

fn set_status_and_notify(app: &AppHandle, next: DictationStatus) -> DictationStatus {
    let state = app.state::<DictationState>();
    state.set(next);

    if let Some(tray) = app.tray_by_id(TRAY_ID) {
        let _ = tray.set_tooltip(Some(next.tray_tooltip()));
    }

    sync_hud_visibility(app, next);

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

fn resolve_local_model(
    app: &AppHandle,
    model_id: &str,
    gpu_backend: crate::settings::GpuBackend,
) -> Result<ResolvedLocalModel, String> {
    let data_dir = app
        .path()
        .app_data_dir()
        .map_err(|err| format!("Failed to resolve app data dir: {err}"))?;
    models::resolve_dictation_model(&data_dir, model_id, gpu_backend)
}

/// Trim leading/trailing near-silence from 16 kHz mono audio (keeping 150 ms padding)
/// so local Whisper and Gemma 4 don't waste compute encoding dead air.
fn trim_silence_16k(samples: &[f32]) -> Vec<f32> {
    const THRESHOLD: f32 = 0.012;
    const PAD_SAMPLES: usize = 2_400; // 150 ms at 16 kHz

    let first = samples.iter().position(|&s| s.abs() >= THRESHOLD);
    let last = samples.iter().rposition(|&s| s.abs() >= THRESHOLD);
    match (first, last) {
        (Some(start), Some(end)) if end >= start => {
            let from = start.saturating_sub(PAD_SAMPLES);
            let to = (end + 1 + PAD_SAMPLES).min(samples.len());
            samples[from..to].to_vec()
        }
        _ => samples.to_vec(),
    }
}

/// Pre-warm the selected local worker asynchronously while the user speaks so stop latency feels instant.
fn prewarm_local_worker(
    app: &AppHandle,
    local_model: &ResolvedLocalModel,
    gpu_backend: crate::settings::GpuBackend,
) {
    let model = local_model.clone();
    let whisper_mgr = app.state::<WhisperWorkerManager>().inner().clone();
    let llama_mgr = app.state::<LlamaWorkerManager>().inner().clone();
    let data_dir = match app.path().app_data_dir() {
        Ok(d) => d,
        Err(_) => return,
    };

    tauri::async_runtime::spawn(async move {
        match model.inference.engine {
            ModelEngine::Whisper => {
                llama_mgr.unload();
                let path = model.path.clone();
                let _ = tauri::async_runtime::spawn_blocking(move || {
                    whisper_mgr.prewarm(&path, 1);
                })
                .await;
            }
            ModelEngine::Gemma4Audio => {
                whisper_mgr.unload();
                if let Some((model_path, mmproj_path)) = model.gemma4_paths() {
                    llama_mgr
                        .prewarm(&data_dir, gpu_backend, model_path, Some(mmproj_path))
                        .await;
                }
            }
            ModelEngine::DualPassWhisperLlama => {
                if let Some((bn_model, en_model, fuser_path)) = model.dual_pass_components() {
                    llama_mgr.unload_if_model_differs(fuser_path);
                    let fuser_owned = fuser_path.to_path_buf();
                    let w1 = whisper_mgr.clone();
                    let bn_path = bn_model.path.clone();
                    let en_path = en_model.path.clone();
                    let whisper_task = tauri::async_runtime::spawn_blocking(move || {
                        w1.prewarm(&bn_path, 2);
                        w1.prewarm(&en_path, 2);
                    });
                    llama_mgr
                        .prewarm(&data_dir, gpu_backend, &fuser_owned, None)
                        .await;
                    let _ = whisper_task.await;
                }
            }
        }
    });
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

    let local_model_res =
        resolve_local_model(app, &app_settings.local_model_id, app_settings.gpu_backend);
    let api_key = match secrets::get_gemini_api_key() {
        Ok(k) => k,
        Err(err) => {
            eprintln!("[Kotha Dictation] Credential Manager warning: {err}");
            None
        }
    };

    match app_settings.mode {
        TranscriptionMode::Cloud if api_key.is_none() => {
            emit_error(
                app,
                "cloud mode requires a gemini api key. open settings to save one.",
            );
            return DictationStatus::Idle;
        }
        TranscriptionMode::Local if local_model_res.is_err() => {
            emit_error(
                app,
                local_model_res
                    .err()
                    .unwrap_or_else(|| "selected local whisper model is not downloaded.".to_string()),
            );
            return DictationStatus::Idle;
        }
        TranscriptionMode::Auto if api_key.is_none() && local_model_res.is_err() => {
            emit_error(
                app,
                "configure a gemini api key or download a local whisper model in settings to start dictating.",
            );
            return DictationStatus::Idle;
        }
        _ => {}
    }

    let local_model = local_model_res.ok();

    let use_cloud = app_settings.mode != TranscriptionMode::Local && api_key.is_some();

    if !use_cloud {
        if let Some(ref model) = local_model {
            prewarm_local_worker(app, model, app_settings.gpu_backend);
        }
    }

    let (pcm_tx, live_task) = if use_cloud {
        let (tx, rx) = mpsc::unbounded_channel::<Vec<u8>>();
        let app_for_interim = app.clone();
        let key = api_key.clone().expect("checked above");
        let task = tauri::async_runtime::spawn(gemini_live::run_live_session(
            key,
            app_settings.custom_vocabulary.clone(),
            rx,
            move |interim_text| {
                let _ = app_for_interim.emit(
                    EVENT_DICTATION_INTERIM,
                    DictationInterimPayload { text: interim_text },
                );
            },
        ));
        (Some(tx), Some(task))
    } else {
        (None, None)
    };

    let app_for_levels = app.clone();
    let level_cb: Arc<dyn Fn(f32) + Send + Sync> = Arc::new(move |level: f32| {
        let _ = app_for_levels.emit(
            EVENT_DICTATION_AUDIO_LEVEL,
            DictationAudioLevelPayload { level },
        );
    });

    let recorder = match AudioRecorder::start(pcm_tx.clone(), Some(level_cb)) {
        Ok(rec) => rec,
        Err(err) => {
            if let Some(handle) = live_task {
                handle.abort();
            }
            emit_error(app, err);
            return DictationStatus::Idle;
        }
    };

    let session = ActiveSession {
        recorder,
        pcm_tx,
        live_task,
        settings: app_settings,
        api_key,
        local_model,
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

        let mut final_text = String::new();
        let mut backend_used = String::new();
        let mut engine_kind = EngineKind::Cloud;
        let mut live_failed = false;
        let cloud_attempted =
            session.settings.mode != TranscriptionMode::Local && session.api_key.is_some();
        let mut errors: Vec<String> = Vec::new();

        // 3. Tier 1: Streaming `gemini-transcribe-live-1` (when Cloud/Auto with API key)
        if let Some(live_handle) = session.live_task.take() {
            match tokio::time::timeout(Duration::from_secs(6), live_handle).await {
                Ok(Ok(Ok(text))) if !text.trim().is_empty() => {
                    final_text = text.trim().to_string();
                    backend_used = DEFAULT_LIVE_MODEL.to_string();
                    engine_kind = EngineKind::Cloud;
                }
                Ok(Ok(Ok(_))) => {
                    live_failed = true;
                    errors.push("live ws returned empty transcript".to_string());
                }
                Ok(Ok(Err(err))) => {
                    live_failed = true;
                    errors.push(format!("live ws: {err}"));
                }
                Ok(Err(join_err)) => {
                    live_failed = true;
                    errors.push(format!("live ws task error: {join_err}"));
                }
                Err(_) => {
                    live_failed = true;
                    errors.push("live ws finalize timed out".to_string());
                }
            }
        }

        // 4. Tier 2: Unary `gemini-transcribe-1` fallback (when Cloud/Auto with API key)
        let mut cloud_confirmed_silence = false;
        if final_text.is_empty() && session.settings.mode != TranscriptionMode::Local {
            if let Some(api_key) = &session.api_key {
                if !errors.is_empty() {
                    eprintln!(
                        "[Kotha Dictation] Tier 1 fallback triggered: {}",
                        errors.join("; ")
                    );
                }
                let wav_bytes = encode_wav_pcm16_mono(&recorded, TARGET_SAMPLE_RATE);
                match gemini_unary::transcribe_wav_unary(
                    api_key,
                    &wav_bytes,
                    &session.settings.custom_vocabulary,
                )
                .await
                {
                    Ok(text) if !text.trim().is_empty() => {
                        final_text = text.trim().to_string();
                        backend_used = DEFAULT_UNARY_MODEL.to_string();
                        engine_kind = EngineKind::Cloud;
                    }
                    Ok(_) => {
                        // Cloud succeeded cleanly with empty output (silence / accidental tap);
                        // do not wake the local dGPU worker unnecessarily.
                        cloud_confirmed_silence = true;
                        errors.clear();
                    }
                    Err(unary_err) => {
                        errors.push(format!("unary: {unary_err}"));
                    }
                }
            }
        }

        // 5. Tier 3: Isolated local GPU worker (`whisper-rs` Vulkan or on-demand `llama-server` Vulkan)
        let allow_local = session.settings.mode == TranscriptionMode::Local
            || (session.settings.mode == TranscriptionMode::Auto
                && !cloud_confirmed_silence
                && (session.api_key.is_none() || !errors.is_empty()));

        if final_text.is_empty() && allow_local {
            if let Some(local_model) = session.local_model.clone() {
                let trimmed_audio = trim_silence_16k(&recorded);
                let whisper_mgr = app_handle.state::<WhisperWorkerManager>().inner().clone();
                let llama_mgr = app_handle.state::<LlamaWorkerManager>().inner().clone();
                let gpu_backend = session.settings.gpu_backend;

                match local_model.inference.engine {
                    ModelEngine::Whisper => {
                        // Mutual exclusion on 6 GB VRAM: unload llama-server before running Whisper.
                        llama_mgr.unload();
                        let audio_for_local = trimmed_audio.clone();
                        let prompt =
                            local_model.build_initial_prompt(&session.settings.custom_vocabulary);

                        let local_res = tauri::async_runtime::spawn_blocking(move || {
                            whisper_mgr.transcribe(
                                &local_model,
                                &audio_for_local,
                                prompt.as_deref(),
                            )
                        })
                        .await;

                        match local_res {
                            Ok(Ok((text, device))) if !text.trim().is_empty() => {
                                final_text = text.trim().to_string();
                                engine_kind = classify_local_engine(&device, gpu_backend);
                                backend_used = format!("whisper-rs ({})", device.to_lowercase());
                            }
                            Ok(Ok(_)) => {}
                            Ok(Err(err)) => errors.push(format!("local worker: {err}")),
                            Err(join_err) => {
                                errors.push(format!("local worker join error: {join_err}"))
                            }
                        }
                    }
                    ModelEngine::Gemma4Audio => {
                        // Mutual exclusion on 6 GB VRAM: unload Whisper before loading Gemma 4 E2B-it (~4.2 GB).
                        whisper_mgr.unload();
                        match (
                            app_handle.path().app_data_dir(),
                            local_model.gemma4_paths(),
                        ) {
                            (Ok(data_dir), Some((model_path, mmproj_path))) => {
                                let wav_bytes =
                                    encode_wav_pcm16_mono(&trimmed_audio, TARGET_SAMPLE_RATE);
                                match llama_mgr
                                    .transcribe_gemma4_audio(
                                        &data_dir,
                                        gpu_backend,
                                        model_path,
                                        mmproj_path,
                                        &wav_bytes,
                                        &session.settings.custom_vocabulary,
                                        local_model.inference.normalize_nfc,
                                    )
                                    .await
                                {
                                    Ok((text, device)) if !text.trim().is_empty() => {
                                        final_text = text.trim().to_string();
                                        engine_kind = classify_local_engine(&device, gpu_backend);
                                        backend_used =
                                            format!("llama-server ({})", device.to_lowercase());
                                    }
                                    Ok(_) => {}
                                    Err(err) => errors.push(format!("gemma 4 worker: {err}")),
                                }
                            }
                            _ => errors.push(
                                "gemma 4 e2b-it audio artifacts are incomplete.".to_string(),
                            ),
                        }
                    }
                    ModelEngine::DualPassWhisperLlama => {
                        match (
                            app_handle.path().app_data_dir(),
                            local_model.dual_pass_components(),
                        ) {
                            (Ok(data_dir), Some((bn_model, en_model, fuser_path))) => {
                                // Free VRAM if llama-server currently holds Gemma 4 (or any model other than the fuser).
                                llama_mgr.unload_if_model_differs(fuser_path);
                                let audio_for_dual = trimmed_audio.clone();
                                let vocab = session.settings.custom_vocabulary.clone();
                                let en_prompt = en_model.build_initial_prompt(&vocab);
                                let bn_prompt = bn_model.build_initial_prompt(&vocab);
                                let whisper_for_passes = whisper_mgr.clone();

                                // Run Bengali.AI and Whisper Turbo in parallel on two warm workers (no reload thrashing).
                                let dual_res = tauri::async_runtime::spawn_blocking(move || {
                                    std::thread::scope(|s| {
                                        let h_bn = s.spawn(|| {
                                            whisper_for_passes.transcribe_with_pool(
                                                &bn_model,
                                                &audio_for_dual,
                                                bn_prompt.as_deref(),
                                                2,
                                            )
                                        });
                                        let h_en = s.spawn(|| {
                                            whisper_for_passes.transcribe_with_pool(
                                                &en_model,
                                                &audio_for_dual,
                                                en_prompt.as_deref(),
                                                2,
                                            )
                                        });
                                        let (draft_bn, _) = h_bn
                                            .join()
                                            .map_err(|_| "bn whisper thread panicked".to_string())??;
                                        let (draft_en, _) = h_en
                                            .join()
                                            .map_err(|_| "en whisper thread panicked".to_string())??;
                                        Ok::<(String, String), String>((draft_bn, draft_en))
                                    })
                                })
                                .await;

                                match dual_res {
                                    Ok(Ok((draft_bn, draft_en)))
                                        if !draft_bn.trim().is_empty()
                                            || !draft_en.trim().is_empty() =>
                                    {
                                        let fuse_attempt = llama_mgr
                                            .fuse_dual_pass_transcript(
                                                &data_dir,
                                                gpu_backend,
                                                fuser_path,
                                                &draft_bn,
                                                &draft_en,
                                                &vocab,
                                                local_model.inference.normalize_nfc,
                                            )
                                            .await;

                                        // If 6 GB VRAM was tight while Whisper was resident, unload Whisper and retry fusion once.
                                        let fuse_res = match fuse_attempt {
                                            Ok(ok) => Ok(ok),
                                            Err(_) => {
                                                whisper_mgr.unload();
                                                llama_mgr
                                                    .fuse_dual_pass_transcript(
                                                        &data_dir,
                                                        gpu_backend,
                                                        fuser_path,
                                                        &draft_bn,
                                                        &draft_en,
                                                        &vocab,
                                                        local_model.inference.normalize_nfc,
                                                    )
                                                    .await
                                            }
                                        };

                                        match fuse_res {
                                            Ok((fused, device)) if !fused.trim().is_empty() => {
                                                final_text = fused.trim().to_string();
                                                engine_kind =
                                                    classify_local_engine(&device, gpu_backend);
                                                backend_used =
                                                    format!("dual-pass ({})", device.to_lowercase());
                                            }
                                            _ => {
                                                let fallback = if !draft_en.trim().is_empty() {
                                                    draft_en.trim().to_string()
                                                } else {
                                                    draft_bn.trim().to_string()
                                                };
                                                final_text = fallback;
                                                engine_kind = EngineKind::Vulkan;
                                                backend_used =
                                                    "dual-pass (whisper fallback)".to_string();
                                            }
                                        }
                                    }
                                    Ok(Ok(_)) => {}
                                    Ok(Err(err)) => {
                                        errors.push(format!("dual-pass whisper: {err}"))
                                    }
                                    Err(join_err) => errors
                                        .push(format!("dual-pass join error: {join_err}")),
                                }
                            }
                            _ => errors.push(
                                "dual-pass mixed-script artifacts are incomplete.".to_string(),
                            ),
                        }
                    }
                }
            } else if session.settings.mode == TranscriptionMode::Local {
                errors.push("selected local model is not downloaded.".to_string());
            }
        }

        // 6. Deliver transcript or report errors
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
                emit_error(&app_handle, format!("transcribed, but auto-paste failed: {err}"));
            }

            let fallback_used = compute_fallback_used(
                session.settings.mode,
                cloud_attempted,
                live_failed,
                engine_kind,
            );

            let _ = app_handle.emit(
                EVENT_DICTATION_COMPLETED,
                DictationCompletedPayload {
                    text: final_text,
                    backend: backend_used,
                    latency_ms,
                    engine_kind,
                    fallback_used,
                },
            );
        } else if !errors.is_empty() {
            emit_error(&app_handle, errors.join(" | "));
        }

        set_status_and_notify(&app_handle, DictationStatus::Idle);
    });

    DictationStatus::Transcribing
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn trims_leading_and_trailing_silence_while_preserving_padding() {
        let mut audio = vec![0.0f32; 16_000]; // 1s leading silence
        audio.extend(vec![0.25f32; 3_200]); // 200ms speech
        audio.extend(vec![0.0f32; 16_000]); // 1s trailing silence

        let trimmed = trim_silence_16k(&audio);
        // 150ms lead pad + 200ms speech + 150ms tail pad = 8,000 samples (0.5s)
        assert_eq!(trimmed.len(), 8_000);
        assert!(trimmed.iter().any(|&s| s > 0.2));
    }

    #[test]
    fn classifies_local_engine_kind_from_worker_device() {
        assert_eq!(
            classify_local_engine("vulkan", GpuBackend::Vulkan),
            EngineKind::Vulkan
        );
        assert_eq!(
            classify_local_engine("cuda · gemma-4-e2b", GpuBackend::Cuda),
            EngineKind::Cuda
        );
        assert_eq!(
            classify_local_engine("cpu · gemma-4-e2b", GpuBackend::Vulkan),
            EngineKind::Cpu
        );
        assert_eq!(
            classify_local_engine("unknown", GpuBackend::Cuda),
            EngineKind::Cuda
        );
    }

    #[test]
    fn computes_fallback_flag_deterministically_across_tiers() {
        // Auto mode: Tier 1 live cloud succeeded -> no fallback
        assert!(!compute_fallback_used(
            TranscriptionMode::Auto,
            true,
            false,
            EngineKind::Cloud
        ));
        // Auto mode: Tier 1 live failed, Tier 2 unary cloud succeeded -> fallback used
        assert!(compute_fallback_used(
            TranscriptionMode::Auto,
            true,
            true,
            EngineKind::Cloud
        ));
        // Auto mode: Cloud attempted & failed, Tier 3 local Vulkan succeeded -> fallback used
        assert!(compute_fallback_used(
            TranscriptionMode::Auto,
            true,
            true,
            EngineKind::Vulkan
        ));
        // Auto mode: No API key configured -> local directly, no fallback
        assert!(!compute_fallback_used(
            TranscriptionMode::Auto,
            false,
            false,
            EngineKind::Vulkan
        ));
        // Local mode: Vulkan GPU succeeded -> no fallback
        assert!(!compute_fallback_used(
            TranscriptionMode::Local,
            false,
            false,
            EngineKind::Vulkan
        ));
        // Local mode: GPU fell back to CPU -> fallback used
        assert!(compute_fallback_used(
            TranscriptionMode::Local,
            false,
            false,
            EngineKind::Cpu
        ));
    }

    #[test]
    fn dictation_completed_payload_serializes_engine_kind_and_fallback_used() {
        let payload = DictationCompletedPayload {
            text: "হ্যালো world".to_string(),
            backend: "whisper-rs (vulkan)".to_string(),
            latency_ms: 420,
            engine_kind: EngineKind::Vulkan,
            fallback_used: true,
        };
        let json = serde_json::to_value(&payload).expect("serialize payload");
        assert_eq!(json["engineKind"], "vulkan");
        assert_eq!(json["fallbackUsed"], true);
        assert_eq!(json["latencyMs"], 420);
    }
}
