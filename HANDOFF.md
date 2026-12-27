# Handoff: Whisper Suite — Rust / Tauri v2 Desktop App

> **How to use this file in a new conversation:**
> Set `C:\Users\princ\Documents\whisper-suite-rust` as your active workspace, start a fresh chat, and paste:
> `Read HANDOFF.md and start Phase 1 (install prerequisites & scaffold the Tauri v2 app).`

---

## 1. Settled Architecture Decisions (from `/grill-me`)

- **Goal:** Shippable, 1-click Windows desktop app (~15–25 MB installer, ~15–25 MB idle RAM) for Bangladeshi Bengali + English **Code-Switching** (**Mixed-Script Output**: `বাংলা` + English), inspired by Khalid Farhan's Shobdo while also supporting 3-hour **Meeting Sessions**.
- **Scope:** **100% Pure Rust backend (zero Python anywhere)** — covers both **Live Dictation** and **3-Hour Meetings**.
- **UI / Form Factor:** **Tauri v2** (Rust backend + lightweight WebView2 frontend + native Windows system tray). WebView2 renders complex `বাংলা` script shaping/ligatures natively.
- **Local GPU Backend:** **Vulkan GPU + CPU fallback** via `whisper-rs` (`whisper.cpp`) — runs fast on NVIDIA (RTX 3060), AMD, and Intel GPUs with zero CUDA DLL bloat in the installer.
- **Speaker Diarization (3-Hour Meetings):** **`sherpa-onnx`** (`pyannote-segmentation-3.0` + speaker embedding ONNX models) for 100% native, zero-Python speaker attribution.
- **Isolation:** This is a brand-new separate repo/folder. **Do NOT modify** the working Python suite at `C:\Users\princ\Documents\whisper-suite` (used daily 5 days/week for 3-hour iPhone Voice Memos meetings).

---

## 2. Target Pipeline Architecture

### Live Dictation (Global Toggle `Ctrl+Alt+Space`, Auto-Paste, 0 MB VRAM Idle)
1. **Tier 1 — Streaming Dictation:** `gemini-transcribe-live-1` over `v1beta` `BidiGenerateContent` WebSocket (`tokio-tungstenite`, 16 kHz 16-bit mono PCM via `cpal`, `SMART` mode + `custom_vocabulary`) → <300–500ms post-stop latency, **0 MB local VRAM**.
2. **Tier 2 — Unary Cloud Fallback:** `gemini-transcribe-1` (`v1beta` Interactions REST API via `reqwest`, explicit 20s timeout, `store: false`).
3. **Tier 3 — Offline Local GPU Fallback:** `whisper-rs` (Vulkan GPU / CPU) running in an **isolated child worker process** that terminates after 5 min idle so Optimus laptops (Zephyrus G14) enter true D3cold dGPU sleep (**0 MB VRAM**). Supports `large-v3`, `large-v3-turbo`, and GGML-converted **Bengali.AI** (`tugstugi_bengaliai-asr_whisper-medium`).

