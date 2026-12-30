use crate::models::ResolvedLocalModel;
use crate::whisper_worker::{encode_i16_le_b64, write_temp_f32_file, TimedSegment};
use crate::worker_runtime::{open_rolling_worker_log, TinyAsrProcess, TinyAsrProcessAdapter};
use serde::Deserialize;
use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, ChildStdout, Command, Stdio};

#[cfg(windows)]
use std::os::windows::process::CommandExt;

#[cfg(windows)]
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

pub const DEFAULT_TINYASR_BEAM: usize = 4;

/// Deduplicate Bengali `।.` / `। .` double full stops until upstream PR #114 merges.
pub fn dedupe_bengali_danda_dot(text: &str) -> String {
    let mut out = text.replace("। .", "।");
    while out.contains("।.") {
        out = out.replace("।.", "।");
    }
    out
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TinyAsrWorkerConfig {
    pub asr_path: PathBuf,
    pub vad_path: PathBuf,
    pub para_path: Option<PathBuf>,
    pub threads: usize,
}

impl TinyAsrWorkerConfig {
    pub fn from_model(model: &ResolvedLocalModel, threads: usize) -> Result<Self, String> {
        let Some((asr, vad, para)) = model.tinyasr_paths() else {
            return Err(format!(
                "tinyasr model '{}' is missing required silero_vad.onnx artifact.",
                model.name
            ));
        };
        Ok(Self {
            asr_path: asr.to_path_buf(),
            vad_path: vad.to_path_buf(),
            para_path: para.map(Path::to_path_buf),
            threads: threads.max(1),
        })
    }
}

/// Deterministic thread-count rule: 1 thread on Battery Saver (avoids x86_64 spin-wait drain
/// while still running 6.5x realtime in file mode); min(4, physical_cores) on AC / meetings.
pub fn compute_tinyasr_threads(logical_cores: usize, on_battery_saver: bool) -> usize {
    if on_battery_saver {
        return 1;
    }
    (logical_cores / 2).clamp(1, 4)
}

pub fn resolve_tinyasr_threads(on_battery_saver: bool) -> usize {
    let logical = std::thread::available_parallelism()
        .map(|n| n.get())
        .unwrap_or(2);
    compute_tinyasr_threads(logical, on_battery_saver)
}

#[derive(Debug, Deserialize)]
#[serde(tag = "event", rename_all = "lowercase")]
enum WorkerEvent {
    Ready {
        device: String,
        #[serde(rename = "loadSeconds")]
        load_seconds: f64,
    },
    Ack,
    Interim {
        text: String,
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

fn find_worker_binary() -> Result<PathBuf, String> {
    let exe = std::env::current_exe()
        .map_err(|err| format!("Failed to locate current executable: {err}"))?;
    let dir = exe
        .parent()
        .ok_or_else(|| "Current executable has no parent directory.".to_string())?;
    let name = if cfg!(windows) {
        "kotha-tinyasr-worker.exe"
    } else {
        "kotha-tinyasr-worker"
    };
    let candidate = dir.join(name);
    if candidate.is_file() {
        return Ok(candidate);
    }
    Err(format!(
        "Local CPU worker binary not found at {}. Run `cargo build --bins` inside src-tauri.",
        candidate.display()
    ))
}

fn open_tinyasr_log(asr_path: &Path) -> Stdio {
    let Some(data_dir) = asr_path.parent().and_then(|p| p.parent()) else {
        return Stdio::inherit();
    };
    open_rolling_worker_log(data_dir, "tinyasr-worker.log")
}

fn build_session_start_request(
    lang: &str,
    context_phrases: &[String],
    beam: usize,
    low_cpu: bool,
    normalize_nfc: bool,
) -> serde_json::Value {
    serde_json::json!({
        "cmd": "session_start",
        "lang": lang,
        "contextPhrases": context_phrases,
        "beam": beam.max(1),
        "lowCpu": low_cpu,
        "normalizeNfc": normalize_nfc,
    })
}

fn build_session_push_request(samples_16k: &[f32]) -> serde_json::Value {
    serde_json::json!({
        "cmd": "session_push",
        "pcm16B64": encode_i16_le_b64(samples_16k),
    })
}

fn build_transcribe_request(
    lang: &str,
    samples_16k: &[f32],
    context_phrases: &[String],
    beam: usize,
    normalize_nfc: bool,
) -> serde_json::Value {
    serde_json::json!({
        "cmd": "transcribe",
        "lang": lang,
        "pcm16B64": encode_i16_le_b64(samples_16k),
        "contextPhrases": context_phrases,
        "beam": beam.max(1),
        "normalizeNfc": normalize_nfc,
    })
}

fn build_transcribe_file_request(
    lang: &str,
    audio_path_f32: &Path,
    context_phrases: &[String],
    beam: usize,
    normalize_nfc: bool,
) -> serde_json::Value {
    serde_json::json!({
        "cmd": "transcribe_file",
        "lang": lang,
        "audioPathF32": audio_path_f32.display().to_string(),
        "contextPhrases": context_phrases,
        "beam": beam.max(1),
        "normalizeNfc": normalize_nfc,
    })
}

pub struct RealTinyAsrProcess {
    child: Option<Child>,
    stdin: ChildStdin,
    stdout: BufReader<ChildStdout>,
    device: String,
}

impl RealTinyAsrProcess {
    fn kill_and_wait(&mut self) {
        if let Some(mut child) = self.child.take() {
            let _ = child.kill();
            let _ = child.wait();
        }
    }

    fn send_json(&mut self, payload: &serde_json::Value) -> Result<(), String> {
        writeln!(self.stdin, "{payload}")
            .and_then(|_| self.stdin.flush())
            .map_err(|err| {
                self.kill_and_wait();
                format!("Failed sending command to TinyASR worker: {err}")
            })
    }

    fn read_event(&mut self) -> Result<WorkerEvent, String> {
        let mut line = String::new();
        loop {
            line.clear();
            let read = match self.stdout.read_line(&mut line) {
                Ok(n) => n,
                Err(err) => {
                    self.kill_and_wait();
                    return Err(format!("Failed reading TinyASR worker output: {err}"));
                }
            };
            if read == 0 {
                self.kill_and_wait();
                return Err("TinyASR worker terminated unexpectedly.".to_string());
            }
            let trimmed = line.trim();
            if trimmed.is_empty() {
                continue;
            }
            if let Ok(event) = serde_json::from_str::<WorkerEvent>(trimmed) {
                return Ok(event);
            }
        }
    }
}

impl Drop for RealTinyAsrProcess {
    fn drop(&mut self) {
        self.shutdown();
    }
}

pub struct RealTinyAsrProcessAdapter;

impl TinyAsrProcessAdapter for RealTinyAsrProcessAdapter {
    fn spawn(&self, config: &TinyAsrWorkerConfig) -> Result<Box<dyn TinyAsrProcess>, String> {
        let worker_bin = find_worker_binary()?;
        let mut cmd = Command::new(&worker_bin);
        cmd.arg("--model")
            .arg(&config.asr_path)
            .arg("--vad")
            .arg(&config.vad_path)
            .arg("--threads")
            .arg(config.threads.max(1).to_string())
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(open_tinyasr_log(&config.asr_path));

        if let Some(ref para) = config.para_path {
            cmd.arg("--para").arg(para);
        }

        #[cfg(windows)]
        cmd.creation_flags(CREATE_NO_WINDOW);

        let mut child = cmd
            .spawn()
            .map_err(|err| format!("Failed to spawn {}: {err}", worker_bin.display()))?;
        let stdin = child
            .stdin
            .take()
            .ok_or_else(|| "Failed to open TinyASR worker stdin pipe.".to_string())?;
        let stdout = child
            .stdout
            .take()
            .ok_or_else(|| "Failed to open TinyASR worker stdout pipe.".to_string())?;
        let mut reader = BufReader::new(stdout);

        let mut line = String::new();
        loop {
            line.clear();
            let read = reader
                .read_line(&mut line)
                .map_err(|err| format!("Failed reading TinyASR handshake: {err}"))?;
            if read == 0 {
                let _ = child.kill();
                let _ = child.wait();
                return Err("TinyASR worker exited before becoming ready.".to_string());
            }
            let trimmed = line.trim();
            if trimmed.is_empty() {
                continue;
            }
            match serde_json::from_str::<WorkerEvent>(trimmed) {
                Ok(WorkerEvent::Ready {
                    device,
                    load_seconds,
                }) => {
                    eprintln!(
                        "[kotha TinyASR Worker] Ready on {device} ({}T) in {load_seconds:.2}s ({}).",
                        config.threads,
                        config.asr_path.display()
                    );
                    return Ok(Box::new(RealTinyAsrProcess {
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

impl TinyAsrProcess for RealTinyAsrProcess {
    fn device(&self) -> &str {
        &self.device
    }

    fn is_alive(&mut self) -> bool {
        self.child
            .as_mut()
            .is_some_and(|c| c.try_wait().ok().flatten().is_none())
    }

    fn session_start(
        &mut self,
        lang: &str,
        context_phrases: &[String],
        beam: usize,
        low_cpu: bool,
        normalize_nfc: bool,
    ) -> Result<(), String> {
        let req = build_session_start_request(lang, context_phrases, beam, low_cpu, normalize_nfc);
        self.send_json(&req)?;
        match self.read_event()? {
            WorkerEvent::Ack => Ok(()),
            WorkerEvent::Error { error } => Err(error),
            WorkerEvent::Bye => {
                self.kill_and_wait();
                Err("TinyASR worker shut down during session_start.".to_string())
            }
            _ => Ok(()),
        }
    }

    fn session_push(
        &mut self,
        samples_16k: &[f32],
        on_interim: &dyn Fn(String),
    ) -> Result<(), String> {
        if samples_16k.is_empty() {
            return Ok(());
        }
        let req = build_session_push_request(samples_16k);
        self.send_json(&req)?;
        loop {
            match self.read_event()? {
                WorkerEvent::Interim { text } => on_interim(text),
                WorkerEvent::Ack => return Ok(()),
                WorkerEvent::Error { error } => return Err(error),
                WorkerEvent::Bye => {
                    self.kill_and_wait();
                    return Err("TinyASR worker shut down during session_push.".to_string());
                }
                _ => continue,
            }
        }
    }

    fn session_finish(&mut self) -> Result<String, String> {
        let req = serde_json::json!({ "cmd": "session_finish" });
        self.send_json(&req)?;
        loop {
            match self.read_event()? {
                WorkerEvent::Result { text, elapsed_ms } => {
                    eprintln!(
                        "[kotha TinyASR Worker] Live session finished in {elapsed_ms}ms."
                    );
                    return Ok(text);
                }
                WorkerEvent::Error { error } => return Err(error),
                WorkerEvent::Bye => {
                    self.kill_and_wait();
                    return Err("TinyASR worker shut down during session_finish.".to_string());
                }
                _ => continue,
            }
        }
    }

    fn session_cancel(&mut self) {
        let req = serde_json::json!({ "cmd": "session_cancel" });
        if self.send_json(&req).is_ok() {
            let _ = self.read_event();
        }
    }

    fn transcribe(
        &mut self,
        model: &ResolvedLocalModel,
        samples_16k: &[f32],
        context_phrases: &[String],
        beam: usize,
    ) -> Result<String, String> {
        let lang = model.inference.language.unwrap_or("bn");
        let req = build_transcribe_request(
            lang,
            samples_16k,
            context_phrases,
            beam,
            model.inference.normalize_nfc,
        );
        self.send_json(&req)?;
        loop {
            match self.read_event()? {
                WorkerEvent::Result { text, elapsed_ms } => {
                    eprintln!(
                        "[kotha TinyASR Worker] Transcribed on {} in {elapsed_ms}ms.",
                        self.device
                    );
                    return Ok(text);
                }
                WorkerEvent::Error { error } => return Err(error),
                WorkerEvent::Bye => {
                    self.kill_and_wait();
                    return Err("TinyASR worker shut down before returning result.".to_string());
                }
                _ => continue,
            }
        }
    }

    fn transcribe_meeting_segments(
        &mut self,
        model: &ResolvedLocalModel,
        samples_16k: &[f32],
        context_phrases: &[String],
        beam: usize,
        on_progress: &dyn Fn(u8),
    ) -> Result<Vec<TimedSegment>, String> {
        let temp_path = write_temp_f32_file(samples_16k)?;
        let result = (|| {
            let lang = model.inference.language.unwrap_or("bn");
            let req = build_transcribe_file_request(
                lang,
                &temp_path,
                context_phrases,
                beam,
                model.inference.normalize_nfc,
            );
            self.send_json(&req)?;
            loop {
                match self.read_event()? {
                    WorkerEvent::Progress { percent } => {
                        on_progress(percent.clamp(0, 100) as u8);
                    }
                    WorkerEvent::Segments {
                        segments,
                        elapsed_ms,
                    } => {
                        eprintln!(
                            "[kotha TinyASR Worker] Transcribed {} meeting segments on {} in {elapsed_ms}ms.",
                            segments.len(),
                            self.device
                        );
                        return Ok(segments);
                    }
                    WorkerEvent::Error { error } => return Err(error),
                    WorkerEvent::Bye => {
                        self.kill_and_wait();
                        return Err(
                            "TinyASR worker shut down before returning segments.".to_string(),
                        );
                    }
                    _ => continue,
                }
            }
        })();

        let _ = std::fs::remove_file(&temp_path);
        result
    }

    fn shutdown(&mut self) {
        if self.child.is_some() {
            let _ = writeln!(self.stdin, r#"{{"cmd":"shutdown"}}"#);
            let _ = self.stdin.flush();
            self.kill_and_wait();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn computes_tinyasr_threads_for_battery_saver_and_ac() {
        assert_eq!(compute_tinyasr_threads(16, true), 1);
        assert_eq!(compute_tinyasr_threads(4, true), 1);
        assert_eq!(compute_tinyasr_threads(1, false), 1);
        assert_eq!(compute_tinyasr_threads(2, false), 1);
        assert_eq!(compute_tinyasr_threads(4, false), 2);
        assert_eq!(compute_tinyasr_threads(8, false), 4);
        assert_eq!(compute_tinyasr_threads(16, false), 4);
    }

    #[test]
    fn serializes_tinyasr_ndjson_requests_cleanly() {
        let start = build_session_start_request(
            "bn",
            &["React".to_string(), "JSX".to_string()],
            4,
            true,
            true,
        );
        assert_eq!(start["cmd"], "session_start");
        assert_eq!(start["lang"], "bn");
        assert_eq!(start["lowCpu"], true);
        assert_eq!(start["beam"], 4);
        assert_eq!(start["normalizeNfc"], true);
        assert_eq!(start["contextPhrases"][1], "JSX");

        let push = build_session_push_request(&[0.0, 0.5]);
        assert_eq!(push["cmd"], "session_push");
        assert!(push["pcm16B64"].as_str().is_some());

        let file_req = build_transcribe_file_request(
            "bn",
            Path::new("meeting.f32"),
            &[],
            4,
            true,
        );
        assert_eq!(file_req["cmd"], "transcribe_file");
        assert_eq!(file_req["audioPathF32"], "meeting.f32");
    }
}
