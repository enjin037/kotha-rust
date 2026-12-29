//! Isolated Vulkan GPU / CPU Whisper inference worker for Kotha.
//!
//! Running `whisper-rs` inside a dedicated child process allows the parent tray
//! app to release 100% of GPU VRAM on idle (terminating this process so Optimus
//! laptops such as Zephyrus G14 enter true D3cold dGPU sleep).

use base64::engine::general_purpose::STANDARD as BASE64;
use base64::Engine;
use serde::{Deserialize, Serialize};
use std::fs;
use std::io::{self, BufRead, Write};
use std::time::Instant;
use unicode_normalization::UnicodeNormalization;
use whisper_rs::{
    FullParams, SamplingStrategy, WhisperContext, WhisperContextParameters, WhisperState,
};

#[derive(Debug, Default, Deserialize)]
struct TranscribeOptions {
    #[serde(default)]
    language: Option<String>,
    #[serde(default, rename = "initialPrompt")]
    initial_prompt: Option<String>,
    #[serde(default, rename = "noTimestamps")]
    no_timestamps: bool,
    #[serde(default, rename = "normalizeNfc")]
    normalize_nfc: bool,
    #[serde(default, rename = "singleSegment")]
    single_segment: bool,
}

#[derive(Debug, Deserialize)]
#[serde(tag = "cmd", rename_all = "snake_case")]
enum WorkerCommand {
    Transcribe {
        #[serde(default, rename = "audioB64")]
        audio_b64: Option<String>,
        #[serde(default, rename = "audioI16B64")]
        audio_i16_b64: Option<String>,
        #[serde(flatten)]
        options: TranscribeOptions,
    },
    TranscribeSegments {
        #[serde(rename = "audioPath")]
        audio_path: String,
        #[serde(flatten)]
        options: TranscribeOptions,
    },
    Shutdown,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
struct SegmentOut {
    start_sec: f64,
    end_sec: f64,
    text: String,
}

#[derive(Debug, Serialize)]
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
        segments: Vec<SegmentOut>,
        #[serde(rename = "elapsedMs")]
        elapsed_ms: u64,
    },
    Error {
        error: String,
    },
    Bye,
}

fn emit(event: &WorkerEvent) {
    if let Ok(line) = serde_json::to_string(event) {
        let mut stdout = io::stdout().lock();
        let _ = writeln!(stdout, "{line}");
        let _ = stdout.flush();
    }
}

fn bytes_to_f32_le(bytes: &[u8]) -> Result<Vec<f32>, String> {
    if bytes.len() % 4 != 0 {
        return Err(format!(
            "Audio byte length ({}) is not a multiple of 4 (f32).",
            bytes.len()
        ));
    }
    let mut samples = Vec::with_capacity(bytes.len() / 4);
    for chunk in bytes.chunks_exact(4) {
        samples.push(f32::from_le_bytes([chunk[0], chunk[1], chunk[2], chunk[3]]));
    }
    Ok(samples)
}

fn decode_f32_le(audio_b64: &str) -> Result<Vec<f32>, String> {
    let bytes = BASE64
        .decode(audio_b64)
        .map_err(|err| format!("Invalid base64 audio payload: {err}"))?;
    bytes_to_f32_le(&bytes)
}

fn decode_i16_le(audio_b64: &str) -> Result<Vec<f32>, String> {
    let bytes = BASE64
        .decode(audio_b64)
        .map_err(|err| format!("Invalid base64 i16 audio payload: {err}"))?;
    if bytes.len() % 2 != 0 {
        return Err(format!(
            "Audio i16 byte length ({}) is not a multiple of 2.",
            bytes.len()
        ));
    }
    let mut samples = Vec::with_capacity(bytes.len() / 2);
    for chunk in bytes.chunks_exact(2) {
        let s = i16::from_le_bytes([chunk[0], chunk[1]]);
        samples.push((s as f32) / 32_768.0);
    }
    Ok(samples)
}

