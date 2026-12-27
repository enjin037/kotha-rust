# Coding Standards (Kotha)

Mechanical checks (`tsc && vite build`, `cargo test`, `scripts/check-secrets.mjs`) run via npm/cargo and the git `pre-commit` hook. This guide covers judgement calls for code review:

- **Optimus VRAM isolation:** Never load `whisper-rs` / Vulkan contexts inside the long-lived `kotha` tray process. All local GPU inference must run inside the isolated `kotha-whisper-worker` child binary so idle unload releases 100% of VRAM.
- **Non-mutating GPU fallback:** A transient Vulkan initialization failure in `kotha-whisper-worker` may fall back to CPU for that worker session, never permanently mutating the user's configured mode.
- **Explicit ASR transcription (never translate):** Always call `params.set_translate(false)` in `whisper-rs` so mixed `বাংলা` + English code-switching is preserved rather than translated to English.
- **Cloud fallback boundary & timeouts:** Every cloud transcription call must set an explicit timeout and treat empty/blank responses or errors as fallback triggers to the next tier.
- **Confidential meeting cleanup:** Cloud Meeting Mode must always delete uploaded Gemini Files API files in an unconditional cleanup path on both success and failure.
- **Zero-secret disk persistence:** Never store API keys in `settings.json` or return raw secrets in logs; store credentials exclusively in Windows Credential Manager via `secrets.rs`.
- **Clipboard safety:** Never overwrite non-text Windows clipboards (images/files) when restoring clipboard contents after auto-paste.
