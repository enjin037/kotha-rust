use crate::audio_decode;
use crate::diarization;
use crate::dictation_policy;
use crate::gemini_unary::{extract_interaction_text, DEFAULT_UNARY_MODEL};
use crate::models;
use crate::secrets;
use crate::settings;
use crate::llama_worker::LlamaWorkerManager;
use crate::whisper_worker::{TimedSegment, WhisperWorkerManager};
use chrono::Local;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::BTreeSet;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};
use tauri::{AppHandle, Emitter, Manager};

pub const EVENT_MEETING_PROGRESS: &str = "meeting-progress";

const INTERACTIONS_URL: &str = "https://generativelanguage.googleapis.com/v1beta/interactions";
const FILES_UPLOAD_URL: &str = "https://generativelanguage.googleapis.com/upload/v1beta/files";
const FILES_BASE_URL: &str = "https://generativelanguage.googleapis.com/v1beta";
const DEFAULT_POLISH_MODEL: &str = "gemini-helium";

const POLISH_PROMPT: &str = "\
You are cleaning up an automated Bengali + English meeting transcript. \
Fix Bengali/Banglish speech recognition errors into natural Mixed-Script Output \
(Bengali words in বাংলা script, English/technical terms in English). \
STRICT RULES: Keep every timestamp (e.g. **[00:12:34] SPEAKER_00:**) and speaker label verbatim. \
Do NOT summarize, omit, or merge speaker turns. Return ONLY the cleaned Markdown lines.";

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MeetingJobRequest {
    pub audio_path: String,
    pub cloud: bool,
    pub diarize: bool,
    pub polish: bool,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MeetingProgressEvent {
    pub stage: String,
    pub detail: String,
    pub percent: Option<u8>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MeetingJobResult {
    pub output_path: String,
    pub polished_path: Option<String>,
    pub markdown_preview: String,
    pub elapsed_sec: u64,
    pub speaker_count: usize,
    pub segment_count: usize,
    pub mode: String,
}

#[derive(Debug, Clone, PartialEq)]
pub struct SpeakerTurn {
    pub speaker: String,
    pub start_sec: f64,
    pub end_sec: f64,
    pub texts: Vec<String>,
}

pub fn resolve_meeting_output_paths(
    audio_path: &Path,
    output_dir: Option<&str>,
) -> (PathBuf, PathBuf) {
    let stem = audio_path
        .file_stem()
        .and_then(|s| s.to_str())
        .filter(|s| !s.trim().is_empty())
        .unwrap_or("meeting");
    let target_dir = output_dir
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(PathBuf::from)
        .unwrap_or_else(|| {
            audio_path
                .parent()
                .filter(|p| !p.as_os_str().is_empty())
                .unwrap_or_else(|| Path::new("."))
                .to_path_buf()
        });
    (
        target_dir.join(format!("{stem}.md")),
        target_dir.join(format!("{stem}.polished.md")),
    )
}

pub fn format_timestamp(seconds: f64) -> String {
    let clamped = if seconds.is_finite() && seconds > 0.0 {
        seconds
    } else {
        0.0
    };
    let total_sec = clamped.round() as u64;
    let hours = total_sec / 3600;
    let minutes = (total_sec % 3600) / 60;
    let secs = total_sec % 60;
    format!("{hours:02}:{minutes:02}:{secs:02}")
}

/// Merge consecutive segments into readable timestamped turns (matching reference transcribe.py).
pub fn group_speaker_turns(segments: &[TimedSegment], diarized: bool) -> Vec<SpeakerTurn> {
    const MAX_PARAGRAPH_SECONDS: f64 = 45.0;
    const PAUSE_BREAK_SECONDS: f64 = 2.0;

    let mut turns: Vec<SpeakerTurn> = Vec::new();
    for seg in segments {
        let text = seg.text.trim();
        if text.is_empty() {
            continue;
        }
        let speaker = seg
            .speaker
            .as_deref()
            .filter(|s| !s.trim().is_empty())
            .unwrap_or("SPEAKER")
            .to_string();

        if let Some(prev) = turns.last_mut() {
            let should_merge = if diarized {
                prev.speaker == speaker
            } else {
                let gap = (seg.start_sec - prev.end_sec).max(0.0);
                let span = (seg.end_sec - prev.start_sec).max(0.0);
                gap < PAUSE_BREAK_SECONDS && span <= MAX_PARAGRAPH_SECONDS
            };

            if should_merge {
                prev.texts.push(text.to_string());
                if seg.end_sec > prev.end_sec {
                    prev.end_sec = seg.end_sec;
                }
                continue;
            }
        }

        turns.push(SpeakerTurn {
            speaker,
            start_sec: seg.start_sec,
            end_sec: seg.end_sec,
            texts: vec![text.to_string()],
        });
    }
    turns
}

pub fn render_local_markdown(
    audio_path: &Path,
    segments: &[TimedSegment],
    model_label: &str,
    diarized: bool,
    elapsed_sec: f64,
) -> (String, usize) {
    let turns = group_speaker_turns(segments, diarized);
    let speakers: BTreeSet<&str> = if diarized {
        turns.iter().map(|t| t.speaker.as_str()).collect()
    } else {
        BTreeSet::new()
    };
    let duration_sec = segments
        .iter()
        .map(|s| s.end_sec)
        .fold(0.0f64, f64::max);

    let stem = audio_path
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("meeting");
    let filename = audio_path
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or("audio");
    let now = Local::now().format("%Y-%m-%d %H:%M");
    let diarization_label = if diarized {
        format!("Enabled ({} speakers)", speakers.len())
    } else {
        "Disabled".to_string()
    };

    let mut lines = vec![
        format!("# Meeting Transcript: {stem}"),
        String::new(),
        format!("- **Source file:** `{filename}`"),
        format!("- **Transcribed:** {now}"),
        format!("- **Audio duration:** {}", format_timestamp(duration_sec)),
        format!("- **Model:** `{model_label}`"),
        format!("- **Diarization:** {diarization_label}"),
        format!("- **Processing time:** {}", format_timestamp(elapsed_sec)),
        String::new(),
        "---".to_string(),
        String::new(),
    ];

    for turn in &turns {
        let ts = format_timestamp(turn.start_sec);
        let body = turn.texts.join(" ");
        if diarized {
            lines.push(format!("**[{ts}] {}:** {body}", turn.speaker));
        } else {
            lines.push(format!("**[{ts}]** {body}"));
        }
        lines.push(String::new());
    }

    (lines.join("\n"), speakers.len())
}

pub fn render_cloud_markdown(
    audio_path: &Path,
    transcript_text: &str,
    model_name: &str,
    elapsed_sec: f64,
) -> String {
    let stem = audio_path
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("meeting");
    let filename = audio_path
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or("audio");
    let now = Local::now().format("%Y-%m-%d %H:%M");

    [
        format!("# Meeting Transcript: {stem}"),
        String::new(),
        format!("- **Source file:** `{filename}`"),
        format!("- **Transcribed:** {now}"),
        format!("- **Model:** `gemini / {model_name}`"),
        "- **Mode:** Cloud Meeting Mode (auto-deleted uploaded file)".to_string(),
        format!("- **Processing time:** {}", format_timestamp(elapsed_sec)),
        String::new(),
        "---".to_string(),
        String::new(),
        transcript_text.trim().to_string(),
        String::new(),
    ]
    .join("\n")
}

pub fn split_markdown_chunks(body: &str, max_chunk_chars: usize) -> Vec<String> {
    let blocks: Vec<&str> = body
        .split("\n\n")
        .map(str::trim)
        .filter(|b| !b.is_empty())
        .collect();
    let mut chunks = Vec::new();
    let mut current: Vec<&str> = Vec::new();
    let mut current_len: usize = 0;

    for block in blocks {
        let added = block.len() + if current.is_empty() { 0 } else { 2 };
        if !current.is_empty() && current_len + added > max_chunk_chars {
            chunks.push(current.join("\n\n"));
            current = vec![block];
            current_len = block.len();
        } else {
            current.push(block);
            current_len += added;
        }
    }
    if !current.is_empty() {
        chunks.push(current.join("\n\n"));
    }
    chunks
}

fn strip_markdown_fence(text: &str) -> String {
    let trimmed = text.trim();
    if let Some(rest) = trimmed.strip_prefix("```") {
        if let Some(newline_idx) = rest.find('\n') {
            let body = &rest[newline_idx + 1..];
            if let Some(stripped) = body.strip_suffix("```") {
                return stripped.trim().to_string();
            }
        }
    }
    trimmed.to_string()
}

fn mime_type_for_path(path: &Path) -> &'static str {
    match path
        .extension()
        .and_then(|e| e.to_str())
        .map(str::to_ascii_lowercase)
        .as_deref()
    {
        Some("m4a") | Some("mp4") => "audio/mp4",
        Some("mp3") => "audio/mpeg",
        Some("wav") => "audio/wav",
        Some("flac") => "audio/flac",
        Some("ogg") => "audio/ogg",
        Some("aac") => "audio/aac",
        Some("webm") => "audio/webm",
        _ => "application/octet-stream",
    }
}

fn emit_progress(app: &AppHandle, stage: &str, detail: impl Into<String>, percent: Option<u8>) {
    let _ = app.emit(
        EVENT_MEETING_PROGRESS,
        MeetingProgressEvent {
            stage: stage.to_string(),
            detail: detail.into(),
            percent,
        },
    );
}

async fn delete_uploaded_file_best_effort(client: &reqwest::Client, api_key: &str, file_name: &str) {
    let url = format!("{FILES_BASE_URL}/{file_name}");
    match client
        .delete(&url)
        .header("x-goog-api-key", api_key)
        .send()
        .await
    {
        Ok(resp) if resp.status().is_success() => {
            eprintln!("[Kotha Cloud Meeting] Deleted uploaded file {file_name}.");
        }
        Ok(resp) => {
            eprintln!(
                "[Kotha Cloud Meeting] Warning: delete {file_name} returned HTTP {}.",
                resp.status()
            );
        }
        Err(err) => {
            eprintln!("[Kotha Cloud Meeting] Warning: delete {file_name} failed: {err}");
        }
    }
}

async fn transcribe_meeting_cloud(
    app: &AppHandle,
    audio_path: &Path,
    api_key: &str,
    custom_vocabulary: &[String],
    diarize: bool,
) -> Result<String, String> {
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(300))
        .build()
        .map_err(|err| format!("Failed creating HTTP client: {err}"))?;

    emit_progress(
        app,
        "uploading",
        "uploading audio to gemini files api (will be auto-deleted after transcription)…",
        Some(10),
    );

    let file_bytes = fs::read(audio_path)
        .map_err(|err| format!("Failed reading {}: {err}", audio_path.display()))?;
    let mime = mime_type_for_path(audio_path);

    let upload_resp = client
        .post(FILES_UPLOAD_URL)
        .query(&[("uploadType", "media")])
        .header("x-goog-api-key", api_key)
        .header("X-Goog-Upload-Protocol", "raw")
        .header("Content-Type", mime)
        .body(file_bytes)
        .send()
        .await
        .map_err(|err| format!("Gemini Files API upload failed: {err}"))?;

    let upload_status = upload_resp.status();
    let upload_text = upload_resp
        .text()
        .await
        .map_err(|err| format!("Failed reading upload response: {err}"))?;
    if !upload_status.is_success() {
        return Err(format!("Files API upload HTTP {upload_status}: {upload_text}"));
    }

    let upload_json: Value = serde_json::from_str(&upload_text)
        .map_err(|err| format!("Invalid Files API JSON: {err}"))?;
    let file_obj = upload_json.get("file").unwrap_or(&upload_json);
    let file_name = file_obj
        .get("name")
        .and_then(|v| v.as_str())
        .map(str::to_string);

    // Run transcription and ALWAYS delete the uploaded file afterward (try/finally guarantee).
    let outcome = async {
        let file_uri = file_obj
            .get("uri")
            .and_then(|v| v.as_str())
            .ok_or_else(|| "Files API response missing file.uri.".to_string())?
            .to_string();

        emit_progress(
            app,
            "transcribing",
            "starting background transcription on gemini-transcribe-1…",
            Some(25),
        );

        let transcription_cfg = if diarize {
            // Verbatim mode is required for speaker diarization (and does not accept custom_vocabulary).
            json!({
                "mode": {
                    "type": "verbatim",
                    "diarization_mode": "speaker"
                }
            })
        } else {
            let mut cfg = json!({ "mode": "smart" });
            if !custom_vocabulary.is_empty() {
                let capped: Vec<&String> = custom_vocabulary.iter().take(1000).collect();
                cfg["custom_vocabulary"] = json!(capped);
            }
            cfg
        };

        let create_payload = json!({
            "model": DEFAULT_UNARY_MODEL,
            "input": [{
                "type": "audio",
                "uri": file_uri,
                "mime_type": mime
            }],
            "generation_config": {
                "transcription_config": transcription_cfg
            },
            "background": true,
            "store": true
        });

        let create_resp = client
            .post(INTERACTIONS_URL)
            .header("x-goog-api-key", api_key)
            .json(&create_payload)
            .send()
            .await
            .map_err(|err| format!("Create background interaction failed: {err}"))?;
        let create_status = create_resp.status();
        let create_text = create_resp
            .text()
            .await
            .map_err(|err| format!("Failed reading interaction response: {err}"))?;
        if !create_status.is_success() {
            return Err(format!(
                "Cloud transcription HTTP {create_status}: {create_text}"
            ));
        }

        let mut interaction: Value = serde_json::from_str(&create_text)
            .map_err(|err| format!("Invalid interaction JSON: {err}"))?;
        let interaction_id = interaction
            .get("id")
            .and_then(|v| v.as_str())
            .ok_or_else(|| "Interaction response missing id.".to_string())?
            .to_string();

        let started = Instant::now();
        let max_wait = Duration::from_secs(3600);
        let mut poll_count: u32 = 0;

        loop {
            let status = interaction
                .get("status")
                .and_then(|v| v.as_str())
                .unwrap_or("");
            if status == "completed" {
                return Ok(extract_interaction_text(&interaction));
            }
            if status == "failed" || status == "cancelled" {
                return Err(format!(
                    "Cloud transcription {status}: {}",
                    interaction
                        .get("errors")
                        .map(|v| v.to_string())
                        .unwrap_or(interaction_id)
                ));
            }
            if started.elapsed() >= max_wait {
                return Err("Cloud transcription timed out after 60 minutes.".to_string());
            }

            poll_count += 1;
            let pct = (30 + (poll_count * 2).min(60)) as u8;
            emit_progress(
                app,
                "transcribing",
                format!("transcribing in gemini cloud (status: {status}, poll #{poll_count})…"),
                Some(pct),
            );

            tokio::time::sleep(Duration::from_secs(5)).await;

            let poll_url = format!("{INTERACTIONS_URL}/{interaction_id}");
            let mut consecutive_poll_errors = 0u32;
            loop {
                match client
                    .get(&poll_url)
                    .header("x-goog-api-key", api_key)
                    .send()
                    .await
                {
                    Ok(poll_resp) if poll_resp.status().is_success() => {
                        let poll_text = poll_resp
                            .text()
                            .await
                            .map_err(|err| format!("Failed reading poll response: {err}"))?;
                        interaction = serde_json::from_str(&poll_text)
                            .map_err(|err| format!("Invalid poll JSON: {err}"))?;
                        break;
                    }
                    Ok(poll_resp) => {
                        consecutive_poll_errors += 1;
                        let st = poll_resp.status();
                        if consecutive_poll_errors >= 5 || !st.is_server_error() {
                            let body = poll_resp.text().await.unwrap_or_default();
                            return Err(format!("Cloud poll HTTP {st}: {body}"));
                        }
                        tokio::time::sleep(Duration::from_secs(5)).await;
                    }
                    Err(err) => {
                        consecutive_poll_errors += 1;
                        if consecutive_poll_errors >= 5 {
                            return Err(format!("Polling interaction failed after retries: {err}"));
                        }
                        tokio::time::sleep(Duration::from_secs(5)).await;
                    }
                }
            }
        }
    }
    .await;

    if let Some(name) = file_name {
        emit_progress(
            app,
            "cleanup",
            "deleting uploaded audio file from gemini files api…",
            Some(95),
        );
        delete_uploaded_file_best_effort(&client, api_key, &name).await;
    }

    outcome
}

