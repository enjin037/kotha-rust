//! Deep Dictation orchestration pipeline.
//!
//! Absorbs `DictationStatus`, tray tooltip formatting, and the unified single-mutex
//! `Listening -> Transcribing -> Idle` session state machine behind injected adapters for audio
//! capture, cloud dictation, clipboard/paste delivery, UI events, and OS environment probes,
//! consuming `SettingsCoordinator` and `LocalWorkerRuntime` directly.

use crate::audio::{encode_wav_pcm16_mono, TARGET_SAMPLE_RATE};
use crate::dictation_policy::{self, ActiveWindowInfo, CursorAppCategory, DictationPlan, PowerStatus};
use crate::gemini_gateway::DEFAULT_UNARY_MODEL;
use crate::gemini_live::DEFAULT_LIVE_MODEL;
use crate::llama_worker::Gemma4AudioRequest;
use crate::models::{ModelEngine, ResolvedLocalModel};
use crate::romanize;
use crate::settings::{AppSettings, GpuBackend, OutputStyle, TranscriptionMode, TriggerMode};
use crate::settings_coordinator::SettingsCoordinator;
use crate::spell_correct;
use crate::tinyasr_worker::{
    dedupe_bengali_danda_dot, resolve_tinyasr_threads, TinyAsrWorkerConfig, DEFAULT_TINYASR_BEAM,
};
use crate::vad::{
    compute_rms, is_whisper_hallucination, stitch_chunk_texts, trim_silence_16k, LocalVadChunker,
    SilenceAutoStopTracker,
};
use crate::worker_runtime::LocalWorkerRuntime;
use serde::{Deserialize, Serialize};
use std::future::Future;
use std::path::PathBuf;
use std::pin::Pin;
use std::sync::{
    atomic::{AtomicBool, Ordering},
    Arc, Mutex,
};
use std::time::{Duration, Instant};
use tokio::sync::mpsc::{self, UnboundedReceiver, UnboundedSender};
use tokio::sync::Notify;
use tokio::task::{AbortHandle, JoinHandle};

const MIN_AUDIO_SAMPLES: usize = 1_600; // 100 ms at 16 kHz

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum DictationStatus {
    Idle,
    Listening,
    Transcribing,
}

impl DictationStatus {
    pub fn tray_tooltip_with_hotkey(self, hotkey: &str) -> String {
        match self {
            DictationStatus::Idle => "kotha (কথা) — idle".to_string(),
            DictationStatus::Listening => {
                let key = hotkey.trim().to_ascii_lowercase();
                let label = if key.is_empty() {
                    "ctrl+alt+space"
                } else {
                    key.as_str()
                };
                format!("kotha (কথা) — listening… (press {label} to stop, esc to cancel)")
            }
            DictationStatus::Transcribing => "kotha (কথা) — transcribing…".to_string(),
        }
    }

    #[cfg(test)]
    pub fn tray_tooltip(self) -> String {
        self.tray_tooltip_with_hotkey("ctrl+alt+space")
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum EngineKind {
    Cloud,
    Vulkan,
    Cuda,
    Cpu,
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct DictationCompletedPayload {
    pub text: String,
    pub backend: String,
    pub latency_ms: u64,
    pub engine_kind: EngineKind,
    pub fallback_used: bool,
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

fn classify_and_label_local_backend(
    prefix: &str,
    device: &str,
    configured: GpuBackend,
) -> (EngineKind, String) {
    (
        classify_local_engine(device, configured),
        format!("{prefix} ({})", device.to_lowercase()),
    )
}

fn compute_fallback_used(
    mode: TranscriptionMode,
    cloud_attempted: bool,
    live_failed: bool,
    engine_kind: EngineKind,
    intentional_cpu_model: bool,
) -> bool {
    match engine_kind {
        EngineKind::Cloud => mode == TranscriptionMode::Auto && live_failed,
        EngineKind::Cpu => {
            if intentional_cpu_model {
                mode == TranscriptionMode::Auto && cloud_attempted
            } else {
                true
            }
        }
        EngineKind::Vulkan | EngineKind::Cuda => mode == TranscriptionMode::Auto && cloud_attempted,
    }
}

/// Resolve the single language code passed to TinyASR: never force `"bn"` onto
/// an English-only TinyASR profile when `OutputStyle::CleanBangla` is selected.
fn resolve_tinyasr_language(model: &ResolvedLocalModel, _output_style: OutputStyle) -> &'static str {
    model.inference.language.unwrap_or("bn")
}

pub trait AudioCaptureHandle: Send {
    fn signal_stop_and_close_channels(&self);
    fn stop(self: Box<Self>) -> Vec<f32>;
}

pub trait AudioCaptureAdapter: Send + Sync {
    fn start(
        &self,
        preferred_device: Option<&str>,
        pcm_tx: Option<UnboundedSender<Vec<u8>>>,
        f32_tx: Option<UnboundedSender<Vec<f32>>>,
        level_cb: Arc<dyn Fn(f32) + Send + Sync>,
    ) -> Result<Box<dyn AudioCaptureHandle>, String>;
}

pub type PipelineFuture<'a, T> = Pin<Box<dyn Future<Output = T> + Send + 'a>>;

pub trait CloudDictationAdapter: Send + Sync {
    fn run_live_session(
        &self,
        api_key: String,
        merged_vocabulary: Vec<String>,
        pcm_rx: UnboundedReceiver<Vec<u8>>,
        on_interim: Arc<dyn Fn(String) + Send + Sync>,
    ) -> PipelineFuture<'static, Result<String, String>>;

    fn transcribe_wav_unary<'a>(
        &'a self,
        api_key: &'a str,
        wav_bytes: &'a [u8],
        custom_vocabulary: &'a [String],
        output_style: OutputStyle,
    ) -> PipelineFuture<'a, Result<String, String>>;

    fn format_transcript<'a>(
        &'a self,
        api_key: &'a str,
        raw_text: &'a str,
        output_style: OutputStyle,
        cursor_category: CursorAppCategory,
    ) -> PipelineFuture<'a, String>;
}

pub trait PasteAdapter: Send + Sync {
    fn deliver_transcript(
        &self,
        text: &str,
        auto_paste: bool,
        restore_clipboard: bool,
    ) -> Result<(), String>;
    fn play_chime(&self, freq_hz: u32, duration_ms: u32);
}

pub trait DictationUiAdapter: Send + Sync {
    fn on_status_changed(&self, status: DictationStatus, hotkey: &str);
    fn on_interim(&self, text: String);
    fn on_audio_level(&self, level: f32);
    fn on_completed(&self, payload: DictationCompletedPayload);
    fn on_error(&self, message: String);
    fn set_escape_cancel(&self, enabled: bool);
}

pub trait DictationEnvAdapter: Send + Sync {
    fn api_key(&self) -> Option<String>;
    fn foreground_window(&self) -> ActiveWindowInfo;
    fn power_status(&self) -> PowerStatus;
    fn installed_model_ids(&self, backend: GpuBackend) -> Vec<String>;
    fn resolve_local_model(
        &self,
        model_id: &str,
        backend: GpuBackend,
    ) -> Result<ResolvedLocalModel, String>;
    fn data_dir(&self) -> Result<PathBuf, String>;
    fn is_key_down(&self, vk: u16) -> bool;
}

pub struct PipelineAdapters {
    pub audio: Arc<dyn AudioCaptureAdapter>,
    pub cloud: Arc<dyn CloudDictationAdapter>,
    pub paste: Arc<dyn PasteAdapter>,
    pub ui: Arc<dyn DictationUiAdapter>,
    pub env: Arc<dyn DictationEnvAdapter>,
}

struct LocalChunkOutcome {
    text: String,
    device: String,
    decoded_any_chunk: bool,
    backend_prefix: &'static str,
}

struct ActiveSession {
    recorder: Box<dyn AudioCaptureHandle>,
    pcm_tx: Option<UnboundedSender<Vec<u8>>>,
    f32_tx: Option<UnboundedSender<Vec<f32>>>,
    live_task: Option<JoinHandle<Result<String, String>>>,
    local_chunk_task: Option<JoinHandle<Result<LocalChunkOutcome, String>>>,
    watcher_stop: Arc<AtomicBool>,
    aborted: Arc<AtomicBool>,
    live_active: Arc<AtomicBool>,
    settings: AppSettings,
    plan: DictationPlan,
    api_key: Option<String>,
    local_model: Option<ResolvedLocalModel>,
}

impl ActiveSession {
    fn abort(mut self) {
        self.watcher_stop.store(true, Ordering::SeqCst);
        self.aborted.store(true, Ordering::SeqCst);
        self.live_active.store(false, Ordering::SeqCst);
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

struct InFlightCancellation {
    session_id: u64,
    aborted: Arc<AtomicBool>,
    live_active: Arc<AtomicBool>,
    finalize_task: Option<AbortHandle>,
    live_task: Option<AbortHandle>,
    chunk_task: Option<AbortHandle>,
}

impl InFlightCancellation {
    fn abort(self) {
        self.aborted.store(true, Ordering::SeqCst);
        self.live_active.store(false, Ordering::SeqCst);
        if let Some(h) = self.live_task {
            h.abort();
        }
        if let Some(h) = self.chunk_task {
            h.abort();
        }
        if let Some(h) = self.finalize_task {
            h.abort();
        }
    }
}

struct PipelineInner {
    status: DictationStatus,
    starting: bool,
    /// Monotonic epoch bumped on `start`, `cancel`, and `abort` so superseded finalize tasks
    /// can never paste text, emit stale events, or clobber a newer session's status.
    session_id: u64,
    active: Option<ActiveSession>,
    in_flight: Option<InFlightCancellation>,
}

struct StartingGuard<'a> {
    inner: &'a Mutex<PipelineInner>,
    active: bool,
}

impl Drop for StartingGuard<'_> {
    fn drop(&mut self) {
        if self.active {
            self.inner
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner())
                .starting = false;
        }
    }
}

struct PipelineCore {
    settings: SettingsCoordinator,
    worker_runtime: LocalWorkerRuntime,
    adapters: PipelineAdapters,
    runtime_handle: tokio::runtime::Handle,
    live_timeout: Duration,
    inner: Mutex<PipelineInner>,
    /// Serializes session-epoch-checked UI/Esc notifications (lock order: `ui_lock` -> `inner`).
    ui_lock: Mutex<()>,
    idle_notify: Notify,
}

