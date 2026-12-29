use crate::audio::{encode_wav_pcm16_mono, AudioRecorder, TARGET_SAMPLE_RATE};
use crate::dictation_policy::{
    self, ActiveWindowInfo, DictationPlan, PowerStatus,
};
use crate::gemini_live::{self, DEFAULT_LIVE_MODEL};
use crate::gemini_unary::{self, DEFAULT_UNARY_MODEL};
use crate::llama_worker::{Gemma4AudioRequest, LlamaWorkerManager};
use crate::models::{self, ModelEngine, ResolvedLocalModel};
use crate::paste;
use crate::romanize;
use crate::secrets;
use crate::settings::{self, AppSettings, GpuBackend, OutputStyle, TranscriptionMode, TriggerMode};
use crate::spell_correct;
use crate::state::{DictationState, DictationStatus};
use crate::whisper_worker::WhisperWorkerManager;
use serde::Serialize;
use std::collections::VecDeque;
use std::sync::{
    atomic::{AtomicBool, Ordering},
    Arc, Mutex,
};
use std::time::{Duration, Instant};
use tauri::{AppHandle, Emitter, Manager, PhysicalPosition};
use tauri_plugin_global_shortcut::{Code, GlobalShortcutExt, Shortcut, ShortcutState};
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

enum SessionRecorder {
    Live(AudioRecorder),
    #[cfg(test)]
    TestHook(Arc<std::sync::atomic::AtomicBool>),
}

impl SessionRecorder {
    fn signal_stop_and_close_channels(&self) {
        match self {
            Self::Live(rec) => rec.signal_stop_and_close_channels(),
            #[cfg(test)]
            Self::TestHook(_) => {}
        }
    }

    fn stop(self) -> Vec<f32> {
        match self {
            Self::Live(rec) => rec.stop(),
            #[cfg(test)]
            Self::TestHook(flag) => {
                flag.store(true, std::sync::atomic::Ordering::SeqCst);
                Vec::new()
            }
        }
    }
}

struct LocalChunkOutcome {
    text: String,
    device: String,
    decoded_any_chunk: bool,
}

struct ActiveSession {
    recorder: SessionRecorder,
    pcm_tx: Option<UnboundedSender<Vec<u8>>>,
    f32_tx: Option<UnboundedSender<Vec<f32>>>,
    live_task: Option<tauri::async_runtime::JoinHandle<Result<String, String>>>,
    local_chunk_task: Option<tauri::async_runtime::JoinHandle<Result<LocalChunkOutcome, String>>>,
    watcher_stop: Arc<AtomicBool>,
    settings: AppSettings,
    plan: DictationPlan,
    api_key: Option<String>,
    local_model: Option<ResolvedLocalModel>,
}

impl ActiveSession {
    fn abort(mut self) {
        self.watcher_stop.store(true, Ordering::SeqCst);
        self.recorder.signal_stop_and_close_channels();
        drop(self.pcm_tx.take());
        drop(self.f32_tx.take());
        if let Some(handle) = self.live_task.take() {
            handle.abort();
        }
        if let Some(handle) = self.local_chunk_task.take() {
            handle.abort();
        }
        let _ = self.recorder.stop();
    }
}

/// Pause-segmented RMS VAD chunker for local Whisper streaming at 16 kHz.
///
/// Parameters (per ADR 0006 / v0.6.0 spec):
/// - 16 ms frames (256 samples)
/// - 48 ms onset (3 consecutive voiced frames)
/// - 250 ms pre-roll ring buffer (16 frames = 4,096 samples)
/// - 650 ms silence hangover (~41 frames) closes a speech chunk
/// - Discard voiced chunks shorter than 300 ms (4,800 voiced samples)
/// - Force-split continuous speech at 22 s (352,000 samples)
struct LocalVadChunker {
    pending: Vec<f32>,
    pre_roll: VecDeque<f32>,
    current: Vec<f32>,
    in_speech: bool,
    onset_frames: usize,
    voiced_samples: usize,
    silence_frames: usize,
}

impl LocalVadChunker {
    const FRAME_SAMPLES: usize = 256; // 16 ms at 16 kHz
    const ONSET_FRAMES_REQUIRED: usize = 3; // 48 ms
    const PRE_ROLL_SAMPLES: usize = 4_000; // 250 ms at 16 kHz
    const SILENCE_HANGOVER_FRAMES: usize = 41; // 656 ms
    const MIN_VOICED_SAMPLES: usize = 4_800; // 300 ms
    const MAX_CHUNK_SAMPLES: usize = 352_000; // 22 s
    const VOICE_RMS_THRESHOLD: f32 = 0.015;

    fn new() -> Self {
        Self {
            pending: Vec::with_capacity(Self::FRAME_SAMPLES * 2),
            pre_roll: VecDeque::with_capacity(Self::PRE_ROLL_SAMPLES + Self::FRAME_SAMPLES),
            current: Vec::new(),
            in_speech: false,
            onset_frames: 0,
            voiced_samples: 0,
            silence_frames: 0,
        }
    }