async fn polish_markdown_with_gemini(
    app: &AppHandle,
    markdown_text: &str,
    api_key: &str,
) -> Result<String, String> {
    let separator = "\n---\n";
    let (prefix, body) = if let Some((head, rest)) = markdown_text.split_once(separator) {
        (format!("{head}{separator}\n"), rest)
    } else {
        (String::new(), markdown_text)
    };

    let chunks = split_markdown_chunks(body, 8000);
    if chunks.is_empty() {
        return Ok(markdown_text.to_string());
    }

    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(60))
        .build()
        .map_err(|err| format!("Failed building polish client: {err}"))?;

    let total = chunks.len();
    let mut polished = Vec::with_capacity(total);
    let mut succeeded_chunks: usize = 0;

    for (idx, chunk) in chunks.iter().enumerate() {
        let pct = (((idx + 1) * 100) / total) as u8;
        emit_progress(
            app,
            "polishing",
            format!("polishing transcript chunk {}/{total} ({DEFAULT_POLISH_MODEL})…", idx + 1),
            Some(pct),
        );

        let payload = json!({
            "model": DEFAULT_POLISH_MODEL,
            "input": format!("{POLISH_PROMPT}\n\n{chunk}"),
            "store": false
        });

        let cleaned = match client
            .post(INTERACTIONS_URL)
            .header("x-goog-api-key", api_key)
            .json(&payload)
            .send()
            .await
        {
            Ok(resp) if resp.status().is_success() => {
                if let Ok(text) = resp.text().await {
                    if let Ok(val) = serde_json::from_str::<Value>(&text) {
                        let out = strip_markdown_fence(&extract_interaction_text(&val));
                        if out.is_empty() {
                            chunk.clone()
                        } else {
                            succeeded_chunks += 1;
                            out
                        }
                    } else {
                        chunk.clone()
                    }
                } else {
                    chunk.clone()
                }
            }
            _ => chunk.clone(),
        };

        polished.push(cleaned);
    }

    if succeeded_chunks == 0 {
        return Err("Transcript polish failed on every chunk (gemini-helium unreachable or returned an error). Raw .md transcript was still saved.".to_string());
    }

    Ok(format!("{prefix}{}\n", polished.join("\n\n")))
}

