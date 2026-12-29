use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use cpal::{SampleFormat, StreamConfig};
use std::sync::{
    atomic::{AtomicBool, Ordering},
    Arc, Mutex,
};
use std::thread::{self, JoinHandle};
use tokio::sync::mpsc::UnboundedSender;

pub const TARGET_SAMPLE_RATE: u32 = 16_000;
const CHUNK_SAMPLES_16K: usize = 1_280; // 80 ms at 16 kHz for low-latency live streaming
const LEVEL_WINDOW_SAMPLES_16K: usize = 800; // 50 ms at 16 kHz (~20 Hz)

fn rms_to_level(rms: f32) -> f32 {
    // Perceptual curve so normal speech (~0.02..0.25 RMS) animates smoothly without clipping.
    (rms * 4.5).sqrt().clamp(0.0, 1.0)
}

/// Streaming RMS level accumulator that emits a normalized [0.0, 1.0] level
/// every `LEVEL_WINDOW_SAMPLES_16K` samples (~20 Hz at 16 kHz).
struct RmsLevelMeter {
    sum_sq: f64,
    count: usize,
}

impl RmsLevelMeter {
    fn new() -> Self {
        Self {
            sum_sq: 0.0,
            count: 0,
        }
    }

    fn push_samples(&mut self, samples: &[f32], mut on_level: impl FnMut(f32)) {
        for &s in samples {
            let v = s.clamp(-1.0, 1.0) as f64;
            self.sum_sq += v * v;
            self.count += 1;
            if self.count >= LEVEL_WINDOW_SAMPLES_16K {
                let rms = (self.sum_sq / (self.count as f64)).sqrt() as f32;
                let level = rms_to_level(rms);
                self.sum_sq = 0.0;
                self.count = 0;
                on_level(level);
            }
        }
    }
}

/// Convert mono f32 [-1.0, 1.0] samples into 16-bit signed little-endian PCM bytes.
pub fn float32_to_pcm16_bytes(samples: &[f32]) -> Vec<u8> {
    let mut out = Vec::with_capacity(samples.len() * 2);
    for &sample in samples {
        let clamped = sample.clamp(-1.0, 1.0);
        let scaled = (clamped * 32_767.0) as i16;
        out.extend_from_slice(&scaled.to_le_bytes());
    }
    out
}

/// Encode mono f32 [-1.0, 1.0] audio into an in-memory 16-bit PCM WAV file.
pub fn encode_wav_pcm16_mono(samples: &[f32], sample_rate: u32) -> Vec<u8> {
    let pcm = float32_to_pcm16_bytes(samples);
    let data_len = pcm.len() as u32;
    let riff_len = 36u32.saturating_add(data_len);
    let byte_rate = sample_rate * 2; // 1 channel * 16-bit (2 bytes)

    let mut wav = Vec::with_capacity(44 + pcm.len());
    wav.extend_from_slice(b"RIFF");
    wav.extend_from_slice(&riff_len.to_le_bytes());
    wav.extend_from_slice(b"WAVE");
    wav.extend_from_slice(b"fmt ");
    wav.extend_from_slice(&16u32.to_le_bytes()); // PCM fmt chunk size
    wav.extend_from_slice(&1u16.to_le_bytes()); // PCM format
    wav.extend_from_slice(&1u16.to_le_bytes()); // 1 channel (mono)
    wav.extend_from_slice(&sample_rate.to_le_bytes());
    wav.extend_from_slice(&byte_rate.to_le_bytes());
    wav.extend_from_slice(&2u16.to_le_bytes()); // block align
    wav.extend_from_slice(&16u16.to_le_bytes()); // bits per sample
    wav.extend_from_slice(b"data");
    wav.extend_from_slice(&data_len.to_le_bytes());
    wav.extend_from_slice(&pcm);
    wav
}