    fn push_pre_roll(&mut self, frame: &[f32]) {
        for &s in frame {
            self.pre_roll.push_back(s);
        }
        while self.pre_roll.len() > Self::PRE_ROLL_SAMPLES {
            self.pre_roll.pop_front();
        }
    }

    fn push_samples(&mut self, samples: &[f32]) -> Vec<Vec<f32>> {
        self.pending.extend_from_slice(samples);
        let mut emitted = Vec::new();

        while self.pending.len() >= Self::FRAME_SAMPLES {
            let frame: Vec<f32> = self.pending.drain(..Self::FRAME_SAMPLES).collect();
            let voiced = compute_rms(&frame) >= Self::VOICE_RMS_THRESHOLD;

            if !self.in_speech {
                self.push_pre_roll(&frame);
                if voiced {
                    self.onset_frames += 1;
                    if self.onset_frames >= Self::ONSET_FRAMES_REQUIRED {
                        self.in_speech = true;
                        self.current.clear();
                        self.current.extend(self.pre_roll.iter().copied());
                        self.pre_roll.clear();
                        self.voiced_samples = self.onset_frames * Self::FRAME_SAMPLES;
                        self.silence_frames = 0;
                        self.onset_frames = 0;
                    }
                } else {
                    self.onset_frames = 0;
                }
            } else {
                self.current.extend_from_slice(&frame);
                if voiced {
                    self.voiced_samples += Self::FRAME_SAMPLES;
                    self.silence_frames = 0;
                } else {
                    self.silence_frames += 1;
                }

                let reached_max = self.current.len() >= Self::MAX_CHUNK_SAMPLES;
                let reached_pause = self.silence_frames >= Self::SILENCE_HANGOVER_FRAMES;

                if reached_pause || reached_max {
                    let chunk = std::mem::take(&mut self.current);
                    let voiced_len = self.voiced_samples;
                    self.in_speech = false;
                    self.voiced_samples = 0;
                    self.silence_frames = 0;
                    self.onset_frames = 0;
                    if voiced_len >= Self::MIN_VOICED_SAMPLES {
                        emitted.push(chunk);
                    }
                }
            }
        }

        emitted
    }

    fn finish(&mut self) -> Option<Vec<f32>> {
        if !self.pending.is_empty() && self.in_speech {
            self.current.extend_from_slice(&self.pending);
            self.pending.clear();
        }
        if self.in_speech && self.voiced_samples >= Self::MIN_VOICED_SAMPLES && !self.current.is_empty() {
            self.in_speech = false;
            self.voiced_samples = 0;
            Some(std::mem::take(&mut self.current))
        } else {
            self.current.clear();
            self.in_speech = false;
            self.voiced_samples = 0;
            None
        }
    }
}

fn compute_rms(samples: &[f32]) -> f32 {
    if samples.is_empty() {
        return 0.0;
    }
    let sum_sq: f64 = samples.iter().map(|&s| (s as f64) * (s as f64)).sum();
    (sum_sq / (samples.len() as f64)).sqrt() as f32
}

/// Filter out classic Whisper silence-hallucination stubs on local Whisper chunks.
fn is_whisper_hallucination(text: &str, chunk_rms: f32) -> bool {
    let trimmed = text.trim();
    if trimmed.is_empty() {
        return true;
    }
    let lower = trimmed.to_ascii_lowercase();
    let stripped = lower
        .trim_matches(|c: char| matches!(c, '.' | '!' | '?' | ',' | ' ' | '♪' | '-'))
        .trim();
    if stripped.is_empty() {
        return true;
    }

    // Always drop explicit Whisper non-speech marker tokens
    if matches!(
        stripped,
        "[blank_audio]"
            | "(blank audio)"
            | "[music]"
            | "(music)"
            | "[applause]"
            | "(applause)"
            | "[silence]"
            | "(silence)"
            | "music"
    ) {
        return true;
    }

    // Drop common YouTube/silence hallucination phrases on low-energy or short silence chunks
    let is_stub_phrase = matches!(
        stripped,
        "thank you"
            | "thanks"
            | "thanks for watching"
            | "thank you for watching"
            | "please subscribe"
            | "subscribe"
            | "you"
            | "bye"
            | "mbc news"
    ) || stripped.starts_with("subtitles by")
        || stripped.starts_with("translated by");

    is_stub_phrase && chunk_rms < 0.03
}

fn stitch_chunk_texts(chunks: &[String]) -> String {
    chunks
        .iter()
        .map(|s| s.trim())
        .filter(|s| !s.is_empty())
        .collect::<Vec<_>>()
        .join(" ")
}