pub async fn run_meeting_job(
    app: AppHandle,
    req: MeetingJobRequest,
) -> Result<MeetingJobResult, String> {
    let started = Instant::now();
    let audio_path = PathBuf::from(&req.audio_path);
    if !audio_path.is_file() {
        return Err(format!("Audio file not found: {}", audio_path.display()));
    }

    let config_dir = app
        .path()
        .app_config_dir()
        .map_err(|err| format!("Failed resolving config dir: {err}"))?;
    let data_dir = app
        .path()
        .app_data_dir()
        .map_err(|err| format!("Failed resolving data dir: {err}"))?;
    let app_settings = settings::load_settings(&config_dir)?;
    let merged_vocabulary = dictation_policy::merge_vocabulary(
        &app_settings.custom_vocabulary,
        &app_settings.active_vocab_packs,
    );

    if let Some(dir) = app_settings.meeting_output_dir.as_deref() {
        fs::create_dir_all(dir)
            .map_err(|err| format!("failed to prepare meeting output folder '{dir}': {err}"))?;
    }
    let (out_path, polished_out_path) =
        resolve_meeting_output_paths(&audio_path, app_settings.meeting_output_dir.as_deref());
    let (markdown, speaker_count, segment_count, mode_label) = if req.cloud {
        let api_key = secrets::get_gemini_api_key()?.ok_or_else(|| {
            "Cloud Meeting Mode requires a Gemini API key. Save one in Settings first.".to_string()
        })?;
        let text = transcribe_meeting_cloud(
            &app,
            &audio_path,
            &api_key,
            &merged_vocabulary,
            req.diarize,
        )
        .await?;
        let md = render_cloud_markdown(
            &audio_path,
            &text,
            DEFAULT_UNARY_MODEL,
            started.elapsed().as_secs_f64(),
        );
        (md, 0, 1, format!("cloud ({DEFAULT_UNARY_MODEL})"))
    } else {
        let local_model =
            models::resolve_meeting_model(&data_dir, &app_settings.local_model_id)?;

        emit_progress(
            &app,
            "decoding",
            format!(
                "decoding {} to 16 khz mono audio…",
                audio_path
                    .file_name()
                    .and_then(|n| n.to_str())
                    .unwrap_or("audio")
                    .to_lowercase()
            ),
            Some(5),
        );
        let decode_path = audio_path.clone();
        let samples_16k = tauri::async_runtime::spawn_blocking(move || {
            audio_decode::decode_audio_file_to_16k_mono(&decode_path)
        })
        .await
        .map_err(|err| format!("audio decode task failed: {err}"))??;

        let duration_str = format_timestamp((samples_16k.len() as f64) / 16_000.0);
        emit_progress(
            &app,
            "transcribing",
            format!("transcribing {duration_str} locally on vulkan gpu…"),
            Some(10),
        );

        // Mutual exclusion on 6 GB VRAM: unload llama-server before local Whisper meeting transcription.
        app.state::<LlamaWorkerManager>().unload();
        let worker_mgr = app.state::<WhisperWorkerManager>().inner().clone();
        let samples_for_whisper = samples_16k.clone();
        let prompt = local_model.build_initial_prompt(&merged_vocabulary);
        let app_for_progress = app.clone();
        let (mut segments, device) = tauri::async_runtime::spawn_blocking(move || {
            worker_mgr.transcribe_meeting_segments(
                &local_model,
                &samples_for_whisper,
                prompt.as_deref(),
                move |pct| {
                    emit_progress(
                        &app_for_progress,
                        "transcribing",
                        format!("transcribing locally ({pct}%)…"),
                        Some(pct),
                    );
                },
            )
        })
        .await
        .map_err(|err| format!("whisper meeting task failed: {err}"))??;

        let mut diarized_ok = false;
        if req.diarize {
            let status = diarization::diarization_status(&data_dir);
            if status.installed {
                emit_progress(
                    &app,
                    "diarizing",
                    "identifying speakers with sherpa-onnx (pyannote-3.0 + 3d-speaker)…",
                    Some(0),
                );
                let data_dir_clone = data_dir.clone();
                let app_for_diar = app.clone();
                let spans = tauri::async_runtime::spawn_blocking(move || {
                    diarization::run_diarization(
                        &data_dir_clone,
                        &samples_16k,
                        None,
                        move |pct| {
                            emit_progress(
                                &app_for_diar,
                                "diarizing",
                                format!("diarizing speakers ({pct}%)…"),
                                Some(pct),
                            );
                        },
                    )
                })
                .await
                .map_err(|err| format!("diarization task failed: {err}"))??;

                diarization::assign_speakers_to_segments(&mut segments, &spans);
                diarized_ok = true;
            } else {
                emit_progress(
                    &app,
                    "diarizing",
                    "diarization onnx models not installed — saving timestamped paragraphs.",
                    None,
                );
            }
        }

        let seg_count = segments.len();
        let model_label = format!("whisper-rs ({device}) / {}", app_settings.local_model_id);
        let (md, speakers) = render_local_markdown(
            &audio_path,
            &segments,
            &model_label,
            diarized_ok,
            started.elapsed().as_secs_f64(),
        );
        (md, speakers, seg_count, format!("local ({})", device.to_lowercase()))
    };

    fs::write(&out_path, &markdown)
        .map_err(|err| format!("Failed writing transcript {}: {err}", out_path.display()))?;

    let mut polished_path: Option<String> = None;
    let mut final_preview = markdown.clone();

    if req.polish {
        if let Some(api_key) = secrets::get_gemini_api_key()? {
            let polished = polish_markdown_with_gemini(&app, &markdown, &api_key).await?;
            fs::write(&polished_out_path, &polished)
                .map_err(|err| format!("Failed writing polished transcript: {err}"))?;
            polished_path = Some(polished_out_path.display().to_string());
            final_preview = polished;
        }
    }

    emit_progress(&app, "done", "transcript saved!", Some(100));

    Ok(MeetingJobResult {
        output_path: out_path.display().to_string(),
        polished_path,
        markdown_preview: final_preview,
        elapsed_sec: started.elapsed().as_secs(),
        speaker_count,
        segment_count,
        mode: mode_label,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn formats_hms_timestamps_accurately() {
        assert_eq!(format_timestamp(0.0), "00:00:00");
        assert_eq!(format_timestamp(65.4), "00:01:05");
        assert_eq!(format_timestamp(3661.0), "01:01:01");
        assert_eq!(format_timestamp(10_800.0), "03:00:00");
    }

    #[test]
    fn groups_consecutive_same_speaker_turns_and_renders_markdown() {
        let segs = vec![
            TimedSegment {
                start_sec: 0.0,
                end_sec: 2.0,
                text: "আসসালামু আলাইকুম।".to_string(),
                speaker: Some("SPEAKER_00".to_string()),
            },
            TimedSegment {
                start_sec: 2.1,
                end_sec: 4.5,
                text: "আজকের sprint review শুরু করি।".to_string(),
                speaker: Some("SPEAKER_00".to_string()),
            },
            TimedSegment {
                start_sec: 5.0,
                end_sec: 7.0,
                text: "Sounds good!".to_string(),
                speaker: Some("SPEAKER_01".to_string()),
            },
        ];

        let turns = group_speaker_turns(&segs, true);
        assert_eq!(turns.len(), 2);
        assert_eq!(turns[0].speaker, "SPEAKER_00");
        assert_eq!(turns[0].texts.len(), 2);
        assert_eq!(turns[1].speaker, "SPEAKER_01");

        let (md, speakers) = render_local_markdown(
            Path::new("weekly_sync.m4a"),
            &segs,
            "whisper-rs (vulkan) / large-v3-turbo-q5_0",
            true,
            12.0,
        );
        assert_eq!(speakers, 2);
        assert!(md.contains("# Meeting Transcript: weekly_sync"));
        assert!(md.contains("**[00:00:00] SPEAKER_00:** আসসালামু আলাইকুম। আজকের sprint review শুরু করি।"));
        assert!(md.contains("**[00:00:05] SPEAKER_01:** Sounds good!"));
    }

    #[test]
    fn splits_markdown_chunks_without_breaking_speaker_turns() {
        let body = "Turn 1 text\n\nTurn 2 text\n\nTurn 3 text";
        let chunks = split_markdown_chunks(body, 25);
        assert_eq!(chunks.len(), 2);
        assert_eq!(chunks[0], "Turn 1 text\n\nTurn 2 text");
        assert_eq!(chunks[1], "Turn 3 text");
    }

    #[test]
    fn resolves_meeting_output_paths_beside_audio_when_output_dir_unset_or_blank() {
        let audio = Path::new("C:\\recordings\\standup.m4a");
        let (raw, polished) = resolve_meeting_output_paths(audio, None);
        assert_eq!(raw, PathBuf::from("C:\\recordings\\standup.md"));
        assert_eq!(polished, PathBuf::from("C:\\recordings\\standup.polished.md"));

        let (raw_blank, polished_blank) = resolve_meeting_output_paths(audio, Some("   "));
        assert_eq!(raw_blank, PathBuf::from("C:\\recordings\\standup.md"));
        assert_eq!(
            polished_blank,
            PathBuf::from("C:\\recordings\\standup.polished.md")
        );
    }

    #[test]
    fn resolves_meeting_output_paths_inside_configured_output_dir() {
        let audio = Path::new("C:\\recordings\\client_sync.wav");
        let (raw, polished) = resolve_meeting_output_paths(audio, Some("  D:\\notes\\kotha  "));
        assert_eq!(raw, PathBuf::from("D:\\notes\\kotha\\client_sync.md"));
        assert_eq!(
            polished,
            PathBuf::from("D:\\notes\\kotha\\client_sync.polished.md")
        );
    }
}
