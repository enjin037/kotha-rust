use crate::audio::{downmix_and_resample_to_mono, TARGET_SAMPLE_RATE};
use std::fs::File;
use std::path::Path;
use std::process::Command;
use symphonia::core::audio::SampleBuffer;
use symphonia::core::codecs::DecoderOptions;
use symphonia::core::errors::Error as SymphoniaError;
use symphonia::core::formats::FormatOptions;
use symphonia::core::io::MediaSourceStream;
use symphonia::core::meta::MetadataOptions;
use symphonia::core::probe::Hint;

#[cfg(windows)]
use std::os::windows::process::CommandExt;

#[cfg(windows)]
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

/// Fast metadata-only duration probe (in seconds) using `symphonia` container/track params,
/// avoiding full PCM decoding so even 3-hour `.m4a` files resolve almost instantaneously.
pub fn probe_audio_duration_secs(path: &Path) -> Result<f64, String> {
    match probe_duration_with_symphonia(path) {
        Ok(secs) if secs.is_finite() && secs > 0.0 => Ok(secs),
        Ok(_) => probe_duration_with_ffprobe(path)
            .map_err(|err| format!("audio duration metadata was empty ({err})")),
        Err(symphonia_err) => probe_duration_with_ffprobe(path).map_err(|ffprobe_err| {
            format!("audio duration probe failed (symphonia: {symphonia_err} | ffprobe: {ffprobe_err})")
        }),
    }
}

fn probe_duration_with_symphonia(path: &Path) -> Result<f64, String> {
    let file =
        File::open(path).map_err(|err| format!("failed to open {}: {err}", path.display()))?;
    let mss = MediaSourceStream::new(Box::new(file), Default::default());

    let mut hint = Hint::new();
    if let Some(ext) = path.extension().and_then(|e| e.to_str()) {
        hint.with_extension(ext);
    }

    let probed = symphonia::default::get_probe()
        .format(
            &hint,
            mss,
            &FormatOptions::default(),
            &MetadataOptions::default(),
        )
        .map_err(|err| format!("unsupported or invalid audio container: {err}"))?;

    let mut format = probed.format;
    let track = format
        .default_track()
        .ok_or_else(|| "no default audio track found in file.".to_string())?;
    let track_id = track.id;
    let params = &track.codec_params;
    let sample_rate = params.sample_rate;
    let time_base = params.time_base;

    if let (Some(n_frames), Some(sr)) = (params.n_frames, sample_rate) {
        if n_frames > 0 && sr > 0 {
            return Ok(n_frames as f64 / sr as f64);
        }
    }

    if let (Some(n_frames), Some(tb)) = (params.n_frames, time_base) {
        if n_frames > 0 {
            let time = tb.calc_time(n_frames);
            let secs = time.seconds as f64 + time.frac;
            if secs.is_finite() && secs > 0.0 {
                return Ok(secs);
            }
        }
    }

    // Fallback for containers lacking header `n_frames` (e.g. raw CBR/VBR MP3 without Xing TOC):
    // scan packet headers only without invoking the audio codec decoder.
    let mut total_dur: u64 = 0;
    loop {
        let packet = match format.next_packet() {
            Ok(p) => p,
            Err(SymphoniaError::IoError(err))
                if err.kind() == std::io::ErrorKind::UnexpectedEof =>
            {
                break;
            }
            Err(SymphoniaError::ResetRequired) => continue,
            Err(err) => return Err(format!("error scanning audio packets: {err}")),
        };
        if packet.track_id() == track_id {
            total_dur = total_dur.saturating_add(packet.dur());
        }
    }

    if total_dur > 0 {
        if let Some(tb) = time_base {
            let time = tb.calc_time(total_dur);
            let secs = time.seconds as f64 + time.frac;
            if secs.is_finite() && secs > 0.0 {
                return Ok(secs);
            }
        }
        if let Some(sr) = sample_rate {
            if sr > 0 {
                return Ok(total_dur as f64 / sr as f64);
            }
        }
    }

    Err("audio track did not expose duration metadata.".to_string())
}

fn probe_duration_with_ffprobe(path: &Path) -> Result<f64, String> {
    let mut cmd = Command::new("ffprobe");
    cmd.args([
        "-v",
        "error",
        "-show_entries",
        "format=duration",
        "-of",
        "default=noprint_wrappers=1:nokey=1",
    ])
    .arg(path);

    #[cfg(windows)]
    cmd.creation_flags(CREATE_NO_WINDOW);

    let output = cmd
        .output()
        .map_err(|err| format!("could not run ffprobe: {err}"))?;
    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        return Err(format!("ffprobe exited with {}: {stderr}", output.status));
    }
    let raw = String::from_utf8_lossy(&output.stdout);
    let secs: f64 = raw
        .trim()
        .parse()
        .map_err(|err| format!("invalid ffprobe duration '{}': {err}", raw.trim()))?;
    if !secs.is_finite() || secs <= 0.0 {
        return Err("ffprobe returned non-positive duration.".to_string());
    }
    Ok(secs)
}

/// Decode an audio file (.m4a, .mp3, .wav, .flac, .ogg, .aac, etc.) into 16 kHz mono f32 samples
/// using pure-Rust `symphonia`, with an automatic `ffmpeg` fallback for uncommon containers.
pub fn decode_audio_file_to_16k_mono(path: &Path) -> Result<Vec<f32>, String> {
    match decode_with_symphonia(path) {
        Ok(samples) if !samples.is_empty() => Ok(samples),
        Ok(_) => Err(format!(
            "Decoded audio from {} was empty.",
            path.display()
        )),
        Err(symphonia_err) => {
            eprintln!(
                "[Kotha Decode] Symphonia could not decode {} ({symphonia_err}); trying ffmpeg fallback.",
                path.display()
            );
            decode_with_ffmpeg(path).map_err(|ffmpeg_err| {
                format!("Audio decode failed (symphonia: {symphonia_err} | ffmpeg: {ffmpeg_err})")
            })
        }
    }
}