async fn decode_and_emit_local_chunk(
    chunk: Vec<f32>,
    whisper_mgr: &WhisperWorkerManager,
    local_model: &ResolvedLocalModel,
    initial_prompt: Option<&str>,
    language_override: Option<&'static str>,
    decoded_chunks: &mut Vec<String>,
    active_device: &mut String,
    app: &AppHandle,
) -> Result<(), String> {
    // Compute RMS over trimmed voiced speech (excluding 900 ms pre-roll + silence hangover)
    // so genuine short utterances like "Thank you." are never misclassified as silence hallucinations.
    let voiced_rms = compute_rms(&trim_silence_16k(&chunk));
    let mgr = whisper_mgr.clone();
    let model = local_model.clone();
    let prompt = initial_prompt.map(str::to_string);
    let (text, device) = tauri::async_runtime::spawn_blocking(move || {
        mgr.transcribe(&model, &chunk, prompt.as_deref(), language_override)
    })
    .await
    .map_err(|err| format!("local chunk worker join error: {err}"))??;

    *active_device = device;
    if !is_whisper_hallucination(&text, voiced_rms) {
        decoded_chunks.push(text.trim().to_string());
        let stitched = stitch_chunk_texts(decoded_chunks);
        let _ = app.emit(
            EVENT_DICTATION_INTERIM,
            DictationInterimPayload { text: stitched },
        );
    }
    Ok(())
}

async fn run_local_whisper_chunked_session(
    mut f32_rx: mpsc::UnboundedReceiver<Vec<f32>>,
    whisper_mgr: WhisperWorkerManager,
    llama_mgr: LlamaWorkerManager,
    local_model: ResolvedLocalModel,
    initial_prompt: Option<String>,
    language_override: Option<&'static str>,
    app: AppHandle,
) -> Result<LocalChunkOutcome, String> {
    // 6 GB VRAM mutual exclusion: unload llama-server before running Whisper chunks.
    llama_mgr.unload();

    let mut chunker = LocalVadChunker::new();
    let mut decoded_chunks: Vec<String> = Vec::new();
    let mut active_device = String::new();
    let mut decoded_any_chunk = false;

    while let Some(frame_batch) = f32_rx.recv().await {
        for chunk in chunker.push_samples(&frame_batch) {
            decoded_any_chunk = true;
            decode_and_emit_local_chunk(
                chunk,
                &whisper_mgr,
                &local_model,
                initial_prompt.as_deref(),
                language_override,
                &mut decoded_chunks,
                &mut active_device,
                &app,
            )
            .await?;
        }
    }

    if let Some(tail) = chunker.finish() {
        decoded_any_chunk = true;
        decode_and_emit_local_chunk(
            tail,
            &whisper_mgr,
            &local_model,
            initial_prompt.as_deref(),
            language_override,
            &mut decoded_chunks,
            &mut active_device,
            &app,
        )
        .await?;
    }

    Ok(LocalChunkOutcome {
        text: stitch_chunk_texts(&decoded_chunks),
        device: active_device,
        decoded_any_chunk,
    })
}

/// Deterministic silence-pause auto-stop tracker driven by ~50 ms RMS audio level ticks.
/// Armed only after speech is detected and strictly suppressed in `HoldToTalk` mode.
#[derive(Debug)]
struct SilenceAutoStopTracker {
    enabled: bool,
    speech_ticks: u32,
    speech_detected: bool,
    quiet_ticks: u32,
    triggered: bool,
}

impl SilenceAutoStopTracker {
    // Aligned with `rms_to_level(rms) = (rms * 4.5).sqrt()`:
    // 0.28 ~= 0.017 RMS (clear speech), 0.22 ~= 0.011 RMS (comfortably above laptop mic room noise).
    const SPEECH_THRESHOLD: f32 = 0.28;
    const SILENCE_THRESHOLD: f32 = 0.22;
    const SPEECH_TICKS_REQUIRED: u32 = 3; // ~150 ms of speech before arming
    const SILENCE_TICKS_REQUIRED: u32 = 60; // ~3.0 s of silence at 50 ms / tick

    fn new(auto_stop_on_pause: bool, trigger_mode: TriggerMode) -> Self {
        Self {
            enabled: auto_stop_on_pause && trigger_mode == TriggerMode::Toggle,
            speech_ticks: 0,
            speech_detected: false,
            quiet_ticks: 0,
            triggered: false,
        }
    }

