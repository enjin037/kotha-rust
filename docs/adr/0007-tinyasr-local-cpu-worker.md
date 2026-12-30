# ADR 0007: TinyASR Local CPU Worker, Model Profiles & Vendored Apache-2.0 Crate

- **Status:** Accepted *(validated by `prototype/tinyasr` Windows MSVC + `SUBAK.KO` + YouTube Bangladeshi Banglish benchmark)*
- **Date:** 2026-12-30
- **Research & Benchmarks:** [tinyasr.md](../research/tinyasr.md) (§1–§9)
- **Throwaway Prototype Branch:** `prototype/tinyasr` (`prototypes/tinyasr/`)

## Context

Primary-source inspection of `dkaraush/tinyasr` (`c2e03f26442ab2e4b9e14c3919a85eede2f86d84`) and `TelegramMessenger/TinyASR` (`0b8ad96c026b90e3d47e20fa2b3d7b0c87a68239`) plus our Windows x86_64 MSVC prototype on AMD Ryzen 7 5800HS established six decisive facts:

1. **License & 2.02 GB git repo trap:** GitHub and Hugging Face HEAD are **Apache-2.0** (relicensed `2026-12-29` in `ded454fb...`), while `crates.io` `tinyasr = "0.1.0"` is still **`GPL-3.0-or-later`** and stale. However, `dkaraush/tinyasr`'s git history is **`2.02 GB`** (`size: 2023610` KB) because binary models were committed to git — raw Cargo `git = "..."` stalls dev checkouts and CI. Sparse-cloning `src/` + `include/` is `< 1 MB`, compiles cleanly on `x86_64-pc-windows-msvc` (`rustc 1.101.0`, `edition = "2024"`), and hits only **1** lint under CI `RUSTFLAGS="-D warnings"` (`dead_code` on `LangInfo.code0` at `src/model.rs:1361`).
2. **Real Bangladeshi Banglish & `SUBAK.KO` winners:**
   - **`gu-bn-pa-si-or-as.tzf.gz`** (`36.52 MiB` gz → `40.81 MiB` raw, `TZF7`) won **both** pure Bangladeshi Bengali (`SUBAK.KO`: `15.08% WER / 2.62% CER`, `0.0%` on `subakko_3`) **and** real-world YouTube Bangladeshi Banglish (*Learn with Sumit* React tutorial: 100% recall on both 25s clips, emitting `index file`, `ES6`, `JSX`, `most loved frameworks`, `2020`, `রিঅ্যাক্টের`).
   - **`bn.tzf.gz`** (`34.17 MiB` gz → `38.26 MiB` raw, `TZF7`) performed strongly on clean studio Bengali (`16.53% WER / 3.15% CER`) and stitched isolated English sentences, and responded well to `set_context_phrases`, but dropped large segments of noisy conversational YouTube Banglish.
   - **`en-es-it-pt.tzf.gz`** (`30.71 MiB` gz → `35.21 MiB` raw, `TZF3`) hit `0.0–4.7%` WER on LibriSpeech at `15.6–23.2×` realtime with a working EOU head (`p = 0.81–0.85`).
   - **Unquantized `f32`** (`bn-f32.tzf`, `241.70 MiB` raw, exported offline from `checkpoints/float32/` with zero PyTorch) was slower (`10.1×` file / **`1.1×` live** — near real-time stall risk per issue `#72`), used `3.1×` peak RAM (`297–366 MiB`), and did not beat QAT INT4.
3. **Speed & threading on Zen 3 x86_64:** File mode runs `6.5×` (1T, `104 MiB` peak) / `9.6×` (2T) / `12.2–16.1×` (4T, `165 MiB` peak), whereas `Session` live mode with `beam=4` runs `1.3–1.5×` (needs `low_cpu: true` / greedy partials on battery or slow CPUs).
4. **No native `.gz` inflate:** `tinyasr` requires uncompressed `.tzf` / `.onnx` / `.tpar` inputs; `flate2` streaming validation + inflate-on-download keeps disk footprint minimal (`~1.12–1.15×` of `.gz`).
5. **Single-language contract & Bengali caveats:** `Session` / `Transcription` accept one language per run; Bengali packs have no EOU head (`eou=[]`), and `bn` live mode can emit `।.` until upstream PR `#114` merges.

## Decision

