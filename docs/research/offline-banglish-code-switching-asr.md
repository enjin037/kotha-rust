# Offline Bangladeshi Bengali + English Code-Switching ASR Research (Kotha v0.4.0)

**Date:** 2026-12-28  
**Target App:** Kotha (`কথা`) — Tauri v2 + pure-Rust Windows desktop app (`whisper-rs 0.16` Vulkan + `sherpa-onnx 2.0`, ~15–25 MB installer, zero Python)  
**Target Hardware:** NVIDIA GeForce RTX 3060 Laptop (**6 GB VRAM**) on Windows x64 via Vulkan, plus CPU fallback; isolated child worker process exiting on idle for **0 MB idle VRAM** (Optimus D3cold sleep).  
**Related Prior Research:** [`docs/research/local-asr-models.md`](./local-asr-models.md), [`docs/adr/0002-model-profiles-and-bengaliai-guardrails.md`](../adr/0002-model-profiles-and-bengaliai-guardrails.md)

---

## 1. Executive Summary & Decision Matrix

Primary-source verification of official model cards, GitHub repositories, and `llama.cpp` source code **disqualifies two of the three initial candidates** (`Gemma 3n` and `Qwen3-ASR`) for Kotha v0.4.0, while uncovering a major 2026 alternative (**Gemma 4 E2B-it**, Apache 2.0, native `llama.cpp` audio) alongside **Dual-Pass Whisper + Local Small LLM Fuse**:

| Architecture | Bengali Audio Supported? | Code-Switching (`বাংলা` + EN)? | Windows Vulkan (`<=6 GB` VRAM)? | Est. 5–10s Clip Latency (RTX 3060) | License | Verdict for Kotha v0.4.0 |
| :--- | :---: | :---: | :---: | :---: | :---: | :--- |
| **1. Gemma 3n (E2B / E4B)** | Unverified (35 audio langs unlisted) | Untested | **NO** (`llama.cpp` explicitly skips Gemma 3n audio) | N/A | Gemma Terms (custom) | **DISQUALIFIED** — no `llama.cpp` audio support; superseded by Gemma 4 |
| **2. Qwen3-ASR (0.6B / 1.7B)** | **NO** (absent from official 30 langs) | **NO** (base bleeds Devanagari; BN fine-tunes break EN) | Yes (`llama.cpp` `qwen3a` & `sherpa-onnx`, ~2.4 GB) | ~0.5–1.0s | Apache-2.0 | **DISQUALIFIED** — no native Bengali; community BN fine-tunes are Bengali-only |
| **3. Dual-Pass Whisper + Local LLM Fuse** | **YES** (15.9–20% BN WER via Bengali.AI) | **YES** (BN draft + EN draft fused to Mixed-Script + punctuation) | **YES** (~3.7–4.5 GB w/ 1.7B–2.3B fuser; ~5.0–5.5 GB w/ 3B–4B) | ~1.4–3.0s | MIT + Apache-2.0 | **STRONG CONTENDER** — highest guaranteed Bangladeshi Bangla acoustic accuracy |
| **4. Gemma 4 E2B-it (Single-Pass Speech-LLM)** *(2026 bonus find)* | **YES** (native audio conformer; ~37% base / ~22% E4B-GRPO) | **YES** (single-pass promptable Mixed-Script + custom vocab + punctuation) | **YES** (`llama.cpp` `gemma4a`, ~3.2 GiB disk / ~4.2 GB VRAM) | ~1.0–2.0s | **Apache-2.0** | **TOP CONTENDER** — cleanest 1-model UX; must benchmark BN accent WER vs. #3 |

