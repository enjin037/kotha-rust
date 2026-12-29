//! Pure 16 kHz audio VAD, silence auto-stop tracking, trimming, and Whisper hallucination filtering.

use crate::settings::TriggerMode;
use std::collections::VecDeque;

/// Pause-segmented RMS VAD chunker for local Whisper streaming at 16 kHz.
///
/// Parameters (per ADR 0006 / v0.6.0 spec):
/// - 16 ms frames (256 samples)
/// - 48 ms onset (3 consecutive voiced frames)
/// - 250 ms pre-roll ring buffer (4,000 samples)
/// - 650 ms silence hangover (~41 frames) closes a speech chunk
/// - Discard voiced chunks shorter than 300 ms (4,800 voiced samples)
/// - Force-split continuous speech at 22 s (352,000 samples)
pub(crate) struct LocalVadChunker {
    pending: Vec<f32>,
    pre_roll: VecDeque<f32>,
    current: Vec<f32>,
    in_speech: bool,
    onset_frames: usize,
    voiced_samples: usize,
    silence_frames: usize,
}

impl LocalVadChunker {
    const FRAME_SAMPLES: usize = 256; // 16 ms at 16 kHz
    const ONSET_FRAMES_REQUIRED: usize = 3; // 48 ms
    const PRE_ROLL_SAMPLES: usize = 4_000; // 250 ms at 16 kHz
    const SILENCE_HANGOVER_FRAMES: usize = 41; // 656 ms
    const MIN_VOICED_SAMPLES: usize = 4_800; // 300 ms
    pub(crate) const MAX_CHUNK_SAMPLES: usize = 352_000; // 22 s
    const VOICE_RMS_THRESHOLD: f32 = 0.015;

    pub(crate) fn new() -> Self {
        Self {
            pending: Vec::with_capacity(Self::FRAME_SAMPLES * 2),
            pre_roll: VecDeque::with_capacity(Self::PRE_ROLL_SAMPLES + Self::FRAME_SAMPLES),
            current: Vec::new(),
            in_speech: false,
            onset_frames: 0,
            voiced_samples: 0,
            silence_frames: 0,
        }
    }

    fn push_pre_roll(&mut self, frame: &[f32]) {
        for &s in frame {
            self.pre_roll.push_back(s);
        }
        while self.pre_roll.len() > Self::PRE_ROLL_SAMPLES {
            self.pre_roll.pop_front();
        }
    }

    pub(crate) fn push_samples(&mut self, samples: &[f32]) -> Vec<Vec<f32>> {
        self.pending.extend_from_slice(samples);
        let mut emitted = Vec::new();

        while self.pending.len() >= Self::FRAME_SAMPLES {
            let frame: Vec<f32> = self.pending.drain(..Self::FRAME_SAMPLES).collect();
            let voiced = compute_rms(&frame) >= Self::VOICE_RMS_THRESHOLD;

            if !self.in_speech {
                self.push_pre_roll(&frame);
                if voiced {
                    self.onset_frames += 1;
                    if self.onset_frames >= Self::ONSET_FRAMES_REQUIRED {
                        self.in_speech = true;
                        self.current.clear();
                        self.current.extend(self.pre_roll.iter().copied());
                        self.pre_roll.clear();
                        self.voiced_samples = self.onset_frames * Self::FRAME_SAMPLES;
                        self.silence_frames = 0;
                        self.onset_frames = 0;
                    }
                } else {
                    self.onset_frames = 0;
                }
            } else {
                self.current.extend_from_slice(&frame);
                if voiced {
                    self.voiced_samples += Self::FRAME_SAMPLES;
                    self.silence_frames = 0;
                } else {
                    self.silence_frames += 1;
                }

                let reached_max = self.current.len() >= Self::MAX_CHUNK_SAMPLES;
                let reached_pause = self.silence_frames >= Self::SILENCE_HANGOVER_FRAMES;

                if reached_pause || reached_max {
                    let chunk = std::mem::take(&mut self.current);
                    let voiced_len = self.voiced_samples;
                    self.in_speech = false;
                    self.voiced_samples = 0;
                    self.silence_frames = 0;
                    self.onset_frames = 0;
                    if voiced_len >= Self::MIN_VOICED_SAMPLES {
                        emitted.push(chunk);
                    }
                }
            }
        }

        emitted
    }

    pub(crate) fn finish(&mut self) -> Option<Vec<f32>> {
        if !self.pending.is_empty() && self.in_speech {
            self.current.extend_from_slice(&self.pending);
            self.pending.clear();
        }
        if self.in_speech && self.voiced_samples >= Self::MIN_VOICED_SAMPLES && !self.current.is_empty() {
            self.in_speech = false;
            self.voiced_samples = 0;
            Some(std::mem::take(&mut self.current))
        } else {
            self.current.clear();
            self.in_speech = false;
            self.voiced_samples = 0;
            None
        }
    }
}

