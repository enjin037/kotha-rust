# Third-Party Notices

Kotha includes or downloads the following third-party components and models:

## tinyasr (`src-tauri/vendor/tinyasr/`) & TinyASR Model Weights
- **Source:** https://github.com/dkaraush/tinyasr (pinned commit `c2e03f26442ab2e4b9e14c3919a85eede2f86d84`)
- **Models:** https://huggingface.co/TelegramMessenger/TinyASR (revision `0b8ad96c026b90e3d47e20fa2b3d7b0c87a68239`)
- **License:** Apache License 2.0 (see [`src-tauri/vendor/tinyasr/LICENSE`](src-tauri/vendor/tinyasr/LICENSE))
- **Local patch:** Added `#[allow(dead_code)]` on `LangInfo.code0` in `src-tauri/vendor/tinyasr/src/model.rs` so `RUSTFLAGS="-D warnings"` passes without the `c-api` feature enabled.
- **Note:** Only the Apache-2.0 source at commit `c2e03f26...` is vendored; the stale `crates.io` `tinyasr = "0.1.0"` release (`GPL-3.0-or-later`) is not used.

## Silero VAD (`silero_vad.onnx`)
- **Source:** https://github.com/snakers4/silero-vad (distributed via `TelegramMessenger/TinyASR/models/silero_vad.onnx.gz`)
- **License:** MIT License

## YODAS v3 Training Corpus (TinyASR Weights Attribution)
- **Source:** https://huggingface.co/datasets/espnet/yodas3
- **License:** Creative Commons Attribution 3.0 (CC BY 3.0)
