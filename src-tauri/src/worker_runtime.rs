use crate::llama_worker::{
    build_gemma4_audio_payload, clean_llm_output, Gemma4AudioRequest, RealLlamaProcessAdapter,
};
use crate::models::ResolvedLocalModel;
use crate::settings::GpuBackend;
use crate::tinyasr_worker::{RealTinyAsrProcessAdapter, TinyAsrWorkerConfig};
use crate::whisper_worker::{RealWhisperProcessAdapter, TimedSegment};
use serde::Serialize;
use std::fs::{self, OpenOptions};
use std::future::Future;
use std::path::{Path, PathBuf};
use std::pin::Pin;
use std::process::Stdio;
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};
use tokio::sync::Notify;

pub const WORKER_LOG_MAX_BYTES: u64 = 5 * 1024 * 1024;

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct WorkerStatusInfo {
    pub running: bool,
    pub device: Option<String>,
    pub model_path: Option<String>,
}

/// Open a rolling 5 MB log file under `<data_dir>/logs/<filename>` for worker child `stderr`,
/// preventing Windows pipe-buffer deadlocks while capping on-disk log growth.
pub fn open_rolling_worker_log(data_dir: &Path, filename: &str) -> Stdio {
    let logs_dir = data_dir.join("logs");
    if fs::create_dir_all(&logs_dir).is_err() {
        return Stdio::inherit();
    }
    let log_path = logs_dir.join(filename);
    let truncate = fs::metadata(&log_path).is_ok_and(|m| m.len() >= WORKER_LOG_MAX_BYTES);
    let file_res = if truncate {
        OpenOptions::new()
            .create(true)
            .write(true)
            .truncate(true)
            .open(&log_path)
    } else {
        OpenOptions::new()
            .create(true)
            .append(true)
            .open(&log_path)
    };
    file_res.map(Stdio::from).unwrap_or_else(|_| Stdio::inherit())
}

pub trait WhisperProcess: Send {
    fn device(&self) -> &str;
    fn is_alive(&mut self) -> bool;
    fn transcribe(
        &mut self,
        model: &ResolvedLocalModel,
        samples_16k: &[f32],
        initial_prompt: Option<&str>,
        language_override: Option<&str>,
    ) -> Result<String, String>;
    fn transcribe_meeting_segments(
        &mut self,
        model: &ResolvedLocalModel,
        samples_16k: &[f32],
        initial_prompt: Option<&str>,
        on_progress: &dyn Fn(u8),
    ) -> Result<Vec<TimedSegment>, String>;
    fn shutdown(&mut self);
}

pub trait WhisperProcessAdapter: Send + Sync {
    fn spawn(&self, model_path: &Path) -> Result<Box<dyn WhisperProcess>, String>;
}

pub trait TinyAsrProcess: Send {
    fn device(&self) -> &str;
    fn is_alive(&mut self) -> bool;
    fn session_start(
        &mut self,
        lang: &str,
        context_phrases: &[String],
        beam: usize,
        low_cpu: bool,
        normalize_nfc: bool,
    ) -> Result<(), String>;
    fn session_push(
        &mut self,
        samples_16k: &[f32],
        on_interim: &dyn Fn(String),
    ) -> Result<(), String>;
    fn session_finish(&mut self) -> Result<String, String>;
    fn session_cancel(&mut self);
    fn transcribe(
        &mut self,
        model: &ResolvedLocalModel,
        samples_16k: &[f32],
        context_phrases: &[String],
        beam: usize,
    ) -> Result<String, String>;
    fn transcribe_meeting_segments(
        &mut self,
        model: &ResolvedLocalModel,
        samples_16k: &[f32],
        context_phrases: &[String],
        beam: usize,
        on_progress: &dyn Fn(u8),
    ) -> Result<Vec<TimedSegment>, String>;
    fn shutdown(&mut self);
}

pub trait TinyAsrProcessAdapter: Send + Sync {
    fn spawn(&self, config: &TinyAsrWorkerConfig) -> Result<Box<dyn TinyAsrProcess>, String>;
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LlamaServerConfig {
    pub backend: GpuBackend,
    pub model_path: PathBuf,
    pub mmproj_path: Option<PathBuf>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LlamaLaunchMode {
    Gpu,
    CpuFallback,
}

#[derive(Debug, Clone)]
pub enum LlamaLaunchError {
    /// GPU startup failed; caller may retry with `LlamaLaunchMode::CpuFallback`.
    GpuInitFailed(String),
    /// Non-recoverable failure (e.g. runtime binary not installed); do not retry CPU fallback.
    Fatal(String),
}

impl LlamaLaunchError {
    pub fn into_message(self) -> String {
        match self {
            Self::GpuInitFailed(msg) | Self::Fatal(msg) => msg,
        }
    }
}

pub type RuntimeFuture<'a, T> = Pin<Box<dyn Future<Output = T> + Send + 'a>>;

pub trait LlamaProcess: Send + Sync {
    fn device(&self) -> &str;
    fn is_alive(&self) -> bool;
    fn complete<'a>(
        &'a self,
        payload: serde_json::Value,
    ) -> RuntimeFuture<'a, Result<String, String>>;
    fn shutdown(&self);
}

pub trait LlamaProcessAdapter: Send + Sync {
    fn launch<'a>(
        &'a self,
        data_dir: &'a Path,
        config: &'a LlamaServerConfig,
        mode: LlamaLaunchMode,
    ) -> RuntimeFuture<'a, Result<Arc<dyn LlamaProcess>, LlamaLaunchError>>;
}

struct WhisperSlot {
    process: Box<dyn WhisperProcess>,
    last_used: Instant,
}

struct WhisperHandle {
    model_path: PathBuf,
    device: String,
    slot: Mutex<WhisperSlot>,
}

struct LlamaSlot {
    process: Arc<dyn LlamaProcess>,
    config: LlamaServerConfig,
    last_used: Instant,
}

struct TinyAsrSlot {
    process: Box<dyn TinyAsrProcess>,
    last_used: Instant,
}

struct TinyAsrHandle {
    config: TinyAsrWorkerConfig,
    device: String,
    slot: Mutex<TinyAsrSlot>,
}

#[derive(Default)]
struct RuntimeState {
    whisper: Option<Arc<WhisperHandle>>,
    llama: Option<LlamaSlot>,
    tinyasr: Option<Arc<TinyAsrHandle>>,
    /// Monotonic cross-worker ownership epoch (bumped on Whisper/Llama/TinyASR activation or `unload_all`).
    vram_epoch: u64,
    /// Monotonic Llama-only epoch (bumped on `evict_for_backend_switch` without disturbing Whisper/TinyASR).
    llama_epoch: u64,
    /// Mutual exclusion flags preventing concurrent Whisper, Llama, and TinyASR spawns.
    spawning_whisper: bool,
    spawning_llama: bool,
    spawning_tinyasr: bool,
    /// Active Llama inference requests; prevents idle watchdog from killing `llama-server` mid-request.
    llama_in_flight_requests: usize,
}

#[derive(Clone, Copy)]
enum SpawnWorkerKind {
    Whisper,
    Llama,
    TinyAsr,
}

struct SpawnFlagGuard {
    state: Arc<Mutex<RuntimeState>>,
    condvar: Arc<Condvar>,
    notify: Arc<Notify>,
    kind: SpawnWorkerKind,
}

impl Drop for SpawnFlagGuard {
    fn drop(&mut self) {
        {
            let mut guard = self
                .state
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            match self.kind {
                SpawnWorkerKind::Whisper => guard.spawning_whisper = false,
                SpawnWorkerKind::Llama => guard.spawning_llama = false,
                SpawnWorkerKind::TinyAsr => guard.spawning_tinyasr = false,
            }
        }
        self.condvar.notify_all();
        self.notify.notify_waiters();
    }
}

struct LlamaRequestGuard {
    state: Arc<Mutex<RuntimeState>>,
}

impl Drop for LlamaRequestGuard {
    fn drop(&mut self) {
        let mut guard = self
            .state
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        guard.llama_in_flight_requests = guard.llama_in_flight_requests.saturating_sub(1);
    }
}

/// Unified runtime owning the isolated Local GPU Worker (`kotha-whisper-worker`),
/// Local LLM Worker (`llama-server`), and Local CPU Worker (`kotha-tinyasr-worker`) behind
/// single-active-worker mutual exclusion, single-flight spawn serialization, non-mutating
/// CPU fallback for Llama, and shared idle-timeout unload.
#[derive(Clone)]
pub struct LocalWorkerRuntime {
    whisper_adapter: Arc<dyn WhisperProcessAdapter>,
    llama_adapter: Arc<dyn LlamaProcessAdapter>,
    tinyasr_adapter: Arc<dyn TinyAsrProcessAdapter>,
    state: Arc<Mutex<RuntimeState>>,
    spawn_condvar: Arc<Condvar>,
    spawn_notify: Arc<Notify>,
    /// Serializes cold Whisper spawns so background prewarm and Chunk 1 never spawn two workers.
    whisper_spawn_lock: Arc<Mutex<()>>,
    /// Serializes cold Llama spawns so background prewarm and transcribe never spawn two servers.
    llama_spawn_lock: Arc<tokio::sync::Mutex<()>>,
    /// Serializes cold TinyASR spawns so background prewarm and session_start never double-spawn.
    tinyasr_spawn_lock: Arc<Mutex<()>>,
}

