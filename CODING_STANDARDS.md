# Coding Standards (Kotha)

Mechanical checks (`tsc && vite build`, `cargo test`, `scripts/check-secrets.mjs`) run via npm/cargo and the git `pre-commit` hook. This guide covers judgement calls for code review:

- **Optimus VRAM isolation:** Never load `whisper-rs` / Vulkan contexts inside the long-lived `kotha` tray process. All local GPU inference must run inside the isolated `kotha-whisper-worker` child binary so idle unload releases 100% of VRAM.
- **Non-mutating GPU fallback:** A transient Vulkan initialization failure in `kotha-whisper-worker` may fall back to CPU for that worker session, never permanently mutating the user's configured mode.
- **Explicit ASR transcription (never translate):** Always call `params.set_translate(false)` in `whisper-rs` so mixed `বাংলা` + English code-switching is preserved rather than translated to English.
- **Cloud fallback boundary & timeouts:** Every cloud transcription call must set an explicit timeout and treat empty/blank responses or errors as fallback triggers to the next tier.
- **Confidential meeting cleanup:** Cloud Meeting Mode must always delete uploaded Gemini Files API files in an unconditional cleanup path on both success and failure.
- **Zero-secret disk persistence:** Never store API keys in `settings.json` or return raw secrets in logs; store credentials exclusively in Windows Credential Manager via `secrets.rs`.
- **Clipboard safety:** Never overwrite non-text Windows clipboards (images/files) when restoring clipboard contents after auto-paste.
- **Single-instance tray discipline:** Keep `tauri-plugin-single-instance` registered first in `src-tauri/src/lib.rs` so relaunching Kotha focuses the existing window rather than spawning duplicate tray instances or conflicting on `Ctrl+Alt+Space`.
- **Compositor-only UI motion & idle efficiency:** Keep stage transitions to `transform` + `opacity` (never animate `filter: blur(...)` on full-viewport layers or spin blurred layers continuously while idle), scope high-frequency event listeners (`dictation-audio-level`) to the leaf view that renders them, and avoid disk I/O in idle background watchdogs.
- **Frameless drag-region hygiene:** Because Tauri v2 `data-tauri-drag-region` checks the exact clicked `event.target`, non-interactive header labels/badges must set `pointer-events: none` so the top bar has no drag dead zones.
- **Model Profile locality:** Define all model-specific inference rules (`language`, `supports_timestamps`, `normalize_nfc`, `default_prompt`) in `src-tauri/src/models.rs` and resolve models through `resolve_dictation_model` / `resolve_meeting_model` rather than branching on model IDs in callers or `kotha-whisper-worker`.
- **Local LLM Worker & multi-file download hygiene:** Keep `llama-server` isolated with 6 GB VRAM mutual exclusion against `kotha-whisper-worker`, non-mutating CPU fallback (`--n-gpu-layers 0`), atomic staged extraction (commit the server binary last), and percent-throttled progress events.