/// Deterministic silence-pause auto-stop tracker driven by ~50 ms RMS audio level ticks.
/// Armed only after speech is detected and strictly suppressed in `HoldToTalk` mode.
#[derive(Debug)]
pub(crate) struct SilenceAutoStopTracker {
    enabled: bool,
    speech_ticks: u32,
    speech_detected: bool,
    quiet_ticks: u32,
    triggered: bool,
}

impl SilenceAutoStopTracker {
    // Aligned with `rms_to_level(rms) = (rms * 4.5).sqrt()`:
    // 0.28 ~= 0.017 RMS (clear speech), 0.22 ~= 0.011 RMS (comfortably above laptop mic room noise).
    const SPEECH_THRESHOLD: f32 = 0.28;
    const SILENCE_THRESHOLD: f32 = 0.22;
    const SPEECH_TICKS_REQUIRED: u32 = 3; // ~150 ms of speech before arming
    const SILENCE_TICKS_REQUIRED: u32 = 60; // ~3.0 s of silence at 50 ms / tick

    pub(crate) fn new(auto_stop_on_pause: bool, trigger_mode: TriggerMode) -> Self {
        Self {
            enabled: auto_stop_on_pause && trigger_mode == TriggerMode::Toggle,
            speech_ticks: 0,
            speech_detected: false,
            quiet_ticks: 0,
            triggered: false,
        }
    }

    /// Push a normalized [0.0, 1.0] 50 ms RMS level sample. Returns `true` once when 3.0s
    /// of continuous silence follows detected speech.
    pub(crate) fn push_level(&mut self, level: f32) -> bool {
        if !self.enabled || self.triggered {
            return false;
        }
        if level >= Self::SPEECH_THRESHOLD {
            self.speech_ticks = self.speech_ticks.saturating_add(1);
            if self.speech_ticks >= Self::SPEECH_TICKS_REQUIRED {
                self.speech_detected = true;
            }
            self.quiet_ticks = 0;
            return false;
        }
        if self.speech_detected && level < Self::SILENCE_THRESHOLD {
            self.quiet_ticks = self.quiet_ticks.saturating_add(1);
            if self.quiet_ticks >= Self::SILENCE_TICKS_REQUIRED {
                self.triggered = true;
                return true;
            }
        } else if !self.speech_detected {
            self.speech_ticks = 0;
        } else {
            self.quiet_ticks = 0;
        }
        false
    }
}

pub(crate) fn compute_rms(samples: &[f32]) -> f32 {
    if samples.is_empty() {
        return 0.0;
    }
    let sum_sq: f64 = samples.iter().map(|&s| (s as f64) * (s as f64)).sum();
    (sum_sq / (samples.len() as f64)).sqrt() as f32
}

/// Trim leading/trailing near-silence from 16 kHz mono audio (keeping 150 ms padding)
/// so local Whisper and Gemma 4 don't waste compute encoding dead air.
pub(crate) fn trim_silence_16k(samples: &[f32]) -> Vec<f32> {
    const THRESHOLD: f32 = 0.012;
    const PAD_SAMPLES: usize = 2_400; // 150 ms at 16 kHz

    let first = samples.iter().position(|&s| s.abs() >= THRESHOLD);
    let last = samples.iter().rposition(|&s| s.abs() >= THRESHOLD);
    match (first, last) {
        (Some(start), Some(end)) if end >= start => {
            let from = start.saturating_sub(PAD_SAMPLES);
            let to = (end + 1 + PAD_SAMPLES).min(samples.len());
            samples[from..to].to_vec()
        }
        _ => samples.to_vec(),
    }
}

/// Filter out classic Whisper silence-hallucination stubs on local Whisper chunks.
pub(crate) fn is_whisper_hallucination(text: &str, chunk_rms: f32) -> bool {
    let trimmed = text.trim();
    if trimmed.is_empty() {
        return true;
    }
    let lower = trimmed.to_ascii_lowercase();
    let stripped = lower
        .trim_matches(|c: char| matches!(c, '.' | '!' | '?' | ',' | ' ' | '♪' | '-'))
        .trim();
    if stripped.is_empty() {
        return true;
    }

    // Always drop explicit Whisper non-speech marker tokens
    if matches!(
        stripped,
        "[blank_audio]"
            | "(blank audio)"
            | "[music]"
            | "(music)"
            | "[applause]"
            | "(applause)"
            | "[silence]"
            | "(silence)"
            | "music"
    ) {
        return true;
    }

    // Drop common YouTube/silence hallucination phrases on low-energy or short silence chunks
    let is_stub_phrase = matches!(
        stripped,
        "thank you"
            | "thanks"
            | "thanks for watching"
            | "thank you for watching"
            | "please subscribe"
            | "subscribe"
            | "you"
            | "bye"
            | "mbc news"
    ) || stripped.starts_with("subtitles by")
        || stripped.starts_with("translated by");

    is_stub_phrase && chunk_rms < 0.03
}