impl Default for LocalWorkerRuntime {
    fn default() -> Self {
        Self::new()
    }
}

impl LocalWorkerRuntime {
    pub fn new() -> Self {
        Self::with_all_adapters(
            Arc::new(RealWhisperProcessAdapter),
            Arc::new(RealLlamaProcessAdapter),
            Arc::new(RealTinyAsrProcessAdapter),
        )
    }

    #[cfg(test)]
    pub fn with_adapters(
        whisper_adapter: Arc<dyn WhisperProcessAdapter>,
        llama_adapter: Arc<dyn LlamaProcessAdapter>,
    ) -> Self {
        Self::with_all_adapters(
            whisper_adapter,
            llama_adapter,
            Arc::new(RealTinyAsrProcessAdapter),
        )
    }

    pub fn with_all_adapters(
        whisper_adapter: Arc<dyn WhisperProcessAdapter>,
        llama_adapter: Arc<dyn LlamaProcessAdapter>,
        tinyasr_adapter: Arc<dyn TinyAsrProcessAdapter>,
    ) -> Self {
        Self {
            whisper_adapter,
            llama_adapter,
            tinyasr_adapter,
            state: Arc::new(Mutex::new(RuntimeState::default())),
            spawn_condvar: Arc::new(Condvar::new()),
            spawn_notify: Arc::new(Notify::new()),
            whisper_spawn_lock: Arc::new(Mutex::new(())),
            llama_spawn_lock: Arc::new(tokio::sync::Mutex::new(())),
            tinyasr_spawn_lock: Arc::new(Mutex::new(())),
        }
    }

    fn shutdown_whisper_handle(handle: Arc<WhisperHandle>) {
        if let Ok(mut w) = handle.slot.lock() {
            w.process.shutdown();
        }
        eprintln!("[kotha Worker] Unloaded local GPU worker (0 MB VRAM).");
    }

    fn shutdown_llama_slot(slot: LlamaSlot) {
        slot.process.shutdown();
        eprintln!("[kotha LLM Worker] Unloaded llama-server (0 MB VRAM).");
    }

    fn shutdown_tinyasr_handle(handle: Arc<TinyAsrHandle>) {
        if let Ok(mut t) = handle.slot.lock() {
            t.process.shutdown();
        }
        eprintln!("[kotha TinyASR Worker] Unloaded local CPU worker (0 MB VRAM).");
    }

    pub fn status(&self) -> WorkerStatusInfo {
        let guard = self.state.lock().expect("worker runtime mutex poisoned");

        let w = match guard.whisper.as_ref() {
            Some(handle) => {
                let busy = handle.slot.try_lock().is_err();
                let device = if busy {
                    format!("{} (busy)", handle.device)
                } else {
                    handle.device.clone()
                };
                Some(WorkerStatusInfo {
                    running: true,
                    device: Some(device),
                    model_path: Some(handle.model_path.display().to_string()),
                })
            }
            None => None,
        };

        let l = guard.llama.as_ref().map(|slot| WorkerStatusInfo {
            running: true,
            device: Some(format!("{} · llama", slot.process.device())),
            model_path: Some(slot.config.model_path.display().to_string()),
        });

        let t = guard.tinyasr.as_ref().map(|handle| {
            let busy = handle.slot.try_lock().is_err();
            let device = if busy {
                format!("{} (busy)", handle.device)
            } else {
                handle.device.clone()
            };
            WorkerStatusInfo {
                running: true,
                device: Some(device),
                model_path: Some(handle.config.asr_path.display().to_string()),
            }
        });

        match (w, l, t) {
            (Some(w), None, None) => w,
            (None, Some(l), None) => l,
            (None, None, Some(t)) => t,
            (None, None, None) => WorkerStatusInfo {
                running: false,
                device: None,
                model_path: None,
            },
            (w, l, t) => WorkerStatusInfo {
                running: true,
                device: Some(
                    [
                        w.as_ref().and_then(|s| s.device.as_deref()),
                        l.as_ref().and_then(|s| s.device.as_deref()),
                        t.as_ref().and_then(|s| s.device.as_deref()),
                    ]
                    .into_iter()
                    .flatten()
                    .collect::<Vec<_>>()
                    .join(" + "),
                ),
                model_path: l
                    .and_then(|s| s.model_path)
                    .or_else(|| w.and_then(|s| s.model_path))
                    .or_else(|| t.and_then(|s| s.model_path)),
            },
        }
    }

    /// Unload all isolated local workers immediately (0 MB VRAM) and cancel any in-flight spawns.
    pub fn unload_all(&self) {
        let (whisper, llama, tinyasr) = {
            let mut guard = self.state.lock().expect("worker runtime mutex poisoned");
            guard.vram_epoch = guard.vram_epoch.wrapping_add(1);
            guard.llama_epoch = guard.llama_epoch.wrapping_add(1);
            (
                guard.whisper.take(),
                guard.llama.take(),
                guard.tinyasr.take(),
            )
        };
        if let Some(w) = whisper {
            Self::shutdown_whisper_handle(w);
        }
        if let Some(l) = llama {
            Self::shutdown_llama_slot(l);
        }
        if let Some(t) = tinyasr {
            Self::shutdown_tinyasr_handle(t);
        }
    }

    /// Evict the GPU-backend-sensitive Local LLM Worker (and cancel any in-flight Llama launch)
    /// when the user switches Vulkan ↔ CUDA, without disturbing Whisper or TinyASR.
    pub fn evict_for_backend_switch(&self) -> WorkerStatusInfo {
        let llama = {
            let mut guard = self.state.lock().expect("worker runtime mutex poisoned");
            guard.llama_epoch = guard.llama_epoch.wrapping_add(1);
            guard.llama.take()
        };
        if let Some(l) = llama {
            Self::shutdown_llama_slot(l);
        }
        self.status()
    }

    /// Unload any idle worker that has been unused for at least `idle_timeout`.
    /// Never terminates a worker that is actively serving an in-flight transcription.
    /// Returns `true` if at least one worker was terminated.
    pub fn unload_if_idle(&self, idle_timeout: Duration) -> bool {
        let (whisper_to_shutdown, llama_to_shutdown, tinyasr_to_shutdown) = {
            let mut guard = self.state.lock().expect("worker runtime mutex poisoned");
            let w_idle = guard.whisper.as_ref().is_some_and(|handle| {
                handle
                    .slot
                    .try_lock()
                    .is_ok_and(|w| w.last_used.elapsed() >= idle_timeout)
            });
            let w = if w_idle { guard.whisper.take() } else { None };

            let l_idle = guard.llama_in_flight_requests == 0
                && guard
                    .llama
                    .as_ref()
                    .is_some_and(|l| l.last_used.elapsed() >= idle_timeout);
            let l = if l_idle { guard.llama.take() } else { None };

            let t_idle = guard.tinyasr.as_ref().is_some_and(|handle| {
                handle
                    .slot
                    .try_lock()
                    .is_ok_and(|t| t.last_used.elapsed() >= idle_timeout)
            });
            let t = if t_idle { guard.tinyasr.take() } else { None };
            (w, l, t)
        };

        let mut unloaded_any = false;
        if let Some(w) = whisper_to_shutdown {
            Self::shutdown_whisper_handle(w);
            eprintln!(
                "[kotha Worker] Idle timeout ({}s) reached — terminated worker for 0 MB VRAM D3cold sleep.",
                idle_timeout.as_secs()
            );
            unloaded_any = true;
        }
        if let Some(l) = llama_to_shutdown {
            Self::shutdown_llama_slot(l);
            eprintln!(
                "[kotha LLM Worker] Idle timeout ({}s) reached — terminated llama-server for 0 MB VRAM D3cold sleep.",
                idle_timeout.as_secs()
            );
            unloaded_any = true;
        }
        if let Some(t) = tinyasr_to_shutdown {
            Self::shutdown_tinyasr_handle(t);
            eprintln!(
                "[kotha TinyASR Worker] Idle timeout ({}s) reached — terminated local CPU worker to reclaim RAM.",
                idle_timeout.as_secs()
            );
            unloaded_any = true;
        }
        unloaded_any
    }

