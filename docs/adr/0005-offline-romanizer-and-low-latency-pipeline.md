# ADR 0005: Offline Bangla Romanizer and Low-Latency Dictation Pipeline

- **Status:** Accepted
- **Date:** 2026-12-29

## Context

In `v0.5.1`, two dictation regressions surfaced in real usage:

1. **`OutputStyle::Romanized` emitted full `বাংলা` script**:
   - Local **Whisper** workers bypassed post-transcription formatting entirely because formatting was gated on `EngineKind::Cloud`.
   - On Cloud paths, `format_transcript_with_gemini` invoked `gemini-helium` without a low `thinking_level` over a cold HTTP client, adding an extra network round-trip and silently falling back to raw `বাংলা` on any HTTP error or timeout.
2. **Noticeable stop → paste latency**:
   - `gemini-transcribe-live-1` drained up to 4 seconds after `audioStreamEnd: true` waiting for `turnComplete`, even after finalized `inputTranscription` had already settled.
   - `gemini_unary.rs` and `llama_worker.rs` created a fresh `reqwest::Client` on every utterance (paying a new TLS handshake each time).
   - `paste.rs` blocked synchronously for 250 ms after `Ctrl+V` to restore the previous clipboard before emitting `dictation-completed` and hiding the **Floating HUD Pill**.
   - Local Whisper did not enable `flash_attn` and base64-encoded 32-bit `f32` PCM (2× the size of `i16` PCM).

## Decision

1. **Deterministic offline Bangla → Romanized transliterator (`src-tauri/src/romanize.rs`)**:
   - Convert `বাংলা` script runs to natural Bangladeshi colloquial phonetic Latin-script Bengali (with Bengali schwa-deletion and conjunct rules) in `< 0.1 ms` offline across **all** transcription tiers (Cloud Live, Cloud Unary, Local Whisper, and Local Gemma 4).
   - Skip the cloud LLM formatting round-trip when only `OutputStyle::Romanized` is active without **Cursor Mode**; still run the local romanizer as a final guarantee after any **Cursor Mode** cloud rewrite so `OutputStyle::Romanized` never leaks `বাংলা` script.
   - Route `OutputStyle::CleanBangla` to `language: Some("bn")` on Local Whisper as well.
2. **Low-latency stop → paste pipeline**:
   - Keep `gemini-transcribe-live-1` as Tier 1 Live Dictation, tighten connect/setup timeouts to `2.5s / 2.5s`, stream 80 ms PCM chunks, and settle `320 ms` after finalized `inputTranscription` arrives post-`audioStreamEnd` (capped at `2.4s`, with `latest_interim` fallback).
   - Reuse pooled HTTP/2 `reqwest::Client` instances (`OnceLock`) in `gemini_unary.rs` and `llama_worker.rs`, and pass `generation_config.thinking_level = "low"` to `gemini-helium` when **Cursor Mode** or `CleanBangla` formatting is active.
   - Enable `flash_attn(true)` and 16-bit PCM IPC (`audioI16B64`) in `kotha-whisper-worker`.
   - Move the 250 ms post-paste clipboard restore in `paste.rs` onto a background thread so HUD dismissal and completion return immediately after `Ctrl+V`.
   - Emit per-phase `[Kotha Latency]` logs (`mic_stop`, `live_ws`, `unary`, `local`, `format`, `paste`).

## Consequences

- **Positive:** `OutputStyle::Romanized` is instant (`< 0.1 ms`), 100% offline-capable, and consistent across Cloud, Whisper, and Gemma 4. Stop → paste latency drops by eliminating the 4s Live WS drain tail, per-utterance TLS handshakes, unnecessary LLM hops, and 250 ms synchronous clipboard restore blocking.
- **Trade-off:** Rule-based Bengali romanization prioritizes speed and offline determinism over context-sensitive LLM spelling for rare irregular words; if a user enables **Cursor Mode** alongside `romanized`, the LLM still rewrites tone/phrasing with `thinking_level: "low"` and the local romanizer guarantees Latin-only output.
