# Kotha (`কথা`) — Agent Navigation Guide

- **Architecture & settled decisions:** Read `HANDOFF.md` for target pipeline tiers, Optimus 0 MB VRAM isolation, and non-goals; read `GLOSSARY.md` and `docs/adr/` for domain vocabulary and UI/architecture trade-offs.
- **Code review standards:** Read `CODING_STANDARDS.md` during reviews; run `npm run check` as the single deterministic verification gate.
- **Windows Vulkan build gotchas:** Use `scripts/build-env.mjs` (invoked by `npm run check` and `npm run tauri`). It sets a short `CARGO_TARGET_DIR` (preventing Windows 260-char `MAX_PATH` `FTK1011` failures in `ggml-vulkan`'s `vulkan-shaders-gen`) and points `CMAKE_TOOLCHAIN_FILE` at `scripts/vulkan-toolchain.cmake` / `scripts/glslc-safe.mjs` (retries `glslc` without `-O` on Vulkan SDK 1.4.370.0's `spirv-opt` `RoundingModeRTE` regression).
- **Gemini `v1beta` wire schemas:** Before modifying `src-tauri/src/gemini_live.rs`, `gemini_unary.rs`, or `meetings.rs`, verify exact `v1beta` Interactions and `BidiGenerateContent` fields against the Gemini Docs MCP (`gemini_search_docs`).
