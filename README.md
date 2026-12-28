# Kotha (`কথা`)

A fast, 100% pure-Rust Windows desktop app (Tauri v2 + React + TypeScript) for **Bangladeshi Bengali + English Code-Switching** (**Mixed-Script Output**: `বাংলা` + English) live voice dictation and **3-hour meeting transcription**.

## Features

- **Editorial Canvas & 0 MB VRAM Liquid-Metal Voice Orb (`v0.3.0`):**
  - Frameless continuous **Editorial Canvas** with a centered **Floating Pill Dock** (`Dictate` · `Meetings` · `Settings`), warm Light/Obsidian Dark themes with 1-click toggle, inline tactile pill chips, and a pure CSS/SVG liquid-metal **Voice Orb** (0 MB VRAM, zero WebGL).
  - **Floating HUD Pill (`Ctrl+Alt+Space`):** Bottom-center frosted pill (`focusable: false`, click-through, 0 MB VRAM) with the mini iridescent Voice Orb, live 20 Hz RMS audio bars, and two-tone streaming `বাংলা` + English preview.
- **Live Global Dictation (`Ctrl+Alt+Space`):**
  - **Tier 1 (0 MB VRAM, <500 ms):** Real-time WebSocket streaming via `gemini-transcribe-live-1` (`v1beta` `BidiGenerateContent`, `SMART` mode + custom vocabulary).
  - **Tier 2 (Cloud Fallback):** Unary REST fallback via `gemini-transcribe-1` (`v1beta` Interactions API, 20s timeout, `store: false`).
  - **Tier 3 (Offline Local GPU):** Isolated `whisper-rs` (Vulkan GPU + CPU fallback) child worker process that auto-terminates after 5 minutes of inactivity so Optimus laptops enter true **D3cold dGPU sleep (0 MB VRAM)**.
  - **Modifier-Safe Auto-Paste:** Waits for `Ctrl`/`Alt`/`Shift`/`Space` release before sending `Ctrl+V`, and preserves text clipboards without clobbering images or files.
- **3-Hour Meeting Sessions:**
  - Drag-and-drop `.m4a` (iPhone Voice Memos), `.mp3`, `.wav`, `.flac`, `.ogg`, or `.aac` — decoded natively in Rust via `symphonia`.
  - Local private transcription via `whisper-rs` (Vulkan) with live progress + native `sherpa-onnx` speaker diarization (`SPEAKER_00`, `SPEAKER_01`, …).
  - Opt-in **Cloud Meeting Mode** (`gemini-transcribe-1` background polling) with guaranteed uploaded-file deletion on completion or error.
  - Opt-in **Markdown Polish** (`gemini-helium`, `store: false`) writing `<stem>.polished.md` while preserving timestamps and speaker labels verbatim.
- **Security First:**
  - Gemini API keys are stored in **Windows Credential Manager** (`keyring`) — never in `settings.json` or tracked files.
  - Zero-Python pre-commit secret guardrail (`scripts/check-secrets.mjs`) blocks leaked `AQ.*`, `AIza*`, `hf_*` keys and `.env*` files.

## Development

### Prerequisites (Windows x64)
Run `.\install-prereqs.cmd` to install Rustup, CMake, Vulkan SDK, LLVM (`libclang.dll`), and Visual Studio 2022 C++ Build Tools.

### Run in Dev Mode
```powershell
npm install
npm run tauri dev
```

### Run Automated Checks
```powershell
npm run check
npm run build
```

### Build Windows Installer (NSIS + MSI)
```powershell
npm run tauri build
```
