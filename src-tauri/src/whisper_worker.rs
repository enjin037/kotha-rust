use crate::models::{ModelInferenceProfile, ResolvedLocalModel};
use crate::worker_runtime::{open_rolling_worker_log, WhisperProcess, WhisperProcessAdapter};
use base64::engine::general_purpose::STANDARD as BASE64;
use base64::Engine;
use serde::{Deserialize, Serialize};
use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, ChildStdout, Command, Stdio};
use std::time::{SystemTime, UNIX_EPOCH};

#[cfg(windows)]
use std::os::windows::process::CommandExt;

#[cfg(windows)]
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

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

pub struct RealWhisperProcess {
    child: Option<Child>,
    stdin: ChildStdin,
    stdout: BufReader<ChildStdout>,
    device: String,
}

impl RealWhisperProcess {
    fn kill_and_wait(&mut self) {
        if let Some(mut child) = self.child.take() {
            let _ = child.kill();
            let _ = child.wait();
        }
    }
}

impl Drop for RealWhisperProcess {
    fn drop(&mut self) {
        self.shutdown();
    }
}

pub struct RealWhisperProcessAdapter;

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

pub(crate) fn encode_i16_le_b64(samples: &[f32]) -> String {
    let mut bytes = Vec::with_capacity(samples.len() * 2);
    for &s in samples {
        let scaled = (s.clamp(-1.0, 1.0) * 32_767.0) as i16;
        bytes.extend_from_slice(&scaled.to_le_bytes());
    }
    BASE64.encode(&bytes)
}

pub(crate) fn write_temp_f32_file(samples: &[f32]) -> Result<PathBuf, String> {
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
    language_override: Option<&str>,
) -> serde_json::Value {
    let language = language_override.or(inference.language);
    serde_json::json!({
        "cmd": "transcribe",
        "audioI16B64": encode_i16_le_b64(samples_16k),
        "language": language,
        "initialPrompt": initial_prompt,
        "noTimestamps": inference.no_timestamps(),
        "normalizeNfc": inference.normalize_nfc,
        "singleSegment": true,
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
        "singleSegment": false,
    })
}

fn open_whisper_log(model_path: &Path) -> Stdio {
    // model_path lives under `<data_dir>/models/<file>.bin`; write rolling logs to `<data_dir>/logs/whisper-worker.log`.
    let Some(data_dir) = model_path.parent().and_then(|p| p.parent()) else {
        return Stdio::inherit();
    };
    open_rolling_worker_log(data_dir, "whisper-worker.log")
}

impl WhisperProcessAdapter for RealWhisperProcessAdapter {
    fn spawn(&self, model_path: &Path) -> Result<Box<dyn WhisperProcess>, String> {
        let worker_bin = find_worker_binary()?;
        let mut cmd = Command::new(&worker_bin);
        cmd.arg("--model-path")
            .arg(model_path)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(open_whisper_log(model_path));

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
                    return Ok(Box::new(RealWhisperProcess {
                        child: Some(child),
                        stdin,
                        stdout: reader,
                        device,
                    }));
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
}

impl WhisperProcess for RealWhisperProcess {
    fn device(&self) -> &str {
        &self.device
    }

    fn is_alive(&mut self) -> bool {
        self.child
            .as_mut()
            .is_some_and(|c| c.try_wait().ok().flatten().is_none())
    }

