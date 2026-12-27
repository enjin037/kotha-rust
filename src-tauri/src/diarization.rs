use crate::whisper_worker::TimedSegment;
use futures_util::StreamExt;
use serde::Serialize;
use sherpa_onnx::{
    FastClusteringConfig, OfflineSpeakerDiarization, OfflineSpeakerDiarizationConfig,
    OfflineSpeakerSegmentationModelConfig, OfflineSpeakerSegmentationPyannoteModelConfig,
    SpeakerEmbeddingExtractorConfig,
};
use std::fs::{self, File};
use std::io::Write;
use std::path::{Path, PathBuf};

const SEG_FILENAME: &str = "pyannote-segmentation-3.0.onnx";
const EMB_FILENAME: &str = "3dspeaker-eres2net-base.onnx";

const SEG_URL: &str =
    "https://huggingface.co/csukuangfj/sherpa-onnx-pyannote-segmentation-3-0/resolve/main/model.onnx";
const EMB_URL: &str =
    "https://huggingface.co/csukuangfj/speaker-embedding-models/resolve/main/3dspeaker_speech_eres2net_base_sv_zh-cn_3dspeaker_16k.onnx";

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DiarizationStatus {
    pub installed: bool,
    pub size_label: String,
}

#[derive(Debug, Clone, PartialEq)]
pub struct SpeakerSpan {
    pub start: f64,
    pub end: f64,
    pub speaker: String,
}

pub fn diarization_dir(data_dir: &Path) -> PathBuf {
    data_dir.join("diarization")
}

pub fn model_paths(data_dir: &Path) -> (PathBuf, PathBuf) {
    let dir = diarization_dir(data_dir);
    (dir.join(SEG_FILENAME), dir.join(EMB_FILENAME))
}

pub fn diarization_status(data_dir: &Path) -> DiarizationStatus {
    let (seg, emb) = model_paths(data_dir);
    let installed = seg.is_file()
        && emb.is_file()
        && fs::metadata(&seg).is_ok_and(|m| m.len() > 0)
        && fs::metadata(&emb).is_ok_and(|m| m.len() > 0);
    DiarizationStatus {
        installed,
        size_label: "~45 MB (pyannote-3.0 + 3D-Speaker ONNX)".to_string(),
    }
}

async fn download_file<F>(url: &str, dest: &Path, on_percent: F) -> Result<(), String>
where
    F: Fn(u8),
{
    if let Some(parent) = dest.parent() {
        fs::create_dir_all(parent)
            .map_err(|err| format!("Failed creating diarization dir: {err}"))?;
    }
    let part = dest.with_extension("onnx.part");
    let client = reqwest::Client::builder()
        .user_agent("Kotha/0.4")
        .build()
        .map_err(|err| format!("Failed building HTTP client: {err}"))?;

    let resp = client
        .get(url)
        .send()
        .await
        .map_err(|err| format!("Failed downloading {url}: {err}"))?;
    if !resp.status().is_success() {
        return Err(format!("Download {url} failed with HTTP {}", resp.status()));
    }

    let total = resp.content_length();
    let mut file =
        File::create(&part).map_err(|err| format!("Failed creating {}: {err}", part.display()))?;
    let mut stream = resp.bytes_stream();
    let mut downloaded: u64 = 0;
    let mut last_pct: Option<u8> = None;

    while let Some(chunk_res) = stream.next().await {
        let chunk = chunk_res.map_err(|err| format!("Download stream error: {err}"))?;
        file.write_all(&chunk)
            .map_err(|err| format!("Write error: {err}"))?;
        downloaded += chunk.len() as u64;
        if let Some(t) = total.filter(|&v| v > 0) {
            let pct = ((downloaded.saturating_mul(100)) / t).min(100) as u8;
            if Some(pct) != last_pct {
                last_pct = Some(pct);
                on_percent(pct);
            }
        }
    }
    file.flush().map_err(|err| format!("Flush error: {err}"))?;
    drop(file);

    if dest.exists() {
        let _ = fs::remove_file(dest);
    }
    fs::rename(&part, dest)
        .map_err(|err| format!("Failed finalizing {}: {err}", dest.display()))?;
    Ok(())
}

pub async fn download_diarization_models<F>(data_dir: &Path, on_progress: F) -> Result<(), String>
where
    F: Fn(&str, u8) + Send + Sync + 'static,
{
    let (seg, emb) = model_paths(data_dir);
    if !seg.is_file() {
        download_file(SEG_URL, &seg, |pct| on_progress("Segmentation ONNX", pct)).await?;
    }
    if !emb.is_file() {
        download_file(EMB_URL, &emb, |pct| on_progress("Speaker Embedding ONNX", pct)).await?;
    }
    Ok(())
}