impl Drop for PipelineCore {
    fn drop(&mut self) {
        let (session, in_flight) = {
            let mut inner = self
                .inner
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            (inner.active.take(), inner.in_flight.take())
        };
        if let Some(session) = session {
            session.abort();
        }
        if let Some(in_flight) = in_flight {
            in_flight.abort();
        }
    }
}

impl PipelineCore {
    fn status(&self) -> DictationStatus {
        self.inner
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .status
    }

    fn is_current_session(&self, captured_id: u64) -> bool {
        self.inner
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .session_id
            == captured_id
    }

    fn emit_status_if_current(
        &self,
        captured_id: u64,
        status: DictationStatus,
        hotkey: &str,
        escape_enabled: bool,
    ) {
        let _ui_guard = self
            .ui_lock
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        if !self.is_current_session(captured_id) {
            return;
        }
        self.adapters.ui.set_escape_cancel(escape_enabled);
        self.adapters.ui.on_status_changed(status, hotkey);
    }

    fn finish_if_current(
        &self,
        captured_id: u64,
        hotkey: &str,
        error: Option<String>,
        completed: Option<DictationCompletedPayload>,
    ) -> bool {
        let _ui_guard = self
            .ui_lock
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let updated = {
            let mut inner = self
                .inner
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            if inner.session_id != captured_id {
                return false;
            }
            if inner
                .in_flight
                .as_ref()
                .is_some_and(|f| f.session_id == captured_id)
            {
                inner.in_flight = None;
            }
            inner.status = DictationStatus::Idle;
            true
        };
        if updated {
            if let Some(msg) = error {
                eprintln!("[Kotha Dictation] {msg}");
                self.adapters.ui.on_error(msg);
            }
            if let Some(payload) = completed {
                self.adapters.ui.on_completed(payload);
            }
            self.adapters.ui.set_escape_cancel(false);
            self.adapters
                .ui
                .on_status_changed(DictationStatus::Idle, hotkey);
            self.idle_notify.notify_waiters();
        }
        updated
    }

    fn emit_error(&self, message: impl Into<String>) {
        let msg = message.into();
        eprintln!("[Kotha Dictation] {msg}");
        self.adapters.ui.on_error(msg);
    }

    fn prewarm_local_worker(
        &self,
        local_model: &ResolvedLocalModel,
        gpu_backend: GpuBackend,
        battery_saver_active: bool,
    ) {
        let model = local_model.clone();
        let runtime = self.worker_runtime.clone();
        let data_dir = match self.adapters.env.data_dir() {
            Ok(d) => d,
            Err(_) => return,
        };
        let handle = self.runtime_handle.clone();

        self.runtime_handle.spawn(async move {
            match model.inference.engine {
                ModelEngine::Whisper => {
                    let path = model.path.clone();
                    let _ = handle
                        .spawn_blocking(move || {
                            runtime.prewarm_whisper(&path);
                        })
                        .await;
                }
                ModelEngine::Gemma4Audio => {
                    if let Some((model_path, mmproj_path)) = model.gemma4_paths() {
                        runtime
                            .prewarm_llama(&data_dir, gpu_backend, model_path, Some(mmproj_path))
                            .await;
                    }
                }
                ModelEngine::TinyAsr => {
                    let threads = resolve_tinyasr_threads(battery_saver_active);
                    if let Ok(cfg) = TinyAsrWorkerConfig::from_model(&model, threads) {
                        let _ = handle
                            .spawn_blocking(move || {
                                runtime.prewarm_tinyasr(&cfg);
                            })
                            .await;
                    }
                }
            }
        });
    }

    fn spawn_hold_to_talk_watcher(
        self: &Arc<Self>,
        trigger_vk: u16,
        stop_flag: Arc<AtomicBool>,
    ) {
        let weak_core = Arc::downgrade(self);
        let _ = std::thread::Builder::new()
            .name("kotha-hold-to-talk".to_string())
            .spawn(move || {
                // Brief settle period before polling release so initial press bounce doesn't stop early.
                std::thread::sleep(Duration::from_millis(60));
                while !stop_flag.load(Ordering::Acquire) {
                    let Some(core) = weak_core.upgrade() else {
                        break;
                    };
                    if !core.adapters.env.is_key_down(trigger_vk) {
                        if !stop_flag.swap(true, Ordering::AcqRel) {
                            core.stop();
                        }
                        break;
                    }
                    std::thread::sleep(Duration::from_millis(15));
                }
            });
    }