pub(crate) fn stitch_chunk_texts(chunks: &[String]) -> String {
    chunks
        .iter()
        .map(|s| s.trim())
        .filter(|s| !s.is_empty())
        .collect::<Vec<_>>()
        .join(" ")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn trims_leading_and_trailing_silence_while_preserving_padding() {
        let mut audio = vec![0.0f32; 16_000]; // 1s leading silence
        audio.extend(vec![0.25f32; 3_200]); // 200ms speech
        audio.extend(vec![0.0f32; 16_000]); // 1s trailing silence

        let trimmed = trim_silence_16k(&audio);
        // 150ms lead pad + 200ms speech + 150ms tail pad = 8,000 samples (0.5s)
        assert_eq!(trimmed.len(), 8_000);
        assert!(trimmed.iter().any(|&s| s > 0.2));
    }

    #[test]
    fn local_vad_chunker_segments_pauses_discards_short_blips_and_force_splits_at_22s() {
        let mut chunker = LocalVadChunker::new();

        // 1. Short 160ms noise blip (< 300ms voiced) followed by 800ms silence -> discarded!
        let blip = vec![0.2f32; 2_560];
        let silence = vec![0.0f32; 12_800];
        assert!(chunker.push_samples(&blip).is_empty());
        assert!(chunker.push_samples(&silence).is_empty());

        // 2. Real 1.0s speech segment + 0.7s silence -> emits 1 chunk with pre-roll!
        let speech = vec![0.25f32; 16_000];
        assert!(chunker.push_samples(&speech).is_empty());
        let emitted = chunker.push_samples(&silence);
        assert_eq!(emitted.len(), 1);
        assert!(emitted[0].len() > 16_000);

        // 3. Continuous 23s speech without pause -> force-splits at 22s!
        let long_speech = vec![0.2f32; 16_000 * 23];
        let split_chunks = chunker.push_samples(&long_speech);
        assert_eq!(split_chunks.len(), 1);
        assert!(split_chunks[0].len() >= LocalVadChunker::MAX_CHUNK_SAMPLES);
    }

    #[test]
    fn hallucination_guard_filters_silence_stubs_while_preserving_real_speech() {
        assert!(is_whisper_hallucination("[BLANK_AUDIO]", 0.2));
        assert!(is_whisper_hallucination("(music)", 0.2));
        assert!(is_whisper_hallucination("Thank you.", 0.01));
        assert!(is_whisper_hallucination("Thanks for watching.", 0.015));
        assert!(is_whisper_hallucination("   ...  ", 0.1));

        // Real loud "Thank you." or normal mixed Bangla+English must NOT be dropped
        assert!(!is_whisper_hallucination("Thank you.", 0.12));
        assert!(!is_whisper_hallucination("আজকে deploy করবো।", 0.01));
    }

    #[test]
    fn silence_auto_stop_fires_after_3s_in_toggle_mode_and_is_suppressed_in_hold_to_talk() {
        // Toggle mode + auto_stop_on_pause enabled
        let mut toggle_tracker = SilenceAutoStopTracker::new(true, TriggerMode::Toggle);
        // Pure silence before speech must never trigger
        for _ in 0..100 {
            assert!(!toggle_tracker.push_level(0.01));
        }
        // Detected speech (>= 3 ticks) arms the tracker
        for _ in 0..4 {
            assert!(!toggle_tracker.push_level(0.35));
        }
        // 59 quiet ticks (2.95s) must not trigger yet
        for _ in 0..59 {
            assert!(!toggle_tracker.push_level(0.02));
        }
        // 60th quiet tick (3.0s) fires once
        assert!(toggle_tracker.push_level(0.02));
        // Does not fire a second time
        assert!(!toggle_tracker.push_level(0.02));

        // HoldToTalk strictly suppresses auto-stop even when auto_stop_on_pause == true
        let mut hold_tracker = SilenceAutoStopTracker::new(true, TriggerMode::HoldToTalk);
        for _ in 0..5 {
            assert!(!hold_tracker.push_level(0.4));
        }
        for _ in 0..100 {
            assert!(!hold_tracker.push_level(0.01));
        }

        // Disabled auto-stop never fires
        let mut disabled_tracker = SilenceAutoStopTracker::new(false, TriggerMode::Toggle);
        for _ in 0..5 {
            assert!(!disabled_tracker.push_level(0.4));
        }
        for _ in 0..100 {
            assert!(!disabled_tracker.push_level(0.01));
        }
    }
}