### Clear Recommendation for Kotha v0.4.0
Both surviving architectures (**Gemma 4 E2B-it Single-Pass** and **Dual-Pass Whisper + Local LLM Fuse**) require the **exact same single new runtime primitive**: an **on-demand downloaded `llama-server` (Windows Vulkan x64)** child worker stored in `%APPDATA%` (keeping Kotha's NSIS/MSI installer at ~15–25 MB, zero Python, and terminating on idle for 0 MB VRAM).

1. **Skip Gemma 3n and Qwen3-ASR completely.**
2. **Adopt an on-demand `llama-server` (Vulkan) child worker** in Kotha v0.4.0.
3. **Run a 20-clip Bangladeshi Banglish A/B benchmark on the RTX 3060 Laptop** before locking the default profile:
   - **Profile A (Cleanest UX, default if Bangla WER is acceptable):** Single-pass **`ggml-org/gemma-4-E2B-it-GGUF`** (`Q4_0` 2.65 GiB + `mmproj-Q8_0` 531 MiB, Apache 2.0) with a Mixed-Script + `custom_vocabulary` system prompt and `enable_thinking: false`.
   - **Profile B (Highest Bangladeshi Bangla accuracy fallback):** **Dual-Pass Whisper** (`bengaliai-whisper-medium` `q5_0`/`q8_0` + `large-v3-turbo-q5_0`) fused by **`gemma-3-4b-it-Q4_K_M`** or **`Qwen3-4B-Q4_K_M`** (or text-only `gemma-4-E2B-it`) via the same `llama-server` worker.

---

## 2. Candidate 1: Gemma 3n (E2B / E4B) — **DISQUALIFIED**

### 2.1 Does Gemma 3n Actually Support Bengali Audio ASR?
- **Primary-source status:** Google's official Gemma 3n documentation and launch announcements state that Gemma 3n is pre-trained on **140+ languages for text** and supports **multimodal/audio understanding in 35 languages** using a Universal Speech Model (USM)-based audio encoder, with Automatic Speech Translation (AST) specifically highlighted for **English ↔ Spanish, French, Italian, and Portuguese**.
  - Sources: [Google Developers Blog — Introducing Gemma 3n](https://developers.googleblog.com/en/introducing-gemma-3n-developer-guide), [Google AI Docs — Gemma 3n](https://ai.google.dev/gemma/docs/gemma-3n), [`onnx-community/gemma-3n-E2B-it-ONNX`](https://huggingface.co/onnx-community/gemma-3n-E2B-it-ONNX)
- **Gap:** Google **does not publish an exhaustive 35-language audio list** or official Bengali (`bn`) ASR WER benchmarks for Gemma 3n.

### 2.2 Runtime Support Status (`llama.cpp` Vulkan / GGUF / ONNX)
- **`llama.cpp` / GGUF (BLOCKER):** Native audio input for Gemma 3n is **explicitly unimplemented** in `llama.cpp`'s `libmtmd` multimodal engine. Verified directly in `ggml-org/llama.cpp` source code ([`tools/mtmd/mtmd-model.cpp` L4962–L4964](https://github.com/ggml-org/llama.cpp/blob/master/tools/mtmd/mtmd-model.cpp)):
  ```cpp
  // TODO: we don't support audio for Gemma 3N, but GGUF contains audio tensors
  // we can remove this check when we implement audio support for Gemma 3N
  const bool skip_audio = res.v && res.v->proj_type == PROJECTOR_TYPE_GEMMA3NV;
  ```
- Furthermore, the official GGUF repos [`ggml-org/gemma-3n-E2B-it-GGUF`](https://huggingface.co/ggml-org/gemma-3n-E2B-it-GGUF) (`Q8_0`: 4,566.3 MB; `f16`: 8,505.7 MB) and [`ggml-org/gemma-3n-E4B-it-GGUF`](https://huggingface.co/ggml-org/gemma-3n-E4B-it-GGUF) (`Q8_0`: 7,012.6 MB; `f16`: 13,103.6 MB) carry the explicit warning:
  > *"This version does not contain multimodal support. We are still working on adding multimodal."*
- **ONNX Runtime:** [`onnx-community/gemma-3n-E2B-it-ONNX`](https://huggingface.co/onnx-community/gemma-3n-E2B-it-ONNX) exports quantized ONNX audio encoders (`audio_encoder_q4f16`: ~383 MB, `audio_encoder_int8`: 654 MB, `audio_encoder_quantized`: 765 MB), but targets `transformers.js` (WebGPU/WASM), **not** `sherpa-onnx`. Running a full multimodal LLM decoder + KV cache + audio encoder directly in Rust via `ort` without `llama.cpp` would require months of custom C++/Rust runtime engineering.
- **License:** Custom [Gemma Terms of Use](https://ai.google.dev/gemma/terms) (`license: gemma`), **not** Apache 2.0.
- **Verdict:** **Dead end.** Google's own **Gemma 4 (E2B / E4B)** directly supersedes Gemma 3n with Apache 2.0 licensing and full native `llama.cpp` audio support (see §5.1).

---

## 3. Candidate 2: Qwen3-ASR (0.6B / 1.7B) — **DISQUALIFIED**

### 3.1 Official Supported Language List (CRITICAL Primary-Source Verification)
Verified verbatim from the official [`QwenLM/Qwen3-ASR` README](https://github.com/QwenLM/Qwen3-ASR/blob/main/README.md) (and [`Qwen/Qwen3-ASR-1.7B`](https://huggingface.co/Qwen/Qwen3-ASR-1.7B)):

> **Qwen3-ASR-1.7B & Qwen3-ASR-0.6B Supported Languages (30 languages + 22 Chinese dialects = 52 total):**  
> `Chinese (zh), English (en), Cantonese (yue), Arabic (ar), German (de), French (fr), Spanish (es), Portuguese (pt), Indonesian (id), Italian (it), Korean (ko), Russian (ru), Thai (th), Vietnamese (vi), Japanese (ja), Turkish (tr), Hindi (hi), Malay (ms), Dutch (nl), Swedish (sv), Danish (da), Finnish (fi), Polish (pl), Czech (cs), Filipino (fil), Persian (fa), Greek (el), Hungarian (hu), Macedonian (mk), Romanian (ro)`

- **FLAG: Bengali (`bn`) is NOT in Qwen3-ASR's official supported language list.** Hindi (`hi`) is the only South Asian language included.
- Because `bn` is absent from base training, unmodified `Qwen3-ASR-0.6B` and `Qwen3-ASR-1.7B` suffer severe language bleeding and script hallucination (e.g., outputting Devanagari script) on Bengali audio.

### 3.2 Community Bengali Fine-Tunes Break Code-Switching
Two Apache-2.0 community fine-tunes exist on Hugging Face, but **both explicitly destroy English code-switching**:
- [`SayedShaun/Qwen3-ASR-0.6B-Bengali`](https://huggingface.co/SayedShaun/Qwen3-ASR-0.6B-Bengali) (Apache-2.0, **14.74% WER / 5.34% CER** on 10,485 held-out Bengali utterances):
  > *"Trained on Bengali audio only, so non-Bengali audio comes out as garbled phonetic Bengali rather than that language. Merging is one-way..."*
- [`amugoodbad229/Qwen3-ASR-Bengali-FT`](https://huggingface.co/amugoodbad229/Qwen3-ASR-Bengali-FT) (Apache-2.0, full-parameter SFT of `Qwen3-ASR-1.7B` on 241h of Bangladeshi `SUST-CSE-Speech/SUBAK.KO`, **23.91% WER / 9.57% CER**): Bengali-only specialization.
- `ehzawad/Qwen3-ASR-1.7B-bn-BD` is gated/private (`HTTP 401 Unauthorized`).

### 3.3 Runtime Support, VRAM, and License (For Future Watchlist)
Ironically, Qwen3-ASR's **runtime ecosystem** is ideal for Kotha:
- **License:** Apache-2.0.
- **`llama.cpp` (Vulkan / GGUF):** Full native audio support via `tools/mtmd/models/qwen3a.cpp` (requires PR [#32571](https://github.com/ggml-org/llama.cpp/pull/32571)). Verified official GGUFs:
  - [`ggml-org/Qwen3-ASR-1.7B-GGUF`](https://huggingface.co/ggml-org/Qwen3-ASR-1.7B-GGUF): `Qwen3-ASR-1.7B-Q8_0.gguf` (`2,165,035,232 B` / 2.02 GiB) + `mmproj-Qwen3-ASR-1.7B-Q8_0.gguf` (`355,709,376 B` / 339 MiB) → **~2.35 GiB** (~2.8–3.2 GB VRAM).
  - [`ggml-org/Qwen3-ASR-0.6B-GGUF`](https://huggingface.co/ggml-org/Qwen3-ASR-0.6B-GGUF): `Qwen3-ASR-0.6B-Q8_0.gguf` (767.5 MB) + `mmproj-Q8_0` (204.5 MB) → **~0.95 GiB**.
- **`sherpa-onnx`:** Native offline Qwen3-ASR support (`conv_frontend` + `encoder` + `decoder` ONNX) in [`k2-fsa/sherpa-onnx`](https://github.com/k2-fsa/sherpa-onnx).
- **Verdict:** **Disqualified today** solely because Bengali is unsupported. Worth revisiting immediately if Qwen ships a `Qwen3-ASR` update adding `bn` or a bilingual Banglish fine-tune appears.

---

## 4. Candidate 3: Dual-Pass Whisper + Local Small LLM Fuse

### 4.1 Pipeline Design
Rather than expecting a single Whisper model to master both Bangladeshi Bengali and English simultaneously, this architecture runs two complementary GGML models in Kotha's existing `whisper-rs` (Vulkan) worker, then fuses both drafts with a small local LLM (`llama-server` Vulkan):

1. **Pass 1 — Bangla-Accurate Draft (`bengaliai-whisper-medium`):**
   - `bengaliAI/tugstugi_bengaliai-asr_whisper-medium` (`q5_0` 539 MB or `q8_0` 823 MB, Apache-2.0, `no_timestamps = true`, NFC normalized).
   - Delivers **15.9%–20% WER** on Bengali (vs. 78.8%–96% for stock Whisper; see [`local-asr-models.md`](./local-asr-models.md)), but transliterates/drops English words and omits punctuation.
2. **Pass 2 — English-Accurate Draft (`large-v3-turbo-q5_0` or `distil-large-v3.5`):**
   - **`ggml-large-v3-turbo-q5_0.bin`** (574 MB, MIT, 4 decoder layers, 7.30% English OOD WER) — already in Kotha's catalog; preserves rough Bangla context alongside accurate English technical terms.
   - Alternative: **`distil-whisper/distil-large-v3.5-ggml`** (1.52 GB `f16`, MIT, 2 decoder layers, 7.08% OOD WER, **1.46× faster** than turbo; source: [`distil-whisper/distil-large-v3.5`](https://huggingface.co/distil-whisper/distil-large-v3.5)). Note: using `large-v3-turbo-q5_0` saves ~945 MB of disk/VRAM over `distil-large-v3.5` `f16` and gives the fuser better alignment anchors on Bangla clauses.
3. **Pass 3 — Local Small LLM Fuse (`llama-server` Vulkan, `temperature = 0.0`):**
   - Prompt receives `Draft_BN` (authoritative for Bangla words), `Draft_EN` (authoritative for English words/technical terms), and Kotha's `custom_vocabulary`, outputting a single clean Mixed-Script sentence (`বাংলা` + English) **with punctuation (`।`, `?`, `,`) restored**.

### 4.2 Exact VRAM Budget on RTX 3060 Laptop (6 GB VRAM)
Windows DWM + WebView2 typically reserve **~0.4–0.7 GB VRAM**, leaving **~5.3–5.6 GB usable VRAM**.

| Component | Quant / Format | Disk Size (Verified) | Est. Runtime VRAM (Vulkan) |
| :--- | :---: | :---: | :---: |
| `bengaliai-whisper-medium` | `q5_0` / `q8_0` | 539 MB / 823 MB | ~1.0–1.3 GB / ~1.3–1.6 GB |
| `ggml-large-v3-turbo` | `q5_0` | 574 MB | ~1.1–1.4 GB |
| *OR* `distil-large-v3.5` | `f16` | 1,520 MB | ~2.0–2.4 GB |
| **Fuser Option A:** `Qwen3-1.7B` | `Q4_K_M` | 1,282 MB (1.19 GiB) | ~1.5–1.7 GB (2K ctx) |
| **Fuser Option B:** `Gemma-3-1B-it` | `Q4_K_M` | 806 MB (769 MiB) | ~1.0–1.2 GB (2K ctx) |
| **Fuser Option C:** `Qwen2.5-3B-Instruct` | `Q4_K_M` | 2,105 MB (1.96 GiB) | ~2.3–2.6 GB (2K ctx) |
| **Fuser Option D:** `Gemma-3-4B-it` | `Q4_K_M` | 2,490 MB (2.32 GiB) | ~2.7–3.0 GB (2K ctx) |
| **Fuser Option E:** `Qwen3-4B` | `Q4_K_M` | 2,497 MB (2.33 GiB) | ~2.7–3.0 GB (2K ctx) |

- **All-resident sweet spot (safe on 6 GB):** `bengaliai-medium-q5_0` (~1.1 GB) + `large-v3-turbo-q5_0` (~1.3 GB) + `Qwen3-1.7B-Q4_K_M` (~1.6 GB) = **~4.0 GB VRAM** (leaves ~1.3–1.6 GB headroom).
- **All-resident with 4B fuser (tight on 6 GB):** `bengaliai-medium-q5_0` (~1.1 GB) + `large-v3-turbo-q5_0` (~1.3 GB) + `Gemma-3-4B-it-Q4_K_M` (~2.8 GB) = **~5.2 GB VRAM** — workable with `-c 1024 -ctk q8_0 -ctv q8_0`, but risks OOM/spillover if the user has other GPU apps open (browser video, games, Figma).
- **Sequential fallback (always safe, ~2.8 GB peak VRAM):** Unload Whisper before running the 4B LLM (or run `bengaliai-medium` on CPU/GPU sequentially), adding ~0.8–1.5s NVMe reload overhead per clip.

### 4.3 End-to-End Latency (5–10s Dictation Clip on RTX 3060 Vulkan)
Assuming warm resident workers and a 5–10s utterance (~20–45 output tokens):
- **Pass 1 (`bengaliai-whisper-medium`, 24 decoder layers):** ~0.5–1.0s
- **Pass 2 (`large-v3-turbo-q5_0`, 4 decoder layers):** ~0.25–0.5s
- **Pass 3 (Local LLM Fuse, ~150–200 prompt tokens prefill + ~30–50 output tokens):**
  - `Qwen3-1.7B-Q4_K_M` / `Qwen2.5-1.5B-Q4_K_M` (~70–100 tok/s on RTX 3060 Vulkan): **~0.5–0.8s**
  - `Qwen2.5-3B` / `Gemma-3-4B` / `Qwen3-4B` (~30–50 tok/s on RTX 3060 Vulkan): **~1.0–1.6s**
- **Total warm end-to-end latency:** **~1.4–2.3s** (1.7B fuser) or **~1.8–3.1s** (3B–4B fuser).

### 4.4 Fusion Quality & Failure Modes of Small (1.5B–4B) LLMs
- **Strengths:** Solves both problems of `bengaliai-whisper-medium` in one step — replaces transliterated English words (e.g., `ডিপ্লয়মেন্ট` → `deployment`) using `Draft_EN` **and** restores natural Bengali/English punctuation (`।`, `?`, `,`).
- **Model selection matters heavily for Bengali script:**
  - **Best 4B fusers:** **`Gemma-3-4B-it`** (262K SentencePiece vocabulary, strong Indic/Bengali pre-training) and **`Qwen3-4B`** (with thinking disabled, `/no_think` / `enable_thinking: false`).
  - **Risk at 1B–1.5B (`Gemma-3-1B`, `Qwen2.5-1.5B`):** Higher rate of instruction drift — accidentally translating Bengali clauses into English, paraphrasing instead of verbatim fusion, or mangling Bengali conjuncts (`যুক্তবর্ণ`) due to higher BPE fertility in Qwen2.5's 152K vocab.
- **Guardrails required in Kotha:** Deterministic `temperature = 0.0`, 2–3 concrete Banglish few-shot examples in the system prompt, max output tokens capped at `~1.5×` input length, and fallback to `Draft_EN` / `Draft_BN` if the fuser emits commentary or exceeds length bounds.

---

## 5. Other 2025–2026 Open-Weights Local Speech-LLM / ASR Models (<=6 GB VRAM)

### 5.1 **GAME CHANGER:** Google **Gemma 4 (E2B / E4B)** — Native Audio + Apache 2.0 + `llama.cpp` Vulkan
Unlike Gemma 3n, **Gemma 4 E2B-it** and **Gemma 4 E4B-it** check every architectural box for Kotha:

- **Primary Sources:** [`google/gemma-4-E2B-it`](https://huggingface.co/google/gemma-4-E2B-it), [`google/gemma-4-E4B-it`](https://huggingface.co/google/gemma-4-E4B-it), [`ggml-org/gemma-4-E2B-it-GGUF`](https://huggingface.co/ggml-org/gemma-4-E2B-it-GGUF), [`ggml-org/gemma-4-E4B-it-GGUF`](https://huggingface.co/ggml-org/gemma-4-E4B-it-GGUF), [`unsloth/gemma-4-E2B-it-GGUF`](https://huggingface.co/unsloth/gemma-4-E2B-it-GGUF).
- **License:** **Apache 2.0** (`https://ai.google.dev/gemma/docs/gemma_4_license`).
- **Architecture:**
  - `gemma-4-E2B-it`: **2.3B effective** (5.1B total with Per-Layer Embeddings / PLE) + ~300M audio conformer encoder (40ms frame rate).
  - `gemma-4-E4B-it`: **4.5B effective** (8B total with PLE) + ~300M audio conformer encoder.
  - Pre-trained on **140+ languages** (35+ languages out-of-the-box), native ASR + speech translation, up to 128K–256K context.
- **Native `llama.cpp` Vulkan Support (Verified in Source Code):**
  - Implemented in [`tools/mtmd/models/gemma4a.cpp`](https://github.com/ggml-org/llama.cpp/blob/master/tools/mtmd/models/gemma4a.cpp) (`PROJECTOR_TYPE_GEMMA4A`) and exposed over `llama-server`'s OpenAI-compatible `/v1/chat/completions` endpoint via `input_audio` (base64 16 kHz mono WAV) with `chat_template_kwargs: { enable_thinking: false }`.
  - **Crucial prompt order note** from `google/gemma-4-E2B-it` model card: place text instructions **before** the audio block (`{"type": "text", ...}` then `{"type": "input_audio", ...}`).
- **Exact Footprint & 6 GB RTX 3060 Fit:**
  - **`gemma-4-E2B-it` (`ggml-org`):** `gemma-4-E2B-it-Q4_0.gguf` (`2,841,481,184 B` / 2.65 GiB) + `mmproj-gemma-4-E2B-it-Q8_0.gguf` (`557,368,096 B` / 531 MiB) = **3.17 GiB on disk → ~4.0–4.5 GB VRAM** with 2K–4K context (`-ctk q8_0 -ctv q8_0`). **Fits 6 GB RTX 3060 comfortably.** (Unsloth also provides `gemma-4-E2B-it-Q4_K_M.gguf` at `3,106,738,272 B` / 2.89 GiB.)
  - **`gemma-4-E4B-it` (`ggml-org`):** `Q4_0` (`4,590,807,392 B` / 4.28 GiB) + `mmproj-Q8_0` (`559,874,848 B` / 534 MiB) = **4.80 GiB on disk → ~5.8–6.5 GB VRAM** — **too tight** for full GPU offload on a 6 GB RTX 3060 (better suited for 8 GB+ GPUs, or partial PLE offload to RAM).
- **Bengali ASR Benchmarks (Primary Sources):**
  - Community/academic evaluations confirm Gemma 4 E2B/E4B natively transcribe Bengali audio, though base zero-shot WER trails dedicated Bengali.AI Whisper Medium:
    - `ARTPARK-IISc/gemma4-e2b-vaani-asr-s2t-t2t` reports base `gemma-4-E2B-it` at **~36.88% WER** on Indian Bengali (Vaani/FLEURS/Kathbath), dropping to **~30.6%** after SFT.
    - [`SutanshuRaj/Kulfi-Gemma4-E4B-ASR`](https://huggingface.co/SutanshuRaj/Kulfi-Gemma4-E4B-ASR) (Apache-2.0, IndicVoices + Kathbath, 11 Indic languages) measured `gemma-4-E4B-it` at **23.49% WER** (warm-up) → **22.15% WER** (GRPO) on Bengali (`bn`) and **10.21%–11.65% WER** on English FLEURS.
- **Why Gemma 4 E2B-it is uniquely compelling for Kotha:**
  - Single-pass **promptable** Mixed-Script `বাংলা` + English transcription, automatic punctuation, and `custom_vocabulary` injection — mimicking Kotha's cloud `gemini-transcribe-1` UX completely offline.
  - Estimated latency for a 5–10s clip on RTX 3060 Vulkan: **~1.0–2.0s** (single audio encode + ~30–50 text tokens at ~45–75 tok/s).
  - **Open question to test locally:** How well base `gemma-4-E2B-it-Q4_0` handles **casual Bangladeshi (Dhaka) Banglish accents** compared to Dual-Pass Whisper (`Bengali.AI Medium` 15.9–20% WER + `large-v3-turbo` + LLM fuse).

### 5.2 Other 2025–2026 Models Checked & Ruled Out

| Model | Primary Source & License | Bengali Audio? | Why Ruled Out for Kotha v0.4.0 |
| :--- | :--- | :---: | :--- |
| **Mistral Voxtral Mini 3B (`2507`)** | [`mistralai/Voxtral-Mini-3B-2507`](https://huggingface.co/mistralai/Voxtral-Mini-3B-2507) (Apache-2.0) | **NO** | Official languages: EN, ES, FR, PT, HI, DE, NL, IT only; requires ~9.5 GB VRAM in fp16/bf16. Community BN fine-tune (`ehzawad/Voxtral-Small-24B-2507-bn-BD`) is 24B (won't fit 6 GB). |
| **Microsoft Phi-4-multimodal-instruct** | [`microsoft/Phi-4-multimodal-instruct`](https://huggingface.co/microsoft/Phi-4-multimodal-instruct) (MIT) | **NO** | Official audio languages: EN, ZH, DE, FR, IT, JA, ES, PT only. Bengali is absent from both audio and text lists. |
| **Qwen2.5-Omni-3B** | [`Qwen/Qwen2.5-Omni-3B`](https://huggingface.co/Qwen/Qwen2.5-Omni-3B) (`qwen-research`) | Unverified | **Non-commercial `qwen-research` license**; ASR benchmarked only on `en/zh/yue/fr`; 18.38 GB BF16 VRAM; no `llama.cpp` Thinker-Talker audio GGUF support. |
| **AI4Bharat IndicConformer 600M** | [`ai4bharat/indic-conformer-600m-multilingual`](https://huggingface.co/ai4bharat/indic-conformer-600m-multilingual) (gated HF; community ONNX exports) | Yes (Indian BN) | Separate per-language decoder heads (no native Mixed-Script Banglish), gated repo, trained on Indian Bengali rather than Bangladeshi accents. |
| **Whisper Large v3 Turbo BN fine-tunes** | [`mozilla-ai/whisper-large-v3-turbo-bn`](https://huggingface.co/mozilla-ai/whisper-large-v3-turbo-bn) (Apache-2.0, 11.05% norm WER), [`ehzawad/whisper-large-v3-turbo-bn-BD`](https://huggingface.co/ehzawad/whisper-large-v3-turbo-bn-BD) (non-commercial) | Yes (BN-only) | Strictly Bengali-only (break English code-switching); `ehzawad` is research-only non-commercial; no pre-converted GGMLs yet. |

---

## 6. Packaging & Architecture Impact on Kotha's Constraints

- **Installer Budget (~15–25 MB):** Prebuilt Windows Vulkan `llama.cpp` archives (`llama-b*-bin-win-vulkan-x64.zip` from [`ggml-org/llama.cpp` Releases](https://github.com/ggml-org/llama.cpp/releases)) are **~25–35 MB** (e.g., `29.7 MB` including all CLI tools; stripping to just `llama-server.exe` + `ggml-vulkan.dll` + `ggml.dll` + `llama.dll` + `mtmd.dll` is smaller, ~10–15 MB compressed). **Recommendation:** Do **not** bundle `llama-server` inside the base NSIS/MSI installer — download it on demand alongside the chosen GGUF model into `%APPDATA%\com.enjin037.kotha\runtime\`, keeping Kotha's base installer under 20 MB with zero CUDA DLL bloat.
- **Optimus 0 MB Idle VRAM:** Spawn `llama-server` as an isolated child process (identical to `kotha-whisper-worker`), bound to `127.0.0.1:<ephemeral-port>`, and terminate it after the existing 5-minute idle timer so the RTX 3060 Laptop returns to D3cold sleep (**0 MB VRAM**).

---

## 7. Verified Direct Download URLs (Checked 2026-12-28 via `curl -sI -L`, HTTP 200)

| Model / Role | File | Exact Size (`Content-Length`) | License | Direct Hugging Face URL |
| :--- | :--- | :---: | :---: | :--- |
| **Gemma 4 E2B-it** (Single-Pass Speech-LLM) | `gemma-4-E2B-it-Q4_0.gguf` | `2,841,481,184 B` (2.65 GiB) | Apache-2.0 | `https://huggingface.co/ggml-org/gemma-4-E2B-it-GGUF/resolve/main/gemma-4-E2B-it-Q4_0.gguf` |
| **Gemma 4 E2B-it Audio/Vision Projector** | `mmproj-gemma-4-E2B-it-Q8_0.gguf` | `557,368,096 B` (531 MiB) | Apache-2.0 | `https://huggingface.co/ggml-org/gemma-4-E2B-it-GGUF/resolve/main/mmproj-gemma-4-E2B-it-Q8_0.gguf` |
| **Gemma 4 E2B-it** (Unsloth `Q4_K_M`) | `gemma-4-E2B-it-Q4_K_M.gguf` | `3,106,738,272 B` (2.89 GiB) | Apache-2.0 | `https://huggingface.co/unsloth/gemma-4-E2B-it-GGUF/resolve/main/gemma-4-E2B-it-Q4_K_M.gguf` |
| **Gemma 4 E4B-it** (8 GB+ GPU option) | `gemma-4-E4B-it-Q4_0.gguf` | `4,590,807,392 B` (4.28 GiB) | Apache-2.0 | `https://huggingface.co/ggml-org/gemma-4-E4B-it-GGUF/resolve/main/gemma-4-E4B-it-Q4_0.gguf` |
| **Gemma 4 E4B-it Audio/Vision Projector** | `mmproj-gemma-4-E4B-it-Q8_0.gguf` | `559,874,848 B` (534 MiB) | Apache-2.0 | `https://huggingface.co/ggml-org/gemma-4-E4B-it-GGUF/resolve/main/mmproj-gemma-4-E4B-it-Q8_0.gguf` |
| **Gemma 3 4B-it** (Dual-Pass Text Fuser) | `gemma-3-4b-it-Q4_K_M.gguf` | `2,489,757,856 B` (2.32 GiB) | Gemma Terms | `https://huggingface.co/ggml-org/gemma-3-4b-it-GGUF/resolve/main/gemma-3-4b-it-Q4_K_M.gguf` |
| **Qwen3 4B** (Dual-Pass Text Fuser, Apache) | `Qwen3-4B-Q4_K_M.gguf` | `2,497,280,640 B` (2.33 GiB) | Apache-2.0 | `https://huggingface.co/ggml-org/Qwen3-4B-GGUF/resolve/main/Qwen3-4B-Q4_K_M.gguf` |
| **Qwen3 1.7B** (Low-VRAM Text Fuser) | `Qwen3-1.7B-Q4_K_M.gguf` | `1,282,439,264 B` (1.19 GiB) | Apache-2.0 | `https://huggingface.co/ggml-org/Qwen3-1.7B-GGUF/resolve/main/Qwen3-1.7B-Q4_K_M.gguf` |
| **Qwen2.5 3B Instruct** (Text Fuser) | `qwen2.5-3b-instruct-q4_k_m.gguf` | `2,104,932,768 B` (1.96 GiB) | Qwen Research* | `https://huggingface.co/Qwen/Qwen2.5-3B-Instruct-GGUF/resolve/main/qwen2.5-3b-instruct-q4_k_m.gguf` |
| **Gemma 3 1B-it** (Ultra-Light Text Fuser) | `gemma-3-1b-it-Q4_K_M.gguf` | `806,058,240 B` (769 MiB) | Gemma Terms | `https://huggingface.co/ggml-org/gemma-3-1b-it-GGUF/resolve/main/gemma-3-1b-it-Q4_K_M.gguf` |

*\*Note: `Qwen2.5-3B-Instruct` uses the non-commercial `qwen-research` license, whereas `Qwen3-1.7B`, `Qwen3-4B`, and `Gemma-4-E2B-it` are all **Apache-2.0** — strongly preferring `Gemma-4-E2B-it` and `Qwen3-1.7B/4B` for a shippable desktop app.*

---

## 8. Recommended Next Steps for Kotha v0.4.0

1. **Empirical 20-Clip Bangladeshi Banglish Bake-Off (Before Coding UI):** Record 20 real 5–10s clips mixing Dhaka Bengali + English tech/work terms and score:
   - `ggml-large-v3-turbo-q5_0.bin` (current Kotha baseline)
   - `gemma-4-E2B-it-Q4_0` + `mmproj-Q8_0` via `llama-server` Vulkan (single-pass promptable Mixed-Script)
   - Dual-Pass (`bengaliai-whisper-medium-q5_0` + `large-v3-turbo-q5_0`) + `Qwen3-4B-Q4_K_M` or `gemma-4-E2B-it` text-only fuse
2. **Ship On-Demand `llama-server` (Vulkan) Child Worker:** Download the official Windows Vulkan binary into `%APPDATA%\com.enjin037.kotha\runtime\` on first offline-Banglish setup, manage its lifecycle with the same 5-minute idle kill timer as `kotha-whisper-worker`, and expose whichever architecture wins the 20-clip bake-off as Kotha v0.4.0's **"Offline Banglish (Mixed-Script)"** profile.