    fn start(self: &Arc<Self>, hold_trigger_vk: Option<u16>) -> DictationStatus {
        // Reserve startup atomically so concurrent triggers cannot open two microphone streams.
        {
            let mut inner = self
                .inner
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            if inner.status != DictationStatus::Idle || inner.starting {
                return inner.status;
            }
            inner.starting = true;
        }
        let mut starting_guard = StartingGuard {
            inner: &self.inner,
            active: true,
        };

        let app_settings = self.settings.current();
        let api_key = self.adapters.env.api_key();

        let window_info = if app_settings.cursor_mode_enabled {
            self.adapters.env.foreground_window()
        } else {
            ActiveWindowInfo::default()
        };
        let power_status = if app_settings.battery_saver {
            self.adapters.env.power_status()
        } else {
            PowerStatus::default()
        };
        let installed_model_ids: Vec<String> =
            if app_settings.battery_saver && power_status.on_battery {
                self.adapters
                    .env
                    .installed_model_ids(app_settings.gpu_backend)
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

        let local_model_res = self
            .adapters
            .env
            .resolve_local_model(&plan.effective_model_id, app_settings.gpu_backend);

        match app_settings.mode {
            TranscriptionMode::Cloud if api_key.is_none() => {
                self.emit_error("cloud mode requires a gemini api key. open settings to save one.");
                return self.status();
            }
            TranscriptionMode::Local if local_model_res.is_err() => {
                self.emit_error(local_model_res.err().unwrap_or_else(|| {
                    "selected local whisper model is not downloaded.".to_string()
                }));
                return self.status();
            }
            TranscriptionMode::Auto if api_key.is_none() && local_model_res.is_err() => {
                self.emit_error(
                    "configure a gemini api key or download a local whisper model in settings to start dictating.",
                );
                return self.status();
            }
            _ => {}
        }

        let local_model = local_model_res.ok();
        let use_cloud = plan.prefer_cloud;

        if !use_cloud {
            if let Some(ref model) = local_model {
                self.prewarm_local_worker(
                    model,
                    app_settings.gpu_backend,
                    plan.battery_saver_active,
                );
            }
        }

        let watcher_stop = Arc::new(AtomicBool::new(false));
        let aborted = Arc::new(AtomicBool::new(false));
        let live_active = Arc::new(AtomicBool::new(true));

        let (pcm_tx, live_task) = if use_cloud {
            if let Some(key) = api_key.clone() {
                let (tx, rx) = mpsc::unbounded_channel::<Vec<u8>>();
                let ui = Arc::clone(&self.adapters.ui);
                let aborted_flag = Arc::clone(&aborted);
                let live_flag = Arc::clone(&live_active);
                let on_interim: Arc<dyn Fn(String) + Send + Sync> = Arc::new(move |interim_text| {
                    if !aborted_flag.load(Ordering::Acquire) && live_flag.load(Ordering::Acquire) {
                        ui.on_interim(interim_text);
                    }
                });
                let fut = self.adapters.cloud.run_live_session(
                    key,
                    plan.merged_vocabulary.clone(),
                    rx,
                    on_interim,
                );
                let task = self.runtime_handle.spawn(fut);
                (Some(tx), Some(task))
            } else {
                (None, None)
            }
        } else {
            (None, None)
        };

        let (f32_tx, local_chunk_task) = if !use_cloud {
            if let Some(ref model) = local_model {
                match model.inference.engine {
                    ModelEngine::Whisper => {
                        let (tx, rx) = mpsc::unbounded_channel::<Vec<f32>>();
                        let ctx = LocalChunkContext {
                            runtime: self.worker_runtime.clone(),
                            local_model: model.clone(),
                            initial_prompt: model.build_initial_prompt(&plan.merged_vocabulary),
                            language_override: (plan.output_style == OutputStyle::CleanBangla)
                                .then_some("bn"),
                            ui: Arc::clone(&self.adapters.ui),
                            handle: self.runtime_handle.clone(),
                            aborted: Arc::clone(&aborted),
                        };
                        let task = self
                            .runtime_handle
                            .spawn(run_local_whisper_chunked_session(rx, ctx));
                        (Some(tx), Some(task))
                    }
                    ModelEngine::TinyAsr if model.inference.supports_live_streaming => {
                        let threads = resolve_tinyasr_threads(plan.battery_saver_active);
                        if let Ok(cfg) = TinyAsrWorkerConfig::from_model(model, threads) {
                            let (tx, rx) = mpsc::unbounded_channel::<Vec<f32>>();
                            let lang = resolve_tinyasr_language(model, plan.output_style);
                            let ctx = TinyAsrLiveContext {
                                runtime: self.worker_runtime.clone(),
                                config: cfg,
                                lang,
                                context_phrases: plan.merged_vocabulary.clone(),
                                beam: DEFAULT_TINYASR_BEAM,
                                low_cpu: plan.battery_saver_active,
                                normalize_nfc: model.inference.normalize_nfc,
                                ui: Arc::clone(&self.adapters.ui),
                                handle: self.runtime_handle.clone(),
                                aborted: Arc::clone(&aborted),
                            };
                            let task = self
                                .runtime_handle
                                .spawn(run_local_tinyasr_live_session(rx, ctx));
                            (Some(tx), Some(task))
                        } else {
                            (None, None)
                        }
                    }
                    _ => (None, None),
                }
            } else {
                (None, None)
            }
        } else {
            (None, None)
        };

        let auto_stop_tracker = Arc::new(Mutex::new(SilenceAutoStopTracker::new(
            app_settings.auto_stop_on_pause,
            app_settings.trigger_mode,
        )));

        let ui_for_levels = Arc::clone(&self.adapters.ui);
        let tracker_for_levels = Arc::clone(&auto_stop_tracker);
        let stop_flag_for_levels = Arc::clone(&watcher_stop);
        let weak_core_for_levels = Arc::downgrade(self);
        let level_cb: Arc<dyn Fn(f32) + Send + Sync> = Arc::new(move |level: f32| {
            ui_for_levels.on_audio_level(level);
            if !stop_flag_for_levels.load(Ordering::Acquire) {
                let should_stop = tracker_for_levels
                    .lock()
                    .map(|mut t| t.push_level(level))
                    .unwrap_or(false);
                if should_stop && !stop_flag_for_levels.swap(true, Ordering::AcqRel) {
                    if let Some(core) = weak_core_for_levels.upgrade() {
                        let handle = core.runtime_handle.clone();
                        handle.spawn(async move {
                            core.stop();
                        });
                    }
                }
            }
        });

        let recorder = match self.adapters.audio.start(
            app_settings.input_device_name.as_deref(),
            pcm_tx.clone(),
            f32_tx.clone(),
            level_cb,
        ) {
            Ok(rec) => rec,
            Err(err) => {
                aborted.store(true, Ordering::SeqCst);
                live_active.store(false, Ordering::SeqCst);
                if let Some(handle) = live_task {
                    handle.abort();
                }
                if let Some(handle) = local_chunk_task {
                    handle.abort();
                }
                self.emit_error(err);
                return self.status();
            }
        };

        let trigger_mode = app_settings.trigger_mode;
        let hotkey = app_settings.hotkey.clone();
        let session = ActiveSession {
            recorder,
            pcm_tx,
            f32_tx,
            live_task,
            local_chunk_task,
            watcher_stop: Arc::clone(&watcher_stop),
            aborted,
            live_active,
            settings: app_settings,
            plan,
            api_key,
            local_model,
        };

        let (captured_id, replaced) = {
            let mut inner = self
                .inner
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            inner.starting = false;
            starting_guard.active = false;
            inner.session_id = inner.session_id.wrapping_add(1);
            let id = inner.session_id;
            inner.status = DictationStatus::Listening;
            (id, inner.active.replace(session))
        };
        if let Some(old_session) = replaced {
            old_session.abort();
        }

        self.adapters.ui.on_interim(String::new());
        self.adapters.paste.play_chime(880, 65);
        self.emit_status_if_current(captured_id, DictationStatus::Listening, &hotkey, true);

        if trigger_mode == TriggerMode::HoldToTalk {
            if let Some(vk) = hold_trigger_vk {
                self.spawn_hold_to_talk_watcher(vk, watcher_stop);
            }
        }

        DictationStatus::Listening
    }

    fn stop(self: &Arc<Self>) -> DictationStatus {
        let taken = {
            let mut inner = self
                .inner
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            if inner.status != DictationStatus::Listening {
                return inner.status;
            }
            match inner.active.take() {
                Some(session) => {
                    let captured_id = inner.session_id;
                    inner.status = DictationStatus::Transcribing;
                    Some((session, captured_id))
                }
                None => {
                    inner.session_id = inner.session_id.wrapping_add(1);
                    inner.status = DictationStatus::Idle;
                    None
                }
            }
        };

        let Some((mut session, captured_id)) = taken else {
            let hotkey = self.settings.current().hotkey;
            self.adapters.ui.set_escape_cancel(false);
            self.adapters
                .ui
                .on_status_changed(DictationStatus::Idle, &hotkey);
            self.idle_notify.notify_waiters();
            return DictationStatus::Idle;
        };

        session.watcher_stop.store(true, Ordering::SeqCst);
        let live_active_for_stop = Arc::clone(&session.live_active);
        let aborted_for_stop = Arc::clone(&session.aborted);
        let live_abort = session.live_task.as_ref().map(JoinHandle::abort_handle);
        let chunk_abort = session
            .local_chunk_task
            .as_ref()
            .map(JoinHandle::abort_handle);
        let hotkey_for_status = session.settings.hotkey.clone();

        self.adapters.paste.play_chime(620, 65);
        self.emit_status_if_current(
            captured_id,
            DictationStatus::Transcribing,
            &hotkey_for_status,
            false,
        );

        let core = Arc::clone(self);
        let finalize_handle = self.runtime_handle.spawn(async move {
            let stop_started = Instant::now();
            let hotkey = session.settings.hotkey.clone();

            // 1. Signal stop + flush/close streaming channels immediately (< 1 ms) so Cloud Live
            //    flushes and Chunked Local Streaming emits its tail concurrently with mic teardown.
            let mic_t0 = Instant::now();
            session.recorder.signal_stop_and_close_channels();
            drop(session.pcm_tx.take());
            drop(session.f32_tx.take());

            let recorder = session.recorder;
            let mic_join = core
                .runtime_handle
                .spawn_blocking(move || recorder.stop());

            let mut final_text = String::new();
            let mut backend_used = String::new();
            let mut engine_kind = EngineKind::Cloud;
            let mut used_local_spell_eligible = false;
            let mut live_failed = false;
            let cloud_attempted =
                session.settings.mode != TranscriptionMode::Local && session.api_key.is_some();
            let mut errors: Vec<String> = Vec::new();
            let mut live_ws_ms: u64 = 0;
            let mut unary_ms: u64 = 0;
            let mut local_ms: u64 = 0;
            let mut format_ms: u64 = 0;

            // 2. Tier 1: Streaming `gemini-transcribe-live-1` (concurrent with mic teardown)
            if let Some(mut live_handle) = session.live_task.take() {
                let live_t0 = Instant::now();
                match tokio::time::timeout(core.live_timeout, &mut live_handle).await {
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
                        // Abort timed-out Live WS task immediately so late frames never overwrite HUD.
                        session.live_active.store(false, Ordering::SeqCst);
                        live_handle.abort();
                        live_failed = true;
                        errors.push("live ws finalize timed out".to_string());
                    }
                }
                live_ws_ms = live_t0.elapsed().as_millis() as u64;
            }

            let recorded = mic_join.await.unwrap_or_default();
            let mic_stop_ms = mic_t0.elapsed().as_millis() as u64;

            if !core.is_current_session(captured_id) {
                if let Some(handle) = session.local_chunk_task.take() {
                    handle.abort();
                }
                return;
            }

            if recorded.len() < MIN_AUDIO_SAMPLES && final_text.is_empty() {
                if let Some(handle) = session.local_chunk_task.take() {
                    handle.abort();
                }
                core.finish_if_current(captured_id, &hotkey, None, None);
                return;
            }

            // 3. Await Chunked Local Whisper Streaming if active.
            let mut local_chunk_handled = false;
            if final_text.is_empty() {
                if let Some(chunk_handle) = session.local_chunk_task.take() {
                    let local_t0 = Instant::now();
                    match chunk_handle.await {
                        Ok(Ok(outcome)) => {
                            if !outcome.text.trim().is_empty() {
                                final_text = outcome.text.trim().to_string();
                                let (ek, be) = classify_and_label_local_backend(
                                    outcome.backend_prefix,
                                    &outcome.device,
                                    session.settings.gpu_backend,
                                );
                                engine_kind = ek;
                                backend_used = be;
                                used_local_spell_eligible = true;
                                local_chunk_handled = true;
                            } else if outcome.decoded_any_chunk {
                                // All chunks decoded and filtered as silence hallucinations;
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

            if !core.is_current_session(captured_id) {
                return;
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
                    match core
                        .adapters
                        .cloud
                        .transcribe_wav_unary(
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

            if !core.is_current_session(captured_id) {
                return;
            }

            // 5. Tier 3: Isolated local GPU worker (Whisper or Gemma 4 via LocalWorkerRuntime)
            let allow_local = !local_chunk_handled
                && (session.settings.mode == TranscriptionMode::Local
                    || (session.settings.mode == TranscriptionMode::Auto
                        && !cloud_confirmed_silence
                        && (session.api_key.is_none() || !errors.is_empty())));

            if final_text.is_empty() && allow_local {
                let local_t0 = Instant::now();
                if let Some(local_model) = session.local_model.clone() {
                    let trimmed_audio = trim_silence_16k(&recorded);
                    let runtime = core.worker_runtime.clone();
                    let gpu_backend = session.settings.gpu_backend;
                    let whisper_lang_override =
                        (session.plan.output_style == OutputStyle::CleanBangla).then_some("bn");

                    match local_model.inference.engine {
                        ModelEngine::Whisper => {
                            let chunk_rms = compute_rms(&trimmed_audio);
                            let audio_for_local = trimmed_audio.clone();
                            let prompt =
                                local_model.build_initial_prompt(&session.plan.merged_vocabulary);

                            let local_res = core
                                .runtime_handle
                                .spawn_blocking(move || {
                                    runtime.transcribe_whisper(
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
                                    let (ek, be) = classify_and_label_local_backend(
                                        "whisper-rs",
                                        &device,
                                        gpu_backend,
                                    );
                                    engine_kind = ek;
                                    backend_used = be;
                                    used_local_spell_eligible = true;
                                }
                                Ok(Ok(_)) => {}
                                Ok(Err(err)) => errors.push(format!("local worker: {err}")),
                                Err(join_err) => {
                                    errors.push(format!("local worker join error: {join_err}"))
                                }
                            }
                        }
                        ModelEngine::Gemma4Audio => {
                            match (core.adapters.env.data_dir(), local_model.gemma4_paths()) {
                                (Ok(data_dir), Some((model_path, mmproj_path))) => {
                                    let wav_bytes =
                                        encode_wav_pcm16_mono(&trimmed_audio, TARGET_SAMPLE_RATE);
                                    match runtime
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
                                            let (ek, be) = classify_and_label_local_backend(
                                                "llama-server",
                                                &device,
                                                gpu_backend,
                                            );
                                            engine_kind = ek;
                                            backend_used = be;
                                        }
                                        Ok(_) => {}
                                        Err(err) => errors.push(format!("gemma 4 worker: {err}")),
                                    }
                                }
                                _ => errors.push(format!(
                                    "{} audio artifacts are incomplete.",
                                    local_model.name.to_ascii_lowercase()
                                )),
                            }
                        }
                        ModelEngine::TinyAsr => {
                            let threads =
                                resolve_tinyasr_threads(session.plan.battery_saver_active);
                            match TinyAsrWorkerConfig::from_model(&local_model, threads) {
                                Ok(cfg) => {
                                    let lang = resolve_tinyasr_language(
                                        &local_model,
                                        session.plan.output_style,
                                    );
                                    let audio_for_local = trimmed_audio.clone();
                                    let vocab = session.plan.merged_vocabulary.clone();
                                    let local_res = core
                                        .runtime_handle
                                        .spawn_blocking(move || {
                                            runtime.transcribe_tinyasr(
                                                &local_model,
                                                &cfg,
                                                &audio_for_local,
                                                &vocab,
                                                DEFAULT_TINYASR_BEAM,
                                            )
                                        })
                                        .await;

                                    match local_res {
                                        Ok(Ok((text, device))) if !text.trim().is_empty() => {
                                            let trimmed = text.trim();
                                            final_text = if lang == "bn" {
                                                dedupe_bengali_danda_dot(trimmed)
                                            } else {
                                                trimmed.to_string()
                                            };
                                            let (ek, be) = classify_and_label_local_backend(
                                                "tinyasr",
                                                &device,
                                                gpu_backend,
                                            );
                                            engine_kind = ek;
                                            backend_used = be;
                                            used_local_spell_eligible = true;
                                        }
                                        Ok(Ok(_)) => {}
                                        Ok(Err(err)) => {
                                            errors.push(format!("tinyasr worker: {err}"));
                                        }
                                        Err(join_err) => {
                                            errors.push(format!(
                                                "tinyasr worker join error: {join_err}"
                                            ));
                                        }
                                    }
                                }
                                Err(err) => errors.push(err),
                            }
                        }
                    }
                } else if session.settings.mode == TranscriptionMode::Local {
                    errors.push("selected local model is not downloaded.".to_string());
                }
                local_ms = local_ms.saturating_add(local_t0.elapsed().as_millis() as u64);
            }

            if !core.is_current_session(captured_id) {
                return;
            }

            // 6. Post-processing order:
            //    Spell Corrector -> Cloud rewrite -> Filler strip -> Offline romanizer.
            if !final_text.is_empty() {
                let fmt_t0 = Instant::now();
                if used_local_spell_eligible && session.settings.english_spell_fix {
                    final_text = spell_correct::correct_text(&final_text);
                }

                if engine_kind == EngineKind::Cloud && session.plan.needs_cloud_formatting() {
                    if let Some(api_key) = &session.api_key {
                        final_text = core
                            .adapters
                            .cloud
                            .format_transcript(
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

            if !core.is_current_session(captured_id) {
                return;
            }

            // 7. Deliver transcript, emit completion payload, and transition back to Idle.
            if !final_text.is_empty() {
                let paste_t0 = Instant::now();
                let text_to_paste = final_text.clone();
                let auto_paste = session.settings.auto_paste;
                let restore_clipboard = session.settings.restore_clipboard;
                let paste_adapter = Arc::clone(&core.adapters.paste);

                let paste_res = core
                    .runtime_handle
                    .spawn_blocking(move || {
                        paste_adapter.deliver_transcript(
                            &text_to_paste,
                            auto_paste,
                            restore_clipboard,
                        )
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

                let paste_error = match paste_res {
                    Ok(Err(err)) => Some(format!("transcribed, but auto-paste failed: {err}")),
                    _ => None,
                };
                let intentional_cpu_model = session
                    .local_model
                    .as_ref()
                    .is_some_and(|m| m.inference.engine == ModelEngine::TinyAsr);
                let fallback_used = compute_fallback_used(
                    session.settings.mode,
                    cloud_attempted,
                    live_failed,
                    engine_kind,
                    intentional_cpu_model,
                );
                core.finish_if_current(
                    captured_id,
                    &hotkey,
                    paste_error,
                    Some(DictationCompletedPayload {
                        text: final_text,
                        backend: backend_used,
                        latency_ms,
                        engine_kind,
                        fallback_used,
                    }),
                );
            } else {
                let err_msg = (!errors.is_empty()).then(|| errors.join(" | "));
                core.finish_if_current(captured_id, &hotkey, err_msg, None);
            }
        });

        // Register in-flight cancellation handles so `abort()` during Transcribing cancels immediately.
        let finalize_abort = finalize_handle.abort_handle();
        let superseded = {
            let mut inner = self
                .inner
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            if inner.session_id == captured_id && inner.status == DictationStatus::Transcribing {
                inner.in_flight = Some(InFlightCancellation {
                    session_id: captured_id,
                    aborted: aborted_for_stop,
                    live_active: live_active_for_stop,
                    finalize_task: Some(finalize_abort),
                    live_task: live_abort,
                    chunk_task: chunk_abort,
                });
                None
            } else {
                Some(InFlightCancellation {
                    session_id: captured_id,
                    aborted: aborted_for_stop,
                    live_active: live_active_for_stop,
                    finalize_task: Some(finalize_abort),
                    live_task: live_abort,
                    chunk_task: chunk_abort,
                })
            }
        };
        if let Some(cancel_stale) = superseded {
            cancel_stale.abort();
        }

        self.status()
    }

    fn cancel(&self) -> DictationStatus {
        let (captured_id, session) = {
            let mut inner = self
                .inner
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            if inner.status != DictationStatus::Listening {
                return inner.status;
            }
            inner.session_id = inner.session_id.wrapping_add(1);
            inner.status = DictationStatus::Idle;
            (inner.session_id, inner.active.take())
        };

        let hotkey = self.settings.current().hotkey;
        if let Some(session) = session {
            session.abort();
        }
        self.adapters.ui.on_interim(String::new());
        self.adapters.paste.play_chime(440, 45);
        self.emit_status_if_current(captured_id, DictationStatus::Idle, &hotkey, false);
        self.idle_notify.notify_waiters();
        DictationStatus::Idle
    }

    fn abort(&self) {
        let (captured_id, session, in_flight) = {
            let mut inner = self
                .inner
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            inner.session_id = inner.session_id.wrapping_add(1);
            inner.status = DictationStatus::Idle;
            (
                inner.session_id,
                inner.active.take(),
                inner.in_flight.take(),
            )
        };

        let hotkey = self.settings.current().hotkey;
        if let Some(session) = session {
            session.abort();
        }
        if let Some(in_flight) = in_flight {
            in_flight.abort();
        }
        self.emit_status_if_current(captured_id, DictationStatus::Idle, &hotkey, false);
        self.idle_notify.notify_waiters();
    }
}

struct LocalChunkContext {
    runtime: LocalWorkerRuntime,
    local_model: ResolvedLocalModel,
    initial_prompt: Option<String>,
    language_override: Option<&'static str>,
    ui: Arc<dyn DictationUiAdapter>,
    handle: tokio::runtime::Handle,
    aborted: Arc<AtomicBool>,
}

async fn decode_and_emit_local_chunk(
    chunk: Vec<f32>,
    ctx: &LocalChunkContext,
    decoded_chunks: &mut Vec<String>,
    active_device: &mut String,
) -> Result<(), String> {
    // Compute RMS over trimmed voiced speech (excluding pre-roll + silence hangover) so short
    // utterances like "Thank you." are never misclassified as silence hallucinations.
    let voiced_rms = compute_rms(&trim_silence_16k(&chunk));
    let rt = ctx.runtime.clone();
    let model = ctx.local_model.clone();
    let prompt = ctx.initial_prompt.clone();
    let lang = ctx.language_override;
    let (text, device) = ctx
        .handle
        .spawn_blocking(move || rt.transcribe_whisper(&model, &chunk, prompt.as_deref(), lang))
        .await
        .map_err(|err| format!("local chunk worker join error: {err}"))??;

    *active_device = device;
    if !is_whisper_hallucination(&text, voiced_rms) {
        decoded_chunks.push(text.trim().to_string());
        if !ctx.aborted.load(Ordering::Acquire) {
            let stitched = stitch_chunk_texts(decoded_chunks);
            ctx.ui.on_interim(stitched);
        }
    }
    Ok(())
}

async fn run_local_whisper_chunked_session(
    mut f32_rx: UnboundedReceiver<Vec<f32>>,
    ctx: LocalChunkContext,
) -> Result<LocalChunkOutcome, String> {
    let mut chunker = LocalVadChunker::new();
    let mut decoded_chunks: Vec<String> = Vec::new();
    let mut active_device = String::new();
    let mut decoded_any_chunk = false;

    while let Some(frame_batch) = f32_rx.recv().await {
        for chunk in chunker.push_samples(&frame_batch) {
            decoded_any_chunk = true;
            decode_and_emit_local_chunk(chunk, &ctx, &mut decoded_chunks, &mut active_device)
                .await?;
        }
    }

    if let Some(tail) = chunker.finish() {
        decoded_any_chunk = true;
        decode_and_emit_local_chunk(tail, &ctx, &mut decoded_chunks, &mut active_device).await?;
    }

    Ok(LocalChunkOutcome {
        text: stitch_chunk_texts(&decoded_chunks),
        device: active_device,
        decoded_any_chunk,
        backend_prefix: "whisper-rs",
    })
}

struct TinyAsrLiveContext {
    runtime: LocalWorkerRuntime,
    config: TinyAsrWorkerConfig,
    lang: &'static str,
    context_phrases: Vec<String>,
    beam: usize,
    low_cpu: bool,
    normalize_nfc: bool,
    ui: Arc<dyn DictationUiAdapter>,
    handle: tokio::runtime::Handle,
    aborted: Arc<AtomicBool>,
}

async fn run_local_tinyasr_live_session(
    mut f32_rx: UnboundedReceiver<Vec<f32>>,
    ctx: TinyAsrLiveContext,
) -> Result<LocalChunkOutcome, String> {
    let lang = ctx.lang;
    let ui = ctx.ui;
    let aborted = ctx.aborted;
    let rt = ctx.runtime;
    let cfg = ctx.config;
    let context_phrases = ctx.context_phrases;
    let beam = ctx.beam;
    let low_cpu = ctx.low_cpu;
    let normalize_nfc = ctx.normalize_nfc;

    let (raw_text, device) = ctx
        .handle
        .spawn_blocking(move || {
            let aborted_cb = Arc::clone(&aborted);
            rt.run_tinyasr_live_session(
                &cfg,
                lang,
                &context_phrases,
                beam,
                low_cpu,
                normalize_nfc,
                &mut f32_rx,
                &aborted,
                &move |preview| {
                    if !aborted_cb.load(Ordering::Acquire) {
                        let cleaned = if lang == "bn" {
                            dedupe_bengali_danda_dot(&preview)
                        } else {
                            preview
                        };
                        ui.on_interim(cleaned);
                    }
                },
            )
        })
        .await
        .map_err(|err| format!("tinyasr live session join error: {err}"))??;

    let cleaned = if lang == "bn" {
        dedupe_bengali_danda_dot(raw_text.trim())
    } else {
        raw_text.trim().to_string()
    };

    Ok(LocalChunkOutcome {
        text: cleaned,
        device,
        decoded_any_chunk: true,
        backend_prefix: "tinyasr",
    })
}

/// Unified dictation pipeline owning status transitions, active session lifecycle, and
/// Tier 1 Live -> Tier 2 Unary -> Tier 3 Local Worker orchestration.
#[derive(Clone)]
pub struct DictationPipeline {
    core: Arc<PipelineCore>,
}

impl DictationPipeline {
    pub fn new(
        settings: SettingsCoordinator,
        worker_runtime: LocalWorkerRuntime,
        adapters: PipelineAdapters,
        runtime_handle: tokio::runtime::Handle,
        live_timeout: Duration,
    ) -> Self {
        Self {
            core: Arc::new(PipelineCore {
                settings,
                worker_runtime,
                adapters,
                runtime_handle,
                live_timeout,
                inner: Mutex::new(PipelineInner {
                    status: DictationStatus::Idle,
                    starting: false,
                    session_id: 0,
                    active: None,
                    in_flight: None,
                }),
                ui_lock: Mutex::new(()),
                idle_notify: Notify::new(),
            }),
        }
    }

    pub fn status(&self) -> DictationStatus {
        self.core.status()
    }

    pub fn toggle(&self) -> DictationStatus {
        match self.core.status() {
            DictationStatus::Idle => self.core.start(None),
            DictationStatus::Listening => self.core.stop(),
            DictationStatus::Transcribing => DictationStatus::Transcribing,
        }
    }

    pub fn handle_shortcut_pressed(&self, trigger_vk: Option<u16>) -> DictationStatus {
        let trigger_mode = self.core.settings.current().trigger_mode;
        let current = self.core.status();

        match trigger_mode {
            TriggerMode::Toggle => self.toggle(),
            TriggerMode::HoldToTalk => match current {
                DictationStatus::Idle => self.core.start(trigger_vk),
                // Ignore OS key auto-repeat while the trigger key is held down.
                DictationStatus::Listening => DictationStatus::Listening,
                DictationStatus::Transcribing => DictationStatus::Transcribing,
            },
        }
    }

    pub fn cancel(&self) -> DictationStatus {
        self.core.cancel()
    }

    pub fn abort(&self) {
        self.core.abort();
    }

    #[cfg(test)]
    async fn wait_for_idle(&self) {
        loop {
            let notified = self.core.idle_notify.notified();
            tokio::pin!(notified);
            notified.as_mut().enable();
            if self.status() == DictationStatus::Idle {
                return;
            }
            notified.await;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::models::{ModelInferenceProfile, ModelRole};
    use crate::settings_coordinator::{
        AutostartAdapter, BackendEvictor, CoordinatorAdapters, PhoneticHookAdapter,
        SettingsObserver, ShortcutRollbackFn, ShortcutsAdapter,
    };
    use crate::whisper_worker::TimedSegment;
    use crate::worker_runtime::{
        LlamaLaunchError, LlamaLaunchMode, LlamaProcess, LlamaProcessAdapter, LlamaServerConfig,
        RuntimeFuture, WhisperProcess, WhisperProcessAdapter, WorkerStatusInfo,
    };
    use std::collections::VecDeque;
    use std::path::Path;
    use std::sync::atomic::AtomicUsize;
    use std::time::{SystemTime, UNIX_EPOCH};

    // --- No-op SettingsCoordinator adapters for pipeline tests ---
    struct NoopShortcuts;
    impl ShortcutsAdapter for NoopShortcuts {
        fn apply(&self, _: &str, _: &str) -> Result<ShortcutRollbackFn, String> {
            Ok(Box::new(|| {}))
        }
    }
    struct NoopPhonetic;
    impl PhoneticHookAdapter for NoopPhonetic {
        fn current_config(&self) -> (bool, bool) {
            (true, true)
        }
        fn sync_config(&self, _: bool, _: bool) {}
        fn is_enabled(&self) -> bool {
            false
        }
        fn set_enabled(&self, enabled: bool) -> Result<bool, String> {
            Ok(enabled)
        }
    }
    struct NoopAutostart;
    impl AutostartAdapter for NoopAutostart {
        fn set_launch_on_login(&self, _: bool) -> Result<(), String> {
            Ok(())
        }
    }
    struct NoopEvictor;
    impl BackendEvictor for NoopEvictor {
        fn evict_for_backend_switch(&self) -> WorkerStatusInfo {
            WorkerStatusInfo {
                running: false,
                device: None,
                model_path: None,
            }
        }
    }
    struct NoopObserver;
    impl SettingsObserver for NoopObserver {
        fn on_settings_changed(&self, _: &AppSettings) {}
        fn on_worker_status_changed(&self, _: WorkerStatusInfo) {}
    }

    fn test_settings(initial: AppSettings) -> SettingsCoordinator {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let dir = std::env::temp_dir().join(format!("kotha_dp_test_{nanos}"));
        SettingsCoordinator::with_initial(
            dir,
            initial,
            CoordinatorAdapters {
                shortcuts: Arc::new(NoopShortcuts),
                phonetic: Arc::new(NoopPhonetic),
                autostart: Arc::new(NoopAutostart),
                backend_evictor: Arc::new(NoopEvictor),
                observer: Arc::new(NoopObserver),
            },
        )
    }

    fn fake_whisper_model() -> ResolvedLocalModel {
        ResolvedLocalModel {
            id: "test-whisper".to_string(),
            name: "Test Whisper".to_string(),
            path: PathBuf::from("test-whisper.bin"),
            aux_paths: Vec::new(),
            inference: ModelInferenceProfile {
                role: ModelRole::CodeSwitch,
                engine: ModelEngine::Whisper,
                language: None,
                supports_timestamps: true,
                supports_live_streaming: false,
                normalize_nfc: false,
                default_prompt: None,
            },
        }
    }

    // --- Fake Whisper & Llama adapters reusing Wave 1 LocalWorkerRuntime ---
    struct FakeWhisperProc {
        device: String,
        responses: Arc<Mutex<VecDeque<Result<String, String>>>>,
        calls: Arc<AtomicUsize>,
    }
    impl WhisperProcess for FakeWhisperProc {
        fn device(&self) -> &str {
            &self.device
        }
        fn is_alive(&mut self) -> bool {
            true
        }
        fn transcribe(
            &mut self,
            _: &ResolvedLocalModel,
            _: &[f32],
            _: Option<&str>,
            _: Option<&str>,
        ) -> Result<String, String> {
            self.calls.fetch_add(1, Ordering::SeqCst);
            self.responses
                .lock()
                .unwrap()
                .pop_front()
                .unwrap_or_else(|| Ok(String::new()))
        }
        fn transcribe_meeting_segments(
            &mut self,
            _: &ResolvedLocalModel,
            _: &[f32],
            _: Option<&str>,
            _: &dyn Fn(u8),
        ) -> Result<Vec<TimedSegment>, String> {
            Ok(Vec::new())
        }
        fn shutdown(&mut self) {}
    }

    struct FakeWhisperAdapter {
        device: String,
        spawns: Arc<AtomicUsize>,
        calls: Arc<AtomicUsize>,
        responses: Arc<Mutex<VecDeque<Result<String, String>>>>,
    }
    impl WhisperProcessAdapter for FakeWhisperAdapter {
        fn spawn(&self, _: &Path) -> Result<Box<dyn WhisperProcess>, String> {
            self.spawns.fetch_add(1, Ordering::SeqCst);
            Ok(Box::new(FakeWhisperProc {
                device: self.device.clone(),
                responses: Arc::clone(&self.responses),
                calls: Arc::clone(&self.calls),
            }))
        }
    }

    struct FakeLlamaAdapter {
        spawns: Arc<AtomicUsize>,
    }
    impl LlamaProcessAdapter for FakeLlamaAdapter {
        fn launch<'a>(
            &'a self,
            _: &'a Path,
            _: &'a LlamaServerConfig,
            _: LlamaLaunchMode,
        ) -> RuntimeFuture<'a, Result<Arc<dyn LlamaProcess>, LlamaLaunchError>> {
            self.spawns.fetch_add(1, Ordering::SeqCst);
            Box::pin(async { Err(LlamaLaunchError::Fatal("unused in test".to_string())) })
        }
    }

    // --- Fake pipeline adapters ---
    struct FakeAudioHandle {
        samples: Vec<f32>,
        stopped: Arc<AtomicBool>,
        f32_tx: Option<UnboundedSender<Vec<f32>>>,
        chunks_to_push: Vec<Vec<f32>>,
    }
    impl AudioCaptureHandle for FakeAudioHandle {
        fn signal_stop_and_close_channels(&self) {
            if let Some(tx) = &self.f32_tx {
                for chunk in &self.chunks_to_push {
                    let _ = tx.send(chunk.clone());
                }
            }
        }
        fn stop(mut self: Box<Self>) -> Vec<f32> {
            self.f32_tx.take();
            self.stopped.store(true, Ordering::SeqCst);
            self.samples
        }
    }

    struct FakeAudioAdapter {
        samples: Vec<f32>,
        chunks_to_push: Vec<Vec<f32>>,
        stopped_flags: Arc<Mutex<Vec<Arc<AtomicBool>>>>,
    }
    impl AudioCaptureAdapter for FakeAudioAdapter {
        fn start(
            &self,
            _: Option<&str>,
            _: Option<UnboundedSender<Vec<u8>>>,
            f32_tx: Option<UnboundedSender<Vec<f32>>>,
            _: Arc<dyn Fn(f32) + Send + Sync>,
        ) -> Result<Box<dyn AudioCaptureHandle>, String> {
            let flag = Arc::new(AtomicBool::new(false));
            self.stopped_flags.lock().unwrap().push(Arc::clone(&flag));
            Ok(Box::new(FakeAudioHandle {
                samples: self.samples.clone(),
                stopped: flag,
                f32_tx,
                chunks_to_push: self.chunks_to_push.clone(),
            }))
        }
    }

    enum LiveBehavior {
        Return(Result<String, String>),
        Hang,
    }

    struct FakeCloudAdapter {
        live: Mutex<LiveBehavior>,
        unary: Mutex<Result<String, String>>,
        format_result: Mutex<String>,
        unary_calls: Arc<AtomicUsize>,
        format_calls: Arc<AtomicUsize>,
        format_gate: Mutex<Option<tokio::sync::watch::Receiver<bool>>>,
    }
    impl FakeCloudAdapter {
        fn new(live: LiveBehavior, unary: Result<String, String>) -> Arc<Self> {
            Arc::new(Self {
                live: Mutex::new(live),
                unary: Mutex::new(unary),
                format_result: Mutex::new("formatted-output".to_string()),
                unary_calls: Arc::new(AtomicUsize::new(0)),
                format_calls: Arc::new(AtomicUsize::new(0)),
                format_gate: Mutex::new(None),
            })
        }
    }
    impl CloudDictationAdapter for FakeCloudAdapter {
        fn run_live_session(
            &self,
            _: String,
            _: Vec<String>,
            mut pcm_rx: UnboundedReceiver<Vec<u8>>,
            _: Arc<dyn Fn(String) + Send + Sync>,
        ) -> PipelineFuture<'static, Result<String, String>> {
            let behavior = match &*self.live.lock().unwrap() {
                LiveBehavior::Return(res) => LiveBehavior::Return(res.clone()),
                LiveBehavior::Hang => LiveBehavior::Hang,
            };
            Box::pin(async move {
                while pcm_rx.recv().await.is_some() {}
                match behavior {
                    LiveBehavior::Return(res) => res,
                    LiveBehavior::Hang => std::future::pending().await,
                }
            })
        }

        fn transcribe_wav_unary<'a>(
            &'a self,
            _: &'a str,
            _: &'a [u8],
            _: &'a [String],
            _: OutputStyle,
        ) -> PipelineFuture<'a, Result<String, String>> {
            self.unary_calls.fetch_add(1, Ordering::SeqCst);
            let res = self.unary.lock().unwrap().clone();
            Box::pin(async move { res })
        }

        fn format_transcript<'a>(
            &'a self,
            _: &'a str,
            _: &'a str,
            _: OutputStyle,
            _: CursorAppCategory,
        ) -> PipelineFuture<'a, String> {
            self.format_calls.fetch_add(1, Ordering::SeqCst);
            let out = self.format_result.lock().unwrap().clone();
            let gate = self.format_gate.lock().unwrap().clone();
            Box::pin(async move {
                if let Some(mut rx) = gate {
                    while !*rx.borrow() {
                        if rx.changed().await.is_err() {
                            break;
                        }
                    }
                }
                out
            })
        }
    }

    #[derive(Default)]
    struct FakePasteAdapter {
        delivered: Arc<Mutex<Vec<String>>>,
        chimes: Arc<Mutex<Vec<(u32, u32)>>>,
    }
    impl PasteAdapter for FakePasteAdapter {
        fn deliver_transcript(&self, text: &str, _: bool, _: bool) -> Result<(), String> {
            self.delivered.lock().unwrap().push(text.to_string());
            Ok(())
        }
        fn play_chime(&self, freq_hz: u32, duration_ms: u32) {
            self.chimes.lock().unwrap().push((freq_hz, duration_ms));
        }
    }

    #[derive(Default)]
    struct FakeUiAdapter {
        statuses: Arc<Mutex<Vec<DictationStatus>>>,
        interims: Arc<Mutex<Vec<String>>>,
        completed: Arc<Mutex<Vec<DictationCompletedPayload>>>,
        errors: Arc<Mutex<Vec<String>>>,
        escape_enabled: Arc<AtomicBool>,
    }
    impl DictationUiAdapter for FakeUiAdapter {
        fn on_status_changed(&self, status: DictationStatus, _: &str) {
            self.statuses.lock().unwrap().push(status);
        }
        fn on_interim(&self, text: String) {
            self.interims.lock().unwrap().push(text);
        }
        fn on_audio_level(&self, _: f32) {}
        fn on_completed(&self, payload: DictationCompletedPayload) {
            self.completed.lock().unwrap().push(payload);
        }
        fn on_error(&self, message: String) {
            self.errors.lock().unwrap().push(message);
        }
        fn set_escape_cancel(&self, enabled: bool) {
            self.escape_enabled.store(enabled, Ordering::SeqCst);
        }
    }

    struct FakeEnvAdapter {
        api_key: Option<String>,
        local_model: Option<ResolvedLocalModel>,
    }
    impl DictationEnvAdapter for FakeEnvAdapter {
        fn api_key(&self) -> Option<String> {
            self.api_key.clone()
        }
        fn foreground_window(&self) -> ActiveWindowInfo {
            ActiveWindowInfo::default()
        }
        fn power_status(&self) -> PowerStatus {
            PowerStatus::default()
        }
        fn installed_model_ids(&self, _: GpuBackend) -> Vec<String> {
            self.local_model.iter().map(|m| m.id.clone()).collect()
        }
        fn resolve_local_model(&self, _: &str, _: GpuBackend) -> Result<ResolvedLocalModel, String> {
            self.local_model
                .clone()
                .ok_or_else(|| "model not downloaded".to_string())
        }
        fn data_dir(&self) -> Result<PathBuf, String> {
            Ok(std::env::temp_dir())
        }
        fn is_key_down(&self, _: u16) -> bool {
            false
        }
    }

    struct TestRig {
        pipeline: DictationPipeline,
        stopped_flags: Arc<Mutex<Vec<Arc<AtomicBool>>>>,
        cloud: Arc<FakeCloudAdapter>,
        paste: Arc<FakePasteAdapter>,
        ui: Arc<FakeUiAdapter>,
        whisper_spawns: Arc<AtomicUsize>,
        whisper_calls: Arc<AtomicUsize>,
        llama_spawns: Arc<AtomicUsize>,
    }

    fn build_rig(
        settings: AppSettings,
        api_key: Option<&str>,
        cloud: Arc<FakeCloudAdapter>,
        whisper_device: &str,
        whisper_responses: Vec<Result<String, String>>,
        audio_samples: Vec<f32>,
        chunks_to_push: Vec<Vec<f32>>,
    ) -> TestRig {
        let whisper_spawns = Arc::new(AtomicUsize::new(0));
        let whisper_calls = Arc::new(AtomicUsize::new(0));
        let llama_spawns = Arc::new(AtomicUsize::new(0));
        let worker_runtime = LocalWorkerRuntime::with_adapters(
            Arc::new(FakeWhisperAdapter {
                device: whisper_device.to_string(),
                spawns: Arc::clone(&whisper_spawns),
                calls: Arc::clone(&whisper_calls),
                responses: Arc::new(Mutex::new(whisper_responses.into())),
            }),
            Arc::new(FakeLlamaAdapter {
                spawns: Arc::clone(&llama_spawns),
            }),
        );
        let stopped_flags = Arc::new(Mutex::new(Vec::new()));
        let paste = Arc::new(FakePasteAdapter::default());
        let ui = Arc::new(FakeUiAdapter::default());
        let pipeline = DictationPipeline::new(
            test_settings(settings),
            worker_runtime,
            PipelineAdapters {
                audio: Arc::new(FakeAudioAdapter {
                    samples: audio_samples,
                    chunks_to_push,
                    stopped_flags: Arc::clone(&stopped_flags),
                }),
                cloud: cloud.clone(),
                paste: paste.clone(),
                ui: ui.clone(),
                env: Arc::new(FakeEnvAdapter {
                    api_key: api_key.map(str::to_string),
                    local_model: Some(fake_whisper_model()),
                }),
            },
            tokio::runtime::Handle::current(),
            Duration::from_millis(40),
        );
        TestRig {
            pipeline,
            stopped_flags,
            cloud,
            paste,
            ui,
            whisper_spawns,
            whisper_calls,
            llama_spawns,
        }
    }

    fn speech_samples(len: usize, amp: f32) -> Vec<f32> {
        vec![amp; len]
    }

    #[tokio::test]
    async fn tier1_live_timeout_falls_back_to_tier2_unary_with_fallback_flag() {
        let rig = build_rig(
            AppSettings {
                mode: TranscriptionMode::Auto,
                ..AppSettings::default()
            },
            Some("fake-key"),
            FakeCloudAdapter::new(LiveBehavior::Hang, Ok("হ্যালো from unary".to_string())),
            "vulkan",
            vec![],
            speech_samples(4_000, 0.2),
            vec![],
        );

        assert_eq!(rig.pipeline.toggle(), DictationStatus::Listening);
        assert!(rig.ui.escape_enabled.load(Ordering::SeqCst));
        assert_eq!(rig.pipeline.toggle(), DictationStatus::Transcribing);
        rig.pipeline.wait_for_idle().await;

        let completed = rig.ui.completed.lock().unwrap();
        assert_eq!(completed.len(), 1);
        assert_eq!(completed[0].text, "হ্যালো from unary");
        assert_eq!(completed[0].backend, DEFAULT_UNARY_MODEL);
        assert_eq!(completed[0].engine_kind, EngineKind::Cloud);
        assert!(completed[0].fallback_used);
        assert_eq!(rig.whisper_spawns.load(Ordering::SeqCst), 0);
        assert_eq!(rig.llama_spawns.load(Ordering::SeqCst), 0);
        assert!(!rig.ui.escape_enabled.load(Ordering::SeqCst));
        assert_eq!(*rig.paste.delivered.lock().unwrap(), vec!["হ্যালো from unary"]);
    }

    #[tokio::test]
    async fn tier2_cloud_confirmed_silence_skips_local_dgpu_wake() {
        let rig = build_rig(
            AppSettings {
                mode: TranscriptionMode::Auto,
                ..AppSettings::default()
            },
            Some("fake-key"),
            FakeCloudAdapter::new(
                LiveBehavior::Return(Err("ws down".to_string())),
                Ok("   ".to_string()),
            ),
            "vulkan",
            vec![Ok("should never run".to_string())],
            speech_samples(4_000, 0.2),
            vec![],
        );

        assert_eq!(rig.pipeline.toggle(), DictationStatus::Listening);
        assert_eq!(rig.pipeline.toggle(), DictationStatus::Transcribing);
        rig.pipeline.wait_for_idle().await;

        assert!(rig.ui.errors.lock().unwrap().is_empty());
        assert!(rig.ui.completed.lock().unwrap().is_empty());
        assert!(rig.paste.delivered.lock().unwrap().is_empty());
        assert_eq!(rig.whisper_spawns.load(Ordering::SeqCst), 0);
        assert_eq!(rig.whisper_calls.load(Ordering::SeqCst), 0);
        assert_eq!(rig.llama_spawns.load(Ordering::SeqCst), 0);
        assert_eq!(rig.pipeline.status(), DictationStatus::Idle);
    }

    #[tokio::test]
    async fn tier2_error_falls_back_to_tier3_local_whisper_and_runs_spell_fix() {
        let rig = build_rig(
            AppSettings {
                mode: TranscriptionMode::Auto,
                english_spell_fix: true,
                ..AppSettings::default()
            },
            Some("fake-key"),
            FakeCloudAdapter::new(
                LiveBehavior::Return(Err("ws down".to_string())),
                Err("unary 503".to_string()),
            ),
            "vulkan",
            vec![Ok("আমি footbal করেছি".to_string())],
            speech_samples(4_000, 0.2),
            vec![],
        );

        rig.pipeline.toggle();
        rig.pipeline.toggle();
        rig.pipeline.wait_for_idle().await;

        let completed = rig.ui.completed.lock().unwrap();
        assert_eq!(completed.len(), 1);
        assert_eq!(completed[0].engine_kind, EngineKind::Vulkan);
        assert!(completed[0].fallback_used);
        assert_eq!(completed[0].text, "আমি football করেছি");
        assert_eq!(rig.whisper_calls.load(Ordering::SeqCst), 1);
    }

    #[tokio::test]
    async fn chunked_local_streaming_emits_interim_and_short_circuits_hallucination_silence() {
        // (a) Real speech chunk decoded during Local Chunked Streaming -> interim emitted, no double decode.
        let mut speech_then_pause = speech_samples(16_000, 0.15);
        speech_then_pause.extend(vec![0.0; 16_000]); // trailing silence triggers chunk flush
        let rig_ok = build_rig(
            AppSettings {
                mode: TranscriptionMode::Local,
                ..AppSettings::default()
            },
            None,
            FakeCloudAdapter::new(LiveBehavior::Hang, Err("unused".to_string())),
            "vulkan",
            vec![Ok("হ্যালো chunk".to_string())],
            speech_then_pause.clone(),
            vec![speech_then_pause],
        );

        rig_ok.pipeline.toggle();
        rig_ok.pipeline.toggle();
        rig_ok.pipeline.wait_for_idle().await;

        assert_eq!(rig_ok.whisper_calls.load(Ordering::SeqCst), 1);
        assert!(rig_ok
            .ui
            .interims
            .lock()
            .unwrap()
            .iter()
            .any(|s| s == "হ্যালো chunk"));
        let completed = rig_ok.ui.completed.lock().unwrap();
        assert_eq!(completed.len(), 1);
        assert_eq!(completed[0].text, "হ্যালো chunk");
        assert!(!completed[0].fallback_used);

        // (b) Low-energy (0.02 RMS: triggers VAD >=0.015, still <0.03 hallucination ceiling)
        //     chunk returning "Thank you." -> filtered, and `decoded_any_chunk` short-circuits Tier 3.
        let mut low_rms_chunk = vec![0.02_f32; 16_000];
        low_rms_chunk.extend(vec![0.0; 16_000]);
        let rig_hall = build_rig(
            AppSettings {
                mode: TranscriptionMode::Local,
                ..AppSettings::default()
            },
            None,
            FakeCloudAdapter::new(LiveBehavior::Hang, Err("unused".to_string())),
            "vulkan",
            vec![Ok("Thank you.".to_string())],
            low_rms_chunk.clone(),
            vec![low_rms_chunk],
        );

        rig_hall.pipeline.toggle();
        rig_hall.pipeline.toggle();
        rig_hall.pipeline.wait_for_idle().await;

        assert_eq!(rig_hall.whisper_calls.load(Ordering::SeqCst), 1);
        assert!(rig_hall.ui.completed.lock().unwrap().is_empty());
        assert!(rig_hall.paste.delivered.lock().unwrap().is_empty());
        assert_eq!(rig_hall.pipeline.status(), DictationStatus::Idle);
    }

    #[tokio::test]
    async fn output_style_romanized_skips_cloud_format_and_clean_bangla_uses_it() {
        let rig_rom = build_rig(
            AppSettings {
                mode: TranscriptionMode::Auto,
                output_style: OutputStyle::Romanized,
                ..AppSettings::default()
            },
            Some("fake-key"),
            FakeCloudAdapter::new(
                LiveBehavior::Return(Ok("আমি ভাত খাই".to_string())),
                Err("unused".to_string()),
            ),
            "vulkan",
            vec![],
            speech_samples(4_000, 0.2),
            vec![],
        );
        rig_rom.pipeline.toggle();
        rig_rom.pipeline.toggle();
        rig_rom.pipeline.wait_for_idle().await;

        assert_eq!(rig_rom.cloud.format_calls.load(Ordering::SeqCst), 0);
        let rom_text = &rig_rom.ui.completed.lock().unwrap()[0].text;
        assert!(
            rom_text.is_ascii() && !rom_text.is_empty(),
            "expected offline romanized ASCII text, got: {rom_text}"
        );

        let rig_bn = build_rig(
            AppSettings {
                mode: TranscriptionMode::Auto,
                output_style: OutputStyle::CleanBangla,
                ..AppSettings::default()
            },
            Some("fake-key"),
            FakeCloudAdapter::new(
                LiveBehavior::Return(Ok("আমি deploy করেছি".to_string())),
                Err("unused".to_string()),
            ),
            "vulkan",
            vec![],
            speech_samples(4_000, 0.2),
            vec![],
        );
        rig_bn.pipeline.toggle();
        rig_bn.pipeline.toggle();
        rig_bn.pipeline.wait_for_idle().await;

        assert_eq!(rig_bn.cloud.format_calls.load(Ordering::SeqCst), 1);
        assert_eq!(
            rig_bn.ui.completed.lock().unwrap()[0].text,
            "formatted-output"
        );
    }

    #[tokio::test]
    async fn esc_cancel_stop_race_abort_and_drop_release_mic_safely() {
        // 1. cancel() during Listening releases mic immediately, chimes 440 Hz, clears Esc, zero paste.
        let rig = build_rig(
            AppSettings {
                mode: TranscriptionMode::Local,
                ..AppSettings::default()
            },
            None,
            FakeCloudAdapter::new(LiveBehavior::Hang, Err("unused".to_string())),
            "vulkan",
            vec![],
            speech_samples(4_000, 0.2),
            vec![],
        );
        assert_eq!(rig.pipeline.toggle(), DictationStatus::Listening);
        assert_eq!(rig.pipeline.cancel(), DictationStatus::Idle);
        assert!(rig.stopped_flags.lock().unwrap()[0].load(Ordering::SeqCst));
        assert!(!rig.ui.escape_enabled.load(Ordering::SeqCst));
        assert!(rig.paste.chimes.lock().unwrap().contains(&(440, 45)));
        assert!(rig.paste.delivered.lock().unwrap().is_empty());

        // 2. cancel() after stop() entered Transcribing is a no-op.
        let (gate_tx, gate_rx) = tokio::sync::watch::channel(false);
        let cloud_gated = FakeCloudAdapter::new(
            LiveBehavior::Return(Ok("আমি deploy করেছি".to_string())),
            Err("unused".to_string()),
        );
        *cloud_gated.format_gate.lock().unwrap() = Some(gate_rx);
        let rig_race = build_rig(
            AppSettings {
                mode: TranscriptionMode::Auto,
                output_style: OutputStyle::CleanBangla,
                ..AppSettings::default()
            },
            Some("fake-key"),
            cloud_gated,
            "vulkan",
            vec![],
            speech_samples(4_000, 0.2),
            vec![],
        );
        assert_eq!(rig_race.pipeline.toggle(), DictationStatus::Listening);
        assert_eq!(rig_race.pipeline.toggle(), DictationStatus::Transcribing);
        assert_eq!(rig_race.pipeline.cancel(), DictationStatus::Transcribing);
        let _ = gate_tx.send(true);
        rig_race.pipeline.wait_for_idle().await;
        assert_eq!(rig_race.ui.completed.lock().unwrap().len(), 1);

        // 3. abort() during Transcribing supersedes the in-flight completion (zero paste / zero event).
        let (abort_tx, abort_rx) = tokio::sync::watch::channel(false);
        let cloud_abort = FakeCloudAdapter::new(
            LiveBehavior::Return(Ok("stale text".to_string())),
            Err("unused".to_string()),
        );
        *cloud_abort.format_gate.lock().unwrap() = Some(abort_rx);
        let rig_abort = build_rig(
            AppSettings {
                mode: TranscriptionMode::Auto,
                output_style: OutputStyle::CleanBangla,
                ..AppSettings::default()
            },
            Some("fake-key"),
            cloud_abort,
            "vulkan",
            vec![],
            speech_samples(4_000, 0.2),
            vec![],
        );
        rig_abort.pipeline.toggle();
        assert_eq!(rig_abort.pipeline.toggle(), DictationStatus::Transcribing);
        rig_abort.pipeline.abort();
        assert_eq!(rig_abort.pipeline.status(), DictationStatus::Idle);
        let _ = abort_tx.send(true);
        tokio::task::yield_now().await;
        tokio::time::sleep(Duration::from_millis(20)).await;
        assert!(rig_abort.ui.completed.lock().unwrap().is_empty());
        assert!(rig_abort.paste.delivered.lock().unwrap().is_empty());

        // 4. Drop releases active mic handle immediately (replacing deleted TestHook test).
        let dropped_flags = {
            let rig_drop = build_rig(
                AppSettings {
                    mode: TranscriptionMode::Local,
                    ..AppSettings::default()
                },
                None,
                FakeCloudAdapter::new(LiveBehavior::Hang, Err("unused".to_string())),
                "vulkan",
                vec![],
                speech_samples(4_000, 0.2),
                vec![],
            );
            assert_eq!(rig_drop.pipeline.toggle(), DictationStatus::Listening);
            Arc::clone(&rig_drop.stopped_flags)
        };
        assert!(dropped_flags.lock().unwrap()[0].load(Ordering::SeqCst));
    }

    #[test]
    fn dictation_status_tooltip_and_completed_payload_json_contracts() {
        for (status, expected) in [
            (DictationStatus::Idle, "idle"),
            (DictationStatus::Listening, "listening"),
            (DictationStatus::Transcribing, "transcribing"),
        ] {
            let tooltip = status.tray_tooltip();
            assert!(tooltip.contains(expected), "tooltip={tooltip}");
            assert!(
                !tooltip.chars().any(|c| c.is_ascii_uppercase()),
                "tray tooltip must be strictly lowercase: {tooltip}"
            );
        }
        assert!(DictationStatus::Listening
            .tray_tooltip_with_hotkey("F9")
            .contains("f9"));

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
    fn classifies_local_engine_kind_and_computes_fallback_flag_across_tiers() {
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

        assert!(!compute_fallback_used(
            TranscriptionMode::Auto,
            true,
            false,
            EngineKind::Cloud,
            false
        ));
        assert!(compute_fallback_used(
            TranscriptionMode::Auto,
            true,
            true,
            EngineKind::Cloud,
            false
        ));
        assert!(compute_fallback_used(
            TranscriptionMode::Auto,
            true,
            true,
            EngineKind::Vulkan,
            false
        ));
        assert!(!compute_fallback_used(
            TranscriptionMode::Auto,
            false,
            false,
            EngineKind::Vulkan,
            false
        ));
        assert!(!compute_fallback_used(
            TranscriptionMode::Local,
            false,
            false,
            EngineKind::Vulkan,
            false
        ));
        assert!(compute_fallback_used(
            TranscriptionMode::Local,
            false,
            false,
            EngineKind::Cpu,
            false
        ));
        assert!(!compute_fallback_used(
            TranscriptionMode::Local,
            false,
            false,
            EngineKind::Cpu,
            true
        ));
        assert!(!compute_fallback_used(
            TranscriptionMode::Auto,
            false,
            false,
            EngineKind::Cpu,
            true
        ));
        assert!(compute_fallback_used(
            TranscriptionMode::Auto,
            true,
            true,
            EngineKind::Cpu,
            true
        ));
    }

    struct FakeTinyAsrPipelineProc {
        last_lang: Arc<Mutex<Option<String>>>,
        last_ctx: Arc<Mutex<Vec<String>>>,
        live_interim: String,
        live_result: String,
        full_result: String,
    }
    impl crate::worker_runtime::TinyAsrProcess for FakeTinyAsrPipelineProc {
        fn device(&self) -> &str {
            "0 mb vram · cpu"
        }
        fn is_alive(&mut self) -> bool {
            true
        }
        fn session_start(
            &mut self,
            lang: &str,
            context_phrases: &[String],
            _beam: usize,
            _low_cpu: bool,
            _normalize_nfc: bool,
        ) -> Result<(), String> {
            *self.last_lang.lock().unwrap() = Some(lang.to_string());
            *self.last_ctx.lock().unwrap() = context_phrases.to_vec();
            Ok(())
        }
        fn session_push(
            &mut self,
            _samples_16k: &[f32],
            on_interim: &dyn Fn(String),
        ) -> Result<(), String> {
            on_interim(self.live_interim.clone());
            Ok(())
        }
        fn session_finish(&mut self) -> Result<String, String> {
            Ok(self.live_result.clone())
        }
        fn session_cancel(&mut self) {}
        fn transcribe(
            &mut self,
            model: &ResolvedLocalModel,
            _samples_16k: &[f32],
            context_phrases: &[String],
            _beam: usize,
        ) -> Result<String, String> {
            *self.last_lang.lock().unwrap() = model.inference.language.map(str::to_string);
            *self.last_ctx.lock().unwrap() = context_phrases.to_vec();
            Ok(self.full_result.clone())
        }
        fn transcribe_meeting_segments(
            &mut self,
            _model: &ResolvedLocalModel,
            _samples_16k: &[f32],
            _context_phrases: &[String],
            _beam: usize,
            _on_progress: &dyn Fn(u8),
        ) -> Result<Vec<TimedSegment>, String> {
            Ok(Vec::new())
        }
        fn shutdown(&mut self) {}
    }

    struct FakeTinyAsrPipelineAdapter {
        last_lang: Arc<Mutex<Option<String>>>,
        last_ctx: Arc<Mutex<Vec<String>>>,
        live_interim: String,
        live_result: String,
        full_result: String,
    }
    impl crate::worker_runtime::TinyAsrProcessAdapter for FakeTinyAsrPipelineAdapter {
        fn spawn(
            &self,
            _config: &TinyAsrWorkerConfig,
        ) -> Result<Box<dyn crate::worker_runtime::TinyAsrProcess>, String> {
            Ok(Box::new(FakeTinyAsrPipelineProc {
                last_lang: self.last_lang.clone(),
                last_ctx: self.last_ctx.clone(),
                live_interim: self.live_interim.clone(),
                live_result: self.live_result.clone(),
                full_result: self.full_result.clone(),
            }))
        }
    }

    #[tokio::test]
    async fn tinyasr_live_streaming_emits_interim_runs_spell_fix_dedupes_danda_and_sets_no_fallback()
    {
        let last_lang = Arc::new(Mutex::new(None));
        let last_ctx = Arc::new(Mutex::new(Vec::new()));
        let rt = LocalWorkerRuntime::with_all_adapters(
            Arc::new(FakeWhisperAdapter {
                device: "vulkan".to_string(),
                spawns: Arc::new(AtomicUsize::new(0)),
                calls: Arc::new(AtomicUsize::new(0)),
                responses: Arc::new(Mutex::new(VecDeque::new())),
            }),
            Arc::new(FakeLlamaAdapter {
                spawns: Arc::new(AtomicUsize::new(0)),
            }),
            Arc::new(FakeTinyAsrPipelineAdapter {
                last_lang: last_lang.clone(),
                last_ctx: last_ctx.clone(),
                live_interim: "আমি footbal করেছি।.".to_string(),
                live_result: "আমি footbal করেছি।.".to_string(),
                full_result: String::new(),
            }),
        );
        let ui = Arc::new(FakeUiAdapter::default());
        let paste = Arc::new(FakePasteAdapter::default());
        let model = ResolvedLocalModel {
            id: "test-tinyasr-live".to_string(),
            name: "test tinyasr live".to_string(),
            path: PathBuf::from("indic.tzf"),
            aux_paths: vec![
                PathBuf::from("silero_vad.onnx"),
                PathBuf::from("tinypar.tpar"),
            ],
            inference: ModelInferenceProfile {
                role: ModelRole::CodeSwitch,
                engine: ModelEngine::TinyAsr,
                language: Some("bn"),
                supports_timestamps: true,
                supports_live_streaming: true,
                normalize_nfc: true,
                default_prompt: None,
            },
        };
        let pipeline = DictationPipeline::new(
            test_settings(AppSettings {
                mode: TranscriptionMode::Local,
                english_spell_fix: true,
                custom_vocabulary: vec!["JSX".to_string()],
                ..AppSettings::default()
            }),
            rt,
            PipelineAdapters {
                audio: Arc::new(FakeAudioAdapter {
                    samples: speech_samples(4_000, 0.2),
                    chunks_to_push: vec![vec![0.2; 1_600]],
                    stopped_flags: Arc::new(Mutex::new(Vec::new())),
                }),
                cloud: FakeCloudAdapter::new(LiveBehavior::Hang, Err("unused".to_string())),
                paste: paste.clone(),
                ui: ui.clone(),
                env: Arc::new(FakeEnvAdapter {
                    api_key: None,
                    local_model: Some(model),
                }),
            },
            tokio::runtime::Handle::current(),
            Duration::from_millis(40),
        );

        assert_eq!(pipeline.toggle(), DictationStatus::Listening);
        assert_eq!(pipeline.toggle(), DictationStatus::Transcribing);
        pipeline.wait_for_idle().await;

        assert_eq!(last_lang.lock().unwrap().as_deref(), Some("bn"));
        assert!(last_ctx.lock().unwrap().contains(&"JSX".to_string()));
        assert!(ui
            .interims
            .lock()
            .unwrap()
            .iter()
            .any(|s| s == "আমি footbal করেছি।"));

        let completed = ui.completed.lock().unwrap();
        assert_eq!(completed.len(), 1);
        assert_eq!(completed[0].text, "আমি football করেছি।");
        assert_eq!(completed[0].engine_kind, EngineKind::Cpu);
        assert_eq!(completed[0].backend, "tinyasr (0 mb vram · cpu)");
        assert!(!completed[0].fallback_used);
    }

    #[tokio::test]
    async fn tinyasr_f32_uses_full_utterance_and_clean_bangla_preserves_en_language() {
        let last_lang = Arc::new(Mutex::new(None));
        let rt = LocalWorkerRuntime::with_all_adapters(
            Arc::new(FakeWhisperAdapter {
                device: "vulkan".to_string(),
                spawns: Arc::new(AtomicUsize::new(0)),
                calls: Arc::new(AtomicUsize::new(0)),
                responses: Arc::new(Mutex::new(VecDeque::new())),
            }),
            Arc::new(FakeLlamaAdapter {
                spawns: Arc::new(AtomicUsize::new(0)),
            }),
            Arc::new(FakeTinyAsrPipelineAdapter {
                last_lang: last_lang.clone(),
                last_ctx: Arc::new(Mutex::new(Vec::new())),
                live_interim: String::new(),
                live_result: String::new(),
                full_result: "hello world".to_string(),
            }),
        );
        let ui = Arc::new(FakeUiAdapter::default());
        let model = ResolvedLocalModel {
            id: "test-tinyasr-en-full".to_string(),
            name: "test tinyasr en full".to_string(),
            path: PathBuf::from("en.tzf"),
            aux_paths: vec![
                PathBuf::from("silero_vad.onnx"),
                PathBuf::from("tinypar.tpar"),
            ],
            inference: ModelInferenceProfile {
                role: ModelRole::EnglishOnly,
                engine: ModelEngine::TinyAsr,
                language: Some("en"),
                supports_timestamps: true,
                supports_live_streaming: false,
                normalize_nfc: false,
                default_prompt: None,
            },
        };
        let pipeline = DictationPipeline::new(
            test_settings(AppSettings {
                mode: TranscriptionMode::Local,
                output_style: OutputStyle::CleanBangla,
                ..AppSettings::default()
            }),
            rt,
            PipelineAdapters {
                audio: Arc::new(FakeAudioAdapter {
                    samples: speech_samples(4_000, 0.2),
                    chunks_to_push: vec![],
                    stopped_flags: Arc::new(Mutex::new(Vec::new())),
                }),
                cloud: FakeCloudAdapter::new(LiveBehavior::Hang, Err("unused".to_string())),
                paste: Arc::new(FakePasteAdapter::default()),
                ui: ui.clone(),
                env: Arc::new(FakeEnvAdapter {
                    api_key: None,
                    local_model: Some(model),
                }),
            },
            tokio::runtime::Handle::current(),
            Duration::from_millis(40),
        );

        assert_eq!(pipeline.toggle(), DictationStatus::Listening);
        assert_eq!(pipeline.toggle(), DictationStatus::Transcribing);
        pipeline.wait_for_idle().await;

        assert_eq!(
            last_lang.lock().unwrap().as_deref(),
            Some("en"),
            "CleanBangla must never force 'bn' onto English-only TinyASR profiles"
        );
        let completed = ui.completed.lock().unwrap();
        assert_eq!(completed.len(), 1);
        assert_eq!(completed[0].text, "hello world");
        assert!(!completed[0].fallback_used);
    }
}