/// Downmix interleaved multi-channel audio to mono and linearly resample to `dst_rate`.
pub fn downmix_and_resample_to_mono(
    interleaved: &[f32],
    channels: usize,
    src_rate: u32,
    dst_rate: u32,
) -> Vec<f32> {
    if interleaved.is_empty() || channels == 0 || src_rate == 0 || dst_rate == 0 {
        return Vec::new();
    }

    let frames = interleaved.len() / channels;
    if frames == 0 {
        return Vec::new();
    }

    let mono: Vec<f32> = if channels == 1 {
        interleaved[..frames].to_vec()
    } else {
        let inv_ch = 1.0 / (channels as f32);
        (0..frames)
            .map(|f| {
                let base = f * channels;
                let mut sum = 0.0f32;
                for ch in 0..channels {
                    sum += interleaved[base + ch];
                }
                sum * inv_ch
            })
            .collect()
    };

    if src_rate == dst_rate {
        return mono;
    }

    let ratio = (src_rate as f64) / (dst_rate as f64);
    let out_len = (((frames as f64) / ratio).round() as usize).max(1);
    let mut out = Vec::with_capacity(out_len);
    for i in 0..out_len {
        let src_pos = (i as f64) * ratio;
        let idx = src_pos.floor() as usize;
        let frac = (src_pos - (idx as f64)) as f32;
        let s0 = mono[idx.min(frames - 1)];
        let s1 = mono[(idx + 1).min(frames - 1)];
        out.push(s0 + (s1 - s0) * frac);
    }
    out
}

/// Return available WASAPI / OS audio input device names (default first, deduplicated).
pub fn list_input_devices() -> Vec<String> {
    let host = cpal::default_host();
    let mut names: Vec<String> = Vec::new();
    if let Some(default_dev) = host.default_input_device() {
        if let Ok(name) = default_dev.name() {
            let trimmed = name.trim();
            if !trimmed.is_empty() {
                names.push(trimmed.to_string());
            }
        }
    }
    if let Ok(devices) = host.input_devices() {
        for dev in devices {
            if let Ok(name) = dev.name() {
                let trimmed = name.trim();
                if !trimmed.is_empty() && !names.iter().any(|existing| existing == trimmed) {
                    names.push(trimmed.to_string());
                }
            }
        }
    }
    names
}

/// Resolve a user's preferred microphone against currently connected devices.
/// Returns `None` when the preferred device is unset or unplugged so capture
/// falls back cleanly to the Windows system default input device.
pub fn select_input_device_name(preferred: Option<&str>, available: &[String]) -> Option<String> {
    let target = preferred?.trim();
    if target.is_empty() {
        return None;
    }
    if let Some(exact) = available.iter().find(|name| name.as_str() == target) {
        return Some(exact.clone());
    }
    available
        .iter()
        .find(|name| name.eq_ignore_ascii_case(target))
        .cloned()
}

/// Handle to an active microphone capture thread.
pub struct AudioRecorder {
    stop_flag: Arc<AtomicBool>,
    recorded_16k: Arc<Mutex<Vec<f32>>>,
    pcm_tx_shared: Arc<Mutex<Option<UnboundedSender<Vec<u8>>>>>,
    f32_tx_shared: Arc<Mutex<Option<UnboundedSender<Vec<f32>>>>>,
    chunk_buf: Arc<Mutex<Vec<f32>>>,
    thread: Option<JoinHandle<()>>,
}

impl AudioRecorder {
    /// Start capturing from the preferred (or default) input device, streaming 16 kHz PCM16 chunks
    /// into `pcm_tx` (Cloud Live), optional 16 kHz f32 frames into `f32_tx` (Chunked Local Streaming),
    /// emitting ~20 Hz RMS levels via `level_cb`, and buffering the full 16 kHz mono recording in memory.
    pub fn start_with_device(
        preferred_device: Option<&str>,
        pcm_tx: Option<UnboundedSender<Vec<u8>>>,
        f32_tx: Option<UnboundedSender<Vec<f32>>>,
        level_cb: Option<Arc<dyn Fn(f32) + Send + Sync>>,
    ) -> Result<Self, String> {
        let stop_flag = Arc::new(AtomicBool::new(false));
        let recorded_16k = Arc::new(Mutex::new(Vec::<f32>::new()));
        let pcm_tx_shared = Arc::new(Mutex::new(pcm_tx));
        let f32_tx_shared = Arc::new(Mutex::new(f32_tx));
        let chunk_buf = Arc::new(Mutex::new(Vec::<f32>::with_capacity(CHUNK_SAMPLES_16K * 2)));

        let (ready_tx, ready_rx) = std::sync::mpsc::channel::<Result<(), String>>();
        let stop_clone = Arc::clone(&stop_flag);
        let recorded_clone = Arc::clone(&recorded_16k);
        let pcm_tx_clone = Arc::clone(&pcm_tx_shared);
        let f32_tx_clone = Arc::clone(&f32_tx_shared);
        let chunk_buf_clone = Arc::clone(&chunk_buf);
        let preferred_owned = preferred_device
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty());

