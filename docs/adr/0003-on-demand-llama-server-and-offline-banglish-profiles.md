# On-Demand `llama-server` Vulkan Worker & Offline Mixed-Script Profiles (v0.4.0)

We added two offline Bangladeshi Bengali + English **Mixed-Script Output** **Model Profiles** to kotha's unified Settings grid, both powered by a single new on-demand **`llama-server` (Windows Vulkan x64)** child worker (**Local LLM Worker**):

1. **`gemma-4-e2b-audio` — Gemma 4 E2B-it (Mixed-Script Speech-LLM):** Single-pass promptable audio transcription (`ggml-org/gemma-4-E2B-it-GGUF` `Q4_0` 2.65 GiB + `mmproj-Q8_0` 531 MiB, Apache-2.0, ~4.2 GB VRAM).
2. **`dual-pass-mixed-script` — Dual-Pass Mixed-Script (Bengali.AI + Turbo + Qwen3):** Runs `bengaliai-whisper-medium` (`q8_0`, 15.9–20% BN WER) + `large-v3-turbo-q5_0` (~7.3% EN WER) in `kotha-whisper-worker`, then fuses both drafts with `Qwen3-1.7B-Q4_K_M` (Apache-2.0, 1.19 GiB) into punctuated **Mixed-Script Output** (~4.2–4.5 GB VRAM).

Primary-source research ([offline-banglish-code-switching-asr.md](../research/offline-banglish-code-switching-asr.md)) disqualified Gemma 3n (no `llama.cpp` audio support), Qwen3-ASR (no native Bengali in its 30 supported languages), Voxtral-Mini-3B, Phi-4-multimodal, and Qwen2.5-Omni-3B.

## Considered Options

- **Bundling `llama-server.exe` inside the Windows installer:** Rejected because it would double the ~13–20 MB installer size for users who only use Cloud or Whisper models. Instead, Kotha downloads a pinned `ggml-org/llama.cpp` Windows Vulkan x64 release (`b13740`) on demand into `%APPDATA%\com.enjin037.kotha\runtime\llama-vulkan\` and extracts only `llama-server.exe` + required `.dll` files.
- **Separate "Speech-LLM / Fusion" settings section:** Rejected in favor of keeping all offline options in one unified **Model Profile** grid where each card handles multi-file + runtime downloads under one progress bar.
- **`Qwen3-4B` or `distil-large-v3.5` inside Dual-Pass:** Rejected as default because 4B + FP16 Whisper pushes past ~5.2–6 GB VRAM on an RTX 3060 Laptop; `bengaliai-whisper-medium` (`q8_0`) + `large-v3-turbo-q5_0` + `Qwen3-1.7B-Q4_K_M` fits comfortably within 6 GB VRAM (~4.2–4.5 GB) with automatic Whisper unload + retry if Vulkan VRAM is tight.
- **Enabling Gemma 4 / Dual-Pass for 3-hour Meeting Sessions:** Deferred — both profiles are scoped to **`Dictation Only`** (`supports_timestamps: false`) in v0.4.0 so timestamped `sherpa-onnx` speaker diarization stays reliable on `large-v3-turbo-q5_0` / `large-v3-q5_0`.

## Consequences

- `kotha-whisper-worker` and `llama-server` share a coordinated 6 GB VRAM lifecycle: switching to `gemma-4-e2b-audio` unloads `kotha-whisper-worker` first; switching to a single Whisper profile unloads `llama-server` first; the 5-minute idle watchdog and **Unload GPU** button terminate both workers so Optimus laptops return to **0 MB VRAM**.
- `ModelCatalogEntry` exposes `engine` (`whisper` | `gemma4Audio` | `dualPassWhisperLlama`) and handles shared-artifact deletion safely (deleting `dual-pass-mixed-script` removes only the fuser GGUF and preserves shared Whisper weights).
- All user-facing UI/UX brand copy uses lowercase **`kotha`**.