    /// Push a normalized [0.0, 1.0] 50 ms RMS level sample. Returns `true` once when 3.0s
    /// of continuous silence follows detected speech.
    fn push_level(&mut self, level: f32) -> bool {
        if !self.enabled || self.triggered {
            return false;
        }
        if level >= Self::SPEECH_THRESHOLD {
            self.speech_ticks = self.speech_ticks.saturating_add(1);
            if self.speech_ticks >= Self::SPEECH_TICKS_REQUIRED {
                self.speech_detected = true;
            }
            self.quiet_ticks = 0;
            return false;
        }
        if self.speech_detected && level < Self::SILENCE_THRESHOLD {
            self.quiet_ticks = self.quiet_ticks.saturating_add(1);
            if self.quiet_ticks >= Self::SILENCE_TICKS_REQUIRED {
                self.triggered = true;
                return true;
            }
        } else if !self.speech_detected {
            self.speech_ticks = 0;
        } else {
            self.quiet_ticks = 0;
        }
        false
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

fn spawn_hold_to_talk_watcher(app: AppHandle, trigger_vk: u16, stop_flag: Arc<AtomicBool>) {
    let _ = std::thread::Builder::new()
        .name("kotha-hold-to-talk".to_string())
        .spawn(move || {
            // Brief settle period before polling release so initial press bounce doesn't prematurely stop.
            std::thread::sleep(Duration::from_millis(60));
            while !stop_flag.load(Ordering::Acquire) {
                if !win_key_is_down(trigger_vk) {
                    if !stop_flag.swap(true, Ordering::AcqRel) {
                        stop_dictation(&app);
                    }
                    break;
                }
                std::thread::sleep(Duration::from_millis(15));
            }
        });
}

#[derive(Default)]
pub struct DictationController {
    active: Mutex<Option<ActiveSession>>,
}

impl DictationController {
    /// Immediately cancel any active recording session, dropping the microphone stream
    /// and aborting any live transcription task. Returns true if a session was active.
    pub fn abort_active(&self) -> bool {
        let session = {
            let mut guard = self
                .active
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            guard.take()
        };
        if let Some(session) = session {
            session.abort();
            true
        } else {
            false
        }
    }
}

impl Drop for DictationController {
    fn drop(&mut self) {
        let _ = self.abort_active();
    }
}

/// Immediately abort any in-flight dictation capture, releasing the Windows microphone
/// handle and hiding the floating HUD (used on tray quit and app exit).
pub fn abort_dictation(app: &AppHandle) {
    unregister_escape_cancel(app);
    let controller = app.state::<DictationController>();
    let _ = controller.abort_active();
    set_status_and_notify(app, DictationStatus::Idle);
}

/// Cancel an active listening session cleanly without pasting anything (bound to `Esc` while listening).
pub fn cancel_dictation(app: &AppHandle) -> DictationStatus {
    if app.state::<DictationState>().get() != DictationStatus::Listening {
        return app.state::<DictationState>().get();
    }
    unregister_escape_cancel(app);
    let controller = app.state::<DictationController>();
    let _ = controller.abort_active();
    let _ = app.emit(
        EVENT_DICTATION_INTERIM,
        DictationInterimPayload {
            text: String::new(),
        },
    );
    paste::play_chime(440, 45);
    set_status_and_notify(app, DictationStatus::Idle)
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

    if next == DictationStatus::Listening {
        register_escape_cancel(app);
    } else {
        unregister_escape_cancel(app);
    }

    if let Some(tray) = app.tray_by_id(TRAY_ID) {
        let hotkey = load_current_settings(app)
            .map(|s| s.hotkey)
            .unwrap_or_else(|_| settings::DEFAULT_DICTATION_HOTKEY.to_string());
        let _ = tray.set_tooltip(Some(next.tray_tooltip_with_hotkey(&hotkey)));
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
                    whisper_mgr.prewarm(&path);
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
        }
    });
}

pub fn toggle_dictation(app: &AppHandle) -> DictationStatus {
    let current = app.state::<DictationState>().get();
    match current {
        DictationStatus::Idle => start_dictation(app, None),
        DictationStatus::Listening => stop_dictation(app),
        DictationStatus::Transcribing => DictationStatus::Transcribing,
    }
}

pub fn handle_dictation_shortcut_pressed(app: &AppHandle, trigger_vk: Option<u16>) -> DictationStatus {
    let trigger_mode = load_current_settings(app)
        .map(|s| s.trigger_mode)
        .unwrap_or_default();
    let current = app.state::<DictationState>().get();

    match trigger_mode {
        TriggerMode::Toggle => toggle_dictation(app),
        TriggerMode::HoldToTalk => match current {
            DictationStatus::Idle => start_dictation(app, trigger_vk),
            // Ignore OS key auto-repeat while the trigger key is being held down.
            DictationStatus::Listening => DictationStatus::Listening,
            DictationStatus::Transcribing => DictationStatus::Transcribing,
        },
    }
}