fn decode_with_symphonia(path: &Path) -> Result<Vec<f32>, String> {
    let file =
        File::open(path).map_err(|err| format!("Failed to open {}: {err}", path.display()))?;
    let mss = MediaSourceStream::new(Box::new(file), Default::default());

    let mut hint = Hint::new();
    if let Some(ext) = path.extension().and_then(|e| e.to_str()) {
        hint.with_extension(ext);
    }

    let probed = symphonia::default::get_probe()
        .format(
            &hint,
            mss,
            &FormatOptions::default(),
            &MetadataOptions::default(),
        )
        .map_err(|err| format!("Unsupported or invalid audio container: {err}"))?;

    let mut format = probed.format;
    let track = format
        .default_track()
        .ok_or_else(|| "No default audio track found in file.".to_string())?;
    let track_id = track.id;
    let mut decoder = symphonia::default::get_codecs()
        .make(&track.codec_params, &DecoderOptions::default())
        .map_err(|err| format!("Failed to initialize audio decoder: {err}"))?;

    let mut mono_native: Vec<f32> = Vec::new();
    let mut detected_rate: Option<u32> = None;
    let mut sample_buf: Option<SampleBuffer<f32>> = None;

    loop {
        let packet = match format.next_packet() {
            Ok(p) => p,
            Err(SymphoniaError::IoError(err))
                if err.kind() == std::io::ErrorKind::UnexpectedEof =>
            {
                break;
            }
            Err(SymphoniaError::ResetRequired) => {
                decoder.reset();
                continue;
            }
            Err(err) => return Err(format!("Error reading audio packet: {err}")),
        };

        if packet.track_id() != track_id {
            continue;
        }

        let decoded = match decoder.decode(&packet) {
            Ok(d) => d,
            Err(SymphoniaError::DecodeError(_)) => continue,
            Err(err) => return Err(format!("Error decoding audio frame: {err}")),
        };

        let spec = *decoded.spec();
        let channels = spec.channels.count();
        detected_rate.get_or_insert(spec.rate);

        let buf = sample_buf.get_or_insert_with(|| {
            SampleBuffer::<f32>::new(decoded.capacity() as u64, spec)
        });
        buf.copy_interleaved_ref(decoded);

        // Downmix to mono at native rate first, then resample the contiguous stream once
        // to eliminate cumulative per-packet rounding drift over 3-hour meetings.
        let mono_chunk = downmix_and_resample_to_mono(
            buf.samples(),
            channels,
            spec.rate,
            spec.rate,
        );
        mono_native.extend_from_slice(&mono_chunk);
    }

    let Some(src_rate) = detected_rate else {
        return Ok(Vec::new());
    };
    Ok(downmix_and_resample_to_mono(
        &mono_native,
        1,
        src_rate,
        TARGET_SAMPLE_RATE,
    ))
}

fn decode_with_ffmpeg(path: &Path) -> Result<Vec<f32>, String> {
    let mut cmd = Command::new("ffmpeg");
    cmd.args([
        "-nostdin",
        "-v",
        "error",
        "-i",
    ])
    .arg(path)
    .args([
        "-ac",
        "1",
        "-ar",
        "16000",
        "-f",
        "f32le",
        "pipe:1",
    ]);

    #[cfg(windows)]
    cmd.creation_flags(CREATE_NO_WINDOW);

    let output = cmd
        .output()
        .map_err(|err| format!("Could not run ffmpeg: {err}"))?;
    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        return Err(format!("ffmpeg exited with {}: {stderr}", output.status));
    }
    let bytes = output.stdout;
    if bytes.len() % 4 != 0 {
        return Err("ffmpeg returned misaligned f32le stream.".to_string());
    }
    let mut samples = Vec::with_capacity(bytes.len() / 4);
    for chunk in bytes.chunks_exact(4) {
        samples.push(f32::from_le_bytes([chunk[0], chunk[1], chunk[2], chunk[3]]));
    }
    Ok(samples)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::audio::encode_wav_pcm16_mono;
    use std::time::{SystemTime, UNIX_EPOCH};

    #[test]
    fn decodes_wav_file_to_16k_mono_f32() {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let path = std::env::temp_dir().join(format!("kotha_decode_test_{nanos}.wav"));
        let source: Vec<f32> = (0..1600).map(|i| ((i as f32) * 0.05).sin() * 0.5).collect();
        let wav = encode_wav_pcm16_mono(&source, 16_000);
        std::fs::write(&path, wav).unwrap();

        let decoded = decode_audio_file_to_16k_mono(&path).expect("symphonia should decode wav");
        assert_eq!(decoded.len(), source.len());
        let max_err = source
            .iter()
            .zip(decoded.iter())
            .map(|(a, b)| (a - b).abs())
            .fold(0.0f32, f32::max);
        assert!(max_err < 0.001, "max quantization error was {max_err}");

        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn probes_wav_duration_from_container_metadata_without_full_decode() {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let path = std::env::temp_dir().join(format!("kotha_probe_test_{nanos}.wav"));
        // 2.5 seconds at 16 kHz = 40,000 samples
        let source = vec![0.0f32; 40_000];
        let wav = encode_wav_pcm16_mono(&source, 16_000);
        std::fs::write(&path, wav).unwrap();

        let secs = probe_audio_duration_secs(&path).expect("symphonia should probe wav duration");
        assert!(
            (secs - 2.5).abs() < 0.05,
            "expected ~2.5s duration, got {secs}"
        );

        let _ = std::fs::remove_file(&path);
    }
}
