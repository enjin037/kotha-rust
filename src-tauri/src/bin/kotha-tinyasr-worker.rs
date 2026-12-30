//! Isolated Local CPU Worker binary for TinyASR (`dkaraush/tinyasr`, Apache-2.0).
//!
//! Runs 100% on CPU (0 MB VRAM even while active) inside a dedicated child process so
//! idle unload guarantees full OS RAM reclamation back to Kotha's tray baseline and
//! isolates the tray + Phonetic Keyboard hook from upstream crashes or OOMs.

use base64::engine::general_purpose::STANDARD as BASE64;
use base64::Engine;
use serde::{Deserialize, Serialize};
use std::fs::File;
use std::io::{self, BufRead, Read, Write};
use std::path::Path;
use std::time::Instant;
use tinyasr::{Event, Models, Options, Session, Transcription, Word};
use unicode_normalization::UnicodeNormalization;

const WORKER_DEVICE_LABEL: &str = "0 mb vram · cpu";
const FILE_CHUNK_SAMPLES: usize = 16_000 * 5; // 5 s streaming window

fn default_beam() -> usize {
    tinyasr::DEFAULT_BEAM
}

#[derive(Debug, Deserialize)]
#[serde(tag = "cmd", rename_all = "snake_case")]
enum WorkerCommand {
    SessionStart {
        lang: String,
        #[serde(default, rename = "contextPhrases")]
        context_phrases: Vec<String>,
        #[serde(default = "default_beam")]
        beam: usize,
        #[serde(default, rename = "lowCpu")]
        low_cpu: bool,
        #[serde(default, rename = "normalizeNfc")]
        normalize_nfc: Option<bool>,
    },
    SessionPush {
        #[serde(rename = "pcm16B64")]
        pcm16_b64: String,
    },
    SessionFinish,
    SessionCancel,
    Transcribe {
        lang: String,
        #[serde(rename = "pcm16B64")]
        pcm16_b64: String,
        #[serde(default, rename = "contextPhrases")]
        context_phrases: Vec<String>,
        #[serde(default = "default_beam")]
        beam: usize,
        #[serde(default, rename = "normalizeNfc")]
        normalize_nfc: Option<bool>,
    },
    TranscribeFile {
        lang: String,
        #[serde(rename = "audioPathF32")]
        audio_path_f32: String,
        #[serde(default, rename = "contextPhrases")]
        context_phrases: Vec<String>,
        #[serde(default = "default_beam")]
        beam: usize,
        #[serde(default, rename = "normalizeNfc")]
        normalize_nfc: Option<bool>,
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

fn is_bangla_lang(lang: &str) -> bool {
    let lower = lang.trim().to_ascii_lowercase();
    lower == "bn" || lower.starts_with("bn-") || lower.starts_with("bn_")
}

/// Deduplicate Bengali `।.` / `। .` double full stops until upstream PR #114 merges.
pub(crate) fn dedupe_bengali_danda_dot(text: &str) -> String {
    let mut out = text.replace("। .", "।");
    while out.contains("।.") {
        out = out.replace("।.", "।");
    }
    out
}

fn normalize_transcript_text(text: &str, lang: &str, normalize_nfc: bool) -> String {
    let trimmed = text.trim();
    let deduped = if is_bangla_lang(lang) {
        dedupe_bengali_danda_dot(trimmed)
    } else {
        trimmed.to_string()
    };
    if normalize_nfc {
        deduped.nfc().collect()
    } else {
        deduped
    }
}

fn join_words(words: &[Word], lang: &str, normalize_nfc: bool) -> String {
    let mut out = String::new();
    for word in words {
        if !out.is_empty() && !word.join && !out.ends_with('\n') && !word.text.starts_with('\n') {
            out.push(' ');
        }
        out.push_str(&word.text);
    }
    normalize_transcript_text(&out, lang, normalize_nfc)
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

struct ActiveLiveSession<'m> {
    session: Session<'m>,
    lang: String,
    normalize_nfc: bool,
    committed: Vec<Word>,
    open: Vec<Word>,
    tail: Vec<Word>,
    last_emitted: String,
    started: Instant,
}

fn apply_session_events(
    committed: &mut Vec<Word>,
    open: &mut Vec<Word>,
    tail: &mut Vec<Word>,
    events: Vec<Event>,
) {
    for ev in events {
        match ev {
            Event::Commit(words) => {
                committed.extend(words);
                open.clear();
                tail.clear();
            }
            Event::Replace(words) => {
                *committed = words;
                open.clear();
                tail.clear();
            }
            Event::Partial {
                open: new_open,
                tail: new_tail,
            } => {
                *open = new_open;
                *tail = new_tail;
            }
            Event::Eou { .. } => {}
        }
    }
}

impl<'m> ActiveLiveSession<'m> {
    fn apply_events(&mut self, events: Vec<Event>) {
        apply_session_events(&mut self.committed, &mut self.open, &mut self.tail, events);
    }

    fn current_text(&self) -> String {
        let mut all = Vec::with_capacity(self.committed.len() + self.open.len() + self.tail.len());
        all.extend_from_slice(&self.committed);
        all.extend_from_slice(&self.open);
        all.extend_from_slice(&self.tail);
        join_words(&all, &self.lang, self.normalize_nfc)
    }

    fn emit_interim_if_changed(&mut self) {
        let text = self.current_text();
        if text != self.last_emitted {
            self.last_emitted = text.clone();
            emit(&WorkerEvent::Interim { text });
        }
    }
}

fn clean_context_phrases(phrases: &[String]) -> Vec<&str> {
    phrases
        .iter()
        .map(|s| s.trim())
        .filter(|s| !s.is_empty())
        .collect()
}

fn run_transcribe_full(
    models: &Models,
    lang: &str,
    pcm16_b64: &str,
    context_phrases: &[String],
    beam: usize,
    normalize_nfc: bool,
) -> Result<(String, u64), String> {
    let t0 = Instant::now();
    let samples = decode_i16_le(pcm16_b64)?;
    let mut tr = Transcription::new(models, lang, beam.max(1))?;
    let ctx = clean_context_phrases(context_phrases);
    if !ctx.is_empty() {
        tr.set_context_phrases(&ctx, tinyasr::DEFAULT_CONTEXT_SCORE);
    }
    tr.push(&samples);
    tr.finish();
    let mut words = Vec::new();
    for piece in tr {
        words.extend(piece);
    }
    let text = join_words(&words, lang, normalize_nfc);
    Ok((text, t0.elapsed().as_millis() as u64))
}

fn run_transcribe_file(
    models: &Models,
    lang: &str,
    audio_path_f32: &str,
    context_phrases: &[String],
    beam: usize,
    normalize_nfc: bool,
) -> Result<(Vec<SegmentOut>, u64), String> {
    let t0 = Instant::now();
    let mut file = File::open(audio_path_f32)
        .map_err(|err| format!("Failed opening audio file {audio_path_f32}: {err}"))?;
    let file_len = file
        .metadata()
        .map_err(|err| format!("Failed reading metadata for {audio_path_f32}: {err}"))?
        .len();
    if file_len % 4 != 0 {
        return Err(format!(
            "Audio f32 byte length ({file_len}) is not a multiple of 4."
        ));
    }
    let total_samples = (file_len / 4) as usize;

    let mut tr = Transcription::new(models, lang, beam.max(1))?;
    let ctx = clean_context_phrases(context_phrases);
    if !ctx.is_empty() {
        tr.set_context_phrases(&ctx, tinyasr::DEFAULT_CONTEXT_SCORE);
    }

    let mut segments = Vec::new();
    let mut collect_piece = |piece: Vec<Word>| {
        if piece.is_empty() {
            return;
        }
        let start_sec = piece.first().map(|w| w.start as f64).unwrap_or(0.0).max(0.0);
        let end_sec = piece
            .last()
            .map(|w| w.end as f64)
            .unwrap_or(start_sec)
            .max(start_sec);
        let text = join_words(&piece, lang, normalize_nfc);
        if !text.is_empty() {
            segments.push(SegmentOut {
                start_sec,
                end_sec,
                text,
            });
        }
    };

    let mut buf = vec![0u8; FILE_CHUNK_SAMPLES * 4];
    let mut samples = Vec::with_capacity(FILE_CHUNK_SAMPLES);
    let mut fed_samples = 0usize;
    let mut last_percent: i32 = -1;

    loop {
        let mut filled = 0usize;
        while filled < buf.len() {
            match file.read(&mut buf[filled..]) {
                Ok(0) => break,
                Ok(n) => filled += n,
                Err(err) => {
                    return Err(format!("Failed reading audio file {audio_path_f32}: {err}"));
                }
            }
        }
        if filled == 0 {
            break;
        }
        let usable = (filled / 4) * 4;
        samples.clear();
        for chunk in buf[..usable].chunks_exact(4) {
            samples.push(f32::from_le_bytes([chunk[0], chunk[1], chunk[2], chunk[3]]));
        }
        fed_samples = fed_samples.saturating_add(samples.len());
        tr.push(&samples);
        for piece in tr.by_ref() {
            collect_piece(piece);
        }
        if total_samples > 0 {
            let pct = ((fed_samples as u64 * 99) / total_samples as u64).min(99) as i32;
            if pct != last_percent {
                last_percent = pct;
                emit(&WorkerEvent::Progress { percent: pct });
            }
        }
    }

    tr.finish();
    for piece in tr {
        collect_piece(piece);
    }
    if last_percent < 100 {
        emit(&WorkerEvent::Progress { percent: 100 });
    }

    Ok((segments, t0.elapsed().as_millis() as u64))
}

fn main() {
    let mut args = std::env::args().skip(1);
    let mut model_path: Option<String> = None;
    let mut vad_path: Option<String> = None;
    let mut para_path: Option<String> = None;
    let mut threads: usize = 1;

    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--model" => model_path = args.next(),
            "--vad" => vad_path = args.next(),
            "--para" => para_path = args.next(),
            "--threads" => {
                if let Some(val) = args.next() {
                    threads = val.parse::<usize>().unwrap_or(1).max(1);
                }
            }
            _ => {}
        }
    }