        let thread = thread::Builder::new()
            .name("kotha-audio-capture".to_string())
            .spawn(move || {
                let host = cpal::default_host();
                let selected_device = preferred_owned.as_deref().and_then(|target| {
                    let devices: Vec<_> = host
                        .input_devices()
                        .ok()?
                        .filter_map(|dev| {
                            let name = dev.name().ok()?.trim().to_string();
                            (!name.is_empty()).then_some((name, dev))
                        })
                        .collect();
                    let names: Vec<String> = devices.iter().map(|(n, _)| n.clone()).collect();
                    let matched = select_input_device_name(Some(target), &names)?;
                    devices
                        .into_iter()
                        .find(|(name, _)| name == &matched)
                        .map(|(_, dev)| dev)
                });
                let Some(device) = selected_device.or_else(|| host.default_input_device()) else {
                    let _ = ready_tx.send(Err("No microphone input device found.".to_string()));
                    return;
                };

                let supported = match device.default_input_config() {
                    Ok(cfg) => cfg,
                    Err(err) => {
                        let _ = ready_tx.send(Err(format!("Failed to query microphone config: {err}")));
                        return;
                    }
                };

                let sample_format = supported.sample_format();
                let config: StreamConfig = supported.into();
                let channels = config.channels as usize;
                let src_rate = config.sample_rate.0;

                let level_meter = Arc::new(Mutex::new(RmsLevelMeter::new()));

                let handle_samples = {
                    let recorded = Arc::clone(&recorded_clone);
                    let pending = Arc::clone(&chunk_buf_clone);
                    let meter_state = Arc::clone(&level_meter);
                    let pcm_tx_ref = Arc::clone(&pcm_tx_clone);
                    let f32_tx_ref = Arc::clone(&f32_tx_clone);
                    let stop_cb = Arc::clone(&stop_clone);
                    let on_level = level_cb.clone();
                    move |interleaved_f32: &[f32]| {
                        if stop_cb.load(Ordering::Acquire) {
                            return;
                        }
                        let resampled = downmix_and_resample_to_mono(
                            interleaved_f32,
                            channels,
                            src_rate,
                            TARGET_SAMPLE_RATE,
                        );
                        if resampled.is_empty() {
                            return;
                        }
                        if let Some(cb) = &on_level {
                            if let Ok(mut meter) = meter_state.lock() {
                                meter.push_samples(&resampled, |level| cb(level));
                            }
                        }
                        if let Ok(mut guard) = recorded.lock() {
                            guard.extend_from_slice(&resampled);
                        }
                        if let Ok(f32_guard) = f32_tx_ref.lock() {
                            if let Some(sender) = f32_guard.as_ref() {
                                let _ = sender.send(resampled.clone());
                            }
                        }
                        if let Ok(pcm_guard) = pcm_tx_ref.lock() {
                            if let Some(sender) = pcm_guard.as_ref() {
                                if let Ok(mut buf) = pending.lock() {
                                    buf.extend_from_slice(&resampled);
                                    while buf.len() >= CHUNK_SAMPLES_16K {
                                        let chunk: Vec<f32> = buf.drain(..CHUNK_SAMPLES_16K).collect();
                                        let _ = sender.send(float32_to_pcm16_bytes(&chunk));
                                    }
                                }
                            }
                        }
                    }
                };

                let err_fn = |err| {
                    eprintln!("[Kotha Audio] Stream error: {err}");
                };

                let stream_result = match sample_format {
                    SampleFormat::F32 => {
                        let handler = handle_samples;
                        device.build_input_stream(
                            &config,
                            move |data: &[f32], _| handler(data),
                            err_fn,
                            None,
                        )
                    }
                    SampleFormat::I16 => {
                        let handler = handle_samples;
                        device.build_input_stream(
                            &config,
                            move |data: &[i16], _| {
                                let converted: Vec<f32> =
                                    data.iter().map(|&s| (s as f32) / 32_768.0).collect();
                                handler(&converted);
                            },
                            err_fn,
                            None,
                        )
                    }
                    SampleFormat::U16 => {
                        let handler = handle_samples;
                        device.build_input_stream(
                            &config,
                            move |data: &[u16], _| {
                                let converted: Vec<f32> = data
                                    .iter()
                                    .map(|&s| ((s as f32) - 32_768.0) / 32_768.0)
                                    .collect();
                                handler(&converted);
                            },
                            err_fn,
                            None,
                        )
                    }
                    _ => Err(cpal::BuildStreamError::StreamConfigNotSupported),
                };

                let stream = match stream_result {
                    Ok(s) => s,
                    Err(err) => {
                        let _ = ready_tx.send(Err(format!(
                            "Failed to build microphone input stream ({sample_format:?}): {err}"
                        )));
                        return;
                    }
                };

                if let Err(err) = stream.play() {
                    let _ = ready_tx.send(Err(format!("Failed to start microphone capture: {err}")));
                    return;
                }

                let _ = ready_tx.send(Ok(()));

                while !stop_clone.load(Ordering::Acquire) {
                    thread::sleep(std::time::Duration::from_millis(5));
                }

                drop(stream);

                // Flush any remaining buffered samples if channels were not already closed early.
                if let Ok(mut pcm_guard) = pcm_tx_clone.lock() {
                    if let Some(sender) = pcm_guard.take() {
                        if let Ok(mut buf) = chunk_buf_clone.lock() {
                            if !buf.is_empty() {
                                let tail: Vec<f32> = buf.drain(..).collect();
                                let _ = sender.send(float32_to_pcm16_bytes(&tail));
                            }
                        }
                    }
                }
                if let Ok(mut f32_guard) = f32_tx_clone.lock() {
                    f32_guard.take();
                }
            })
            .map_err(|err| format!("Failed to spawn audio thread: {err}"))?;

