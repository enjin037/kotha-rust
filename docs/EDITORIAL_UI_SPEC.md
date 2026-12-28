# Kotha (`কথা`) — v0.3.0 Editorial Canvas & Voice Orb UI Spec

> **Status:** Approved via `/grill-with-docs` (see `GLOSSARY.md` and `docs/adr/0001-editorial-canvas-and-voice-orb.md`).

## 1. Visual Direction (`adamperlis.com`-Inspired Editorial Minimalism)

Replace the v0.2.0 Windows 11 Mica + `NavigationView` sidebar shell with a warm, airy, tactile **Editorial Canvas** where **Dictation**, **Meeting Sessions**, and **Preferences** flow seamlessly into one another.

- **No Mica / No Sidebar / No Gray Form Boxes:** Drop translucent Mica and the 210 px sidebar in favor of crisp intentional surfaces, generous whitespace, hairline `1px` rules, and tactile pill chips.
- **Warm Dual Theme (Light & Dark + 1-Click Toggle):**
  - **Warm Light:** Canvas `#ffffff`, Stone Wash `#f5f5f2`, Chip `#efefeb`, Hairline `#ebebe7`, Primary Ink `#161615`, Muted Ink `#8a8a85`, Lilac accent `#f2e6fc` / `#8b3fd1`, Sun accent `#f2e97c`.
  - **Warm Obsidian Dark:** Canvas `#111110`, Stone Wash `#1a1a18`, Chip `#232320`, Hairline `#252522`, Primary Ink `#f5f5f2`, Muted Ink `#8e8e88`, soft lilac/sun dark tints.
  - Auto-syncs to system `prefers-color-scheme` by default, with a 1-click Light/Dark pill toggle in the **Floating Pill Dock**.
- **Two-Tone Editorial Typography:** Pair high-contrast `--ink` for the primary clause with `--muted` for trailing context, using SF Pro / Segoe UI Variable + `Nirmala UI` / `Noto Sans Bengali` for crisp `বাংলা` + English mixed script, plus monospace for shortcuts and metrics.

## 2. Frameless Window & Floating Pill Dock

- **Frameless Main Window (`decorations: false`):** Edge-to-edge canvas with a sticky translucent **Floating Pill Dock** acting as the custom drag region:
  - **Left:** `Kotha · কথা` two-tone wordmark + quiet live VRAM status indicator (`0 MB VRAM · Idle` / `Listening` / `GPU Active`).
  - **Center:** Centered frosted pills (`Dictate` · `Meetings` · `Settings`) that smooth-scroll to each section and track scroll position automatically.
  - **Right:** 1-click Light/Dark theme pill + minimal `_` / `□` / `×` window controls (`×` hides to tray).

## 3. Living Spatial Anchor — 0 MB VRAM Voice Orb

- Pure CSS/SVG iridescent liquid-metal **Voice Orb** (zero WebGL, **0 MB dGPU VRAM**):
  - **Idle:** Calm breathing pearl/chrome sheen.
  - **Listening:** Interactive scale/ripple driven by 20 Hz RMS microphone levels + subtle chromatic rim dispersion.
  - **Transcribing:** Smooth orbital chrome shimmer.
- Appears as the clickable hero centerpiece on the **Editorial Canvas** and as the mini orb inside the **Floating HUD Pill**.

## 4. Full-Viewport Stages & Atmospheric Dissolve

Each section occupies a full `100%` viewport-height **Stage** (`scroll-snap-type: y mandatory`) so only one chapter is ever visible at a time—zero peeking content below:

- **Transition Choreography:** Switching via the **Floating Pill Dock** or smooth mouse-wheel scroll glides the viewport vertically while the outgoing **Stage** dissolves into nothing (`opacity: 0`, `±22px` drift, `7px` atmospheric blur) and the incoming **Stage** rises and sharpens into existence (`480ms cubic-bezier(0.22, 1, 0.36, 1)`).
- **`01` Dictate (Pure Live Stage):** Two-tone headline, clickable **Voice Orb**, `Start Listening` + `Ctrl + Alt + Space` keycap, live two-tone streaming `বাংলা` + English words, one quiet clickable engine indicator pill, and a `#f5f5f2` copyable **Last Transcript** card shown only after dictating.
- **`02` Meetings:** Tactile `#f5f5f2` dropzone stage + inline flowing option chips (`Local Vulkan` / `Cloud`, `Speakers On/Off` with inline 1-click ONNX pack download, `Gemini Polish On/Off`), thin progress bar, and copyable Markdown output viewer.
- **`03` Preferences & Local Models:** Hairline-separated editorial rows with instant-save tactile chips (Engine Mode `Auto · Cloud · Local`, Auto-Paste, Restore Clipboard, Global Hotkey) and smooth inline disclosure panels for Gemini API Key (Windows Credential Manager), Custom `বাংলা` + English Vocabulary chips/editor, and Local Offline Whisper GGML model cards (select, download, delete, unload GPU worker).

## 5. Matching Floating HUD Pill (`Ctrl+Alt+Space`)

- Warm frosted `#ffffff/88` (Light) or `#181817/88` (Dark) floating pill with `1px` hairline border, mini iridescent **Voice Orb**, 7 crisp RMS-reactive audio bars, and expanding two-tone live `বাংলা` + English text. Never steals focus (`focusable: false`, click-through).