    let (Some(model_path), Some(vad_path)) = (model_path, vad_path) else {
        emit(&WorkerEvent::Error {
            error: "Missing required --model and/or --vad arguments.".to_string(),
        });
        std::process::exit(1);
    };

    let t0 = Instant::now();
    let mut models = match Models::load_file(&model_path, &vad_path) {
        Ok(m) => m,
        Err(err) => {
            emit(&WorkerEvent::Error {
                error: format!("Failed to load TinyASR model/VAD: {err}"),
            });
            std::process::exit(1);
        }
    };
    if let Some(ref para) = para_path {
        if let Err(err) = models.set_para_file(Some(Path::new(para))) {
            eprintln!("[kotha TinyASR Worker] Warning: failed to load tinypar ({err}); continuing without paragraphing.");
        }
    }
    models.set_threads(threads);

    emit(&WorkerEvent::Ready {
        device: WORKER_DEVICE_LABEL.to_string(),
        load_seconds: (t0.elapsed().as_secs_f64() * 100.0).round() / 100.0,
    });

    let mut active_session: Option<ActiveLiveSession<'_>> = None;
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
                    error: format!("Invalid tinyasr worker command JSON: {err}"),
                });
                continue;
            }
        };

        match cmd {
            WorkerCommand::Shutdown => {
                drop(active_session.take());
                emit(&WorkerEvent::Bye);
                break;
            }
            WorkerCommand::SessionStart {
                lang,
                context_phrases,
                beam,
                low_cpu,
                normalize_nfc,
            } => {
                drop(active_session.take());
                let clock_origin = Instant::now();
                let opt = Options {
                    clock: Some(Box::new(move || clock_origin.elapsed().as_secs_f64())),
                    decode_rtf: 0.1,
                    beam: beam.max(1),
                    low_cpu,
                };
                match Session::new(&models, &lang, opt) {
                    Ok(mut session) => {
                        let ctx = clean_context_phrases(&context_phrases);
                        if !ctx.is_empty() {
                            session.set_context_phrases(&ctx, tinyasr::DEFAULT_CONTEXT_SCORE);
                        }
                        active_session = Some(ActiveLiveSession {
                            session,
                            normalize_nfc: normalize_nfc.unwrap_or_else(|| is_bangla_lang(&lang)),
                            lang,
                            committed: Vec::new(),
                            open: Vec::new(),
                            tail: Vec::new(),
                            last_emitted: String::new(),
                            started: Instant::now(),
                        });
                        emit(&WorkerEvent::Ack);
                    }
                    Err(err) => emit(&WorkerEvent::Error { error: err }),
                }
            }
            WorkerCommand::SessionPush { pcm16_b64 } => {
                let Some(sess) = active_session.as_mut() else {
                    emit(&WorkerEvent::Error {
                        error: "No active TinyASR live session.".to_string(),
                    });
                    continue;
                };
                match decode_i16_le(&pcm16_b64) {
                    Ok(samples) => {
                        let events = sess.session.push(&samples);
                        sess.apply_events(events);
                        sess.emit_interim_if_changed();
                        emit(&WorkerEvent::Ack);
                    }
                    Err(err) => emit(&WorkerEvent::Error { error: err }),
                }
            }
            WorkerCommand::SessionFinish => {
                let Some(mut sess) = active_session.take() else {
                    emit(&WorkerEvent::Error {
                        error: "No active TinyASR live session to finish.".to_string(),
                    });
                    continue;
                };
                let events = sess.session.finish();
                sess.apply_events(events);
                let text = join_words(&sess.committed, &sess.lang, sess.normalize_nfc);
                let elapsed_ms = sess.started.elapsed().as_millis() as u64;
                emit(&WorkerEvent::Result { text, elapsed_ms });
            }
            WorkerCommand::SessionCancel => {
                drop(active_session.take());
                emit(&WorkerEvent::Ack);
            }
            WorkerCommand::Transcribe {
                lang,
                pcm16_b64,
                context_phrases,
                beam,
                normalize_nfc,
            } => {
                let nfc = normalize_nfc.unwrap_or_else(|| is_bangla_lang(&lang));
                match run_transcribe_full(&models, &lang, &pcm16_b64, &context_phrases, beam, nfc)
                {
                    Ok((text, elapsed_ms)) => emit(&WorkerEvent::Result { text, elapsed_ms }),
                    Err(err) => emit(&WorkerEvent::Error { error: err }),
                }
            }
            WorkerCommand::TranscribeFile {
                lang,
                audio_path_f32,
                context_phrases,
                beam,
                normalize_nfc,
            } => {
                let nfc = normalize_nfc.unwrap_or_else(|| is_bangla_lang(&lang));
                match run_transcribe_file(
                    &models,
                    &lang,
                    &audio_path_f32,
                    &context_phrases,
                    beam,
                    nfc,
                ) {
                    Ok((segments, elapsed_ms)) => emit(&WorkerEvent::Segments {
                        segments,
                        elapsed_ms,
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

    fn w(text: &str, join: bool) -> Word {
        Word {
            text: text.to_string(),
            start: 0.0,
            end: 0.5,
            join,
        }
    }

    #[test]
    fn dedupes_bengali_danda_dot_sequences() {
        assert_eq!(dedupe_bengali_danda_dot("আমি বাড়ি যাচ্ছি।."), "আমি বাড়ি যাচ্ছি।");
        assert_eq!(dedupe_bengali_danda_dot("হ্যালো। . কেমন আছেন?"), "হ্যালো। কেমন আছেন?");
        assert_eq!(dedupe_bengali_danda_dot("হ্যালো।.."), "হ্যালো।");
    }

    #[test]
    fn joins_words_respecting_join_flag_and_normalizes_bengali() {
        let words = vec![
            w("আমি", false),
            w("ES6", false),
            w("\u{09AF}\u{09BC}।.", false),
        ];
        assert_eq!(join_words(&words, "bn", true), "আমি ES6 য়।");

        let joined = vec![w("foo", false), w("bar", true), w("baz", false)];
        assert_eq!(join_words(&joined, "en", false), "foobar baz");
    }

    #[test]
    fn rejects_invalid_base64_and_odd_byte_i16_payloads() {
        assert!(decode_i16_le("not-valid-base64!!!").is_err());
        assert!(decode_i16_le(&BASE64.encode([0u8, 1u8, 2u8])).is_err());
    }

    #[test]
    fn apply_session_events_clears_open_and_tail_on_commit_and_replace() {
        let mut committed = Vec::new();
        let mut open = vec![w("draft", false)];
        let mut tail = vec![w("tail", false)];

        apply_session_events(
            &mut committed,
            &mut open,
            &mut tail,
            vec![Event::Commit(vec![w("final", false)])],
        );
        assert!(open.is_empty());
        assert!(tail.is_empty());
        assert_eq!(join_words(&committed, "bn", false), "final");

        apply_session_events(
            &mut committed,
            &mut open,
            &mut tail,
            vec![
                Event::Partial {
                    open: vec![w("next", false)],
                    tail: vec![w("live", false)],
                },
                Event::Replace(vec![w("para", false)]),
            ],
        );
        assert!(open.is_empty());
        assert!(tail.is_empty());
        assert_eq!(join_words(&committed, "bn", false), "para");
    }
}