fn load_f32_file(path: &str) -> Result<Vec<f32>, String> {
    let bytes = fs::read(path).map_err(|err| format!("Failed reading audio file {path}: {err}"))?;
    bytes_to_f32_le(&bytes)
}

fn load_context(
    model_path: &str,
    cpu_only: bool,
) -> Result<(WhisperContext, String, Option<String>), String> {
    if !cpu_only {
        let mut gpu_params = WhisperContextParameters::default();
        gpu_params.use_gpu(true);
        gpu_params.flash_attn(true);
        match WhisperContext::new_with_params(model_path, gpu_params) {
            Ok(ctx) => return Ok((ctx, "vulkan".to_string(), None)),
            Err(gpu_err) => {
                let mut cpu_params = WhisperContextParameters::default();
                cpu_params.use_gpu(false);
                let ctx = WhisperContext::new_with_params(model_path, cpu_params).map_err(
                    |cpu_err| {
                        format!(
                            "Failed to load Whisper model on Vulkan ({gpu_err}) and CPU ({cpu_err})"
                        )
                    },
                )?;
                return Ok((ctx, "cpu".to_string(), Some(gpu_err.to_string())));
            }
        }
    }

    let mut cpu_params = WhisperContextParameters::default();
    cpu_params.use_gpu(false);
    let ctx = WhisperContext::new_with_params(model_path, cpu_params)
        .map_err(|err| format!("Failed to load Whisper model on CPU: {err}"))?;
    Ok((ctx, "cpu".to_string(), None))
}

fn normalize_transcript_text(text: &str, normalize_nfc: bool) -> String {
    let trimmed = text.trim();
    if normalize_nfc {
        trimmed.nfc().collect()
    } else {
        trimmed.to_string()
    }
}

/// Cap Whisper worker threads to physical cores (avoiding SMT hyperthread oversubscription).
fn compute_whisper_threads(logical_cores: usize) -> i32 {
    (logical_cores / 2).clamp(2, 6) as i32
}

fn transcribe_segments(
    state: &mut WhisperState,
    samples: &[f32],
    options: &TranscribeOptions,
    report_progress: bool,
) -> Result<Vec<SegmentOut>, String> {
    let mut params = FullParams::new(SamplingStrategy::Greedy { best_of: 1 });
    let threads = std::thread::available_parallelism()
        .map(|n| compute_whisper_threads(n.get()))
        .unwrap_or(4);
    params.set_n_threads(threads);
    // Explicitly transcribe (never translate) so code-switched Bengali + English is preserved.
    params.set_translate(false);
    params.set_language(options.language.as_deref());
    params.set_no_context(true);
    params.set_no_timestamps(options.no_timestamps);
    params.set_single_segment(options.single_segment);
    params.set_print_special(false);
    params.set_print_progress(false);
    params.set_print_realtime(false);
    params.set_print_timestamps(false);

    if let Some(prompt) = options.initial_prompt.as_deref() {
        if !prompt.trim().is_empty() {
            params.set_initial_prompt(prompt);
        }
    }

    if report_progress {
        params.set_progress_callback_safe(|percent| {
            emit(&WorkerEvent::Progress { percent });
        });
    }

    state
        .full(params, samples)
        .map_err(|err| format!("Whisper inference failed: {err}"))?;

    let num_segments = state.full_n_segments();
    let mut segments = Vec::new();
    for i in 0..num_segments {
        if let Some(seg) = state.get_segment(i) {
            if let Ok(text) = seg.to_str_lossy() {
                let normalized = normalize_transcript_text(&text, options.normalize_nfc);
                if !normalized.is_empty() {
                    segments.push(SegmentOut {
                        start_sec: (seg.start_timestamp() as f64) * 0.01,
                        end_sec: (seg.end_timestamp() as f64) * 0.01,
                        text: normalized,
                    });
                }
            }
        }
    }

    Ok(segments)
}