/// Run offline speaker diarization on 16 kHz mono f32 audio using `sherpa-onnx`.
pub fn run_diarization<F>(
    data_dir: &Path,
    samples_16k: &[f32],
    num_speakers: Option<i32>,
    on_progress: F,
) -> Result<Vec<SpeakerSpan>, String>
where
    F: Fn(u8),
{
    let (seg_path, emb_path) = model_paths(data_dir);
    if !seg_path.is_file() || !emb_path.is_file() {
        return Err("Diarization ONNX models are not installed yet.".to_string());
    }

    let threads = std::thread::available_parallelism()
        .map(|n| (n.get() / 2).clamp(1, 6) as i32)
        .unwrap_or(2);

    let config = OfflineSpeakerDiarizationConfig {
        segmentation: OfflineSpeakerSegmentationModelConfig {
            pyannote: OfflineSpeakerSegmentationPyannoteModelConfig {
                model: Some(seg_path.display().to_string()),
                window_shift_ratio: 0.1,
            },
            num_threads: threads,
            debug: false,
            provider: Some("cpu".to_string()),
        },
        embedding: SpeakerEmbeddingExtractorConfig {
            model: Some(emb_path.display().to_string()),
            num_threads: threads,
            debug: false,
            provider: Some("cpu".to_string()),
        },
        clustering: FastClusteringConfig {
            num_clusters: num_speakers.unwrap_or(-1),
            threshold: 0.5,
            compute_confidence: false,
        },
        min_duration_on: 0.3,
        min_duration_off: 0.5,
    };

    let diarizer = OfflineSpeakerDiarization::create(&config).ok_or_else(|| {
        "Failed to initialize sherpa-onnx OfflineSpeakerDiarization with the installed ONNX models."
            .to_string()
    })?;

    let result = diarizer
        .process_with_callback(samples_16k, |done, total| {
            if total > 0 {
                let pct = (((done.max(0) as u64) * 100) / (total as u64)).min(100) as u8;
                on_progress(pct);
            }
        })
        .ok_or_else(|| "sherpa-onnx speaker diarization failed to produce results.".to_string())?;

    let spans = result
        .sort_by_start_time()
        .into_iter()
        .map(|seg| SpeakerSpan {
            start: seg.start as f64,
            end: seg.end as f64,
            speaker: format!("SPEAKER_{:02}", seg.speaker.max(0)),
        })
        .collect();

    Ok(spans)
}

/// Assign the best-matching speaker label to each Whisper timed segment by maximum time overlap
/// (falling back to the nearest speaker span if there is no direct overlap).
pub fn assign_speakers_to_segments(segments: &mut [TimedSegment], spans: &[SpeakerSpan]) {
    if spans.is_empty() {
        return;
    }

    for seg in segments.iter_mut() {
        let mut best_speaker: Option<&str> = None;
        let mut best_overlap: f64 = 0.0;

        for span in spans {
            let overlap = (seg.end_sec.min(span.end) - seg.start_sec.max(span.start)).max(0.0);
            if overlap > best_overlap {
                best_overlap = overlap;
                best_speaker = Some(span.speaker.as_str());
            }
        }

        if let Some(speaker) = best_speaker {
            seg.speaker = Some(speaker.to_string());
        } else {
            // Fall back to nearest span midpoint
            let mid = (seg.start_sec + seg.end_sec) * 0.5;
            if let Some(nearest) = spans.iter().min_by(|a, b| {
                let da = ((a.start + a.end) * 0.5 - mid).abs();
                let db = ((b.start + b.end) * 0.5 - mid).abs();
                da.total_cmp(&db)
            }) {
                seg.speaker = Some(nearest.speaker.clone());
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn assigns_speakers_by_maximum_overlap_and_nearest_fallback() {
        let mut segments = vec![
            TimedSegment {
                start_sec: 0.0,
                end_sec: 3.0,
                text: "হ্যালো সবাই।".to_string(),
                speaker: None,
            },
            TimedSegment {
                start_sec: 3.2,
                end_sec: 6.0,
                text: "Let's start the meeting.".to_string(),
                speaker: None,
            },
            TimedSegment {
                start_sec: 7.0,
                end_sec: 7.5,
                text: "ঠিক আছে।".to_string(),
                speaker: None,
            },
        ];

        let spans = vec![
            SpeakerSpan {
                start: 0.0,
                end: 3.1,
                speaker: "SPEAKER_00".to_string(),
            },
            SpeakerSpan {
                start: 3.3,
                end: 6.2,
                speaker: "SPEAKER_01".to_string(),
            },
        ];

        assign_speakers_to_segments(&mut segments, &spans);
        assert_eq!(segments[0].speaker.as_deref(), Some("SPEAKER_00"));
        assert_eq!(segments[1].speaker.as_deref(), Some("SPEAKER_01"));
        assert_eq!(segments[2].speaker.as_deref(), Some("SPEAKER_01"));
    }
}