fn start_dictation(app: &AppHandle, hold_trigger_vk: Option<u16>) -> DictationStatus {
    let app_settings = match load_current_settings(app) {
        Ok(s) => s,
        Err(err) => {
            emit_error(app, err);
            return DictationStatus::Idle;
        }
    };

    let api_key = match secrets::get_gemini_api_key() {
        Ok(k) => k,
        Err(err) => {
            eprintln!("[Kotha Dictation] Credential Manager warning: {err}");
            None
        }
    };

    let window_info = if app_settings.cursor_mode_enabled {
        dictation_policy::detect_foreground_window()
    } else {
        ActiveWindowInfo::default()
    };
    let power_status = if app_settings.battery_saver {
        dictation_policy::detect_power_status()
    } else {
        PowerStatus::default()
    };
    let installed_model_ids: Vec<String> =
        if app_settings.battery_saver && power_status.on_battery {
            app.path()
                .app_data_dir()
                .map(|data_dir| {
                    models::list_models(&data_dir, app_settings.gpu_backend)
                        .into_iter()
                        .filter(|m| m.installed)
                        .map(|m| m.id)
                        .collect()
                })
                .unwrap_or_default()
        } else {
            Vec::new()
        };

    let plan = dictation_policy::resolve_dictation_plan(
        &app_settings,
        api_key.is_some(),
        &installed_model_ids,
        &window_info,
        power_status,
    );

    if app_settings.cursor_mode_enabled {
        if let Some(ref proc_name) = window_info.process_name {
            eprintln!(
                "[Kotha Dictation] cursor mode: foreground '{}' -> {:?}",
                proc_name, plan.cursor_category
            );
        }
    }
    if plan.battery_saver_active && plan.effective_model_id != app_settings.local_model_id {
        let pct = power_status
            .battery_percent
            .map(|p| format!("{p}%"))
            .unwrap_or_else(|| "unknown%".to_string());
        eprintln!(
            "[Kotha Dictation] battery saver ({pct}): routing local model '{}' -> '{}'",
            app_settings.local_model_id, plan.effective_model_id
        );
    }

    let local_model_res =
        resolve_local_model(app, &plan.effective_model_id, app_settings.gpu_backend);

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

    let use_cloud = plan.prefer_cloud;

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
            plan.merged_vocabulary.clone(),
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

    let (f32_tx, local_chunk_task) = if !use_cloud {
        if let Some(ref model) = local_model {
            if model.inference.engine == ModelEngine::Whisper {
                let (tx, rx) = mpsc::unbounded_channel::<Vec<f32>>();
                let whisper_mgr = app.state::<WhisperWorkerManager>().inner().clone();
                let llama_mgr = app.state::<LlamaWorkerManager>().inner().clone();
                let model_clone = model.clone();
                let prompt = model.build_initial_prompt(&plan.merged_vocabulary);
                let lang_override =
                    (plan.output_style == OutputStyle::CleanBangla).then_some("bn");
                let app_for_local = app.clone();
                let task = tauri::async_runtime::spawn(run_local_whisper_chunked_session(
                    rx,
                    whisper_mgr,
                    llama_mgr,
                    model_clone,
                    prompt,
                    lang_override,
                    app_for_local,
                ));
                (Some(tx), Some(task))
            } else {
                (None, None)
            }
        } else {
            (None, None)
        }
    } else {
        (None, None)
    };

    let watcher_stop = Arc::new(AtomicBool::new(false));
    let auto_stop_tracker = Arc::new(Mutex::new(SilenceAutoStopTracker::new(
        app_settings.auto_stop_on_pause,
        app_settings.trigger_mode,
    )));

    let app_for_levels = app.clone();
    let tracker_for_levels = Arc::clone(&auto_stop_tracker);
    let stop_flag_for_levels = Arc::clone(&watcher_stop);
    let level_cb: Arc<dyn Fn(f32) + Send + Sync> = Arc::new(move |level: f32| {
        let _ = app_for_levels.emit(
            EVENT_DICTATION_AUDIO_LEVEL,
            DictationAudioLevelPayload { level },
        );
        if !stop_flag_for_levels.load(Ordering::Acquire) {
            let should_stop = tracker_for_levels
                .lock()
                .map(|mut t| t.push_level(level))
                .unwrap_or(false);
            if should_stop && !stop_flag_for_levels.swap(true, Ordering::AcqRel) {
                let app_clone = app_for_levels.clone();
                tauri::async_runtime::spawn(async move {
                    stop_dictation(&app_clone);
                });
            }
        }
    });

    let recorder = match AudioRecorder::start_with_device(
        app_settings.input_device_name.as_deref(),
        pcm_tx.clone(),
        f32_tx.clone(),
        Some(level_cb),
    ) {
        Ok(rec) => rec,
        Err(err) => {
            if let Some(handle) = live_task {
                handle.abort();
            }
            if let Some(handle) = local_chunk_task {
                handle.abort();
            }
            emit_error(app, err);
            return DictationStatus::Idle;
        }
    };

    let trigger_mode = app_settings.trigger_mode;
    let session = ActiveSession {
        recorder: SessionRecorder::Live(recorder),
        pcm_tx,
        f32_tx,
        live_task,
        local_chunk_task,
        watcher_stop: Arc::clone(&watcher_stop),
        settings: app_settings,
        plan,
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
    let next_status = set_status_and_notify(app, DictationStatus::Listening);

    if trigger_mode == TriggerMode::HoldToTalk {
        if let Some(vk) = hold_trigger_vk {
            spawn_hold_to_talk_watcher(app.clone(), vk, watcher_stop);
        }
    }

    next_status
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

    session.watcher_stop.store(true, Ordering::SeqCst);
    paste::play_chime(620, 65);
    set_status_and_notify(app, DictationStatus::Transcribing);

    let app_handle = app.clone();
    tauri::async_runtime::spawn(async move {
        let stop_started = Instant::now();

        // 1. Signal stop + flush/close streaming channels IMMEDIATELY (< 1 ms) so Cloud Live sends
        //    `audioStreamEnd: true` and Local Chunked Streaming flushes its tail without blocking on
        //    OS microphone stream teardown; join the recorder thread concurrently.
        let mic_t0 = Instant::now();
        session.recorder.signal_stop_and_close_channels();
        drop(session.pcm_tx.take());
        drop(session.f32_tx.take());

        let recorder = session.recorder;
        let mic_join = tauri::async_runtime::spawn_blocking(move || recorder.stop());

        let mut final_text = String::new();
        let mut backend_used = String::new();
        let mut engine_kind = EngineKind::Cloud;
        let mut used_local_whisper = false;
        let mut live_failed = false;
        let cloud_attempted =
            session.settings.mode != TranscriptionMode::Local && session.api_key.is_some();
        let mut errors: Vec<String> = Vec::new();
        let mut live_ws_ms: u64 = 0;
        let mut unary_ms: u64 = 0;
        let mut local_ms: u64 = 0;
        let mut format_ms: u64 = 0;

        // 2. Tier 1: Streaming `gemini-transcribe-live-1` (concurrent with microphone teardown)
        if let Some(live_handle) = session.live_task.take() {
            let live_t0 = Instant::now();
            match tokio::time::timeout(Duration::from_millis(3_500), live_handle).await {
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
            live_ws_ms = live_t0.elapsed().as_millis() as u64;
        }

        // Collect full 16 kHz mono buffer (already completing concurrently)
        let recorded = mic_join.await.unwrap_or_default();
        let mic_stop_ms = mic_t0.elapsed().as_millis() as u64;

        if recorded.len() < MIN_AUDIO_SAMPLES && final_text.is_empty() {
            if let Some(handle) = session.local_chunk_task.take() {
                handle.abort();
            }
            set_status_and_notify(&app_handle, DictationStatus::Idle);
            return;
        }

        // 3. Await Chunked Local Whisper Streaming if active (already decoded pauses while speaking!)
        let mut local_chunk_handled = false;
        if final_text.is_empty() {
            if let Some(chunk_handle) = session.local_chunk_task.take() {
                let local_t0 = Instant::now();
                match chunk_handle.await {
                    Ok(Ok(outcome)) => {
                        if !outcome.text.trim().is_empty() {
                            final_text = outcome.text.trim().to_string();
                            engine_kind =
                                classify_local_engine(&outcome.device, session.settings.gpu_backend);
                            backend_used =
                                format!("whisper-rs ({})", outcome.device.to_lowercase());
                            used_local_whisper = true;
                            local_chunk_handled = true;
                        } else if outcome.decoded_any_chunk {
                            // All chunks were decoded and filtered as silence hallucinations;
                            // do not re-run a redundant full-utterance decode.
                            local_chunk_handled = true;
                        }
                    }
                    Ok(Err(err)) => errors.push(format!("local chunk worker: {err}")),
                    Err(join_err) => errors.push(format!("local chunk join error: {join_err}")),
                }
                local_ms = local_t0.elapsed().as_millis() as u64;
            }
        }

        // 4. Tier 2: Unary `gemini-transcribe-1` fallback (when Cloud/Auto with API key)
        let mut cloud_confirmed_silence = false;
        if final_text.is_empty() && session.settings.mode != TranscriptionMode::Local {
            if let Some(api_key) = &session.api_key {
                let unary_t0 = Instant::now();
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
                    &session.plan.merged_vocabulary,
                    session.plan.output_style,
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
                unary_ms = unary_t0.elapsed().as_millis() as u64;
            }
        }

        // 5. Tier 3: Isolated local GPU worker (`whisper-rs` Vulkan or on-demand `llama-server` Vulkan)
        let allow_local = !local_chunk_handled
            && (session.settings.mode == TranscriptionMode::Local
                || (session.settings.mode == TranscriptionMode::Auto
                    && !cloud_confirmed_silence
                    && (session.api_key.is_none() || !errors.is_empty())));

        if final_text.is_empty() && allow_local {
            let local_t0 = Instant::now();
            if let Some(local_model) = session.local_model.clone() {
                let trimmed_audio = trim_silence_16k(&recorded);
                let whisper_mgr = app_handle.state::<WhisperWorkerManager>().inner().clone();
                let llama_mgr = app_handle.state::<LlamaWorkerManager>().inner().clone();
                let gpu_backend = session.settings.gpu_backend;
                let whisper_lang_override =
                    (session.plan.output_style == OutputStyle::CleanBangla).then_some("bn");

                match local_model.inference.engine {
                    ModelEngine::Whisper => {
                        // Mutual exclusion on 6 GB VRAM: unload llama-server before running Whisper.
                        llama_mgr.unload();
                        let chunk_rms = compute_rms(&trimmed_audio);
                        let audio_for_local = trimmed_audio.clone();
                        let prompt =
                            local_model.build_initial_prompt(&session.plan.merged_vocabulary);

                        let local_res = tauri::async_runtime::spawn_blocking(move || {
                            whisper_mgr.transcribe(
                                &local_model,
                                &audio_for_local,
                                prompt.as_deref(),
                                whisper_lang_override,
                            )
                        })
                        .await;

                        match local_res {
                            Ok(Ok((text, device)))
                                if !is_whisper_hallucination(&text, chunk_rms) =>
                            {
                                final_text = text.trim().to_string();
                                engine_kind = classify_local_engine(&device, gpu_backend);
                                backend_used = format!("whisper-rs ({})", device.to_lowercase());
                                used_local_whisper = true;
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
                                    .transcribe_gemma4_audio(Gemma4AudioRequest {
                                        data_dir: &data_dir,
                                        backend: gpu_backend,
                                        model_path,
                                        mmproj_path,
                                        wav_bytes: &wav_bytes,
                                        custom_vocabulary: &session.plan.merged_vocabulary,
                                        output_style: session.plan.output_style,
                                        cursor_category: session.plan.cursor_category,
                                        normalize_nfc: local_model.inference.normalize_nfc,
                                    })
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
                }
            } else if session.settings.mode == TranscriptionMode::Local {
                errors.push("selected local model is not downloaded.".to_string());
            }
            local_ms = local_ms.saturating_add(local_t0.elapsed().as_millis() as u64);
        }

        // 6. Apply Latin-only Spell Corrector (Local Whisper), Cloud Output Style / Cursor Mode
        //    formatting, deterministic filler stripping, and offline Bangla -> Romanized transliteration.
        if !final_text.is_empty() {
            let fmt_t0 = Instant::now();
            if used_local_whisper && session.settings.english_spell_fix {
                final_text = spell_correct::correct_text(&final_text);
            }

            if engine_kind == EngineKind::Cloud && session.plan.needs_cloud_formatting() {
                if let Some(api_key) = &session.api_key {
                    final_text = gemini_unary::format_transcript_with_gemini(
                        api_key,
                        &final_text,
                        session.plan.output_style,
                        session.plan.cursor_category,
                    )
                    .await;
                }
            }

            if session.plan.strip_fillers {
                let cleaned = dictation_policy::strip_filler_words(&final_text);
                if !cleaned.is_empty() {
                    final_text = cleaned;
                }
            }

            if session.plan.output_style == OutputStyle::Romanized {
                let romanized = romanize::romanize_bangla_text(&final_text);
                if !romanized.trim().is_empty() {
                    final_text = romanized;
                }
            }
            format_ms = fmt_t0.elapsed().as_millis() as u64;
        }

        // 7. Deliver transcript (clipboard set + Ctrl+V; clipboard restore runs async in paste.rs),
        //    then immediately emit `dictation-completed` & hide HUD.
        if !final_text.is_empty() {
            let paste_t0 = Instant::now();
            let text_to_paste = final_text.clone();
            let auto_paste = session.settings.auto_paste;
            let restore_clipboard = session.settings.restore_clipboard;

            let paste_res = tauri::async_runtime::spawn_blocking(move || {
                paste::deliver_transcript(&text_to_paste, auto_paste, restore_clipboard)
            })
            .await;
            let paste_ms = paste_t0.elapsed().as_millis() as u64;
            let latency_ms = stop_started.elapsed().as_millis() as u64;

            eprintln!(
                "[Kotha Latency] backend={} total={}ms (mic_stop={}ms live_ws={}ms unary={}ms local={}ms format={}ms paste={}ms)",
                backend_used,
                latency_ms,
                mic_stop_ms,
                live_ws_ms,
                unary_ms,
                local_ms,
                format_ms,
                paste_ms
            );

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
            set_status_and_notify(&app_handle, DictationStatus::Idle);
        } else {
            if !errors.is_empty() {
                emit_error(&app_handle, errors.join(" | "));
            }
            set_status_and_notify(&app_handle, DictationStatus::Idle);
        }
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

    #[test]
    fn abort_active_and_drop_immediately_release_active_microphone_session() {
        use std::sync::atomic::{AtomicBool, Ordering};

        let stopped = Arc::new(AtomicBool::new(false));
        let controller = DictationController::default();
        assert!(!controller.abort_active());

        let settings = AppSettings::default();
        let plan = dictation_policy::resolve_dictation_plan(
            &settings,
            false,
            &[],
            &ActiveWindowInfo::default(),
            PowerStatus::default(),
        );
        {
            let mut guard = controller.active.lock().unwrap();
            *guard = Some(ActiveSession {
                recorder: SessionRecorder::TestHook(Arc::clone(&stopped)),
                pcm_tx: None,
                f32_tx: None,
                live_task: None,
                local_chunk_task: None,
                watcher_stop: Arc::new(AtomicBool::new(false)),
                settings: settings.clone(),
                plan: plan.clone(),
                api_key: None,
                local_model: None,
            });
        }

        assert!(controller.abort_active());
        assert!(stopped.load(Ordering::SeqCst));
        assert!(!controller.abort_active());

        // Also verify Drop releases any remaining active session.
        let stopped_on_drop = Arc::new(AtomicBool::new(false));
        {
            let dropped_controller = DictationController::default();
            let mut guard = dropped_controller.active.lock().unwrap();
            *guard = Some(ActiveSession {
                recorder: SessionRecorder::TestHook(Arc::clone(&stopped_on_drop)),
                pcm_tx: None,
                f32_tx: None,
                live_task: None,
                local_chunk_task: None,
                watcher_stop: Arc::new(AtomicBool::new(false)),
                settings,
                plan,
                api_key: None,
                local_model: None,
            });
        }
        assert!(stopped_on_drop.load(Ordering::SeqCst));
    }

    #[test]
    fn local_vad_chunker_segments_pauses_discards_short_blips_and_force_splits_at_22s() {
        let mut chunker = LocalVadChunker::new();

        // 1. Short 160ms noise blip (< 300ms voiced) followed by 800ms silence -> discarded!
        let blip = vec![0.2f32; 2_560];
        let silence = vec![0.0f32; 12_800];
        assert!(chunker.push_samples(&blip).is_empty());
        assert!(chunker.push_samples(&silence).is_empty());

        // 2. Real 1.0s speech segment + 0.7s silence -> emits 1 chunk with pre-roll!
        let speech = vec![0.25f32; 16_000];
        assert!(chunker.push_samples(&speech).is_empty());
        let emitted = chunker.push_samples(&silence);
        assert_eq!(emitted.len(), 1);
        assert!(emitted[0].len() > 16_000);

        // 3. Continuous 23s speech without pause -> force-splits at 22s!
        let long_speech = vec![0.2f32; 16_000 * 23];
        let split_chunks = chunker.push_samples(&long_speech);
        assert_eq!(split_chunks.len(), 1);
        assert!(split_chunks[0].len() >= LocalVadChunker::MAX_CHUNK_SAMPLES);
    }

    #[test]
    fn hallucination_guard_filters_silence_stubs_while_preserving_real_speech() {
        assert!(is_whisper_hallucination("[BLANK_AUDIO]", 0.2));
        assert!(is_whisper_hallucination("(music)", 0.2));
        assert!(is_whisper_hallucination("Thank you.", 0.01));
        assert!(is_whisper_hallucination("Thanks for watching.", 0.015));
        assert!(is_whisper_hallucination("   ...  ", 0.1));

        // Real loud "Thank you." or normal mixed Bangla+English must NOT be dropped
        assert!(!is_whisper_hallucination("Thank you.", 0.12));
        assert!(!is_whisper_hallucination("আজকে deploy করবো।", 0.01));
    }

    #[test]
    fn silence_auto_stop_fires_after_3s_in_toggle_mode_and_is_suppressed_in_hold_to_talk() {
        // Toggle mode + auto_stop_on_pause enabled
        let mut toggle_tracker = SilenceAutoStopTracker::new(true, TriggerMode::Toggle);
        // Pure silence before speech must never trigger
        for _ in 0..100 {
            assert!(!toggle_tracker.push_level(0.01));
        }
        // Detected speech (>= 3 ticks) arms the tracker
        for _ in 0..4 {
            assert!(!toggle_tracker.push_level(0.35));
        }
        // 59 quiet ticks (2.95s) must not trigger yet
        for _ in 0..59 {
            assert!(!toggle_tracker.push_level(0.02));
        }
        // 60th quiet tick (3.0s) fires once
        assert!(toggle_tracker.push_level(0.02));
        // Does not fire a second time
        assert!(!toggle_tracker.push_level(0.02));

        // HoldToTalk strictly suppresses auto-stop even when auto_stop_on_pause == true
        let mut hold_tracker = SilenceAutoStopTracker::new(true, TriggerMode::HoldToTalk);
        for _ in 0..5 {
            assert!(!hold_tracker.push_level(0.4));
        }
        for _ in 0..100 {
            assert!(!hold_tracker.push_level(0.01));
        }

        // Disabled auto-stop never fires
        let mut disabled_tracker = SilenceAutoStopTracker::new(false, TriggerMode::Toggle);
        for _ in 0..5 {
            assert!(!disabled_tracker.push_level(0.4));
        }
        for _ in 0..100 {
            assert!(!disabled_tracker.push_level(0.01));
        }
    }
}