1. **Vendor `< 1 MB` Apache-2.0 `tinyasr` Crate:**
   - Vendor `dkaraush/tinyasr` (`src/`, `Cargo.toml`, `LICENSE`, `README.md`) at pinned commit `c2e03f26442ab2e4b9e14c3919a85eede2f86d84` under `src-tauri/vendor/tinyasr/` (never `crates.io` `0.1.0` GPL-3.0-or-later and never a raw 2.02 GB Cargo `git` dep).
   - Apply a documented 1-line `#[allow(dead_code)]` on `LangInfo.code0` so CI `RUSTFLAGS="-D warnings"` stays green; migrate to crates.io once an Apache-2.0 release (`#106`) ships.
   - Record third-party attributions: `tinyasr` + weights (**Apache-2.0**), `silero_vad.onnx` (**MIT**), YODAS v3 (**CC BY 3.0**).

2. **Isolated Local CPU Worker (`kotha-tinyasr-worker`) With Single-Active-Worker Mutual Exclusion:**
   - Run TinyASR inside an isolated child binary (`kotha-tinyasr-worker`, `0 MB VRAM` even while active), never in-process inside `kotha.exe`, so idle unload guarantees full OS RAM reclamation back to Kotha's `~15–25 MB` tray baseline and isolates the tray + **Phonetic Keyboard** hook from upstream crashes/OOMs.
   - Manage `kotha-tinyasr-worker` inside `LocalWorkerRuntime` under **single-active-local-worker** mutual exclusion (evicting Whisper/Llama when TinyASR spawns and vice versa), sharing the existing inactivity unload timer and showing `0 mb vram · cpu` when active.

