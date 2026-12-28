# Kotha (`কথা`) — Fluent 2 + `smooth.exe` UI Redesign Spec

> **Status:** Approved via `/grill-me`. Ready to implement in a fresh session.

## 1. Visual Direction & Design Tokens

Replace the v0.1.0 dark-indigo "AI-style" skin with an authentic **Windows 11 Fluent 2** desktop interface (inspired by **Microsoft PowerToys**, **WinUI 3 Gallery**, and **`fursonek/smooth` (`smooth.exe`)** frosted glass islands).

- **No AI Slop:** Remove all `#4f46e5 → #8b5cf6` gradients, neon box-shadow glows, dark navy `#0e1015` backgrounds, and emoji icons (`🎙️`).
- **System Theme Sync (Light & Dark):** Follow Windows 11 Light/Dark mode automatically (`prefers-color-scheme`), with crisp Fluent 2 neutral layering:
  - **Light Mode:** Mica base `#F3F3F3` (transparent when Mica active), Layer fill `rgba(255, 255, 255, 0.72)`, Control fill `rgba(255, 255, 255, 0.85)`, Hairline border `rgba(0, 0, 0, 0.075)`, Text `#1B1B1B` / `#5D5D5D`, Accent `#0067C0`.
  - **Dark Mode:** Mica base `#202020` (transparent when Mica active), Layer fill `rgba(255, 255, 255, 0.05)`, Control fill `rgba(255, 255, 255, 0.075)`, Hairline border `rgba(255, 255, 255, 0.08)`, Text `#FFFFFF` / `#B4B4B4`, Accent `#60CDFF`.
- **Native Windows 11 Mica Backdrop:** Enable native Mica on the main window (`tauri.conf.json` / `windowEffects: ["mica"]` with clean solid fallback on Windows 10). Keep the native Windows 11 titlebar so Snap Layouts, DWM rounded corners, and native window controls work seamlessly.
- **Typography:** `"Segoe UI Variable Text", "Segoe UI", "Nirmala UI", "Noto Sans Bengali", system-ui, sans-serif` for crisp mixed `বাংলা` + English rendering.
- **Iconography:** Replace all emojis and text badges with clean, uniform 16px/20px monochrome **Fluent System Icons** (inline SVGs).

---

## 2. Main Window Layout (`NavigationView` + `SettingsCard`)

- **Fluent 2 `NavigationView` Left Rail (~210 px):**
  - Clean app header (`Kotha` / `কথা` with crisp monochrome icon — no purple square).
  - Nav items (**Dictation**, **Meetings**, **Settings**) with Fluent SVG icons, subtle hover fill, and the signature Windows 11 **3px vertical accent indicator pill** on the left of the active item.
  - Quiet bottom status strip showing idle VRAM state (`0 MB VRAM · Idle` / `Listening` / `Local GPU Active`).
- **PowerToys-Style `SettingsCard` Rows:**
  - Replace bulky boxed forms with clean horizontal `SettingsCard` rows: leading Fluent icon + title + muted 1-line description on the left, native-feeling Windows 11 **ToggleSwitch**, radio/segmented control, or subtle secondary button on the right.
  - Compact keycap badges (`Ctrl` + `Alt` + `Space`) styled like Windows 11 Settings / PowerToys.
  - Clean `InfoBar` banners (subtle left accent bar + icon + dismiss button) for errors and confirmations instead of loud colored boxes.
- **Dictation View:** Clean status hero card (glass island surface, crisp mic icon, keycap shortcut, Start/Stop button), subtle live interim transcript strip, and clean copyable **Last Transcript** card with copy-to-clipboard button.
- **Meetings View:** Crisp Fluent dropzone with SVG waveform/document icon (no emoji), `SettingsCard` toggles for Local vs Cloud, Speaker Diarization (with inline 1-click ONNX pack download), and Gemini Polish, plus a Windows 11 thin 3px indeterminate/determinate progress bar and clean Markdown output viewer.

---

## 3. `smooth.exe`-Style Floating Dictation Pill HUD

Add a second lightweight Tauri window (`label: "hud"`) for live dictation feedback without opening the main window:

- **Window Properties:** `decorations: false`, `transparent: true`, `alwaysOnTop: true`, `skipTaskbar: true`, `focusable: false` (never steals focus from Notepad, VS Code, or Chrome when `Ctrl+Alt+Space` is pressed), `visible: false` when idle.
- **Position:** Bottom-center of the primary monitor, floating ~56 px above the taskbar.
- **Appearance:** Frosted glass island pill (`border-radius: 999px`, subtle 1px specular border, crisp elevation shadow, Light/Dark theme synced).
- **Live Audio Waveform:** Emit lightweight RMS audio levels (~20 Hz) from `src-tauri/src/audio.rs` (`dictation-audio-level` event) to drive real-time animated vertical soundwave bars inside the pill (like `smooth.exe`'s live wave pill).
- **Live Interim Preview:** Smoothly expands horizontally/upward when `dictation-interim` text arrives so you see live `বাংলা` + English words forming as you speak; transitions to a compact `Transcribing…` state on stop, then hides automatically on `Idle`.
- **VRAM Constraint:** Pure WebView2 HTML/CSS/SVG — **0 MB dGPU VRAM** overhead.

---

## 4. Verification Checklist

- `npm run check` (`tsc --noEmit`, secret guardrail tests + scan, `cargo test`) passes with 0 errors and 0 warnings.
- Manual check in Windows 11 Light Mode and Dark Mode: Mica renders cleanly, Bengali (`বাংলা`) text shapes crisply, `Ctrl+Alt+Space` shows the floating HUD pill without stealing focus from another app, live waveform reacts to voice, and auto-paste works into the original window.
- Commit, push to `enjin037/kotha-rust`, and rebuild `v0.2.0` NSIS/MSI installers when ready.