    fn acquire_whisper(&self, model_path: &Path) -> Result<Arc<WhisperHandle>, String> {
        let _spawn_guard = self
            .whisper_spawn_lock
            .lock()
            .expect("whisper spawn lock poisoned");

        // Coordinate cross-worker ownership atomically before spawning.
        let (epoch, evicted_llama, evicted_tinyasr, evicted_whisper, warm_hit) = {
            let mut guard = self.state.lock().expect("worker runtime mutex poisoned");
            while guard.spawning_llama || guard.spawning_tinyasr {
                guard = self
                    .spawn_condvar
                    .wait(guard)
                    .expect("worker runtime condvar poisoned");
            }

            // Bump epoch so any trailing Llama or TinyASR call cannot coexist concurrently.
            guard.vram_epoch = guard.vram_epoch.wrapping_add(1);
            let epoch = guard.vram_epoch;
            let evicted_llama = guard.llama.take();
            let evicted_tinyasr = guard.tinyasr.take();

            let mut warm_hit: Option<Arc<WhisperHandle>> = None;
            let mut evicted_whisper: Option<Arc<WhisperHandle>> = None;

            if let Some(existing) = guard.whisper.as_ref().cloned() {
                let reuse = if existing.model_path == model_path {
                    match existing.slot.try_lock() {
                        // Healthy warm idle worker for the same model -> reuse directly.
                        Ok(mut w) => w.process.is_alive(),
                        // Busy worker actively transcribing the same model -> reuse without evicting!
                        Err(std::sync::TryLockError::WouldBlock) => true,
                        // Poisoned worker -> evict and respawn.
                        Err(std::sync::TryLockError::Poisoned(_)) => false,
                    }
                } else {
                    false
                };
                if reuse {
                    warm_hit = Some(existing);
                } else {
                    evicted_whisper = guard.whisper.take();
                }
            }

            if warm_hit.is_none() {
                guard.spawning_whisper = true;
            }
            (epoch, evicted_llama, evicted_tinyasr, evicted_whisper, warm_hit)
        };

        if let Some(l) = evicted_llama {
            Self::shutdown_llama_slot(l);
        }
        if let Some(t) = evicted_tinyasr {
            Self::shutdown_tinyasr_handle(t);
        }
        if let Some(old_w) = evicted_whisper {
            Self::shutdown_whisper_handle(old_w);
        }
        if let Some(hit) = warm_hit {
            return Ok(hit);
        }

        // RAII guard ensures `spawning_whisper` is always cleared and waiters woken on error/panic.
        let _flag_guard = SpawnFlagGuard {
            state: self.state.clone(),
            condvar: self.spawn_condvar.clone(),
            notify: self.spawn_notify.clone(),
            kind: SpawnWorkerKind::Whisper,
        };

        let process = self.whisper_adapter.spawn(model_path)?;
        let device = process.device().to_string();
        let fresh = Arc::new(WhisperHandle {
            model_path: model_path.to_path_buf(),
            device,
            slot: Mutex::new(WhisperSlot {
                process,
                last_used: Instant::now(),
            }),
        });

        // Atomically verify VRAM epoch and install inside the SAME mutex critical section (zero TOCTOU).
        let install_res = {
            let mut guard = self.state.lock().expect("worker runtime mutex poisoned");
            if guard.vram_epoch != epoch {
                Err(fresh)
            } else {
                let replaced = guard.whisper.replace(fresh.clone());
                Ok((fresh, replaced))
            }
        };

        match install_res {
            Ok((installed, replaced)) => {
                if let Some(old) = replaced {
                    Self::shutdown_whisper_handle(old);
                }
                Ok(installed)
            }
            Err(stale) => {
                Self::shutdown_whisper_handle(stale);
                Err("Whisper worker spawn was superseded by another worker request.".to_string())
            }
        }
    }

    fn remove_whisper(&self, target: &Arc<WhisperHandle>) {
        let mut guard = self.state.lock().expect("worker runtime mutex poisoned");
        if guard.whisper.as_ref().is_some_and(|w| Arc::ptr_eq(w, target)) {
            guard.whisper.take();
        }
    }

    fn with_whisper_slot<T>(
        &self,
        model_path: &Path,
        op: impl FnOnce(&mut dyn WhisperProcess) -> Result<T, String>,
    ) -> Result<(T, String), String> {
        let handle = self.acquire_whisper(model_path)?;
        let mut slot = handle.slot.lock().expect("whisper slot instance poisoned");

        match op(&mut *slot.process) {
            Ok(val) => {
                slot.last_used = Instant::now();
                let device = slot.process.device().to_string();
                Ok((val, device))
            }
            Err(err) => {
                let alive = slot.process.is_alive();
                if alive {
                    slot.last_used = Instant::now();
                } else {
                    drop(slot);
                    self.remove_whisper(&handle);
                }
                Err(err)
            }
        }
    }

    /// Pre-warm the Local GPU Worker (`kotha-whisper-worker`) while the user speaks.
    pub fn prewarm_whisper(&self, model_path: &Path) {
        let _ = self.acquire_whisper(model_path);
    }

    /// Transcribe short 16 kHz mono f32 dictation audio on the isolated Local GPU Worker.
    /// Automatically enforces 6 GB VRAM mutual exclusion against the Local LLM Worker.
    pub fn transcribe_whisper(
        &self,
        model: &ResolvedLocalModel,
        samples_16k: &[f32],
        initial_prompt: Option<&str>,
        language_override: Option<&str>,
    ) -> Result<(String, String), String> {
        self.with_whisper_slot(&model.path, |proc| {
            proc.transcribe(model, samples_16k, initial_prompt, language_override)
        })
    }

    /// Transcribe a long-form Meeting Session into timestamped segments, streaming progress.
    /// Automatically enforces 6 GB VRAM mutual exclusion against the Local LLM Worker.
    pub fn transcribe_meeting_segments<F>(
        &self,
        model: &ResolvedLocalModel,
        samples_16k: &[f32],
        initial_prompt: Option<&str>,
        on_progress: F,
    ) -> Result<(Vec<TimedSegment>, String), String>
    where
        F: Fn(u8),
    {
        self.with_whisper_slot(&model.path, |proc| {
            proc.transcribe_meeting_segments(model, samples_16k, initial_prompt, &on_progress)
        })
    }

    async fn ensure_llama_server(
        &self,
        data_dir: &Path,
        config: LlamaServerConfig,
    ) -> Result<Arc<dyn LlamaProcess>, String> {
        // Single-flight spawn serialization: prevents background prewarm + transcribe from
        // launching two concurrent `llama-server` instances on the same GPU.
        let _spawn_guard = self.llama_spawn_lock.lock().await;

        // Wait asynchronously if a Whisper spawn is currently active so both binaries never
        // allocate 6 GB VRAM simultaneously, then claim VRAM ownership atomically.
        let (vram_epoch, llama_epoch, evicted_whisper, evicted_tinyasr, evicted_llama, warm_hit) =
            loop {
                let notified = self.spawn_notify.notified();
                tokio::pin!(notified);
                notified.as_mut().enable();

                let step = {
                    let mut guard = self.state.lock().expect("worker runtime mutex poisoned");
                    if guard.spawning_whisper || guard.spawning_tinyasr {
                        None
                    } else {
                        guard.vram_epoch = guard.vram_epoch.wrapping_add(1);
                        let v_epoch = guard.vram_epoch;
                        let l_epoch = guard.llama_epoch;
                        let evicted_whisper = guard.whisper.take();
                        let evicted_tinyasr = guard.tinyasr.take();

                        let mut warm_hit: Option<Arc<dyn LlamaProcess>> = None;
                        let mut evicted_llama: Option<LlamaSlot> = None;

                        if let Some(running) = guard.llama.as_mut() {
                            if running.process.is_alive() && running.config == config {
                                running.last_used = Instant::now();
                                warm_hit = Some(running.process.clone());
                            } else {
                                evicted_llama = guard.llama.take();
                            }
                        }

                        if warm_hit.is_none() {
                            guard.spawning_llama = true;
                        }
                        Some((
                            v_epoch,
                            l_epoch,
                            evicted_whisper,
                            evicted_tinyasr,
                            evicted_llama,
                            warm_hit,
                        ))
                    }
                };

                if let Some(res) = step {
                    break res;
                }
                notified.await;
            };

        if let Some(w) = evicted_whisper {
            Self::shutdown_whisper_handle(w);
        }
        if let Some(t) = evicted_tinyasr {
            Self::shutdown_tinyasr_handle(t);
        }
        if let Some(old_l) = evicted_llama {
            Self::shutdown_llama_slot(old_l);
        }
        if let Some(hit) = warm_hit {
            return Ok(hit);
        }

        let _flag_guard = SpawnFlagGuard {
            state: self.state.clone(),
            condvar: self.spawn_condvar.clone(),
            notify: self.spawn_notify.clone(),
            kind: SpawnWorkerKind::Llama,
        };

        let is_still_current = || {
            let guard = self.state.lock().expect("worker runtime mutex poisoned");
            guard.vram_epoch == vram_epoch && guard.llama_epoch == llama_epoch
        };

        // Try GPU offload first; fall back non-mutatingly to CPU if GPU init/VRAM fails.
        let process = match self
            .llama_adapter
            .launch(data_dir, &config, LlamaLaunchMode::Gpu)
            .await
        {
            Ok(proc) => proc,
            Err(LlamaLaunchError::Fatal(msg)) => return Err(msg),
            Err(LlamaLaunchError::GpuInitFailed(gpu_err)) => {
                if !is_still_current() {
                    return Err(
                        "llama-server launch was superseded by another worker request.".to_string(),
                    );
                }
                eprintln!(
                    "[kotha LLM Worker] GPU startup failed ({gpu_err}); retrying on CPU (non-mutating fallback)..."
                );
                self.llama_adapter
                    .launch(data_dir, &config, LlamaLaunchMode::CpuFallback)
                    .await
                    .map_err(|cpu_err| {
                        format!(
                            "llama-server failed on GPU ({gpu_err}) and CPU ({})",
                            cpu_err.into_message()
                        )
                    })?
            }
        };

        // Atomically verify both epochs and install inside the SAME mutex critical section (zero TOCTOU).
        let install_res = {
            let mut guard = self.state.lock().expect("worker runtime mutex poisoned");
            if guard.vram_epoch != vram_epoch || guard.llama_epoch != llama_epoch {
                Err(process)
            } else {
                let replaced = guard.llama.replace(LlamaSlot {
                    process: process.clone(),
                    config,
                    last_used: Instant::now(),
                });
                Ok((process, replaced))
            }
        };

        match install_res {
            Ok((installed, replaced)) => {
                if let Some(old) = replaced {
                    Self::shutdown_llama_slot(old);
                }
                Ok(installed)
            }
            Err(stale) => {
                stale.shutdown();
                Err("llama-server launch was superseded by another worker request.".to_string())
            }
        }
    }