3. **Optional Model Profiles (All `recommended: false`) & Battery Saver:**
   - Keep `recommended: true` strictly on existing defaults (`large-v3-turbo-q5_0`, `whisper-medium-bn-en-cs-q8_0`) and keep `DEFAULT_LOCAL_MODEL_ID = "large-v3-turbo-q5_0"`. Set **`recommended: false`** on **all** TinyASR catalog entries so they appear as optional selectable alternatives in Settings → Local Offline Models.
   - Ship four TinyASR **Model Profiles** in `src-tauri/src/models.rs` (all `estimated_vram_mb: 0`, `supports_timestamps: true`):
     - **`tinyasr-indic-bn`** (`models/gu-bn-pa-si-or-as.tzf.gz`, `~37 mb` gz / `~41 mb` raw, `lang = "bn"`, **`ModelRole::CodeSwitch`**, `heavy_on_battery: false`): best overall Bangladeshi Bengali + conversational Banglish CPU model (`15.08%` WER on `SUBAK.KO`, native `ES6`/`JSX`/`index file` emission). Preferred **Battery Saver** fallback for `BanglaOnly` and lightweight CPU option for `CodeSwitch`.
     - **`tinyasr-bn`** (`models/bn.tzf.gz`, `~34 mb` gz / `~38 mb` raw, `lang = "bn"`, **`ModelRole::BanglaOnly`**, `heavy_on_battery: false`): dedicated single-language Bengali pack (`16.53%` WER on `SUBAK.KO`).
     - **`tinyasr-en`** (`models/en-es-it-pt.tzf.gz`, `~31 mb` gz / `~35 mb` raw, `lang = "en"`, **`ModelRole::EnglishOnly`**, `heavy_on_battery: false`): fast English CPU model with EOU head; preferred **Battery Saver** fallback for `EnglishOnly`.
     - **`tinyasr-indic-f32`** (unquantized `f32` `TZF7` exported offline from `checkpoints/float32/gu-bn-pa-si-or-as` and hosted on `enjin037/kotha-rust` GitHub Releases via `ArtifactDownloader`'s `github_release_auth`, `lang = "bn"`, **`ModelRole::CodeSwitch`**, `heavy_on_battery: true`, `recommended: false`): opt-in unquantized `f32` build mirroring `bengaliai-whisper-medium-f16` alongside `q8_0`. Uses file/full-utterance decode rather than `Session` live mode (avoiding `1.1×` live stall risk).
   - Share `silero_vad.onnx` (`1.85 MiB` gz → `2.10 MiB` raw) and `tinypar.tpar` (`0.68 MiB` gz → `0.77 MiB` raw) under `models/`, downloaded once when any TinyASR profile is installed and deleted only when the last TinyASR profile is removed. Defer `tinylid` from v1 catalog.

4. **Dictation (`Live Local Streaming`) & Meeting Sessions:**
   - **Dictation (INT4 packs):** Use TinyASR's native `Session` (320 ms **Live Local Streaming** + full-context re-decode + `silero_vad.onnx` + `set_context_phrases` for **Custom Vocabulary**, with `low_cpu: true` when on battery), streaming previews into the **Floating HUD Pill** and pasting once on stop. Do **not** double-chunk through `LocalVadChunker`. *(Unquantized `f32` uses full-utterance `Transcription` on stop to prevent `1.1×` live stalls.)*
   - **Meeting Sessions:** Support TinyASR (`supports_timestamps: true`) using `Transcription` (`~2–3 MiB` sliding audio window) + `tinypar.tpar` + `sherpa-onnx` diarization, labeled clearly as single-language CPU-only.

5. **`ArtifactDownloader` Streaming `.gz` Validation & Locality:**
   - Add `flate2` to stream-validate outer gzip (`1f 8b 08`) **and** decompressed inner magic (`TZF1`–`TZF7`, `TPAR4\0\0\0`, `TLID`, or Silero ONNX protobuf) in `< 1 KB` of streamed bytes, atomically committing only the uncompressed file to disk (no duplicate `.gz`).
   - Keep **Custom Models** GGML/GGUF-only in v1.
   - Keep all TinyASR catalog IDs, download URLs, `lang` codes, and streaming flags strictly inside `src-tauri/src/models.rs` so `scripts/check-model-locality.mjs` passes unchanged.

6. **Threading, Post-Processing & `fallback_used` Semantics:**
   - Use **`1` thread** when **Battery Saver** is active on battery (`6.5×` file mode, `104 MiB` peak, avoids `x86_64` spin-wait battery drain) and **`min(4, physical_cores)`** on AC power / **Meeting Sessions** (`12–16×` file mode).
   - Run Latin-only **Spell Corrector** on local TinyASR output when `english_spell_fix` is ON, dedupe `।.` on Bengali output until upstream PR `#114` merges, keep filler stripping and offline **Romanized** as-is, never force `lang = "bn"` onto `tinyasr-en` for **Clean Bangla**, and fix `compute_fallback_used` so intentionally selected CPU-only TinyASR models report `fallback_used: false` (unless Cloud failed in `Auto` mode).

## Considered Options

- **Raw Cargo `git = "https://github.com/dkaraush/tinyasr"` dependency:** Rejected after prototype proved the git repo is `2.02 GB` and stalls clean checkouts/CI.
- **In-process CPU inference inside `kotha.exe`:** Rejected to guarantee OS RAM reclamation back to `~15–25 MB` idle and isolate the tray/hook from an upstream crate with zero Windows CI.
- **Using `bn.tzf.gz` as the primary Banglish profile:** Rejected after YouTube Banglish testing showed `bn.tzf` dropped 70–80% of conversational segments while `gu-bn-pa-si-or-as.tzf` achieved 100% recall + native Latin technical terms (`ES6`, `JSX`, `index file`) and better `SUBAK.KO` WER (`15.08%` vs `16.53%`).
- **Using `tinylid` utterance routing in v1:** Deferred because `gu-bn-pa-si-or-as.tzf` handles single-pass Banglish cleanly without loading two models + `tinylid` (`+31 MB` RAM, `+1.5 s` LID latency on 25s clips).
- **Running unquantized `f32` in `Session` live mode:** Rejected because `1.1×` live RTF on Zen 3 risks open-region stall/OOM (issue `#72`); full-utterance `Transcription` (`10–11×` at 4T) is fast and safe.

## Consequences

- **Positive:** Adds zero-VRAM, tiny-download (`31–37 MiB` gz) CPU profiles for Banglish (`indic-bn`), Bengali (`bn`), English (`en`), plus an opt-in unquantized `f32` profile — all `recommended: false`, preserving every existing default and passing `check-model-locality.mjs` and `RUSTFLAGS="-D warnings"`.
- **Trade-offs:** Vendoring `src-tauri/vendor/tinyasr/` adds `< 1 MB` of third-party Apache-2.0 source to the repo (easily swapped to `crates.io` once `#106` lands); `tinyasr-indic-f32` requires a one-time offline export & GitHub Release upload before that profile's URL goes live.