fn main() {
    let mut args = std::env::args().skip(1);
    let mut model_path: Option<String> = None;
    let mut cpu_only = false;

    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--model-path" => {
                model_path = args.next();
            }
            "--cpu-only" => {
                cpu_only = true;
            }
            _ => {}
        }
    }

    let Some(model_path) = model_path else {
        emit(&WorkerEvent::Error {
            error: "Missing required --model-path argument.".to_string(),
        });
        std::process::exit(1);
    };

    let t0 = Instant::now();
    let (ctx, device, fallback_reason) = match load_context(&model_path, cpu_only) {
        Ok(loaded) => loaded,
        Err(err) => {
            emit(&WorkerEvent::Error { error: err });
            std::process::exit(1);
        }
    };
    let mut state = match ctx.create_state() {
        Ok(s) => s,
        Err(err) => {
            emit(&WorkerEvent::Error {
                error: format!("Failed to create whisper state: {err}"),
            });
            std::process::exit(1);
        }
    };

    emit(&WorkerEvent::Ready {
        device,
        load_seconds: (t0.elapsed().as_secs_f64() * 100.0).round() / 100.0,
        fallback_reason,
    });

    let stdin = io::stdin();
    for line_res in stdin.lock().lines() {
        let Ok(line) = line_res else {
            break;
        };
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        let cmd: WorkerCommand = match serde_json::from_str(trimmed) {
            Ok(c) => c,
            Err(err) => {
                emit(&WorkerEvent::Error {
                    error: format!("Invalid worker command JSON: {err}"),
                });
                continue;
            }
        };

        match cmd {
            WorkerCommand::Shutdown => {
                emit(&WorkerEvent::Bye);
                break;
            }
            WorkerCommand::Transcribe {
                audio_b64,
                audio_i16_b64,
                options,
            } => {
                let t1 = Instant::now();
                let decoded = if let Some(b64) = audio_i16_b64.as_deref() {
                    decode_i16_le(b64)
                } else if let Some(b64) = audio_b64.as_deref() {
                    decode_f32_le(b64)
                } else {
                    Err("Missing audioI16B64 / audioB64 payload.".to_string())
                };
                match decoded
                    .and_then(|samples| transcribe_segments(&mut state, &samples, &options, false))
                {
                    Ok(segs) => {
                        let text = segs
                            .into_iter()
                            .map(|s| s.text)
                            .collect::<Vec<_>>()
                            .join(" ");
                        emit(&WorkerEvent::Result {
                            text,
                            elapsed_ms: t1.elapsed().as_millis() as u64,
                        });
                    }
                    Err(err) => emit(&WorkerEvent::Error { error: err }),
                }
            }
            WorkerCommand::TranscribeSegments {
                audio_path,
                options,
            } => {
                let t1 = Instant::now();
                match load_f32_file(&audio_path)
                    .and_then(|samples| transcribe_segments(&mut state, &samples, &options, true))
                {
                    Ok(segments) => emit(&WorkerEvent::Segments {
                        segments,
                        elapsed_ms: t1.elapsed().as_millis() as u64,
                    }),
                    Err(err) => emit(&WorkerEvent::Error { error: err }),
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn normalizes_decomposed_bengali_nukta_sequences_to_nfc() {
        let decomposed = "  \u{09AF}\u{09BC} \u{09A1}\u{09BC} \u{09A2}\u{09BC}  ";
        assert_eq!(normalize_transcript_text(decomposed, true), "য় ড় ঢ়");
        assert_eq!(
            normalize_transcript_text(decomposed, false),
            "\u{09AF}\u{09BC} \u{09A1}\u{09BC} \u{09A2}\u{09BC}"
        );
    }

    #[test]
    fn caps_whisper_threads_to_physical_core_range() {
        assert_eq!(compute_whisper_threads(2), 2);
        assert_eq!(compute_whisper_threads(4), 2);
        assert_eq!(compute_whisper_threads(8), 4);
        assert_eq!(compute_whisper_threads(12), 6);
        assert_eq!(compute_whisper_threads(16), 6);
        assert_eq!(compute_whisper_threads(32), 6);
    }
}