        match ready_rx.recv_timeout(std::time::Duration::from_secs(3)) {
            Ok(Ok(())) => Ok(Self {
                stop_flag,
                recorded_16k,
                pcm_tx_shared,
                f32_tx_shared,
                chunk_buf,
                thread: Some(thread),
            }),
            Ok(Err(err)) => {
                let _ = thread.join();
                Err(err)
            }
            Err(_) => {
                stop_flag.store(true, Ordering::Release);
                let _ = thread.join();
                Err("Timed out initializing microphone input.".to_string())
            }
        }
    }

    /// Immediately signal stop, flush any remaining `< 80 ms` PCM tail, and close streaming
    /// channels without blocking for OS audio-device teardown so `audioStreamEnd: true` or
    /// local tail-chunk decoding starts in < 1 ms.
    pub fn signal_stop_and_close_channels(&self) {
        self.stop_flag.store(true, Ordering::Release);
        if let Ok(mut pcm_guard) = self.pcm_tx_shared.lock() {
            if let Some(sender) = pcm_guard.take() {
                if let Ok(mut buf) = self.chunk_buf.lock() {
                    if !buf.is_empty() {
                        let tail: Vec<f32> = buf.drain(..).collect();
                        let _ = sender.send(float32_to_pcm16_bytes(&tail));
                    }
                }
            }
        }
        if let Ok(mut f32_guard) = self.f32_tx_shared.lock() {
            f32_guard.take();
        }
    }

    /// Stop recording and return the full captured 16 kHz mono f32 audio buffer.
    pub fn stop(mut self) -> Vec<f32> {
        self.signal_stop_and_close_channels();
        if let Some(handle) = self.thread.take() {
            let _ = handle.join();
        }
        let mut guard = self
            .recorded_16k
            .lock()
            .expect("audio buffer mutex poisoned");
        std::mem::take(&mut *guard)
    }
}

