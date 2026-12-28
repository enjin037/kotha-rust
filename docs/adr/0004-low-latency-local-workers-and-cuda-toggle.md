# Low-Latency Local Workers, Discrete GPU Pinning & On-Demand CUDA Toggle (v0.4.1)

Live diagnostics on an Optimus Zephyrus G14 (NVIDIA RTX 3060 6 GB + AMD Radeon iGPU) exposed three causes of slow local dictation and Gemma 4 HTTP timeouts:

1. **Multi-GPU Vulkan split & 4-slot KV bloat:** Without `--device` and `--parallel 1`, `llama-server` split Gemma 4 E2B across both `Vulkan0` (RTX 3060) and `Vulkan1` (AMD iGPU) and allocated `n_slots = 4` × 2048 context, spilling `mmproj` out of 5.2 GiB free VRAM and dropping prompt processing to **0.33 tok/s** (timing out after 45s). Pinning the discrete GPU, setting `--parallel 1 --ctx-size 1024 --flash-attn on`, and enabling `--no-mmproj-offload` on ≤ 6.5 GiB GPUs cut startup from **24s → 6s** and eliminated timeouts.
2. **Cold-start on Stop & Dual-Pass reload thrashing:** Local workers previously waited until dictation stopped to load models, and `WhisperWorkerManager` held only a single child process—killing and reloading `bengaliai-whisper-medium` and `large-v3-turbo-q5_0` on every Dual-Pass utterance.
3. **NVIDIA CUDA speed option:** NVIDIA GPU users can achieve substantially faster prompt processing and audio encoding with `llama.cpp`'s prebuilt Windows CUDA 12.4 runtime than Vulkan, without bloating Kotha's base installer.

## Considered Options

- **Bundling CUDA DLLs inside Kotha's Windows installer:** Rejected — CUDA runtime DLLs add ~400–750 MB and break the ~13–25 MB installer goal. Instead, `gpuBackend: "cuda"` downloads `llama-b13740-bin-win-cuda-12.4-x64.zip` + `cudart-llama-bin-win-cuda-12.4-x64.zip` on demand into `%APPDATA%\com.enjin037.kotha\runtime\llama-cuda\`, keeping `llama-vulkan` as the default for all GPUs.
- **Keeping `WhisperWorkerManager` single-slot for Dual-Pass:** Rejected because reloading ~1.4 GB of weights twice per utterance destroys conversational feel. Allowing up to 2 resident Whisper workers in Dual-Pass mode (still terminated together on the 5-minute idle watchdog / **Unload GPU**) keeps warm latency sub-second.

## Consequences

- `AppSettings` adds `gpuBackend: "vulkan" | "cuda"` (default `"vulkan"`). Switching backends unloads the active `Local LLM Worker` and provisions the selected runtime on demand.
- `start_dictation` asynchronously pre-warms the selected local worker the moment recording begins (preserving 0 MB VRAM while idle before the hotkey is pressed).
- `kotha-whisper-worker` uses `single_segment(true)` and tuned thread counts for short dictation clips, and `dictation.rs` trims leading/trailing silence before local inference.
- Footer version in `src/App.tsx` is imported dynamically from `package.json` so UI version text can never go stale.
