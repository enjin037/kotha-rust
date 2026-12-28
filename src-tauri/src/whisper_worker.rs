use crate::models::{ModelInferenceProfile, ResolvedLocalModel};
use base64::engine::general_purpose::STANDARD as BASE64;
use base64::Engine;
use serde::{Deserialize, Serialize};
use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, ChildStdout, Command, Stdio};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

#[cfg(windows)]
use std::os::windows::process::CommandExt;

#[cfg(windows)]
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct WorkerStatusInfo {
    pub running: bool,
    pub device: Option<String>,
    pub model_path: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TimedSegment {
    pub start_sec: f64,
    pub end_sec: f64,
    pub text: String,
    #[serde(default)]
    pub speaker: Option<String>,
}

#[derive(Debug, Deserialize)]
#[serde(tag = "event", rename_all = "lowercase")]
enum WorkerEvent {
    Ready {
        device: String,
        #[serde(rename = "loadSeconds")]
        load_seconds: f64,
        #[serde(rename = "fallbackReason")]
        fallback_reason: Option<String>,
    },
    Progress {
        percent: i32,
    },
    Result {
        text: String,
        #[serde(rename = "elapsedMs")]
        elapsed_ms: u64,
    },
    Segments {
        segments: Vec<TimedSegment>,
        #[serde(rename = "elapsedMs")]
        elapsed_ms: u64,
    },
    Error {
        error: String,
    },
    Bye,
}

struct RunningWorker {
    child: Child,
    stdin: ChildStdin,
    stdout: BufReader<ChildStdout>,
    device: String,
    model_path: PathBuf,
    last_used: Instant,
}

impl RunningWorker {
    fn shutdown(mut self) {
        let _ = writeln!(self.stdin, r#"{{"cmd":"shutdown"}}"#);
        let _ = self.stdin.flush();
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

#[derive(Clone, Default)]
pub struct WhisperWorkerManager {
    inner: Arc<Mutex<Option<RunningWorker>>>,
}

fn find_worker_binary() -> Result<PathBuf, String> {
    let exe = std::env::current_exe()
        .map_err(|err| format!("Failed to locate current executable: {err}"))?;
    let dir = exe
        .parent()
        .ok_or_else(|| "Current executable has no parent directory.".to_string())?;
    let name = if cfg!(windows) {
        "kotha-whisper-worker.exe"
    } else {
        "kotha-whisper-worker"
    };
    let candidate = dir.join(name);
    if candidate.is_file() {
        return Ok(candidate);
    }
    Err(format!(
        "Local worker binary not found at {}. Run `cargo build --bins` inside src-tauri.",
        candidate.display()
    ))
}

fn encode_f32_le_b64(samples: &[f32]) -> String {
    let mut bytes = Vec::with_capacity(samples.len() * 4);
    for &s in samples {
        bytes.extend_from_slice(&s.to_le_bytes());
    }
    BASE64.encode(&bytes)
}

fn write_temp_f32_file(samples: &[f32]) -> Result<PathBuf, String> {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_err(|err| format!("Clock error: {err}"))?
        .as_nanos();
    let path = std::env::temp_dir().join(format!("kotha_meeting_{nanos}.f32"));
    let mut file = std::fs::File::create(&path)
        .map_err(|err| format!("Failed creating temp audio file {}: {err}", path.display()))?;
    let mut chunk_bytes = Vec::with_capacity(65_536);
    for chunk in samples.chunks(16_384) {
        chunk_bytes.clear();
        for &s in chunk {
            chunk_bytes.extend_from_slice(&s.to_le_bytes());
        }
        file.write_all(&chunk_bytes)
            .map_err(|err| format!("Failed writing temp audio file: {err}"))?;
    }
    file.flush()
        .map_err(|err| format!("Failed flushing temp audio file: {err}"))?;
    Ok(path)
}

fn build_transcribe_request(
    samples_16k: &[f32],
    inference: &ModelInferenceProfile,
    initial_prompt: Option<&str>,
) -> serde_json::Value {
    serde_json::json!({
        "cmd": "transcribe",
        "audioB64": encode_f32_le_b64(samples_16k),
        "language": inference.language,
        "initialPrompt": initial_prompt,
        "noTimestamps": inference.no_timestamps(),
        "normalizeNfc": inference.normalize_nfc,
    })
}

fn build_meeting_segments_request(
    audio_path: &Path,
    inference: &ModelInferenceProfile,
    initial_prompt: Option<&str>,
) -> serde_json::Value {
    serde_json::json!({
        "cmd": "transcribe_segments",
        "audioPath": audio_path.display().to_string(),
        "language": inference.language,
        "initialPrompt": initial_prompt,
        "noTimestamps": inference.no_timestamps(),
        "normalizeNfc": inference.normalize_nfc,
    })
}

impl WhisperWorkerManager {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn status(&self) -> WorkerStatusInfo {
        let guard = self.inner.lock().expect("worker mutex poisoned");
        match guard.as_ref() {
            Some(w) => WorkerStatusInfo {
                running: true,
                device: Some(w.device.clone()),
                model_path: Some(w.model_path.display().to_string()),
            },
            None => WorkerStatusInfo {
                running: false,
                device: None,
                model_path: None,
            },
        }
    }

    pub fn unload(&self) {
        let worker = {
            let mut guard = self.inner.lock().expect("worker mutex poisoned");
            guard.take()
        };
        if let Some(w) = worker {
            w.shutdown();
            eprintln!("[Kotha Worker] Unloaded local GPU worker (0 MB VRAM).");
        }
    }

    /// Unload the child worker if it has been idle for at least `idle_timeout`.
    pub fn unload_if_idle(&self, idle_timeout: Duration) -> bool {
        let worker = {
            let mut guard = self.inner.lock().expect("worker mutex poisoned");
            let should_unload = guard
                .as_ref()
                .is_some_and(|w| w.last_used.elapsed() >= idle_timeout);
            if should_unload {
                guard.take()
            } else {
                None
            }
        };
        if let Some(w) = worker {
            w.shutdown();
            eprintln!(
                "[Kotha Worker] Idle timeout ({}s) reached — terminated worker for 0 MB VRAM D3cold sleep.",
                idle_timeout.as_secs()
            );
            return true;
        }
        false
    }

    fn spawn_worker(model_path: &Path) -> Result<RunningWorker, String> {
        let worker_bin = find_worker_binary()?;
        let mut cmd = Command::new(&worker_bin);
        cmd.arg("--model-path")
            .arg(model_path)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::inherit());

        #[cfg(windows)]
        cmd.creation_flags(CREATE_NO_WINDOW);

        let mut child = cmd
            .spawn()
            .map_err(|err| format!("Failed to spawn {}: {err}", worker_bin.display()))?;

        let stdin = child
            .stdin
            .take()
            .ok_or_else(|| "Failed to open worker stdin pipe.".to_string())?;
        let stdout = child
            .stdout
            .take()
            .ok_or_else(|| "Failed to open worker stdout pipe.".to_string())?;
        let mut reader = BufReader::new(stdout);

        let mut line = String::new();
        loop {
            line.clear();
            let read = reader
                .read_line(&mut line)
                .map_err(|err| format!("Failed reading worker handshake: {err}"))?;
            if read == 0 {
                let _ = child.kill();
                let _ = child.wait();
                return Err("Whisper worker exited before becoming ready.".to_string());
            }
            let trimmed = line.trim();
            if trimmed.is_empty() {
                continue;
            }
            match serde_json::from_str::<WorkerEvent>(trimmed) {
                Ok(WorkerEvent::Ready {
                    device,
                    load_seconds,
                    fallback_reason,
                }) => {
                    if let Some(reason) = fallback_reason {
                        eprintln!(
                            "[Kotha Worker] Vulkan fallback to CPU for this session: {reason}"
                        );
                    }
                    eprintln!(
                        "[Kotha Worker] Ready on {device} in {load_seconds:.2}s ({}).",
                        model_path.display()
                    );
                    return Ok(RunningWorker {
                        child,
                        stdin,
                        stdout: reader,
                        device,
                        model_path: model_path.to_path_buf(),
                        last_used: Instant::now(),
                    });
                }
                Ok(WorkerEvent::Error { error }) => {
                    let _ = child.kill();
                    let _ = child.wait();
                    return Err(error);
                }
                _ => continue,
            }
        }
    }

    fn ensure_worker<'a>(
        guard: &'a mut Option<RunningWorker>,
        model_path: &Path,
    ) -> Result<&'a mut RunningWorker, String> {
        let needs_restart = match guard.as_mut() {
            Some(w) => {
                w.model_path != model_path || w.child.try_wait().ok().flatten().is_some()
            }
            None => true,
        };

        if needs_restart {
            if let Some(old) = guard.take() {
                old.shutdown();
            }
            let fresh = Self::spawn_worker(model_path)?;
            *guard = Some(fresh);
        }

        Ok(guard.as_mut().expect("worker initialized"))
    }

    /// Transcribe short 16 kHz mono f32 audio (dictation) using the isolated local Vulkan/CPU worker.
    /// Returns `(text, active_device)`.
    pub fn transcribe(
        &self,
        model: &ResolvedLocalModel,
        samples_16k: &[f32],
        initial_prompt: Option<&str>,
    ) -> Result<(String, String), String> {
        let mut guard = self.inner.lock().expect("worker mutex poisoned");
        let worker = Self::ensure_worker(&mut guard, &model.path)?;

        let req = build_transcribe_request(samples_16k, &model.inference, initial_prompt);

        if let Err(err) = writeln!(worker.stdin, "{req}").and_then(|_| worker.stdin.flush()) {
            if let Some(dead) = guard.take() {
                dead.shutdown();
            }
            return Err(format!("Failed sending audio to local worker: {err}"));
        }

        let mut line = String::new();
        loop {
            line.clear();
            let read = worker
                .stdout
                .read_line(&mut line)
                .map_err(|err| format!("Failed reading worker output: {err}"))?;
            if read == 0 {
                if let Some(dead) = guard.take() {
                    dead.shutdown();
                }
                return Err("Whisper worker terminated unexpectedly during transcription.".to_string());
            }
            let trimmed = line.trim();
            if trimmed.is_empty() {
                continue;
            }
            match serde_json::from_str::<WorkerEvent>(trimmed) {
                Ok(WorkerEvent::Result { text, elapsed_ms }) => {
                    worker.last_used = Instant::now();
                    let device = worker.device.clone();
                    eprintln!("[Kotha Worker] Transcribed on {device} in {elapsed_ms}ms.");
                    return Ok((text, device));
                }
                Ok(WorkerEvent::Error { error }) => {
                    worker.last_used = Instant::now();
                    return Err(error);
                }
                Ok(WorkerEvent::Bye) => {
                    if let Some(dead) = guard.take() {
                        dead.shutdown();
                    }
                    return Err("Whisper worker shut down before returning result.".to_string());
                }
                _ => continue,
            }
        }
    }

    /// Transcribe a long-form meeting (up to 3+ hours) into timestamped segments,
    /// streaming progress percentages via `on_progress`.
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
        let temp_path = write_temp_f32_file(samples_16k)?;
        let result = (|| {
            let mut guard = self.inner.lock().expect("worker mutex poisoned");
            let worker = Self::ensure_worker(&mut guard, &model.path)?;

            let req =
                build_meeting_segments_request(&temp_path, &model.inference, initial_prompt);

            if let Err(err) = writeln!(worker.stdin, "{req}").and_then(|_| worker.stdin.flush()) {
                if let Some(dead) = guard.take() {
                    dead.shutdown();
                }
                return Err(format!("Failed sending meeting job to local worker: {err}"));
            }

            let mut line = String::new();
            loop {
                line.clear();
                let read = worker
                    .stdout
                    .read_line(&mut line)
                    .map_err(|err| format!("Failed reading worker output: {err}"))?;
                if read == 0 {
                    if let Some(dead) = guard.take() {
                        dead.shutdown();
                    }
                    return Err("Whisper worker terminated unexpectedly during meeting transcription.".to_string());
                }
                let trimmed = line.trim();
                if trimmed.is_empty() {
                    continue;
                }
                match serde_json::from_str::<WorkerEvent>(trimmed) {
                    Ok(WorkerEvent::Progress { percent }) => {
                        on_progress(percent.clamp(0, 100) as u8);
                    }
                    Ok(WorkerEvent::Segments {
                        segments,
                        elapsed_ms,
                    }) => {
                        worker.last_used = Instant::now();
                        let device = worker.device.clone();
                        eprintln!(
                            "[Kotha Worker] Transcribed {} meeting segments on {device} in {elapsed_ms}ms.",
                            segments.len()
                        );
                        return Ok((segments, device));
                    }
                    Ok(WorkerEvent::Error { error }) => {
                        worker.last_used = Instant::now();
                        return Err(error);
                    }
                    Ok(WorkerEvent::Bye) => {
                        if let Some(dead) = guard.take() {
                            dead.shutdown();
                        }
                        return Err("Whisper worker shut down before returning segments.".to_string());
                    }
                    _ => continue,
                }
            }
        })();

        let _ = std::fs::remove_file(&temp_path);
        result
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn encodes_f32_samples_to_base64_little_endian() {
        let samples = [0.0f32, 1.0f32, -1.0f32];
        let b64 = encode_f32_le_b64(&samples);
        let decoded = BASE64.decode(b64).unwrap();
        assert_eq!(decoded.len(), 12);
        let restored: Vec<f32> = decoded
            .chunks_exact(4)
            .map(|c| f32::from_le_bytes([c[0], c[1], c[2], c[3]]))
            .collect();
        assert_eq!(restored, samples);
    }

    #[test]
    fn fresh_manager_reports_unloaded_status() {
        let mgr = WhisperWorkerManager::new();
        let st = mgr.status();
        assert!(!st.running);
        assert!(st.device.is_none());
        assert!(!mgr.unload_if_idle(Duration::from_secs(300)));
    }

    #[test]
    fn transcribe_request_serializes_model_inference_profile() {
        let profile = ModelInferenceProfile {
            role: crate::models::ModelRole::BanglaOnly,
            engine: crate::models::ModelEngine::Whisper,
            language: Some("bn"),
            supports_timestamps: false,
            normalize_nfc: true,
            default_prompt: None,
        };
        let req = build_transcribe_request(&[0.0f32], &profile, Some("কথা"));
        assert_eq!(req["cmd"], "transcribe");
        assert_eq!(req["language"], "bn");
        assert_eq!(req["noTimestamps"], true);
        assert_eq!(req["normalizeNfc"], true);
        assert_eq!(req["initialPrompt"], "কথা");
    }
}
