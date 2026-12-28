# Local (Offline) ASR Models Research for Kotha (`কথা`)

**Date:** 2026-12-28  
**Target App:** Kotha (`কথা`) — Tauri v2 + pure Rust Windows desktop app (`whisper-rs 0.16` with Vulkan GPU + CPU fallback, `sherpa-onnx 2.0` for speaker diarization, ~15–25 MB installer with on-demand in-app model downloads)  
**Target Hardware:** NVIDIA GeForce RTX 3060 Laptop (6 GB VRAM) via Vulkan, plus x86-64 CPU fallback; isolated child worker process (`kotha-whisper-worker`) terminating on idle for 0 MB VRAM / D3cold dGPU sleep.

---

## 1. Executive Summary & Recommended Model Lineup

No single offline model currently wins all four categories simultaneously. Specifically, **Bangla-only fine-tunes** dramatically outperform stock OpenAI Whisper on pure Bengali (15.9%–20% WER vs. 78.8%–96% WER), but they are trained strictly on Bengali-script corpora and drop or transliterate English words during code-switching. Conversely, **stock multilingual Whisper (`large-v3-turbo` / `large-v3`)** is the best local `whisper-rs` option for mixed-script `বাংলা` + English code-switching, while **Distil-Whisper v3.5** and **`.en` quantized models** dominate fast English-only inference.

| Use Case | Primary Pick (`whisper-rs` GGML) | Size (Disk) | Quant | License | Why / Key Trade-off |
| :--- | :--- | :--- | :--- | :--- | :--- |
| **1. Conversational Bangladeshi Bangla (Bangla-only)** | `bengaliAI/tugstugi_bengaliai-asr_whisper-medium` via **`winshades/bengaliai-whisper-medium-ggml`** (`q5_0`) or **`SayedShaun/bengali-whisper-medium-ggml`** (`q8_0`) | 539 MB (`q5_0`) / 823 MB (`q8_0`) | `q5_0` or `q8_0` | Apache-2.0 | 1st-place Bengali.AI Kaggle ASR weights; **15.9%–20% WER** on FLEURS vs. **96%** for stock `large-v3-turbo`. **Requires `no_timestamps = true`** in `whisper-rs`; emits no punctuation; Bengali-only. |
| **2. Fast Conversational English (English-only)** | **`distil-whisper/distil-large-v3.5-ggml`** (`ggml-model.bin`) or **`ggml-large-v3-turbo-q5_0.bin`** | 1.52 GB (`f16`) / 574 MB (`q5_0`) | `f16` / `q5_0` | MIT | `distil-large-v3.5` has only 2 decoder layers (**1.46× faster** than `large-v3-turbo`, **7.08% OOD short-form WER**). For 3-hour English meetings, `large-v3-turbo-q5_0` wins on long-form WER (**10.25%** vs. **11.39%**) at ~1/3 the disk size. |
| **3. Bangla + English Code-Switching (`বাংলা` + English)** | **`ggml-large-v3-turbo-q5_0.bin`** (default) / **`ggml-large-v3-turbo-q8_0.bin`** (higher fidelity) / **`ggml-large-v3-q5_0.bin`** (meetings) | 574 MB / 874 MB / 1.08 GB | `q5_0` / `q8_0` | MIT | Preserves mixed-script `বাংলা` + Latin English tokens (unlike Bengali-only fine-tunes). Still trails cloud Tier 1 (`gemini-transcribe-live-1`) on casual Bangladeshi Banglish; mitigate with `translate = false` + mixed-script `initial_prompt`. |
| **4. Fastest Execution (GPU & CPU Fallback)** | **GPU (RTX 3060 Vulkan):** `ggml-large-v3-turbo-q5_0.bin` (multilingual) or `distil-large-v3.5` (English)<br>**CPU-only English:** `ggml-small.en-q5_1.bin` / `ggml-base.en-q5_1.bin`<br>**CPU-only Bangla (future `sherpa-onnx`):** `SayedShaun/bangla-zipformer-onnx` (`int8`) | 574 MB / 190 MB / 59.7 MB / 71 MB | `q5_0` / `q5_1` / `int8` | MIT / CC BY-SA 4.0 | `large-v3-turbo` prunes decoder layers from 32 → 4 (~6–8× faster than `large-v3`, fits easily in 6 GB VRAM). On CPU-only hardware, `small.en-q5_1` (190 MB) and `base.en-q5_1` (59.7 MB) run comfortably faster than real-time. |