    /// Pre-warm `llama-server` asynchronously while the user speaks so stop latency is minimal.
    pub async fn prewarm_llama(
        &self,
        data_dir: &Path,
        backend: GpuBackend,
        model_path: &Path,
        mmproj_path: Option<&Path>,
    ) {
        let _ = self
            .ensure_llama_server(
                data_dir,
                LlamaServerConfig {
                    backend,
                    model_path: model_path.to_path_buf(),
                    mmproj_path: mmproj_path.map(Path::to_path_buf),
                },
            )
            .await;
    }

    /// Transcribe dictation audio using the isolated Local LLM Worker (**Gemma 4 E2B-it**).
    /// Automatically enforces 6 GB VRAM mutual exclusion against the Local GPU Worker.
    pub async fn transcribe_gemma4_audio(
        &self,
        req: Gemma4AudioRequest<'_>,
    ) -> Result<(String, String), String> {
        let process = self
            .ensure_llama_server(
                req.data_dir,
                LlamaServerConfig {
                    backend: req.backend,
                    model_path: req.model_path.to_path_buf(),
                    mmproj_path: Some(req.mmproj_path.to_path_buf()),
                },
            )
            .await?;

        let payload = build_gemma4_audio_payload(
            req.wav_bytes,
            req.custom_vocabulary,
            req.output_style,
            req.cursor_category,
        );

        // Track in-flight Llama inference so idle watchdog cannot terminate `llama-server` mid-request.
        {
            let mut guard = self.state.lock().expect("worker runtime mutex poisoned");
            guard.llama_in_flight_requests += 1;
        }
        let _req_guard = LlamaRequestGuard {
            state: self.state.clone(),
        };

        let raw = match process.complete(payload).await {
            Ok(text) => text,
            Err(err) => {
                if !process.is_alive() {
                    let mut guard = self.state.lock().expect("worker runtime mutex poisoned");
                    if guard
                        .llama
                        .as_ref()
                        .is_some_and(|l| Arc::ptr_eq(&l.process, &process))
                    {
                        guard.llama.take();
                    }
                }
                return Err(err);
            }
        };

        {
            let mut guard = self.state.lock().expect("worker runtime mutex poisoned");
            if let Some(running) = guard.llama.as_mut() {
                if Arc::ptr_eq(&running.process, &process) {
                    running.last_used = Instant::now();
                }
            }
        }

        Ok((
            clean_llm_output(&raw, req.normalize_nfc),
            format!("{} · gemma-4-e2b", process.device()),
        ))
    }

    fn acquire_tinyasr(&self, config: &TinyAsrWorkerConfig) -> Result<Arc<TinyAsrHandle>, String> {
        let _spawn_guard = self
            .tinyasr_spawn_lock
            .lock()
            .expect("tinyasr spawn lock poisoned");

        let (epoch, evicted_whisper, evicted_llama, evicted_tinyasr, warm_hit) = {
            let mut guard = self.state.lock().expect("worker runtime mutex poisoned");
            while guard.spawning_whisper || guard.spawning_llama {
                guard = self
                    .spawn_condvar
                    .wait(guard)
                    .expect("worker runtime condvar poisoned");
            }

            guard.vram_epoch = guard.vram_epoch.wrapping_add(1);
            let epoch = guard.vram_epoch;
            let evicted_whisper = guard.whisper.take();
            let evicted_llama = guard.llama.take();

            let mut warm_hit: Option<Arc<TinyAsrHandle>> = None;
            let mut evicted_tinyasr: Option<Arc<TinyAsrHandle>> = None;

            if let Some(existing) = guard.tinyasr.as_ref().cloned() {
                let reuse = if existing.config == *config {
                    match existing.slot.try_lock() {
                        Ok(mut t) => t.process.is_alive(),
                        Err(std::sync::TryLockError::WouldBlock) => true,
                        Err(std::sync::TryLockError::Poisoned(_)) => false,
                    }
                } else {
                    false
                };
                if reuse {
                    warm_hit = Some(existing);
                } else {
                    evicted_tinyasr = guard.tinyasr.take();
                }
            }

            if warm_hit.is_none() {
                guard.spawning_tinyasr = true;
            }
            (epoch, evicted_whisper, evicted_llama, evicted_tinyasr, warm_hit)
        };

        if let Some(w) = evicted_whisper {
            Self::shutdown_whisper_handle(w);
        }
        if let Some(l) = evicted_llama {
            Self::shutdown_llama_slot(l);
        }
        if let Some(old_t) = evicted_tinyasr {
            Self::shutdown_tinyasr_handle(old_t);
        }
        if let Some(hit) = warm_hit {
            return Ok(hit);
        }

        let _flag_guard = SpawnFlagGuard {
            state: self.state.clone(),
            condvar: self.spawn_condvar.clone(),
            notify: self.spawn_notify.clone(),
            kind: SpawnWorkerKind::TinyAsr,
        };

        let process = self.tinyasr_adapter.spawn(config)?;
        let device = process.device().to_string();
        let fresh = Arc::new(TinyAsrHandle {
            config: config.clone(),
            device,
            slot: Mutex::new(TinyAsrSlot {
                process,
                last_used: Instant::now(),
            }),
        });

        let install_res = {
            let mut guard = self.state.lock().expect("worker runtime mutex poisoned");
            if guard.vram_epoch != epoch {
                Err(fresh)
            } else {
                let replaced = guard.tinyasr.replace(fresh.clone());
                Ok((fresh, replaced))
            }
        };

        match install_res {
            Ok((installed, replaced)) => {
                if let Some(old) = replaced {
                    Self::shutdown_tinyasr_handle(old);
                }
                Ok(installed)
            }
            Err(stale) => {
                Self::shutdown_tinyasr_handle(stale);
                Err("TinyASR worker spawn was superseded by another worker request.".to_string())
            }
        }
    }

    fn remove_tinyasr(&self, target: &Arc<TinyAsrHandle>) {
        let mut guard = self.state.lock().expect("worker runtime mutex poisoned");
        if guard
            .tinyasr
            .as_ref()
            .is_some_and(|t| Arc::ptr_eq(t, target))
        {
            guard.tinyasr.take();
        }
    }

    fn with_tinyasr_slot<T>(
        &self,
        config: &TinyAsrWorkerConfig,
        op: impl FnOnce(&mut dyn TinyAsrProcess) -> Result<T, String>,
    ) -> Result<(T, String), String> {
        let handle = self.acquire_tinyasr(config)?;
        let mut slot = handle.slot.lock().expect("tinyasr slot instance poisoned");

        match op(&mut *slot.process) {
            Ok(val) => {
                slot.last_used = Instant::now();
                let device = slot.process.device().to_string();
                Ok((val, device))
            }
            Err(err) => {
                let alive = slot.process.is_alive();
                if alive {
                    slot.last_used = Instant::now();
                } else {
                    drop(slot);
                    self.remove_tinyasr(&handle);
                }
                Err(err)
            }
        }
    }

    /// Pre-warm the Local CPU Worker (`kotha-tinyasr-worker`) while the user speaks.
    pub fn prewarm_tinyasr(&self, config: &TinyAsrWorkerConfig) {
        let _ = self.acquire_tinyasr(config);
    }

    /// Run a native TinyASR **Live Local Streaming** session (320 ms chunks) on the warm CPU worker.
    #[allow(clippy::too_many_arguments)]
    pub fn run_tinyasr_live_session(
        &self,
        config: &TinyAsrWorkerConfig,
        lang: &str,
        context_phrases: &[String],
        beam: usize,
        low_cpu: bool,
        normalize_nfc: bool,
        f32_rx: &mut tokio::sync::mpsc::UnboundedReceiver<Vec<f32>>,
        aborted: &std::sync::atomic::AtomicBool,
        on_interim: &dyn Fn(String),
    ) -> Result<(String, String), String> {
        self.with_tinyasr_slot(config, |proc| {
            proc.session_start(lang, context_phrases, beam, low_cpu, normalize_nfc)?;
            while let Some(chunk) = f32_rx.blocking_recv() {
                if aborted.load(std::sync::atomic::Ordering::Acquire) {
                    proc.session_cancel();
                    return Ok(String::new());
                }
                proc.session_push(&chunk, on_interim)?;
            }
            if aborted.load(std::sync::atomic::Ordering::Acquire) {
                proc.session_cancel();
                return Ok(String::new());
            }
            proc.session_finish()
        })
    }

