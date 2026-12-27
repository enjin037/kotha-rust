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
}
