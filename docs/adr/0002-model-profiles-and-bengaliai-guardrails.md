# Offline Model Profiles & Bengali.AI Inference Guardrails

We expanded Kotha's offline catalog into role-based **Model Profiles** (all 1-click downloadable in Settings) and centralized model-specific inference rules inside the catalog rather than scattering model-ID string checks across dictation, meetings, and the **Local GPU Worker**.

Primary-source benchmarks (see [local-asr-models.md](../research/local-asr-models.md)) showed that no single offline GGML model wins every workload: `bengaliAI/tugstugi_bengaliai-asr_whisper-medium` drops Bengali WER from ~79–96% (stock Whisper) to ~15.9–20%, but its timestamp tokens were left untrained during fine-tuning (causing `whisper-rs` decoder derailment unless `no_timestamps = true`), it emits Bengali-only text with decomposed nukta sequences, and it drops/transliterates English during code-switching. Meanwhile, `large-v3-turbo-q5_0` remains the best local model for **Mixed-Script Output**, and `distil-large-v3.5` / `small.en-q5_1` dominate fast English-only dictation.

## Considered Options

- **Single universal local model (`large-v3-turbo-q5_0` only):** Rejected because pure conversational Bangladeshi Bengali suffers dramatically higher WER than the Bengali.AI fine-tune, and English-only users give up 1.46× GPU speed (`distil-large-v3.5`) or lightweight CPU speed (`small.en-q5_1`).
- **Manual drop-in for Bengali.AI (`download_url: None`):** Rejected because GitHub release users could not install Bengali.AI from inside Settings without hunting for GGML conversions and manually locating `%APPDATA%\com.enjin037.kotha\models`.
- **Single `q5_0` quantization for Bengali.AI only:** Rejected in favor of offering both near-lossless `q8_0` (~823 MB, under the existing `bengaliai-whisper-medium` ID) and unquantized `f16` (~1.53 GB, `bengaliai-whisper-medium-f16`) from `SayedShaun/bengali-whisper-medium-ggml` so RTX 3060 (6 GB VRAM) users get maximum Bangla fidelity.
- **Allowing Bengali.AI in timestamped Meeting Sessions:** Rejected because untrained timestamp tokens derail `whisper-rs` when timestamps are enabled, and disabling timestamps prevents segment alignment with `sherpa-onnx` speaker diarization.

## Consequences

- Every entry in `src-tauri/src/models.rs` is 1-click downloadable from Settings and carries an explicit `ModelInferenceProfile` (`role`, `language`, `supports_timestamps` with derived `no_timestamps()`, `normalize_nfc`, `default_prompt`).
- `kotha-whisper-worker` accepts `noTimestamps` on `Transcribe` / `TranscribeSegments` commands, applies `params.set_no_timestamps(true)` when requested, and applies Unicode NFC normalization when `normalizeNfc` is set.
- **Meeting Sessions** reject non-timestamped **Model Profiles** up front with an actionable error pointing to `large-v3-turbo-q5_0` or `large-v3-q5_0`.
- Existing `settings.json` files pointing at `bengaliai-whisper-medium` remain valid and map cleanly to the 1-click `q8_0` build (`bengaliai-whisper-medium.bin`).