    fn shutdown(&mut self) {
        if self.child.is_some() {
            let _ = writeln!(self.stdin, r#"{{"cmd":"shutdown"}}"#);
            let _ = self.stdin.flush();
            self.kill_and_wait();
        }
    }

    fn transcribe(
        &mut self,
        model: &ResolvedLocalModel,
        samples_16k: &[f32],
        initial_prompt: Option<&str>,
        language_override: Option<&str>,
    ) -> Result<String, String> {
        let req = build_transcribe_request(
            samples_16k,
            &model.inference,
            initial_prompt,
            language_override,
        );

        if let Err(err) = writeln!(self.stdin, "{req}").and_then(|_| self.stdin.flush()) {
            self.kill_and_wait();
            return Err(format!("Failed sending audio to local worker: {err}"));
        }

        let mut line = String::new();
        loop {
            line.clear();
            let read = match self.stdout.read_line(&mut line) {
                Ok(n) => n,
                Err(err) => {
                    self.kill_and_wait();
                    return Err(format!("Failed reading worker output: {err}"));
                }
            };
            if read == 0 {
                self.kill_and_wait();
                return Err(
                    "Whisper worker terminated unexpectedly during transcription.".to_string(),
                );
            }
            let trimmed = line.trim();
            if trimmed.is_empty() {
                continue;
            }
            match serde_json::from_str::<WorkerEvent>(trimmed) {
                Ok(WorkerEvent::Result { text, elapsed_ms }) => {
                    eprintln!(
                        "[kotha Worker] Transcribed on {} in {elapsed_ms}ms.",
                        self.device
                    );
                    return Ok(text);
                }
                Ok(WorkerEvent::Error { error }) => return Err(error),
                Ok(WorkerEvent::Bye) => {
                    self.kill_and_wait();
                    return Err("Whisper worker shut down before returning result.".to_string());
                }
                _ => continue,
            }
        }
    }

    fn transcribe_meeting_segments(
        &mut self,
        model: &ResolvedLocalModel,
        samples_16k: &[f32],
        initial_prompt: Option<&str>,
        on_progress: &dyn Fn(u8),
    ) -> Result<Vec<TimedSegment>, String> {
        let temp_path = write_temp_f32_file(samples_16k)?;
        let result = (|| {
            let req =
                build_meeting_segments_request(&temp_path, &model.inference, initial_prompt);

            if let Err(err) = writeln!(self.stdin, "{req}").and_then(|_| self.stdin.flush()) {
                self.kill_and_wait();
                return Err(format!("Failed sending meeting job to local worker: {err}"));
            }

            let mut line = String::new();
            loop {
                line.clear();
                let read = match self.stdout.read_line(&mut line) {
                    Ok(n) => n,
                    Err(err) => {
                        self.kill_and_wait();
                        return Err(format!("Failed reading worker output: {err}"));
                    }
                };
                if read == 0 {
                    self.kill_and_wait();
                    return Err(
                        "Whisper worker terminated unexpectedly during meeting transcription."
                            .to_string(),
                    );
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
                        eprintln!(
                            "[kotha Worker] Transcribed {} meeting segments on {} in {elapsed_ms}ms.",
                            segments.len(),
                            self.device
                        );
                        return Ok(segments);
                    }
                    Ok(WorkerEvent::Error { error }) => return Err(error),
                    Ok(WorkerEvent::Bye) => {
                        self.kill_and_wait();
                        return Err(
                            "Whisper worker shut down before returning segments.".to_string(),
                        );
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
    fn encodes_i16_samples_to_base64_little_endian() {
        let samples = [0.0f32, 1.0f32, -1.0f32];
        let b64 = encode_i16_le_b64(&samples);
        let decoded = BASE64.decode(b64).unwrap();
        assert_eq!(decoded.len(), 6);
        let restored: Vec<i16> = decoded
            .chunks_exact(2)
            .map(|c| i16::from_le_bytes([c[0], c[1]]))
            .collect();
        assert_eq!(restored, vec![0, 32_767, -32_767]);
    }

    #[test]
    fn transcribe_request_serializes_model_inference_profile() {
        let profile = ModelInferenceProfile {
            role: crate::models::ModelRole::BanglaOnly,
            engine: crate::models::ModelEngine::Whisper,
            language: Some("bn"),
            supports_timestamps: false,
            supports_live_streaming: false,
            normalize_nfc: true,
            default_prompt: None,
        };
        let req = build_transcribe_request(&[0.0f32], &profile, Some("কথা"), None);
        assert_eq!(req["cmd"], "transcribe");
        assert!(req["audioI16B64"].as_str().is_some());
        assert_eq!(req["language"], "bn");
        assert_eq!(req["noTimestamps"], true);
        assert_eq!(req["normalizeNfc"], true);
        assert_eq!(req["initialPrompt"], "কথা");

        let overridden = build_transcribe_request(&[0.0f32], &profile, None, Some("en"));
        assert_eq!(overridden["language"], "en");
    }
}