    /// Transcribe full-utterance dictation audio on the isolated Local CPU Worker (`tinyasr-indic-f32` or fallback).
    pub fn transcribe_tinyasr(
        &self,
        model: &ResolvedLocalModel,
        config: &TinyAsrWorkerConfig,
        samples_16k: &[f32],
        context_phrases: &[String],
        beam: usize,
    ) -> Result<(String, String), String> {
        self.with_tinyasr_slot(config, |proc| {
            proc.transcribe(model, samples_16k, context_phrases, beam)
        })
    }

    /// Transcribe a long-form Meeting Session into timestamped segments on the Local CPU Worker.
    pub fn transcribe_tinyasr_meeting_segments<F>(
        &self,
        model: &ResolvedLocalModel,
        config: &TinyAsrWorkerConfig,
        samples_16k: &[f32],
        context_phrases: &[String],
        beam: usize,
        on_progress: F,
    ) -> Result<(Vec<TimedSegment>, String), String>
    where
        F: Fn(u8),
    {
        self.with_tinyasr_slot(config, |proc| {
            proc.transcribe_meeting_segments(model, samples_16k, context_phrases, beam, &on_progress)
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::dictation_policy::CursorAppCategory;
    use crate::models::{ModelEngine, ModelInferenceProfile, ModelRole};
    use crate::settings::OutputStyle;
    use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

    struct FakeWhisperProcess {
        device: String,
        alive: Arc<AtomicBool>,
        shutdowns: Arc<AtomicUsize>,
        live_count: Arc<AtomicUsize>,
        transcribe_delay: Duration,
    }

    impl WhisperProcess for FakeWhisperProcess {
        fn device(&self) -> &str {
            &self.device
        }

        fn is_alive(&mut self) -> bool {
            self.alive.load(Ordering::SeqCst)
        }

        fn transcribe(
            &mut self,
            _model: &ResolvedLocalModel,
            _samples_16k: &[f32],
            _initial_prompt: Option<&str>,
            _language_override: Option<&str>,
        ) -> Result<String, String> {
            if !self.transcribe_delay.is_zero() {
                std::thread::sleep(self.transcribe_delay);
            }
            Ok("হ্যালো whisper".to_string())
        }

        fn transcribe_meeting_segments(
            &mut self,
            _model: &ResolvedLocalModel,
            _samples_16k: &[f32],
            _initial_prompt: Option<&str>,
            on_progress: &dyn Fn(u8),
        ) -> Result<Vec<TimedSegment>, String> {
            on_progress(100);
            Ok(vec![TimedSegment {
                start_sec: 0.0,
                end_sec: 2.0,
                text: "meeting chunk".to_string(),
                speaker: None,
            }])
        }

        fn shutdown(&mut self) {
            if self.alive.swap(false, Ordering::SeqCst) {
                self.shutdowns.fetch_add(1, Ordering::SeqCst);
                self.live_count.fetch_sub(1, Ordering::SeqCst);
            }
        }
    }

    struct FakeWhisperAdapter {
        spawns: Arc<AtomicUsize>,
        shutdowns: Arc<AtomicUsize>,
        live_count: Arc<AtomicUsize>,
        spawn_delay: Duration,
        transcribe_delay: Duration,
        device: String,
        shared_concurrent_spawns: Option<Arc<AtomicUsize>>,
        shared_peak_spawns: Option<Arc<AtomicUsize>>,
    }

    impl FakeWhisperAdapter {
        fn new(spawn_delay: Duration) -> Arc<Self> {
            Arc::new(Self {
                spawns: Arc::new(AtomicUsize::new(0)),
                shutdowns: Arc::new(AtomicUsize::new(0)),
                live_count: Arc::new(AtomicUsize::new(0)),
                spawn_delay,
                transcribe_delay: Duration::ZERO,
                device: "vulkan".to_string(),
                shared_concurrent_spawns: None,
                shared_peak_spawns: None,
            })
        }
    }

    impl WhisperProcessAdapter for FakeWhisperAdapter {
        fn spawn(&self, _model_path: &Path) -> Result<Box<dyn WhisperProcess>, String> {
            if let (Some(cur), Some(peak)) =
                (&self.shared_concurrent_spawns, &self.shared_peak_spawns)
            {
                let active = cur.fetch_add(1, Ordering::SeqCst) + 1;
                peak.fetch_max(active, Ordering::SeqCst);
            }
            if !self.spawn_delay.is_zero() {
                std::thread::sleep(self.spawn_delay);
            }
            if let Some(cur) = &self.shared_concurrent_spawns {
                cur.fetch_sub(1, Ordering::SeqCst);
            }

            self.spawns.fetch_add(1, Ordering::SeqCst);
            self.live_count.fetch_add(1, Ordering::SeqCst);
            Ok(Box::new(FakeWhisperProcess {
                device: self.device.clone(),
                alive: Arc::new(AtomicBool::new(true)),
                shutdowns: self.shutdowns.clone(),
                live_count: self.live_count.clone(),
                transcribe_delay: self.transcribe_delay,
            }))
        }
    }

    struct FakeLlamaProcess {
        device: String,
        alive: AtomicBool,
        shutdowns: Arc<AtomicUsize>,
        live_count: Arc<AtomicUsize>,
        complete_delay: Duration,
        crash_on_complete: bool,
    }

    impl LlamaProcess for FakeLlamaProcess {
        fn device(&self) -> &str {
            &self.device
        }

        fn is_alive(&self) -> bool {
            self.alive.load(Ordering::SeqCst)
        }

        fn complete<'a>(
            &'a self,
            _payload: serde_json::Value,
        ) -> RuntimeFuture<'a, Result<String, String>> {
            let delay = self.complete_delay;
            let crash = self.crash_on_complete;
            Box::pin(async move {
                if !delay.is_zero() {
                    tokio::time::sleep(delay).await;
                }
                if crash {
                    self.shutdown();
                    return Err("simulated llama-server crash mid-inference".to_string());
                }
                Ok("হ্যালো gemma".to_string())
            })
        }

        fn shutdown(&self) {
            if self.alive.swap(false, Ordering::SeqCst) {
                self.shutdowns.fetch_add(1, Ordering::SeqCst);
                self.live_count.fetch_sub(1, Ordering::SeqCst);
            }
        }
    }

    struct FakeLlamaAdapter {
        gpu_launches: Arc<AtomicUsize>,
        cpu_launches: Arc<AtomicUsize>,
        shutdowns: Arc<AtomicUsize>,
        live_count: Arc<AtomicUsize>,
        fail_gpu: Arc<AtomicBool>,
        launch_delay: Duration,
        complete_delay: Duration,
        crash_on_complete: bool,
        shared_concurrent_spawns: Option<Arc<AtomicUsize>>,
        shared_peak_spawns: Option<Arc<AtomicUsize>>,
    }

    impl FakeLlamaAdapter {
        fn new(launch_delay: Duration, fail_gpu: bool) -> Arc<Self> {
            Arc::new(Self {
                gpu_launches: Arc::new(AtomicUsize::new(0)),
                cpu_launches: Arc::new(AtomicUsize::new(0)),
                shutdowns: Arc::new(AtomicUsize::new(0)),
                live_count: Arc::new(AtomicUsize::new(0)),
                fail_gpu: Arc::new(AtomicBool::new(fail_gpu)),
                launch_delay,
                complete_delay: Duration::ZERO,
                crash_on_complete: false,
                shared_concurrent_spawns: None,
                shared_peak_spawns: None,
            })
        }
    }

    impl LlamaProcessAdapter for FakeLlamaAdapter {
        fn launch<'a>(
            &'a self,
            _data_dir: &'a Path,
            config: &'a LlamaServerConfig,
            mode: LlamaLaunchMode,
        ) -> RuntimeFuture<'a, Result<Arc<dyn LlamaProcess>, LlamaLaunchError>> {
            let backend = config.backend;
            Box::pin(async move {
                if let (Some(cur), Some(peak)) =
                    (&self.shared_concurrent_spawns, &self.shared_peak_spawns)
                {
                    let active = cur.fetch_add(1, Ordering::SeqCst) + 1;
                    peak.fetch_max(active, Ordering::SeqCst);
                }
                if !self.launch_delay.is_zero() {
                    tokio::time::sleep(self.launch_delay).await;
                }
                if let Some(cur) = &self.shared_concurrent_spawns {
                    cur.fetch_sub(1, Ordering::SeqCst);
                }

                match mode {
                    LlamaLaunchMode::Gpu => {
                        self.gpu_launches.fetch_add(1, Ordering::SeqCst);
                        if self.fail_gpu.load(Ordering::SeqCst) {
                            return Err(LlamaLaunchError::GpuInitFailed(
                                "simulated Vulkan OOM".to_string(),
                            ));
                        }
                        self.live_count.fetch_add(1, Ordering::SeqCst);
                        let dev = match backend {
                            GpuBackend::Vulkan => "vulkan",
                            GpuBackend::Cuda => "cuda",
                        };
                        Ok(Arc::new(FakeLlamaProcess {
                            device: dev.to_string(),
                            alive: AtomicBool::new(true),
                            shutdowns: self.shutdowns.clone(),
                            live_count: self.live_count.clone(),
                            complete_delay: self.complete_delay,
                            crash_on_complete: self.crash_on_complete,
                        }) as Arc<dyn LlamaProcess>)
                    }
                    LlamaLaunchMode::CpuFallback => {
                        self.cpu_launches.fetch_add(1, Ordering::SeqCst);
                        self.live_count.fetch_add(1, Ordering::SeqCst);
                        Ok(Arc::new(FakeLlamaProcess {
                            device: "cpu".to_string(),
                            alive: AtomicBool::new(true),
                            shutdowns: self.shutdowns.clone(),
                            live_count: self.live_count.clone(),
                            complete_delay: self.complete_delay,
                            crash_on_complete: self.crash_on_complete,
                        }) as Arc<dyn LlamaProcess>)
                    }
                }
            })
        }
    }

    fn fake_whisper_model() -> ResolvedLocalModel {
        ResolvedLocalModel {
            id: "test-whisper".to_string(),
            name: "test whisper".to_string(),
            path: PathBuf::from("fake-whisper.bin"),
            aux_paths: vec![],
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

    #[tokio::test]
    async fn enforces_6gb_vram_mutual_exclusion_between_whisper_and_gemma4() {
        let whisper_adapter = FakeWhisperAdapter::new(Duration::ZERO);
        let llama_adapter = FakeLlamaAdapter::new(Duration::ZERO, false);
        let runtime =
            LocalWorkerRuntime::with_adapters(whisper_adapter.clone(), llama_adapter.clone());

        let model = fake_whisper_model();
        let (w_text, w_dev) = runtime
            .transcribe_whisper(&model, &[0.1, 0.2], None, None)
            .expect("whisper transcribe");
        assert_eq!(w_text, "হ্যালো whisper");
        assert_eq!(w_dev, "vulkan");
        assert_eq!(whisper_adapter.live_count.load(Ordering::SeqCst), 1);
        assert_eq!(llama_adapter.live_count.load(Ordering::SeqCst), 0);
        assert!(runtime.status().running);

        // Activating Gemma 4 MUST automatically unload Whisper without caller intervention.
        let (g_text, g_dev) = runtime
            .transcribe_gemma4_audio(Gemma4AudioRequest {
                data_dir: Path::new("."),
                backend: GpuBackend::Vulkan,
                model_path: Path::new("gemma.gguf"),
                mmproj_path: Path::new("mmproj.gguf"),
                wav_bytes: b"RIFF",
                custom_vocabulary: &[],
                output_style: OutputStyle::MixedScript,
                cursor_category: CursorAppCategory::General,
                normalize_nfc: true,
            })
            .await
            .expect("gemma4 transcribe");
        assert_eq!(g_text, "হ্যালো gemma");
        assert_eq!(g_dev, "vulkan · gemma-4-e2b");
        assert_eq!(whisper_adapter.live_count.load(Ordering::SeqCst), 0);
        assert_eq!(whisper_adapter.shutdowns.load(Ordering::SeqCst), 1);
        assert_eq!(llama_adapter.live_count.load(Ordering::SeqCst), 1);

        // Activating Whisper again MUST automatically unload Gemma 4.
        let _ = runtime
            .transcribe_whisper(&model, &[0.1], None, None)
            .expect("whisper transcribe 2");
        assert_eq!(llama_adapter.live_count.load(Ordering::SeqCst), 0);
        assert_eq!(llama_adapter.shutdowns.load(Ordering::SeqCst), 1);
        assert_eq!(whisper_adapter.live_count.load(Ordering::SeqCst), 1);
    }

    #[tokio::test]
    async fn single_flight_spawn_lock_serializes_concurrent_prewarm_and_transcribe_on_both_workers() {
        let whisper_adapter = Arc::new(FakeWhisperAdapter {
            spawns: Arc::new(AtomicUsize::new(0)),
            shutdowns: Arc::new(AtomicUsize::new(0)),
            live_count: Arc::new(AtomicUsize::new(0)),
            spawn_delay: Duration::from_millis(30),
            transcribe_delay: Duration::from_millis(60),
            device: "vulkan".to_string(),
            shared_concurrent_spawns: None,
            shared_peak_spawns: None,
        });
        let llama_adapter = FakeLlamaAdapter::new(Duration::from_millis(40), false);
        let runtime =
            LocalWorkerRuntime::with_adapters(whisper_adapter.clone(), llama_adapter.clone());

        // Concurrent Llama prewarm + transcribe -> MUST spawn only ONCE!
        let rt1 = runtime.clone();
        let rt2 = runtime.clone();
        let prewarm = tokio::spawn(async move {
            rt1.prewarm_llama(
                Path::new("."),
                GpuBackend::Vulkan,
                Path::new("gemma.gguf"),
                Some(Path::new("mmproj.gguf")),
            )
            .await;
        });
        let transcribe = tokio::spawn(async move {
            rt2.transcribe_gemma4_audio(Gemma4AudioRequest {
                data_dir: Path::new("."),
                backend: GpuBackend::Vulkan,
                model_path: Path::new("gemma.gguf"),
                mmproj_path: Path::new("mmproj.gguf"),
                wav_bytes: b"RIFF",
                custom_vocabulary: &[],
                output_style: OutputStyle::MixedScript,
                cursor_category: CursorAppCategory::General,
                normalize_nfc: true,
            })
            .await
        });
        let (_, res) = tokio::join!(prewarm, transcribe);
        assert!(res.unwrap().is_ok());
        assert_eq!(
            llama_adapter.gpu_launches.load(Ordering::SeqCst),
            1,
            "concurrent llama prewarm + transcribe must spawn exactly once"
        );

        // Concurrent Whisper transcribe (slow 60ms) + trailing prewarm -> MUST NOT evict or double-spawn!
        let model = fake_whisper_model();
        let rt_w1 = runtime.clone();
        let rt_w2 = runtime.clone();
        let m1 = model.clone();
        let m2 = model.clone();
        let w_transcribe = tokio::task::spawn_blocking(move || {
            rt_w1.transcribe_whisper(&m1, &[0.1, 0.2], None, None)
        });
        tokio::time::sleep(Duration::from_millis(45)).await;
        let w_prewarm = tokio::task::spawn_blocking(move || {
            rt_w2.prewarm_whisper(&m2.path);
        });
        let (w_res, _) = tokio::join!(w_transcribe, w_prewarm);
        assert!(w_res.unwrap().is_ok());
        assert_eq!(
            whisper_adapter.spawns.load(Ordering::SeqCst),
            1,
            "busy whisper worker must be reused by trailing prewarm without eviction or double-spawn"
        );
        assert_eq!(whisper_adapter.shutdowns.load(Ordering::SeqCst), 0);
    }

    #[tokio::test]
    async fn cross_worker_spawns_never_overlap_in_vram() {
        let concurrent = Arc::new(AtomicUsize::new(0));
        let peak = Arc::new(AtomicUsize::new(0));

        let whisper_adapter = Arc::new(FakeWhisperAdapter {
            spawns: Arc::new(AtomicUsize::new(0)),
            shutdowns: Arc::new(AtomicUsize::new(0)),
            live_count: Arc::new(AtomicUsize::new(0)),
            spawn_delay: Duration::from_millis(50),
            transcribe_delay: Duration::ZERO,
            device: "vulkan".to_string(),
            shared_concurrent_spawns: Some(concurrent.clone()),
            shared_peak_spawns: Some(peak.clone()),
        });
        let llama_adapter = Arc::new(FakeLlamaAdapter {
            gpu_launches: Arc::new(AtomicUsize::new(0)),
            cpu_launches: Arc::new(AtomicUsize::new(0)),
            shutdowns: Arc::new(AtomicUsize::new(0)),
            live_count: Arc::new(AtomicUsize::new(0)),
            fail_gpu: Arc::new(AtomicBool::new(false)),
            launch_delay: Duration::from_millis(50),
            complete_delay: Duration::ZERO,
            crash_on_complete: false,
            shared_concurrent_spawns: Some(concurrent),
            shared_peak_spawns: Some(peak.clone()),
        });
        let runtime =
            LocalWorkerRuntime::with_adapters(whisper_adapter.clone(), llama_adapter.clone());

        let rt_w = runtime.clone();
        let rt_l = runtime.clone();
        let model = fake_whisper_model();

        let t_whisper = tokio::task::spawn_blocking(move || {
            rt_w.prewarm_whisper(&model.path);
        });
        let t_llama = tokio::spawn(async move {
            rt_l.prewarm_llama(
                Path::new("."),
                GpuBackend::Vulkan,
                Path::new("gemma.gguf"),
                Some(Path::new("mmproj.gguf")),
            )
            .await;
        });

        let _ = tokio::join!(t_whisper, t_llama);

        assert_eq!(
            peak.load(Ordering::SeqCst),
            1,
            "Whisper and Llama must never spawn concurrently on the same 6 GB GPU"
        );
        let total_live = whisper_adapter.live_count.load(Ordering::SeqCst)
            + llama_adapter.live_count.load(Ordering::SeqCst);
        assert!(
            total_live <= 1,
            "at most one worker may remain resident in VRAM, got {total_live}"
        );
    }

    #[tokio::test]
    async fn backend_switch_cancels_inflight_llama_launch() {
        let whisper_adapter = FakeWhisperAdapter::new(Duration::ZERO);
        let llama_adapter = FakeLlamaAdapter::new(Duration::from_millis(60), false);
        let runtime = LocalWorkerRuntime::with_adapters(whisper_adapter, llama_adapter.clone());

        let rt = runtime.clone();
        let launch_task = tokio::spawn(async move {
            rt.prewarm_llama(
                Path::new("."),
                GpuBackend::Vulkan,
                Path::new("gemma.gguf"),
                Some(Path::new("mmproj.gguf")),
            )
            .await;
        });

        tokio::time::sleep(Duration::from_millis(15)).await;
        let status = runtime.evict_for_backend_switch();
        assert!(!status.running);

        launch_task.await.unwrap();
        assert!(
            !runtime.status().running,
            "stale in-flight Vulkan launch must be discarded after backend switch"
        );
        assert_eq!(llama_adapter.live_count.load(Ordering::SeqCst), 0);
    }

    #[tokio::test]
    async fn idle_timeout_evicts_active_worker_and_never_kills_inflight_llama_request() {
        let whisper_adapter = FakeWhisperAdapter::new(Duration::ZERO);
        let llama_adapter = Arc::new(FakeLlamaAdapter {
            gpu_launches: Arc::new(AtomicUsize::new(0)),
            cpu_launches: Arc::new(AtomicUsize::new(0)),
            shutdowns: Arc::new(AtomicUsize::new(0)),
            live_count: Arc::new(AtomicUsize::new(0)),
            fail_gpu: Arc::new(AtomicBool::new(false)),
            launch_delay: Duration::ZERO,
            complete_delay: Duration::from_millis(50),
            crash_on_complete: false,
            shared_concurrent_spawns: None,
            shared_peak_spawns: None,
        });
        let runtime =
            LocalWorkerRuntime::with_adapters(whisper_adapter.clone(), llama_adapter.clone());

        assert!(!runtime.status().running);
        assert!(!runtime.unload_if_idle(Duration::from_secs(300)));

        // Kick off an in-flight Llama request (50ms) and trigger idle check at 20ms with 10ms timeout.
        let rt = runtime.clone();
        let req_task = tokio::spawn(async move {
            rt.transcribe_gemma4_audio(Gemma4AudioRequest {
                data_dir: Path::new("."),
                backend: GpuBackend::Vulkan,
                model_path: Path::new("gemma.gguf"),
                mmproj_path: Path::new("mmproj.gguf"),
                wav_bytes: b"RIFF",
                custom_vocabulary: &[],
                output_style: OutputStyle::MixedScript,
                cursor_category: CursorAppCategory::General,
                normalize_nfc: true,
            })
            .await
        });

        tokio::time::sleep(Duration::from_millis(20)).await;
        assert!(
            !runtime.unload_if_idle(Duration::from_millis(10)),
            "idle watchdog must not unload llama-server while a completion is in flight"
        );
        assert!(req_task.await.unwrap().is_ok());

        // Now that the request finished, waiting past idle_timeout evicts Llama cleanly.
        tokio::time::sleep(Duration::from_millis(20)).await;
        assert!(runtime.unload_if_idle(Duration::from_millis(10)));
        assert!(!runtime.status().running);
        assert_eq!(llama_adapter.live_count.load(Ordering::SeqCst), 0);

        // Load Whisper worker and verify idle unload.
        let model = fake_whisper_model();
        runtime.prewarm_whisper(&model.path);
        assert!(runtime.status().running);
        tokio::time::sleep(Duration::from_millis(20)).await;
        assert!(runtime.unload_if_idle(Duration::from_millis(10)));
        assert!(!runtime.status().running);
        assert_eq!(whisper_adapter.live_count.load(Ordering::SeqCst), 0);
    }

    #[tokio::test]
    async fn llama_gpu_failure_falls_back_non_mutatingly_to_cpu_and_evicts_crashed_server() {
        let whisper_adapter = FakeWhisperAdapter::new(Duration::ZERO);
        let llama_adapter = FakeLlamaAdapter::new(Duration::ZERO, true);
        let runtime =
            LocalWorkerRuntime::with_adapters(whisper_adapter.clone(), llama_adapter.clone());

        let configured_backend = GpuBackend::Vulkan;
        let (text, device) = runtime
            .transcribe_gemma4_audio(Gemma4AudioRequest {
                data_dir: Path::new("."),
                backend: configured_backend,
                model_path: Path::new("gemma.gguf"),
                mmproj_path: Path::new("mmproj.gguf"),
                wav_bytes: b"RIFF",
                custom_vocabulary: &[],
                output_style: OutputStyle::MixedScript,
                cursor_category: CursorAppCategory::General,
                normalize_nfc: true,
            })
            .await
            .expect("CPU fallback should succeed when GPU init fails");

        assert_eq!(text, "হ্যালো gemma");
        assert_eq!(device, "cpu · gemma-4-e2b");
        assert_eq!(llama_adapter.gpu_launches.load(Ordering::SeqCst), 1);
        assert_eq!(llama_adapter.cpu_launches.load(Ordering::SeqCst), 1);

        // Unload & clear transient GPU fault: next session MUST try GPU again (non-mutating!).
        let status = runtime.evict_for_backend_switch();
        assert!(!status.running);
        llama_adapter.fail_gpu.store(false, Ordering::SeqCst);

        let (_, device2) = runtime
            .transcribe_gemma4_audio(Gemma4AudioRequest {
                data_dir: Path::new("."),
                backend: configured_backend,
                model_path: Path::new("gemma.gguf"),
                mmproj_path: Path::new("mmproj.gguf"),
                wav_bytes: b"RIFF",
                custom_vocabulary: &[],
                output_style: OutputStyle::MixedScript,
                cursor_category: CursorAppCategory::General,
                normalize_nfc: true,
            })
            .await
            .expect("recovered GPU session should succeed");
        assert_eq!(device2, "vulkan · gemma-4-e2b");
        assert_eq!(llama_adapter.gpu_launches.load(Ordering::SeqCst), 2);
        assert_eq!(llama_adapter.cpu_launches.load(Ordering::SeqCst), 1);

        // Verify a mid-inference crash evicts the dead Llama slot so status() reports running=false.
        let crashing_llama = Arc::new(FakeLlamaAdapter {
            gpu_launches: Arc::new(AtomicUsize::new(0)),
            cpu_launches: Arc::new(AtomicUsize::new(0)),
            shutdowns: Arc::new(AtomicUsize::new(0)),
            live_count: Arc::new(AtomicUsize::new(0)),
            fail_gpu: Arc::new(AtomicBool::new(false)),
            launch_delay: Duration::ZERO,
            complete_delay: Duration::ZERO,
            crash_on_complete: true,
            shared_concurrent_spawns: None,
            shared_peak_spawns: None,
        });
        let crash_rt = LocalWorkerRuntime::with_adapters(whisper_adapter, crashing_llama);
        let err = crash_rt
            .transcribe_gemma4_audio(Gemma4AudioRequest {
                data_dir: Path::new("."),
                backend: GpuBackend::Vulkan,
                model_path: Path::new("gemma.gguf"),
                mmproj_path: Path::new("mmproj.gguf"),
                wav_bytes: b"RIFF",
                custom_vocabulary: &[],
                output_style: OutputStyle::MixedScript,
                cursor_category: CursorAppCategory::General,
                normalize_nfc: true,
            })
            .await
            .expect_err("crashed server must return error");
        assert!(err.contains("crash"));
        assert!(
            !crash_rt.status().running,
            "crashed llama-server must be evicted from runtime slot"
        );
    }

    struct FakeTinyAsrProcess {
        device: String,
        alive: Arc<AtomicBool>,
        shutdowns: Arc<AtomicUsize>,
        live_count: Arc<AtomicUsize>,
        cancelled: Arc<AtomicBool>,
        crash_on_transcribe: bool,
        push_delay: Duration,
    }

    impl TinyAsrProcess for FakeTinyAsrProcess {
        fn device(&self) -> &str {
            &self.device
        }

        fn is_alive(&mut self) -> bool {
            self.alive.load(Ordering::SeqCst)
        }

        fn session_start(
            &mut self,
            _lang: &str,
            _context_phrases: &[String],
            _beam: usize,
            _low_cpu: bool,
            _normalize_nfc: bool,
        ) -> Result<(), String> {
            Ok(())
        }

        fn session_push(
            &mut self,
            _samples_16k: &[f32],
            on_interim: &dyn Fn(String),
        ) -> Result<(), String> {
            if !self.push_delay.is_zero() {
                std::thread::sleep(self.push_delay);
            }
            on_interim("হ্যালো React".to_string());
            Ok(())
        }

        fn session_finish(&mut self) -> Result<String, String> {
            Ok("হ্যালো React ES6।".to_string())
        }

        fn session_cancel(&mut self) {
            self.cancelled.store(true, Ordering::SeqCst);
        }

        fn transcribe(
            &mut self,
            _model: &ResolvedLocalModel,
            _samples_16k: &[f32],
            _context_phrases: &[String],
            _beam: usize,
        ) -> Result<String, String> {
            if self.crash_on_transcribe {
                self.shutdown();
                return Err("simulated tinyasr crash".to_string());
            }
            Ok("হ্যালো tinyasr".to_string())
        }

        fn transcribe_meeting_segments(
            &mut self,
            _model: &ResolvedLocalModel,
            _samples_16k: &[f32],
            _context_phrases: &[String],
            _beam: usize,
            on_progress: &dyn Fn(u8),
        ) -> Result<Vec<TimedSegment>, String> {
            on_progress(50);
            on_progress(100);
            Ok(vec![TimedSegment {
                start_sec: 0.0,
                end_sec: 3.0,
                text: "মিটিং transcript।".to_string(),
                speaker: None,
            }])
        }

        fn shutdown(&mut self) {
            if self.alive.swap(false, Ordering::SeqCst) {
                self.shutdowns.fetch_add(1, Ordering::SeqCst);
                self.live_count.fetch_sub(1, Ordering::SeqCst);
            }
        }
    }

    struct FakeTinyAsrAdapter {
        spawns: Arc<AtomicUsize>,
        shutdowns: Arc<AtomicUsize>,
        live_count: Arc<AtomicUsize>,
        cancelled: Arc<AtomicBool>,
        crash_on_transcribe: bool,
        push_delay: Duration,
    }

    impl FakeTinyAsrAdapter {
        fn new(crash_on_transcribe: bool, push_delay: Duration) -> Arc<Self> {
            Arc::new(Self {
                spawns: Arc::new(AtomicUsize::new(0)),
                shutdowns: Arc::new(AtomicUsize::new(0)),
                live_count: Arc::new(AtomicUsize::new(0)),
                cancelled: Arc::new(AtomicBool::new(false)),
                crash_on_transcribe,
                push_delay,
            })
        }
    }

    impl TinyAsrProcessAdapter for FakeTinyAsrAdapter {
        fn spawn(&self, _config: &TinyAsrWorkerConfig) -> Result<Box<dyn TinyAsrProcess>, String> {
            self.spawns.fetch_add(1, Ordering::SeqCst);
            self.live_count.fetch_add(1, Ordering::SeqCst);
            Ok(Box::new(FakeTinyAsrProcess {
                device: "0 mb vram · cpu".to_string(),
                alive: Arc::new(AtomicBool::new(true)),
                shutdowns: self.shutdowns.clone(),
                live_count: self.live_count.clone(),
                cancelled: self.cancelled.clone(),
                crash_on_transcribe: self.crash_on_transcribe,
                push_delay: self.push_delay,
            }))
        }
    }

    fn fake_tinyasr_config() -> TinyAsrWorkerConfig {
        TinyAsrWorkerConfig {
            asr_path: PathBuf::from("fake.tzf"),
            vad_path: PathBuf::from("silero_vad.onnx"),
            para_path: Some(PathBuf::from("tinypar.tpar")),
            threads: 4,
        }
    }

    fn fake_tinyasr_model() -> ResolvedLocalModel {
        ResolvedLocalModel {
            id: "test-tinyasr".to_string(),
            name: "test tinyasr".to_string(),
            path: PathBuf::from("fake.tzf"),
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
        }
    }

    #[tokio::test]
    async fn enforces_single_active_worker_across_whisper_tinyasr_and_llama() {
        let whisper = FakeWhisperAdapter::new(Duration::ZERO);
        let llama = FakeLlamaAdapter::new(Duration::ZERO, false);
        let tinyasr = FakeTinyAsrAdapter::new(false, Duration::ZERO);
        let rt = LocalWorkerRuntime::with_all_adapters(
            whisper.clone(),
            llama.clone(),
            tinyasr.clone(),
        );

        let w_model = fake_whisper_model();
        let t_model = fake_tinyasr_model();
        let t_cfg = fake_tinyasr_config();

        // 1. Start Whisper
        rt.prewarm_whisper(&w_model.path);
        assert_eq!(whisper.live_count.load(Ordering::SeqCst), 1);

        // 2. Activating TinyASR evicts Whisper and reports "0 mb vram · cpu"
        let (text, dev) = rt
            .transcribe_tinyasr(&t_model, &t_cfg, &[0.1], &[], 4)
            .expect("tinyasr transcribe");
        assert_eq!(text, "হ্যালো tinyasr");
        assert_eq!(dev, "0 mb vram · cpu");
        assert_eq!(whisper.live_count.load(Ordering::SeqCst), 0);
        assert_eq!(tinyasr.live_count.load(Ordering::SeqCst), 1);
        assert_eq!(rt.status().device.as_deref(), Some("0 mb vram · cpu"));

        // 3. Activating Llama evicts TinyASR
        let _ = rt
            .transcribe_gemma4_audio(Gemma4AudioRequest {
                data_dir: Path::new("."),
                backend: GpuBackend::Vulkan,
                model_path: Path::new("gemma.gguf"),
                mmproj_path: Path::new("mmproj.gguf"),
                wav_bytes: b"RIFF",
                custom_vocabulary: &[],
                output_style: OutputStyle::MixedScript,
                cursor_category: CursorAppCategory::General,
                normalize_nfc: true,
            })
            .await
            .expect("llama transcribe");
        assert_eq!(tinyasr.live_count.load(Ordering::SeqCst), 0);
        assert_eq!(llama.live_count.load(Ordering::SeqCst), 1);

        // 4. Activating TinyASR again evicts Llama; activating Whisper evicts TinyASR
        rt.prewarm_tinyasr(&t_cfg);
        assert_eq!(llama.live_count.load(Ordering::SeqCst), 0);
        assert_eq!(tinyasr.live_count.load(Ordering::SeqCst), 1);

        rt.prewarm_whisper(&w_model.path);
        assert_eq!(tinyasr.live_count.load(Ordering::SeqCst), 0);
        assert_eq!(whisper.live_count.load(Ordering::SeqCst), 1);
    }

    #[tokio::test]
    async fn tinyasr_live_session_streams_interim_protects_from_idle_unload_and_evicts_crash() {
        let tinyasr = FakeTinyAsrAdapter::new(false, Duration::from_millis(50));
        let rt = LocalWorkerRuntime::with_all_adapters(
            FakeWhisperAdapter::new(Duration::ZERO),
            FakeLlamaAdapter::new(Duration::ZERO, false),
            tinyasr.clone(),
        );
        let cfg = fake_tinyasr_config();

        let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel::<Vec<f32>>();
        tx.send(vec![0.1; 1600]).unwrap();
        drop(tx);

        let rt_sess = rt.clone();
        let cfg_sess = cfg.clone();
        let interims = Arc::new(Mutex::new(Vec::<String>::new()));
        let interims_cb = interims.clone();
        let aborted = Arc::new(AtomicBool::new(false));
        let aborted_sess = aborted.clone();
        let task = tokio::task::spawn_blocking(move || {
            rt_sess.run_tinyasr_live_session(
                &cfg_sess,
                "bn",
                &[],
                4,
                false,
                true,
                &mut rx,
                &aborted_sess,
                &move |s| interims_cb.lock().unwrap().push(s),
            )
        });

        tokio::time::sleep(Duration::from_millis(20)).await;
        assert!(
            !rt.unload_if_idle(Duration::from_millis(5)),
            "idle watchdog must never unload TinyASR during an active live session"
        );
        let (final_text, dev) = task.await.unwrap().expect("live session result");
        assert_eq!(final_text, "হ্যালো React ES6।");
        assert_eq!(dev, "0 mb vram · cpu");
        assert_eq!(*interims.lock().unwrap(), vec!["হ্যালো React".to_string()]);

        // Wait past idle timeout and verify unload reclaims the worker.
        tokio::time::sleep(Duration::from_millis(20)).await;
        assert!(rt.unload_if_idle(Duration::from_millis(10)));
        assert!(!rt.status().running);

        // Verify cancel path invokes session_cancel.
        let (tx2, mut rx2) = tokio::sync::mpsc::unbounded_channel::<Vec<f32>>();
        tx2.send(vec![0.1; 1600]).unwrap();
        drop(tx2);
        let rt_cancel = rt.clone();
        let cfg_cancel = cfg.clone();
        let (cancelled_text, _) = tokio::task::spawn_blocking(move || {
            let aborted2 = AtomicBool::new(true);
            rt_cancel.run_tinyasr_live_session(
                &cfg_cancel,
                "bn",
                &[],
                4,
                true,
                true,
                &mut rx2,
                &aborted2,
                &|_| {},
            )
        })
        .await
        .unwrap()
        .unwrap();
        assert!(cancelled_text.is_empty());
        assert!(tinyasr.cancelled.load(Ordering::SeqCst));

        // Verify crash evicts dead slot.
        let crash_rt = LocalWorkerRuntime::with_all_adapters(
            FakeWhisperAdapter::new(Duration::ZERO),
            FakeLlamaAdapter::new(Duration::ZERO, false),
            FakeTinyAsrAdapter::new(true, Duration::ZERO),
        );
        let err = crash_rt
            .transcribe_tinyasr(&fake_tinyasr_model(), &cfg, &[0.1], &[], 4)
            .expect_err("simulated crash must return error");
        assert!(err.contains("crash"));
        assert!(!crash_rt.status().running);
    }
}