### 3-Hour Meeting Sessions (Drag-and-Drop `.m4a` / Audio)
1. **Default Local Mode (100% Free & Private):** Decode audio (`symphonia` or bundled `ffmpeg`) → `whisper-rs` (Vulkan) with live progress bar → `sherpa-onnx` speaker diarization → timestamped Markdown (`SPEAKER_00`, `SPEAKER_01`, ...).
2. **Opt-in Cloud Mode (`--cloud` / UI toggle):** `gemini-transcribe-1` (`v1beta`, Files API upload + `background: true` polling + **`try/finally` delete uploaded file** so confidential meetings aren't retained).
3. **Opt-in Transcript Polish:** `gemini-helium` chunked Markdown cleanup writing `<stem>.polished.md` while preserving all timestamps & speaker labels.

### Security & Guardrails (Mandatory)
- Store API keys in Windows Credential Manager (via `keyring` crate) or gitignored `.env` — **never** in tracked files.
- Add a deterministic secret scanner + git `pre-commit` hook (`AQ.*`, `AIza*`, `hf_*`, `.env*`) from day one (reference `C:\Users\princ\Documents\whisper-suite\scripts\check_secrets.py`).

---

## 3. Working Reference Codebase (Read-Only)

Your working Python reference implementation lives at `C:\Users\princ\Documents\whisper-suite`:
- **Domain Glossary:** `C:\Users\princ\Documents\whisper-suite\GLOSSARY.md`
- **Architecture Decision Records:** `C:\Users\princ\Documents\whisper-suite\docs\adr\0001..0003`
- **Coding Standards:** `C:\Users\princ\Documents\whisper-suite\CODING_STANDARDS.md`
- **Gemini `v1beta` Live WS reference:** `C:\Users\princ\Documents\whisper-suite\gemini_live_backend.py`
- **Gemini `v1beta` Unary + Cloud Meeting + Polish reference:** `C:\Users\princ\Documents\whisper-suite\gemini_backend.py`
- **Dictation UX (modifier-release wait, clipboard protection, 3-tier fallback):** `C:\Users\princ\Documents\whisper-suite\dictate.py`
- **Meeting Markdown formatting & speaker turns:** `C:\Users\princ\Documents\whisper-suite\transcribe.py`

*(Note: Always consult the `gemini-api-dev` and `gemini-live-api-dev` skills / Gemini Docs MCP for current `v1beta` wire schemas; never use deprecated `gemini-2.5-*` models.)*

---

## 4. Machine Environment & Prerequisites (Verified on Zephyrus G14 RTX 3060)

- **OS:** Windows (x64), GPU: NVIDIA GeForce RTX 3060 Laptop (6 GB VRAM, driver 621.47)
- **Already Installed:**
  - `node` `v24.19.0` / `npm` `11.17.0` ✅
  - `ffmpeg` `9.1` ✅
  - `git` ✅ (GitHub connected as `enjin037`)
- **Missing Prerequisites (Install via `.\install-prereqs.cmd`):**
  - `Rustlang.Rustup` (`rustc` + `cargo`) ⬜
  - `Microsoft.VisualStudio.2022.BuildTools` (C++ desktop workload `VCTools`) ⬜
  - `Kitware.CMake` (required to compile `whisper-rs` / `whisper.cpp`) ⬜
  - `KhronosGroup.VulkanSDK` (required for `whisper-rs` Vulkan GPU backend) ⬜

---

## 5. Suggested Build Phases (for `/plan` or `/to-spec` → `/implement-spec`)

1. **Phase 1 — Toolchain & Skeleton:** Run `install-prereqs.cmd`, initialize git + secret `pre-commit` guardrail, scaffold Tauri v2 app (`npm create tauri-app`) with system tray + global hotkey (`Ctrl+Alt+Space`) + Settings UI (API key, mode toggle, custom vocabulary).
2. **Phase 2 — Cloud Dictation (0 MB VRAM):** Implement `cpal` 16 kHz capture + Win32 modifier-safe paste + `gemini-transcribe-live-1` WebSocket streaming (`tokio-tungstenite`) + `gemini-transcribe-1` unary fallback (`reqwest`).
3. **Phase 3 — Offline Local GPU Worker:** Add isolated `whisper-rs` (Vulkan) child worker binary with 5-min idle termination (0 MB VRAM / D3cold sleep) + in-app GGML model downloader (`large-v3-turbo`, `large-v3`, Bengali.AI GGML).
4. **Phase 4 — 3-Hour Meetings & Diarization:** Add Meetings tab (drag-and-drop `.m4a`, live progress, `whisper-rs` Vulkan + `sherpa-onnx` speaker diarization, `--cloud` mode with file-delete cleanup, and `--polish`).
5. **Phase 5 — Packaging & Release:** Build signed/clean Windows NSIS/MSI installer (`cargo tauri build`), test on a clean machine, and publish to GitHub (`enjin037`).