---

## 2. Category Deep Dive (Primary-Source Evidence)

### 2.1 Conversational Bangladeshi Bengali (Bangla-Only)

#### Why Stock OpenAI Whisper Models Underperform on Pure Bangla
Primary-source evaluations show that unmodified multilingual Whisper models suffer high Word Error Rates (WER) on Bengali:
- **Common Voice 21.0 Bengali (`9,363` test clips):** On `mozilla-ai/whisper-large-v3-turbo-bn`'s official evaluation card, baseline stock `openai/whisper-large-v3-turbo` scored **78.84% Normalized WER** (**107.03% Orthographic WER**, 62.52% Normalized CER), whereas fine-tuning on 21,409 Bengali Common Voice samples dropped it to **11.05% Normalized WER** (**26.44% Orthographic WER**, 6.06% Normalized CER).  
  Source: [mozilla-ai/whisper-large-v3-turbo-bn](https://huggingface.co/mozilla-ai/whisper-large-v3-turbo-bn)
- **FLEURS Bengali (`25` test clips via `whisper.cpp`):** WinShades measured stock `ggml-base-q5_1` at **110% WER** and stock `ggml-large-v3-turbo-q5_0` at **96% WER**, compared to **19% WER (f16)** and **20% WER (q5_0)** for `bengaliAI/tugstugi_bengaliai-asr_whisper-medium`.  
  Source: [winshades/bengaliai-whisper-medium-ggml](https://huggingface.co/winshades/bengaliai-whisper-medium-ggml)

#### Best Local Bangla-Only Model: `bengaliAI/tugstugi_bengaliai-asr_whisper-medium`
- **Provenance:** Fine-tune of `openai/whisper-medium` (769M params) trained by Erdene-Ochir Tuguldur (`tugstugi`, team Chimege) as the ASR half of the **1st-place solution** in the [Bengali.AI Speech Recognition](https://www.kaggle.com/competitions/bengaliai-speech) Kaggle competition (0.312 public / 0.372 private WER on out-of-distribution Bangladeshi regional speech). Mirrored at [`bengaliAI/tugstugi_bengaliai-asr_whisper-medium`](https://huggingface.co/bengaliAI/tugstugi_bengaliai-asr_whisper-medium) under **Apache-2.0**.  
  Sources: [SayedShaun/bengali-whisper-medium](https://huggingface.co/SayedShaun/bengali-whisper-medium), [bengaliAI/tugstugi_bengaliai-asr_whisper-medium](https://huggingface.co/bengaliAI/tugstugi_bengaliai-asr_whisper-medium)
- **Measured `whisper.cpp` GGML Benchmarks:**
  - `bhaskaro/ainotes-whisper-bengali-medium-q5_1` (`q5_1`, 586.6 MB) measured via `whisper.cpp` (`no_timestamps`, greedy decoding): **15.9% WER / 4.6% CER** on FLEURS `bn_in` (128 clips) and **10.3% WER** on AI4Bharat Kathbath, versus **43.4% WER** and **32.3% WER** for a small Bengali model.  
    Source: [bhaskaro/ainotes-whisper-bengali-medium-q5_1](https://huggingface.co/bhaskaro/ainotes-whisper-bengali-medium-q5_1)
  - `winshades/bengaliai-whisper-medium-ggml` (`q5_0`, 539.3 MB) measured via `whisper.cpp` on FLEURS (25 clips): **20% WER** (vs. 19% at `f16` — only 1 percentage point quantization loss for 65% smaller size).  
    Source: [winshades/bengaliai-whisper-medium-ggml](https://huggingface.co/winshades/bengaliai-whisper-medium-ggml)
  - `Arefxp/protiddhoni-bangla-whisper-medium-ggml` (`q8_0`, 823.4 MB): matches the unquantized model on their internal Bangla test set (**4.0% WER / 0.9% CER**).  
    Source: [Arefxp/protiddhoni-bangla-whisper-medium-ggml](https://huggingface.co/Arefxp/protiddhoni-bangla-whisper-medium-ggml)

#### Comparison of Pre-Converted Bengali.AI GGML Hugging Face Repos
All five community GGML repos below convert the **exact same upstream weights** (`bengaliAI/tugstugi_bengaliai-asr_whisper-medium`, Apache-2.0) using `whisper.cpp`'s `convert-h5-to-ggml.py` and `whisper-quantize` — confirmed by identical byte sizes across independent conversions (`f16` = `1,533,808,263` bytes; `q8_0` = `823,414,983` bytes; `q5_0` = `539,257,671` bytes):

| Repo | Available Quants | Exact Byte Sizes | Provenance / Notes |
| :--- | :--- | :--- | :--- |
| **`winshades/bengaliai-whisper-medium-ggml`** | `q5_0` | `539,257,671` (514 MiB / 539 MB) | **Best documented `q5_0`:** pins upstream commit `da605cc...`, `whisper.cpp` commit `d09f61a`, `whisper-quantize` `b5130`, and publishes SHA-256 `2c64c7f1e2c8f2417ed1fe5b78c7238933c00a2cdc2ef33e7087a95475256605`. |
| **`SayedShaun/bengali-whisper-medium-ggml`** | `f16`, `q8_0`, `q6_k`, `q4_0`, `q2_k` | `1,533,808,263` / `823,414,983` / `639,896,719` / `444,538,567` / `266,940,247` | **Best multi-quant menu** (`q8_0` near-lossless, `q6_k` strong quality-per-byte). Explicitly warns that `q2_k` hallucinates/drops words on low-resource fine-tunes. |
| **`Arefxp/protiddhoni-bangla-whisper-medium-ggml`** | `q8_0` | `823,414,983` (785 MiB / 823 MB) | Byte-identical size to SayedShaun's `q8_0`. Powers the offline Bangla dictation app প্রতিধ্বনি (Protiddhoni). |
| **`tastudioby0mf99/tas-bangla-whisper`** | `f16`, `q5_0` (+ `BanglaASR` small) | `1,533,808,263` / `539,257,671` | Byte-identical `q5_0` size to WinShades; also bundles smaller `bangla-speech-processing/BanglaASR` (Whisper small, MIT, 175 MB `q5_0`). |
| **`bhaskaro/ainotes-whisper-bengali-medium-q5_1`** | `q5_1` | `586,617,206` (559 MiB / 587 MB) | Verified token table byte-for-byte against `ggerganov`'s GGML; documents the critical `no_timestamps` requirement. |

#### Critical Implementation Caveats for `bengaliAI/tugstugi_bengaliai-asr_whisper-medium` in Kotha
1. **`no_timestamps` MUST be enabled (`params.set_no_timestamps(true)`):** The Bengali.AI competition fine-tune was trained with timestamp prediction disabled, leaving timestamp tokens untrained. `bhaskaro/ainotes-whisper-bengali-medium-q5_1` documents that leaving timestamps enabled causes `whisper.cpp` to derail into fluent, unrelated hallucinations. **Action for Kotha:** `src-tauri/src/bin/kotha-whisper-worker.rs` currently does not call `params.set_no_timestamps(true)` — this must be set for Bengali.AI models (which also makes it best suited for **dictation** rather than timestamped 3-hour meetings unless audio is VAD-chunked externally).
2. **Bengali-only (no English code-switching):** `SayedShaun/bengali-whisper-medium` explicitly lists *"Bengali only"* under Limitations. English words spoken inside Bangla sentences are either dropped or phonetically transliterated into Bengali script.
3. **No punctuation:** The ASR model outputs unpunctuated Bengali text (`SayedShaun/bengali-whisper-medium` pairs it with a separate MuRIL punctuation restorer, `asr-punctuation-restore-bn`).
4. **Unicode NFC normalization:** The model emits precomposed Bengali characters (`য়`, `ড়`, `ঢ়`) that some corpora encode as base + nukta; applying NFC normalization ensures consistent string handling.
5. **Notable PyTorch-only watch item:** `mozilla-ai/whisper-large-v3-turbo-bn` (Apache-2.0, `model.safetensors` 3.24 GB, **11.05% Normalized WER** on Common Voice 21.0 Bengali) and `banglabridge/large-v3-turbo-bn` (Apache-2.0, 23.7% WER on CV 17.0) are faster 4-decoder-layer `large-v3-turbo` Bengali fine-tunes, but neither publishes pre-converted GGML weights yet. They are also Bengali-only.

---

### 2.2 Fast, Conversational English (English-Only)

Primary-source benchmarks from [`distil-whisper/distil-large-v3.5`](https://huggingface.co/distil-whisper/distil-large-v3.5) (evaluated across the 7 Open ASR Leaderboard short-form datasets and 5 long-form datasets):

| Model | Params | Decoder Layers | Rel. Speed (RTFx) | Short-Form OOD WER | Long-Form OOD WER | GGML File Size | License |
| :--- | :---: | :---: | :---: | :---: | :---: | :---: | :---: |
| `openai/whisper-large-v3` | 1,550M | 32 | ~0.2× | 7.12% | — | 3.10 GB (`f16`) / 1.08 GB (`q5_0`) | MIT |
| `openai/whisper-large-v3-turbo` | 809M | 4 | 1.0× | 7.30% | **10.25%** | 1.62 GB (`f16`) / **574 MB (`q5_0`)** | MIT |
| `distil-whisper/distil-large-v3` | 756M | 2 | 1.44× | 7.53% | 11.60% | 1.52 GB (`f16`) | MIT |
| **`distil-whisper/distil-large-v3.5`** | 756M | 2 | **1.46×** | **7.08%** | 11.39% | 1.52 GB (`f16`) | MIT |

- **Official `whisper.cpp` GGML support:** Both [`distil-whisper/distil-large-v3-ggml`](https://huggingface.co/distil-whisper/distil-large-v3-ggml) (`ggml-distil-large-v3.bin`, 1.52 GB) and [`distil-whisper/distil-large-v3.5-ggml`](https://huggingface.co/distil-whisper/distil-large-v3.5-ggml) (`ggml-model.bin`, 1.52 GB) are officially maintained by the Distil-Whisper team and run natively in `whisper.cpp` / `whisper-rs`.
- **Key takeaway for Kotha:**
  - For **short English dictation** on RTX 3060 Vulkan: `distil-large-v3.5` is ~1.46× faster than `large-v3-turbo` and slightly more accurate (7.08% vs. 7.30% OOD WER; 14.63% vs. 16.13% on AMI conversational meetings). However, the official GGML is `f16` only (1.52 GB) — there is no official `q5_0` release yet.
  - For **3-hour English meetings** or **smaller disk footprint**: `ggml-large-v3-turbo-q5_0.bin` (574 MB) is already in Kotha's catalog, beats `distil-large-v3.5` on long-form OOD WER (10.25% vs. 11.39%), and handles multilingual audio too.
  - For **CPU-only English fallback**: `ggml-small.en-q5_1.bin` (190 MB) and `ggml-base.en-q5_1.bin` (59.7 MB) from [`ggerganov/whisper.cpp`](https://huggingface.co/ggerganov/whisper.cpp) are MIT-licensed, English-specialized, and run smoothly on any laptop CPU.

---

### 2.3 Bangla + English Code-Switching (`বাংলা` + English Mixed-Script)

This is Kotha's signature workload — and the hardest category for local offline ASR:
- **Why Bengali-only fine-tunes fail at code-switching:** Models like `bengaliAI/tugstugi_bengaliai-asr_whisper-medium` and `mozilla-ai/whisper-large-v3-turbo-bn` are fine-tuned exclusively on Bengali-script transcripts. When a Bangladeshi speaker says *"আজকের deployment টা production এ push করেছি"*, Bengali-only fine-tunes tend to transliterate *"deployment"*, *"production"*, and *"push"* into Bengali script (`ডিপ্লয়মেন্ট`, `প্রোডাকশন`) or drop them.
- **Best Local `whisper-rs` Models for Code-Switching:**
  1. **`ggml-large-v3-turbo-q5_0.bin` (574 MB) / `ggml-large-v3-turbo-q8_0.bin` (874 MB):** Retains `large-v3`'s full 32-layer multilingual encoder trained on >5M hours of weakly supervised multilingual speech, with 4 pruned decoder layers fine-tuned for 2 epochs on multilingual transcription data (excluding translation). Sources: [openai/whisper-large-v3-turbo](https://huggingface.co/openai/whisper-large-v3-turbo), [openai/whisper#2363](https://github.com/openai/whisper/discussions/2363).
  2. **`ggml-large-v3-q5_0.bin` (1.08 GB):** Full 32-layer decoder; ~6–8× slower than `turbo`, but offers stronger decoding stability on difficult mixed-language meeting segments where 4 decoder layers hallucinate or flip scripts.
- **Known Limitations of Local Whisper on Bangla+English Code-Switching:**
  - Stock Whisper's base Bengali accuracy is significantly weaker than its English accuracy (see §2.1), and Whisper predicts a single language token per 30-second window.
  - **Best practices in Kotha's `kotha-whisper-worker.rs`:**
    - Keep `params.set_translate(false)` (already implemented in Kotha) so Bengali segments are never translated to English.
    - Use `params.set_initial_prompt(...)` with a short mixed-script Bengali + English prompt containing domain terms (e.g., *"আজকের meeting এ API, deployment, React, database নিয়ে কথা বলব।"*) — Whisper's decoder conditions on the prompt's script mix and vocabulary.
    - Keep **Cloud Tier 1 (`gemini-transcribe-live-1`) / Tier 2 (`gemini-transcribe-1`)** as the primary path for daily Banglish code-switching dictation, positioning local `large-v3-turbo` as the private/offline fallback (exactly matching `HANDOFF.md`).

---

### 2.4 Fastest Execution on Consumer Windows Hardware (RTX 3060 6 GB Vulkan + CPU Fallback)

#### Official `whisper.cpp` Memory Footprint
From [`ggml-org/whisper.cpp`](https://github.com/ggml-org/whisper.cpp#memory-usage) (`f16` unquantized baselines):

| Architecture | Disk (`f16`) | Runtime RAM/VRAM (`f16`) | Quantized Disk (`q5_0` / `q5_1`) | Fits RTX 3060 (6 GB VRAM)? |
| :--- | :---: | :---: | :---: | :---: |
| `tiny` / `tiny.en` | 75 MiB | ~273 MB | 32.2 MB (`q5_1`) | Yes (trivial) |
| `base` / `base.en` | 142 MiB | ~388 MB | 59.7 MB (`q5_1`) | Yes (trivial) |
| `small` / `small.en` | 466 MiB | ~852 MB | 190.1 MB (`q5_1`) | Yes (trivial) |
| `medium` / Bengali.AI `medium` | 1.5 GiB | ~2.1 GB | 539.3 MB (`q5_0`) | Yes (~1.2–2.1 GB VRAM) |
| `large-v3-turbo` (32 enc / 4 dec) | 1.5 GiB | ~2.0–3.5 GB | 574.0 MB (`q5_0`) | **Yes — sweet spot** |
| `distil-large-v3.5` (32 enc / 2 dec) | 1.42 GiB | ~2.0–3.0 GB | *(f16 only officially)* | Yes |
| `large-v3` (32 enc / 32 dec) | 2.9 GiB | ~3.9 GB | 1.08 GB (`q5_0`) | Yes (tighter at `f16`; comfortable at `q5_0`) |

#### Quantization Trade-offs (`whisper.cpp` / `whisper-rs`)
- **`q5_0` / `q5_1`:** Best default balance of VRAM, download size (~35% of `f16`), and accuracy (WinShades measured only +1% WER difference vs. `f16` on Bengali.AI medium). `ggerganov/whisper.cpp` uses `q5_1` for `tiny`/`base`/`small` and `q5_0` for `medium`/`large-*`.
- **`q8_0`:** Near-lossless (~54% of `f16`); ideal when disk space (~820–874 MB) is not a concern and maximum Bangla character accuracy is desired.
- **`q6_k` / `q4_0`:** Available in `SayedShaun/bengali-whisper-medium-ggml`; `q6_k` (640 MB) offers a strong middle ground; `q4_0` (445 MB) helps CPU-only machines.
- **`q2_k`:** **Avoid** — `SayedShaun/bengali-whisper-medium-ggml` explicitly warns that 2-bit quantization on a low-resource Bengali fine-tune causes hallucinations and dropped words.

---

## 3. Non-Whisper Local ASR Alternatives & Runtime Compatibility

Kotha links two native inference engines in `src-tauri/Cargo.toml`:
1. **`whisper-rs 0.16` (Vulkan + CPU)** — only loads `whisper.cpp` GGML `.bin` files.
2. **`sherpa-onnx 2.0` (ONNX Runtime)** — currently used for `pyannote` speaker diarization, so adding an ONNX ASR model later would **not** bloat the installer with a new runtime, though it would require new Rust inference code.

Evaluation of leading non-Whisper local ASR models against primary model cards:

| Model | Primary Source & License | Languages Supported | Bangla Support? | Compatibility & Verdict for Kotha |
| :--- | :--- | :--- | :---: | :--- |
| **NVIDIA Parakeet TDT 0.6B v2** | [`nvidia/parakeet-tdt-0.6b-v2`](https://huggingface.co/nvidia/parakeet-tdt-0.6b-v2) (CC-BY-4.0) | English (`en`) only | **No** | Not compatible with `whisper-rs` (NeMo/ONNX via `sherpa-onnx`). Top-tier English-only accuracy & speed, but adds code complexity and gives zero Bengali support. |
| **NVIDIA Parakeet TDT 0.6B v3** | [`nvidia/parakeet-tdt-0.6b-v3`](https://huggingface.co/nvidia/parakeet-tdt-0.6b-v3) (CC-BY-4.0) | 25 European languages (`en, es, fr, de, ru, uk, ...`) | **No** | Not compatible with `whisper-rs`. Explicitly excludes South Asian / Indic languages including Bengali. |
| **FunAudioLLM SenseVoiceSmall** | [`FunAudioLLM/SenseVoiceSmall`](https://huggingface.co/FunAudioLLM/SenseVoiceSmall) (FunAudioLLM custom license) | `zh, en, ja, ko, yue` (5 East Asian + English) | **No** | Not compatible with `whisper-rs` (runs in `sherpa-onnx`). Ultra-fast for Chinese/English, but **does not support Bengali**. |
| **Moonshine Base** | [`moonshine-ai/moonshine-base`](https://huggingface.co/moonshine-ai/moonshine-base) (MIT) | English (`en`) only | **No** | Not compatible with `whisper-rs` (runs in `sherpa-onnx` / ONNX). Variable-length encoder is great for short English dictation on CPU, but no Bengali support. |
| **Bangla Zipformer2 ONNX** | [`SayedShaun/bangla-zipformer-onnx`](https://huggingface.co/SayedShaun/bangla-zipformer-onnx) (CC BY-SA 4.0) | Bengali (`bn`) only | **Yes** | **Notable future option for `sherpa-onnx`:** 65.5M params, **`int8` = 71 MB**, **62 ms/clip on CPU** (4 threads, beam search), **14.4% WER / 4.3% CER**. Caveats: Bengali-only (no code-switching), ~20s max clip length, **CC BY-SA 4.0** share-alike license. |
| **Sherpa-ONNX Streaming Zipformer BN** | [`k2-fsa/sherpa-onnx` ASR Releases](https://github.com/k2-fsa/sherpa-onnx/releases/tag/asr-models) (`sherpa-onnx-streaming-zipformer-bn-vosk-2026-02-09`) | Bengali (`bn`) only | **Yes** | True real-time streaming Bengali on CPU via `sherpa-onnx`, but Bengali-only and requires a separate streaming transducer pipeline. |

**Conclusion on non-Whisper models:** Keep `whisper-rs` (Vulkan + CPU) as Kotha's single unified local ASR engine for now. None of Parakeet, SenseVoice, or Moonshine support Bengali. Only `SayedShaun/bangla-zipformer-onnx` (via Kotha's existing `sherpa-onnx` crate) is worth bookmarking as a future ultra-fast CPU-only Bangla dictation add-on if CC BY-SA 4.0 compliance is acceptable.

---

## 4. Verified Direct Hugging Face Download URLs

Every URL below was verified on **2026-12-28** via `curl.exe -sI -L` and resolved cleanly (`HTTP/1.1 302 Found -> HTTP/1.1 200 OK`) with exact `Content-Length` byte counts:

| Model / Role | Quant | Exact Size | License | Direct Download URL (Verified HTTP 200) |
| :--- | :--- | :---: | :---: | :--- |
| **Whisper Large v3 Turbo** (Code-Switch Default) | `q5_0` | 574,041,195 B (547 MiB) | MIT | `https://huggingface.co/ggerganov/whisper.cpp/resolve/main/ggml-large-v3-turbo-q5_0.bin` |
| **Whisper Large v3 Turbo** (Code-Switch HQ) | `q8_0` | 874,188,075 B (834 MiB) | MIT | `https://huggingface.co/ggerganov/whisper.cpp/resolve/main/ggml-large-v3-turbo-q8_0.bin` |
| **Whisper Large v3 Turbo** (FP16) | `f16` | 1,624,555,275 B (1.51 GiB) | MIT | `https://huggingface.co/ggerganov/whisper.cpp/resolve/main/ggml-large-v3-turbo.bin` |
| **Whisper Large v3** (Max Multilingual Meetings) | `q5_0` | 1,081,140,203 B (1.01 GiB) | MIT | `https://huggingface.co/ggerganov/whisper.cpp/resolve/main/ggml-large-v3-q5_0.bin` |
| **Whisper Large v3** (FP16) | `f16` | 3,095,033,483 B (2.88 GiB) | MIT | `https://huggingface.co/ggerganov/whisper.cpp/resolve/main/ggml-large-v3.bin` |
| **Whisper Medium** (Multilingual CPU Fallback) | `q5_0` | 539,212,467 B (514 MiB) | MIT | `https://huggingface.co/ggerganov/whisper.cpp/resolve/main/ggml-medium-q5_0.bin` |
| **Distil-Whisper Large v3.5** (Fastest High-Accuracy EN) | `f16` | 1,519,521,155 B (1.42 GiB) | MIT | `https://huggingface.co/distil-whisper/distil-large-v3.5-ggml/resolve/main/ggml-model.bin` |
| **Distil-Whisper Large v3** (EN) | `f16` | 1,519,521,155 B (1.42 GiB) | MIT | `https://huggingface.co/distil-whisper/distil-large-v3-ggml/resolve/main/ggml-distil-large-v3.bin` |
| **Whisper Small.en** (Fast CPU EN) | `q5_1` | 190,098,681 B (181 MiB) | MIT | `https://huggingface.co/ggerganov/whisper.cpp/resolve/main/ggml-small.en-q5_1.bin` |
| **Whisper Base.en** (Ultra-Fast CPU EN) | `q5_1` | 59,721,011 B (57 MiB) | MIT | `https://huggingface.co/ggerganov/whisper.cpp/resolve/main/ggml-base.en-q5_1.bin` |
| **Bengali.AI Whisper Medium** (WinShades, SHA-256 verified) | `q5_0` | 539,257,671 B (514 MiB) | Apache-2.0 | `https://huggingface.co/winshades/bengaliai-whisper-medium-ggml/resolve/main/ggml-bengaliai-whisper-medium-q5_0.bin` |
| **Bengali.AI Whisper Medium** (SayedShaun HQ) | `q8_0` | 823,414,983 B (785 MiB) | Apache-2.0 | `https://huggingface.co/SayedShaun/bengali-whisper-medium-ggml/resolve/main/ggml-model-q8_0.bin` |
| **Bengali.AI Whisper Medium** (SayedShaun K-quant) | `q6_k` | 639,896,719 B (610 MiB) | Apache-2.0 | `https://huggingface.co/SayedShaun/bengali-whisper-medium-ggml/resolve/main/ggml-model-q6_k.bin` |
| **Bengali.AI Whisper Medium** (SayedShaun CPU) | `q4_0` | 444,538,567 B (424 MiB) | Apache-2.0 | `https://huggingface.co/SayedShaun/bengali-whisper-medium-ggml/resolve/main/ggml-model-q4_0.bin` |
| **Bengali.AI Whisper Medium** (SayedShaun FP16) | `f16` | 1,533,808,263 B (1.43 GiB) | Apache-2.0 | `https://huggingface.co/SayedShaun/bengali-whisper-medium-ggml/resolve/main/ggml-model-f16.bin` |
| **Bengali.AI Whisper Medium** (Arefxp / Protiddhoni) | `q8_0` | 823,414,983 B (785 MiB) | Apache-2.0 | `https://huggingface.co/Arefxp/protiddhoni-bangla-whisper-medium-ggml/resolve/main/ggml-bangla-medium-q8_0.bin` |
| **Bengali.AI Whisper Medium** (TAS Bangla) | `q5_0` | 539,257,671 B (514 MiB) | Apache-2.0 | `https://huggingface.co/tastudioby0mf99/tas-bangla-whisper/resolve/main/ggml-bangla-medium-q5.bin` |
| **Bengali.AI Whisper Medium** (TAS Bangla FP16) | `f16` | 1,533,808,263 B (1.43 GiB) | Apache-2.0 | `https://huggingface.co/tastudioby0mf99/tas-bangla-whisper/resolve/main/ggml-bangla-medium.bin` |
| **Bengali.AI Whisper Medium** (Bhaskaro / AINotes) | `q5_1` | 586,617,206 B (559 MiB) | Apache-2.0 | `https://huggingface.co/bhaskaro/ainotes-whisper-bengali-medium-q5_1/resolve/main/ggml-model.bin` |

---

## 5. Actionable Recommendations for Kotha's Codebase

1. **Upgrade `bengaliai-whisper-medium` in [`src-tauri/src/models.rs`](file:///c:/Users/princ/Documents/whisper-suite-rust/src-tauri/src/models.rs) from manual drop-in (`download_url: None`) to 1-click download:**
   - Recommended primary URL: `winshades/bengaliai-whisper-medium-ggml` (`q5_0`, 539 MB, SHA-256 published) or `SayedShaun/bengali-whisper-medium-ggml` (`q8_0`, 823 MB, near-lossless). Pin a specific Hugging Face revision commit hash if you want supply-chain immutability.
2. **Add `no_timestamps` support in [`src-tauri/src/bin/kotha-whisper-worker.rs`](file:///c:/Users/princ/Documents/whisper-suite-rust/src-tauri/src/bin/kotha-whisper-worker.rs):**
   - Pass `no_timestamps: true` (calling `params.set_no_timestamps(true)`) whenever the selected model is `bengaliai-whisper-medium` (or for all single-shot dictation calls), preventing untrained timestamp tokens from derailing decoding.
3. **Add `distil-large-v3.5` (or `small.en-q5_1`) to the optional catalog** for users who want dedicated English-only speed, and optionally add `large-v3-turbo-q8_0` (874 MB) as a higher-fidelity local code-switching option alongside `large-v3-turbo-q5_0` (574 MB).
4. **Normalize Bengali output to Unicode NFC** in Rust (e.g., `unicode-normalization` crate) before pasting or saving transcripts from `bengaliai-whisper-medium`.