impl Drop for AudioRecorder {
    fn drop(&mut self) {
        self.signal_stop_and_close_channels();
        if let Some(handle) = self.thread.take() {
            let _ = handle.join();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn converts_float32_to_pcm16_le_with_clamping() {
        let bytes = float32_to_pcm16_bytes(&[-1.5, -1.0, 0.0, 1.0, 1.5]);
        assert_eq!(bytes.len(), 10);
        let vals: Vec<i16> = bytes
            .chunks_exact(2)
            .map(|c| i16::from_le_bytes([c[0], c[1]]))
            .collect();
        assert_eq!(vals, vec![-32767, -32767, 0, 32767, 32767]);
    }

    #[test]
    fn downmixes_stereo_and_resamples_48k_to_16k() {
        // 48 stereo frames (96 floats) at 48 kHz -> 16 mono frames at 16 kHz
        let mut stereo = Vec::new();
        for _ in 0..48 {
            stereo.push(0.2);
            stereo.push(0.6);
        }
        let mono_16k = downmix_and_resample_to_mono(&stereo, 2, 48_000, 16_000);
        assert_eq!(mono_16k.len(), 16);
        for sample in mono_16k {
            assert!((sample - 0.4).abs() < 1e-5);
        }
    }

    #[test]
    fn encodes_valid_wav_header() {
        let samples = vec![0.0f32; 160];
        let wav = encode_wav_pcm16_mono(&samples, 16_000);
        assert_eq!(&wav[0..4], b"RIFF");
        assert_eq!(&wav[8..12], b"WAVE");
        assert_eq!(&wav[12..16], b"fmt ");
        assert_eq!(&wav[36..40], b"data");
        let data_len = u32::from_le_bytes([wav[40], wav[41], wav[42], wav[43]]);
        assert_eq!(data_len as usize, 160 * 2);
        assert_eq!(wav.len(), 44 + 320);
    }

    #[test]
    fn computes_bounded_rms_level() {
        let mut meter = RmsLevelMeter::new();
        let mut emitted = Vec::new();

        meter.push_samples(&[0.0; LEVEL_WINDOW_SAMPLES_16K], |lvl| emitted.push(lvl));
        meter.push_samples(&[0.05; LEVEL_WINDOW_SAMPLES_16K], |lvl| emitted.push(lvl));
        meter.push_samples(&[0.25; LEVEL_WINDOW_SAMPLES_16K], |lvl| emitted.push(lvl));
        meter.push_samples(&[1.0; LEVEL_WINDOW_SAMPLES_16K], |lvl| emitted.push(lvl));

        assert_eq!(emitted.len(), 4);
        assert_eq!(emitted[0], 0.0);
        assert!(emitted[1] > 0.0 && emitted[1] < emitted[2]);
        assert!((emitted[3] - 1.0).abs() < 1e-6);
    }

    #[test]
    fn resolves_preferred_microphone_or_falls_back_to_default_when_unplugged() {
        let available = vec![
            "Microphone Array (Realtek)".to_string(),
            "Fifine K669 USB".to_string(),
        ];
        assert_eq!(
            select_input_device_name(Some("Fifine K669 USB"), &available).as_deref(),
            Some("Fifine K669 USB")
        );
        assert_eq!(
            select_input_device_name(Some("  fifine k669 usb "), &available).as_deref(),
            Some("Fifine K669 USB")
        );
        assert_eq!(
            select_input_device_name(Some("Unplugged Headset"), &available),
            None
        );
        assert_eq!(select_input_device_name(None, &available), None);
        assert_eq!(select_input_device_name(Some("   "), &available), None);
    }
}
