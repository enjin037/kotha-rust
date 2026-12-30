# Telegram Messenger TinyASR (`dkaraush/tinyasr`) — Primary-Source Research

**Date:** 2026-12-30  
**Target App:** Kotha (`কথা`) — Tauri v2 + pure-Rust Windows x64 desktop app (`src-tauri/Cargo.toml`: `edition = "2021"`, `whisper-rs 0.16` Vulkan + `sherpa-onnx 2.0`, 0 MB idle VRAM / Optimus D3cold sleep invariant)  
**Pinned Primary Revisions Inspected:**
- GitHub repository: [`dkaraush/tinyasr`](https://github.com/dkaraush/tinyasr) at commit `c2e03f26442ab2e4b9e14c3919a85eede2f86d84` (`2026-12-29T14:22:19Z`)
- Hugging Face model repo: [`TelegramMessenger/TinyASR`](https://huggingface.co/TelegramMessenger/TinyASR) at revision `0b8ad96c026b90e3d47e20fa2b3d7b0c87a68239` (`2026-12-29T14:22:39Z`)
- crates.io registry: [`tinyasr` `0.1.0`](https://crates.io/api/v1/crates/tinyasr) (published `2026-12-16T00:45:17Z` — **stale, GPL-3.0-or-later!**)

> **Scope note:** All facts below come exclusively from primary sources (GitHub REST API, raw files at pinned commit SHAs, Hugging Face Hub API, HTTP `Range: bytes=0-1023` / `0-131071` probes, and crates.io API). **No model weights were downloaded in full, and `tinyasr` has not yet been compiled or run on real Bangladeshi Banglish audio in this workspace.** Runtime unknowns are separated explicitly in §8.

---

## 1. Executive Summary

| Dimension | Verified Primary-Source Fact | Integration Implication for Kotha |
| :--- | :--- | :--- |
| **License** | **Apache-2.0** on GitHub HEAD and HF HEAD (relicensed from GPL-3.0 on `2026-12-29`), **but `crates.io` `tinyasr = "0.1.0"` is still `GPL-3.0-or-later`** | **Never** depend on `tinyasr = "0.1.0"` from crates.io. Pin a git `rev` at or after `ded454fb883c967cbb970a866170ada4b7f85fc9` (e.g., `c2e03f26...`) or wait for a new Apache-2.0 crates.io release ([#106](https://github.com/dkaraush/tinyasr/issues/106)). |
| **Runtime & Hardware** | Pure Rust, **zero Cargo dependencies**, **no `build.rs`**, **CPU-only** (zero GPU/Vulkan/CUDA/wgpu code), `std` + `no_std`, runtime x86_64 SIMD dispatch (SSE2/AVX/AVX2/AVX-512/VNNI) | **Zero VRAM impact** — strictly preserves Kotha's Optimus 0 MB idle VRAM / D3cold sleep invariant and adds no CMake/Vulkan/DLL build complexity. |
| **Windows x86_64 MSVC** | Statically clean (`0` Unix-only `std::os`/`libc`/`#[link]`/`mmap` hits; `0` x86_64 inline `asm!`). **`edition = "2024"`** (compatible with local `rustc 1.101.0` & CI `stable`). **No upstream Windows CI** exists. | Needs a quick compile/test verification on `x86_64-pc-windows-msvc` before integration. |
| **File Format** | HF distributes **`.gz` (gzip, `1f 8b 08`)** archives. **`tinyasr` does NOT decompress `.gz` natively** — caller must inflate first. Inner magic bytes: `TZF7` (`bn`, `gu-bn-pa-si-or-as`), `TZF3` (`en-*`), `TLID` (`tinylid`), `TPAR4\0\0\0` (`tinypar`), ONNX protobuf (`silero_vad`). | Kotha's `src-tauri/Cargo.toml` currently has `zip` (`deflate`), not `flate2`. Needs gzip decompression (e.g., `flate2` or streaming decode on download) and magic-byte validation on uncompressed bytes. |
| **Bengali Accuracy (Published)** | `models/bn.tzf.gz` (`35,834,382` B / `34.17 MiB`, 64.4M params, Zapformer INT4): **14.45% WER / 4.63% CER** on FLEURS (`n=400`), **9.86% / 2.62%** on CV17, **15.96% / 6.91%** on IndicVoices — vs. Whisper `large-v3-turbo` at **92.30% / 106.65% / 105.02% WER** in the same table. | Dramatically smaller (`34 MiB` vs `539 MiB` `bengaliai-whisper-medium-q5_0`) and CPU-fast. **Must benchmark on Kotha's Bangladeshi Banglish audio** before ranking against Bengali.AI or Gemma 4. |
| **Code-Switching (`bn` + EN)** | `bn/tokens.json` (`1,056` tokens) contains **132 Latin tokens** including all `a-z`/`A-Z` and frequent English merges (`▁the` ID 228, `▁and`, `▁that`, `▁you`, `ing`, `ion`); `gu-bn-pa-si-or-as` has **290 Latin tokens**. However, **no BN+EN code-switching benchmark exists**, and open issues report code-switching gaps on other packs ([#85](https://github.com/dkaraush/tinyasr/issues/85), [#108](https://github.com/dkaraush/tinyasr/issues/108), [#111](https://github.com/dkaraush/tinyasr/issues/111)). | **Proven:** vocabulary can emit mixed Bengali + Latin + ASCII/Bengali digits. **Unproven:** actual acoustic accuracy on Bangladeshi Banglish code-switching. |
| **Bengali Danda & EOU Caveats** | `bn` `text_config` omits `lang.0.full_stop` / `lang.0.ends`; `src/text.rs` `is_end()` omits `।` (U+0964), causing double full stops (`।.`) in live mode (open PR [#114](https://github.com/dkaraush/tinyasr/pull/114)). `bn` and `gu-bn-pa-si-or-as` have **no EOU head** (sentences end on 1.6 s silence live, 3.0 s file mode). | Post-process/dedupe `।.` until PR #114 lands; verify end-of-utterance UX on dictation pauses. |

---

## 2. Exact License Resolution (Apache-2.0 vs. GPL-3.0-or-later Conflict)

The conflict in secondary sources comes from **a real license transition on 2026-12-29** plus a **stale `crates.io` release**:

### 2.1 Verified Timeline & Current State

| Date (UTC) | Source / Commit | License | Details |
| :--- | :--- | :--- | :--- |
| `2026-11-17T12:12:32Z` | GitHub [`1e719246...`](https://api.github.com/repos/dkaraush/tinyasr/commits?path=LICENSE&per_page=10) | `GPL-3.0-or-later` | Initial GPL-3.0 license commit (`safer usage of model files, license, bumped version to 2`). |
| `2026-12-16T00:45:17Z` | crates.io [`tinyasr 0.1.0`](https://crates.io/api/v1/crates/tinyasr) (from GH [`fe093cb2...`](https://raw.githubusercontent.com/dkaraush/tinyasr/fe093cb214523821999dc66caca0a5ba0d87c07e/Cargo.toml)) | **`GPL-3.0-or-later`** | **STALE — DO NOT USE.** Also predates `tinylid` 2.5× speedup (`f8b2a9bf`), context biasing (`e20edf8d`), and single-language API enforcement (`39021c53`). `dependencies: []` ([crates.io deps API](https://crates.io/api/v1/crates/tinyasr/0.1.0/dependencies)). |
| `2026-12-28T22:38:31Z` | GitHub [`8bdecc4d...`](https://api.github.com/repos/dkaraush/tinyasr/commits/8bdecc4d2bdd3eb53f3c7961372f8b102ea86dd) | `GPL-3.0-or-later` + GPLv3 §7 App Store exception | Added `LICENSE-EXCEPTION.md` (3 lines). |
| `2026-12-28T22:47:30Z` | HF `f17c83f5...` | GPLv3 §7 exception | Mirrored `LICENSE-EXCEPTION.md` to Hugging Face. |
| `2026-12-29T12:33:52Z` | GitHub [`ded454fb...`](https://api.github.com/repos/dkaraush/tinyasr/commits/ded454fb883c967cbb970a866170ada4b7f85fc9) | **`Apache-2.0`** | `"License update from GPL-v3 to Apache 2.0"`: updated `Cargo.toml` (`+2/-3`), replaced `LICENSE` (`+202/-674`), **deleted `LICENSE-EXCEPTION.md`**, updated `README.md` (`+2/-2`). |
| `2026-12-29T12:39:50Z` – `12:45:03Z` | HF `06594b0e...`, `044d057f...`, `5f53dc96...`, `72d3693c...` | **`apache-2.0`** | Deleted `LICENSE-EXCEPTION.md`, replaced `LICENSE`, updated `README.md` & YAML frontmatter. |
| `2026-12-30T00:29:04Z` | GitHub issue [`#80`](https://github.com/dkaraush/tinyasr/issues/80) | **`Apache-2.0`** confirmed | Maintainer `@dkaraush` confirmed: *"License was changed to Apache 2.0, you are free to use it."* |

### 2.2 Verification Across Every Primary Artifact (at HEAD)
- **GitHub repo license API** (`https://api.github.com/repos/dkaraush/tinyasr/license`): `spdx_id: "Apache-2.0"`, `path: "LICENSE"`, `sha: "d645695673349e3947e8e5ae42332d0ac3164cd7"`.
- **GitHub `Cargo.toml`** ([`Cargo.toml` L5](https://raw.githubusercontent.com/dkaraush/tinyasr/c2e03f26442ab2e4b9e14c3919a85eede2f86d84/Cargo.toml)): `license = "Apache-2.0"`.
- **GitHub `README.md`** ([`README.md` L138-L142](https://raw.githubusercontent.com/dkaraush/tinyasr/c2e03f26442ab2e4b9e14c3919a85eede2f86d84/README.md)): *"tinyasr, including the model files in `models/`, is licensed under the Apache License 2.0."*
- **Hugging Face API metadata** (`https://huggingface.co/api/models/TelegramMessenger/TinyASR`): `cardData.license: "apache-2.0"`, tag `"license:apache-2.0"`.
- **Hugging Face `README.md`** ([`README.md` L266-L270](https://huggingface.co/TelegramMessenger/TinyASR/resolve/0b8ad96c026b90e3d47e20fa2b3d7b0c87a68239/README.md)): *"tinyasr, including the quantized models in `models/` and float32 checkpoints in `checkpoints/`, is licensed under the Apache License 2.0."*
- **HF vs. GH `LICENSE` file byte comparison:** GitHub `LICENSE` is `11,358` bytes (ends with `License.\n`); HF `LICENSE` is `11,357` bytes (ends with `License.`). Byte-identical after trailing-newline strip — both are standard Apache License 2.0 text. Neither repo contains a `NOTICE`, `COPYING`, or `LICENSE-EXCEPTION.md` file at root.
- **Sub-crate `web/wasm/Cargo.toml`** ([link](https://raw.githubusercontent.com/dkaraush/tinyasr/c2e03f26442ab2e4b9e14c3919a85eede2f86d84/web/wasm/Cargo.toml)): does not declare a separate `license` field; depends on root `tinyasr`.

### 2.3 Minor Licensing / Attribution Hygiene Notes
1. **Unfilled copyright line in `LICENSE` appendix:** `LICENSE` line 189 still has the template placeholder `Copyright [yyyy] [name of copyright owner]` (open PR [`#113`](https://github.com/dkaraush/tinyasr/pull/113) flags this).
2. **Third-party bundled model & training data attribution** (cited in both `README.md` files):
   - **`models/silero_vad.onnx.gz`:** [Silero VAD](https://github.com/snakers4/silero-vad) — **MIT** license.
   - **Training corpus:** [YODAS v3](https://huggingface.co/datasets/espnet/yodas3) (ESPnet, **CC BY 3.0**; per-source YouTube CC attribution on dataset card). Note open issue [`#126`](https://github.com/dkaraush/tinyasr/issues/126) requesting clarification on YODAS version/attribution for `ko.tzf.gz`.
   - **Uzbek pack only:** collaboration with `kotib.ai`.
3. **Rule for Kotha:** Cite `Apache-2.0` (git HEAD `c2e03f26...` / HF `0b8ad96c...`) plus MIT for `silero_vad.onnx`, and **never** use `tinyasr = "0.1.0"` from crates.io (still GPL-3.0-or-later).

---

## 3. `Cargo.toml`, Rust Toolchain & Windows x86_64 MSVC Compatibility

### 3.1 Exact Upstream `Cargo.toml`
From [`dkaraush/tinyasr/Cargo.toml`](https://raw.githubusercontent.com/dkaraush/tinyasr/c2e03f26442ab2e4b9e14c3919a85eede2f86d84/Cargo.toml) (`c2e03f26...`):

```toml
[package]
name = "tinyasr"
version = "0.1.0"
edition = "2024"
license = "Apache-2.0"
# ...
include = ["src/**", "include/**", "Cargo.toml", "README.md", "LICENSE"]

[lib]
crate-type = ["rlib", "staticlib"]

[features]
default = ["std"]
std = []
c-api = []

[dependencies]

[profile.release]
opt-level = 3
lto = "thin"
codegen-units = 1
panic = "abort"
```

- **No `rust-version` (MSRV)** field is declared (and `crates.io` reports `rust_version: null`).
- **No `build.rs`**, **no `.cargo/config.toml`**, **no C/C++ build dependencies**, **zero Cargo dependencies**.
- Note: `[profile.release]` (`panic = "abort"`, `lto = "thin"`) in a dependency crate is ignored by Cargo; only the workspace root profile applies.
- Note: `edition = "2024"` and `#[unsafe(no_mangle)]` (`src/ffi.rs`) require **Rust >= 1.85**.

### 3.2 Comparison Against Kotha's Build & CI Environment

| Setting | `dkaraush/tinyasr` (`c2e03f26...`) | Kotha (`src-tauri/Cargo.toml` & `.github/workflows/ci.yml`) | Compatibility |
| :--- | :--- | :--- | :--- |
| Rust `edition` | `2024` | `2021` ([`src-tauri/Cargo.toml` L6](file:///c:/Users/princ/Documents/whisper-suite-rust/src-tauri/Cargo.toml#L6)) | **Compatible** — Cargo permits `edition = "2021"` crates to depend on `edition = "2024"` crates when `rustc >= 1.85`. |
| Local `rustc` | — | `rustc 1.101.0 (4fe83d837 2026-12-22)` / `cargo 1.101.0` | **Compatible** |
| CI Rust toolchain | — | `dtolnay/rust-toolchain@stable` on `windows-latest` ([`ci.yml` L48](file:///c:/Users/princ/Documents/whisper-suite-rust/.github/workflows/ci.yml#L48)) | **Compatible** |
| `RUSTFLAGS` | — | `"-D warnings"` ([`ci.yml` L39](file:///c:/Users/princ/Documents/whisper-suite-rust/.github/workflows/ci.yml#L39)) | **Compatible** — Cargo applies `--cap-lints allow` to git/registry deps (verify on first build). |
| Gzip inflate crate | **None** (caller unzips) | Has `zip = "2"` (`deflate`), **no `flate2`** | **Gap** — add `flate2` (or decompress during download) if fetching `.tzf.gz` from HF. |
| Upstream CI coverage | **Only `pages-build-deployment`** ([GH workflows API](https://api.github.com/repos/dkaraush/tinyasr/actions/workflows)) | `windows-latest` MSVC | **No upstream Windows MSVC CI.** |

### 3.3 Static Source Audit for Windows x86_64 MSVC, SIMD, `unsafe`, Threading & GPU

Searched across all 20 Rust files under `src/` at `c2e03f26...`:

- **OS/FFI portability:** `0` hits for `std::os`, `libc`, `#[link]`, or `mmap`/`memmap`.
- **Inline assembly:** `10` `core::arch::asm!` blocks total — **all gated to ARM/AArch64** (`smmla`, `sdot` in `src/kernels.rs:354,394,2549,2765,3049,3120,3192,3236` and `src/lid/gemm.rs:132,172`). **`0` inline asm on `x86_64`.**
- **`unsafe` policy:** Crate root sets `#![deny(unsafe_code)]` (`src/lib.rs:39`), with scoped `#[allow(unsafe_code)]` (44 occurrences) in `src/kernels.rs`, `src/ffi.rs` (only under `feature = "c-api"`), `src/compat.rs` (only `not(feature = "std")`), and `src/par.rs` (thread pool `Job` `Send` + lifetime erasure in `Pool::run`, guarded by `Finish` drop barrier).
- **x86_64 SIMD dispatch (`src/kernels.rs:4390-4550`, `5343-5378`):**
  - Uses `core::arch::x86_64::*` + runtime `std::arch::is_x86_feature_detected!`:
    - Float levels (`X86`): `Sse2` → `Avx` → `Avx2`+`fma` → `Avx512` (`avx512f,bw,dq,vl`).
    - Integer levels (`IntX86`): `Avx` → `Avx2` → `AvxVnni` (`avxvnni`) → `Avx512Vnni` (`avx512vnni`).
  - Optional env overrides: `TINYASR_X86` (`sse2`/`avx`/`avx2`) and `TINYASR_INT_X86` (`avx2`).
  - **Issue [#106](https://github.com/dkaraush/tinyasr/issues/106) caveat:** Runtime dispatch is safe on older CPUs, **but the compiled binary contains AVX-512 instructions** (no Cargo feature exists to disable them at compile time).
- **GPU usage:** **`0` hits** for `cuda`, `vulkan`, `wgpu`, `metal`, `gpu`, or `opencl` anywhere in `src/`. **Strictly CPU-only.** *(Note: `benchmark.html`'s `1316.8x` RTX PRO 6000 Blackwell figure is an external CUDA/bf16 eval run, not the Rust crate.)*
- **Threading & cleanup (`src/par.rs`, `src/pool.rs`):**
  - Defaults to **1 thread** (calling thread only; spawns zero threads unless `set_threads(> 1)` is called).
  - `set_threads(n)` spawns `n - 1` named `"tinyasr"` `std::thread` workers lazily on first parallel step; `Drop for Pool` sets `quit = true`, wakes all workers, and **`join()`s them cleanly** (`src/par.rs:423-431`).
  - On `x86_64`, worker idle wait uses adaptive spin-then-block (`timed_spin()` returns `true` unconditionally on `x86_64`, `src/par.rs:76-78`, spinning up to measured `wake_ns` before `Condvar::wait`).
  - `set_parallel_for(...)` lets the host supply its own thread pool instead.
  - `pool.rs` caches scratch `Vec<f32>`/`Vec<i8>` buffers (up to `CAP = 3 << 20` values = ~12 MiB) during a pass, **and `Models::with_threads()` calls `pool::clear()` before returning** (`src/lib.rs:212-219`), freeing scratch buffers at rest.
- **No-`build.rs` compile status:** Not yet build-tested via `cargo check` in this workspace (read-only research scope).

---

## 4. Exact Hugging Face File Inventory, Download URLs, Sizes & Binary Magic Bytes

From [`https://huggingface.co/api/models/TelegramMessenger/TinyASR/tree/main?recursive=true`](https://huggingface.co/api/models/TelegramMessenger/TinyASR/tree/main?recursive=true) and [`?blobs=true`](https://huggingface.co/api/models/TelegramMessenger/TinyASR?blobs=true) at revision `0b8ad96c026b90e3d47e20fa2b3d7b0c87a68239`:
- **Total repo storage:** `11,424,515,780` bytes (~10.64 GiB), `387` files (`private: false`, `gated: false`).
- **`models/`:** **`41` files** (`38` quantized INT4 `*.tzf.gz` ASR packs + `tinylid.bin.gz` + `tinypar.tpar.gz` + `silero_vad.onnx.gz`), totaling **`1,361,016,065` bytes** (~1.27 GiB).
- **`checkpoints/float32/`:** Float32 `.safetensors` checkpoints (30 original `model.safetensors`, 10 dequantized `model.dequantized.safetensors`), `config.json`, `tokens.json`, SentencePiece `tokenizer.model`/`tokenizer.vocab`, and [`checkpoints/manifest.json`](https://huggingface.co/TelegramMessenger/TinyASR/resolve/0b8ad96c026b90e3d47e20fa2b3d7b0c87a68239/checkpoints/manifest.json). Only `en-es-it-pt` and `en-ru-uk` ship `eou_head.dequantized.safetensors` (`1,001,368` B each).
- **`train/`:** PyTorch/Icefall training, tokenizer, QAT, and `.tzf` export scripts (`train/README.md`).

### 4.1 Key Runtime Packs for Kotha (`TelegramMessenger/TinyASR`)

Resolve URL base: `https://huggingface.co/TelegramMessenger/TinyASR/resolve/main/` (pinned revision: `0b8ad96c026b90e3d47e20fa2b3d7b0c87a68239`).

| File | Resolve URL (`.../resolve/main/...`) | Exact Bytes (MiB) | LFS SHA-256 | Arch / Float32 Origin |
| :--- | :--- | ---: | :--- | :--- |
| `models/bn.tzf.gz` | [`models/bn.tzf.gz`](https://huggingface.co/TelegramMessenger/TinyASR/resolve/main/models/bn.tzf.gz) | `35,834,382` (`34.17`) | `acf676cdf33b97072f83224a5af7af105f1a4d86d7e448b6a4afc5d387cba791` | Zapformer (`TZF7`), original (64,430,689 params) |
| `models/gu-bn-pa-si-or-as.tzf.gz` | [`models/gu-bn-pa-si-or-as.tzf.gz`](https://huggingface.co/TelegramMessenger/TinyASR/resolve/main/models/gu-bn-pa-si-or-as.tzf.gz) | `38,290,793` (`36.52`) | `5199fb8981ed019731d7baa1b078043607814b9c10ee76f0ef741a4583d9c83d` | Zapformer (`TZF7`), original (69,681,249 params) |
| `models/en-es-it-pt.tzf.gz` | [`models/en-es-it-pt.tzf.gz`](https://huggingface.co/TelegramMessenger/TinyASR/resolve/main/models/en-es-it-pt.tzf.gz) | `32,201,841` (`30.71`) | `7f2dcfcf16abd076769291aff538afa48ae08697c1ec69b90c7b9896f28b2e20` | Zipformer (`TZF3`), original + EOU (65,929,462 params) |
| `models/en-ru-uk.tzf.gz` | [`models/en-ru-uk.tzf.gz`](https://huggingface.co/TelegramMessenger/TinyASR/resolve/main/models/en-ru-uk.tzf.gz) | `33,400,935` (`31.85`) | `5215d4e6c90b9c119f1267862d83833ba5b6ea9c28c5df4ebefe4265e26f2f53` | Zipformer (`TZF3`), original + EOU (66,195,196 params) |
| `models/en-fa.tzf.gz` | [`models/en-fa.tzf.gz`](https://huggingface.co/TelegramMessenger/TinyASR/resolve/main/models/en-fa.tzf.gz) | `30,111,631` (`28.72`) | `026ec5da9f9eede7619f2c18e1fe2766a389dd6368f998572d2edc7cb9e36411` | Zipformer, original |
| `models/en-km.tzf.gz` | [`models/en-km.tzf.gz`](https://huggingface.co/TelegramMessenger/TinyASR/resolve/main/models/en-km.tzf.gz) | `30,127,841` (`28.73`) | `3c967ecf85208ef859f8610084df306b844f01a82f072aeda1413f960774d590` | Zipformer, original |
| `models/tinylid.bin.gz` | [`models/tinylid.bin.gz`](https://huggingface.co/TelegramMessenger/TinyASR/resolve/main/models/tinylid.bin.gz) | `3,877,996` (`3.70`) | `40237963d6012b31ac8a62a3efe887f0a1a1a07ed6dd99bf0b3e48b739029876` | Whisper-tiny 4L int4g32 (`TLID`), original |
| `models/tinypar.tpar.gz` | [`models/tinypar.tpar.gz`](https://huggingface.co/TelegramMessenger/TinyASR/resolve/main/models/tinypar.tpar.gz) | `714,826` (`0.68`) | `cc84c450dd4e4fd84932e09f1e4154cced22ce2026a2e949d26ceeca072a4d50` | 4L Transformer int4g64 (`TPAR4`), original |
| `models/silero_vad.onnx.gz` | [`models/silero_vad.onnx.gz`](https://huggingface.co/TelegramMessenger/TinyASR/resolve/main/models/silero_vad.onnx.gz) | `1,936,861` (`1.85`) | `4f4fd094f7d05a852d037c5c190c91fd2c0b87047f4f788da63ad7322e7fbc13` | Silero VAD ONNX (MIT) |

*(No standalone `en.tzf.gz` exists — English is bundled in `en-es-it-pt`, `en-ru-uk`, `en-fa`, and `en-km`.)*

### 4.2 Remaining 32 ASR Packs in `models/`
All `.tzf.gz` packs in `TelegramMessenger/TinyASR/models/` (exact bytes from HF API tree):
- `am.tzf.gz` (`36,730,123`), `ar.tzf.gz` (`31,288,180`), `be.tzf.gz` (`36,771,925`), `bg-sr-hr-bs-sl-mk.tzf.gz` (`36,792,910`), `el.tzf.gz` (`35,845,004`), `fa.tzf.gz` (`35,815,690`), `fr-de.tzf.gz` (`32,274,593`), `he.tzf.gz` (`37,799,563`), `hi-mr-ur.tzf.gz` (`31,845,582`), `hu-fi-et.tzf.gz` (`37,774,766`), `id-ms.tzf.gz` (`31,307,736`), `ja.tzf.gz` (`38,764,152`), `ka-hy.tzf.gz` (`36,813,389`), `kk-ky.tzf.gz` (`37,766,858`), `ko.tzf.gz` (`37,771,646`), `ku.tzf.gz` (`36,787,158`), `lt-lv.tzf.gz` (`36,807,639`), `mn.tzf.gz` (`36,715,471`), `my.tzf.gz` (`35,838,550`), `nl-sv-no-da-is-af.tzf.gz` (`38,278,216`), `pl-cs-sk.tzf.gz` (`31,813,763`), `ro-sq.tzf.gz` (`36,809,390`), `ta-te-kn-ml.tzf.gz` (`38,749,394`), `tg.tzf.gz` (`36,742,394`), `th-lo.tzf.gz` (`36,804,870`), `tk.tzf.gz` (`36,778,359`), `tr-az.tzf.gz` (`31,313,496`), `tt-ba.tzf.gz` (`37,754,681`), `uz.tzf.gz` (`34,192,838`), `vi.tzf.gz` (`36,794,068`), `yue.tzf.gz` (`39,728,127`), `zh.tzf.gz` (`37,248,428`).

*(Sidecar config/tokenizer files are NOT needed at runtime — every `.tzf`, `.bin`, and `.tpar` embeds its own config, language rules, and token pieces. Notice also a minor gzip-header difference between GH and HF for `tinylid.bin.gz` (`3,878,012` vs `3,877,996`, 16 B) and `tinypar.tpar.gz` (`714,848` vs `714,826`, 22 B): HF stripped `orig_name`/`mtime` with `gzip -n`, whereas GH retains `tinylid_v16.bin` and `tinypar_v5_q4g64.tpar`.)*

*(Unquantized `f32` availability check: `tinyasr/src/model.rs` supports per-tensor `integer = 0` (`TensorMeta::F32`) inside `TZF1` and `TZF3`–`TZF7` files. However, Hugging Face `models/` ships **only INT4-quantized `*.tzf.gz` files** — no pre-built unquantized `f32` `.tzf` files exist upstream. Unquantized float32 weights live in `checkpoints/float32/<pack>/model.safetensors` (`257.8 MB` for `bn`, `278.8 MB` for `gu-bn-pa-si-or-as`) and must be exported to `TZF7` via [`train/export_tzf_zapformer.py`](https://huggingface.co/TelegramMessenger/TinyASR/resolve/0b8ad96c026b90e3d47e20fa2b3d7b0c87a68239/train/export_tzf_zapformer.py) before `tinyasr` can load them.)*

### 4.3 Verified Outer & Inner Magic Bytes (HTTP `Range: bytes=0-1023` + Cross-Check vs. Rust Parsers)

| File (HF `0b8ad96c...`) | Outer Header (`hex[0:10]`) | Gzip `orig_name` | Inner Magic (Decompressed Bytes) | Rust Parser Check |
| :--- | :--- | :--- | :--- | :--- |
| `models/bn.tzf.gz` | `1f 8b 08 08 20 c7 1f 6b 02 03` | `bn.tzf` | `54 5a 46 37` = **`TZF7`** (followed by `u32` cfg count `43`, `"arch"=1`, `"n_stacks"=4`, ...) | `src/model.rs:292-301` accepts `TZF1`–`TZF7` |
| `models/gu-bn-pa-si-or-as.tzf.gz` | `1f 8b 08 08 9d 7c 1b 6b 02 03` | `gu-bn-pa-si-or-as.tzf` | `54 5a 46 37` = **`TZF7`** (`cfg` count `43`, `"arch"=1`, ...) | `src/model.rs:300` |
| `models/en-es-it-pt.tzf.gz` | `1f 8b 08 08 b9 e7 fe 6a 02 03` | `en-es-it-pt.tzf` | `54 5a 46 33` = **`TZF3`** (`cfg` count `66`, `"shared"=32`, `"lang_size"=1024`, `"n_langs"=4`, ...) | `src/model.rs:300` |
| `models/en-ru-uk.tzf.gz` | `1f 8b 08 08 b8 e7 fe 6a 02 03` | `en-ru-uk.tzf` | `54 5a 46 33` = **`TZF3`** (`cfg` count `66`, `"shared"=32`, `"lang_size"=1024`, `"n_langs"=3`, ...) | `src/model.rs:300` |
| `models/tinylid.bin.gz` | `1f 8b 08 00 00 00 00 00 02 03` | *(stripped)* | `54 4c 49 44 01 00 00 00` = **`TLID` + `u32(1)`** (`n_mels=80`, `d=384`, `heads=6`, `n_layers=4`, `n_langs=79`, ...) | `src/lid/mod.rs:326` checks `b"TLID"` + `u32(1)` |
| `models/tinypar.tpar.gz` | `1f 8b 08 00 00 00 00 00 02 03` | *(stripped)* | `54 50 41 52 34 00 00 00 5e 1b 00 00` = **`TPAR4\0\0\0` + `u32` JSON hdr len `7006`** (`{"magic": "TPAR4", "version": 5, "group_size": 64, ...`) | `src/tinypar.rs:200` checks `b"TPAR4\0\0\0"` |
| `models/silero_vad.onnx.gz` | `1f 8b 08 08 e6 49 0c 6b 02 ff` | `silero_vad.onnx` | `08 08 12 06 73 69 6c 65 72 6f` (ONNX protobuf: `ir_version=8`, `producer_name="silero"`) | `src/vad.rs:58-64` parses Silero v5 or v6 |

**Critical decompression rule:** `tinyasr` **never** inflates `.gz` files itself (`src/lib.rs:15-16,140,180`: *"uncompressed - the host unzips a .tzf.gz"*). Passing raw `.tzf.gz` bytes yields `Err("not a tinyasr model file (TZF1/TZF2/TZF3/TZF4/TZF5/TZF6/TZF7)")`. For lowest peak RAM, decompress to disk once on download and load via `Models::load_file(asr_path, vad_path)` (which streams one tensor at a time, `src/lib.rs:167-177`).

*(Note: Because `models/` `.tzf.gz` files were not downloaded in full, exact uncompressed on-disk sizes were not measured; float32 master checkpoints are `257.8 MB` for `bn` and `278.8 MB` for `gu-bn-pa-si-or-as`, while INT4 packed `.tzf` weights are typically slightly larger than `.tzf.gz` — confirm exact uncompressed size during prototype download.)*

---

## 5. Language Capabilities, Output Semantics, Timestamps & Auxiliary Models

### 5.1 Bengali (`bn`) vs. Indic (`gu-bn-pa-si-or-as`) Tokenizers & Code-Switching Analysis
Inspected directly from [`checkpoints/float32/bn/tokens.json`](https://huggingface.co/TelegramMessenger/TinyASR/resolve/0b8ad96c026b90e3d47e20fa2b3d7b0c87a68239/checkpoints/float32/bn/tokens.json), [`tokenizer.vocab`](https://huggingface.co/TelegramMessenger/TinyASR/resolve/0b8ad96c026b90e3d47e20fa2b3d7b0c87a68239/checkpoints/float32/bn/tokenizer/tok_bn/tokenizer.vocab), [`bn/config.json`](https://huggingface.co/TelegramMessenger/TinyASR/resolve/0b8ad96c026b90e3d47e20fa2b3d7b0c87a68239/checkpoints/float32/bn/config.json), [`gu-bn-pa-si-or-as/tokens.json`](https://huggingface.co/TelegramMessenger/TinyASR/resolve/0b8ad96c026b90e3d47e20fa2b3d7b0c87a68239/checkpoints/float32/gu-bn-pa-si-or-as/tokens.json), and [`gu-bn-pa-si-or-as/config.json`](https://huggingface.co/TelegramMessenger/TinyASR/resolve/0b8ad96c026b90e3d47e20fa2b3d7b0c87a68239/checkpoints/float32/gu-bn-pa-si-or-as/config.json):

- **`models/bn.tzf.gz` (`n_langs=1`, `shared=1056`, `lang_size=0`, `arch=1` Zapformer v10 `c6`):**
  - `1,056` total tokens (`1,024` SentencePiece BPE pieces + 32 special/punct/reserved prefix slots):
    - `765` non-digit Bengali-script pieces (`U+0980..U+09FF` excl. digits) + **`10` Bengali digits `০–৯`** (`948`–`964`)
    - **`132` Latin/English tokens** — including **every single lowercase `a–z` and uppercase `A–Z`**, plus high-frequency English BPE merges such as `▁t` (score `-70`), `▁th` (`-103`), `▁a` (`-108`), `in` (`-112`), `er` (`-140`), `▁the` (`-195`), `ing` (`-282`), `▁I` (`-287`), `▁you` (`486`), `▁and` (`501`), `▁that` (`567`), `▁is` (`616`), `▁be` (`649`), `▁it` (`652`), `▁we` (`782`)
    - **`10` ASCII digits `0–9`** (`889`–`915`)
    - **`39` punctuation/symbol tokens**, including **Bengali danda `।` (ID `833`)**, `,`, `.`, `?`, `!`, `:`, `…`, `—`, `-`, `"`, `«`, `»`, `'`, `;`, `@`, `(`, `)`, `%`, `$`, `€`, `£`
    - `23` special (`<blk>`, `<sos/eos>`, `<unk>`, `<reserved23..31>`, `<dup:bn:...>`) + `1` `▁` + `76` stray other-script tokens (Arabic/Devanagari/CJK/ZWNJ/ZWJ, etc.)
  - **What this proves:** `bn.tzf.gz`'s tokenizer was trained on text containing substantial embedded English (consistent with YODAS v3 YouTube Bengali transcripts) and *structurally can* emit mixed Bengali + Latin English + punctuation + both digit systems.
  - **What this does NOT prove:** Actual Bangladeshi Banglish code-switching WER or whether technical English words come out in Latin vs. transliterated Bengali. Note open issues [`#85`](https://github.com/dkaraush/tinyasr/issues/85) (RU/EN IT terms: `Sentry` → `"в центре"`, `CORS` → `"курсы"` on `en-ru-uk`, 5/9 vs. Whisper `large-v3-turbo` 9/9) and [`#108`](https://github.com/dkaraush/tinyasr/issues/108) (`en-fa.tzf` `tinyasr_file_*` dropping minority-language segments during EN↔FA code-switching).
- **`models/gu-bn-pa-si-or-as.tzf.gz` (`n_langs=6`, `shared=3616`, `lang_size=0`, `arch=1` Zapformer):**
  - Covers `gu`, `bn`, `pa`, `si`, `or`, `as`. Contains `926` Bengali-codepoint tokens (shared partly with Assamese) and **`290` Latin tokens**.
  - Explicitly includes `ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz` and `।` inside `lang.1.own` (`bn`) — confirming intentional Latin-letter retention for Bengali, though note `tinyasr` **still enforces one language code per session/file** (`one_lang()` in `src/lib.rs:93-112`) and never switches languages mid-stream.
  - `bn.tzf.gz` is dedicated to Bengali (`34.17 MiB` vs `36.52 MiB`), whereas `gu-bn-pa-si-or-as` shares capacity across 6 languages. (No separate WER row for `gu-bn-pa-si-or-as` appears in `benchmark.html` or `README.md`.)

### 5.2 Punctuation, Capitalization & Known Bengali Bugs
- **Punctuation & capitalization:** Built into the ASR model itself (`src/train_tokenizer.py:20` preserves case and punctuation; `src/text.rs:240-250` capitalizes sentence starts via `cap()`).
- **Double full-stop bug on Bengali `।` (U+0964):**
  - `bn/config.json` has `"text_config": {"arch": "zapformer", "lang.0": "bn"}` with **no** `lang.0.full_stop` or `lang.0.ends`.
  - `src/model.rs:1428` defaults `full_stop` to `'.'`, and `src/text.rs:219` `is_end()` checks only `['.', '?', '!', '…', '។', '؟']` + `lang.ends`.
  - Result: when `bn` emits `।`, `Session::end_sentence()` / `Transcription::next_here()` appends a trailing `.`, producing **`।.`** — confirmed by open PR [`#114`](https://github.com/dkaraush/tinyasr/pull/114) (not yet merged as of `2026-12-30`).
- **Word timestamps:** Yes — `Word { text: String, start: f32, end: f32, join: bool }` (`src/lib.rs:116-122`), adjusted by transducer emission lag (`LAG = 0.32` s default, `TINYASR_LAG` env var, `src/text.rs:200-213`) and VAD-trimmed.
- **No per-word / per-segment confidence scores** in `Word` or `Event` (internal `W.lp` log-prob is not exposed publicly; only `Event::Eou { at, p }` and `lid::Model::detect` return probabilities).
- **End-of-turn (EOU) head:** Checked `checkpoints/README.md` AND the first 131 KB safetensors headers of `bn`, `gu-bn-pa-si-or-as`, `en-es-it-pt`, and `en-ru-uk`:
  - Only `en-ru-uk` and `en-es-it-pt` ship `eou_head.dequantized.safetensors` (`1,001,368` B).
  - Neither `bn` nor `gu-bn-pa-si-or-as` has `eou_head.*` in `checkpoints/float32/` (`eou_keys=[]`). Per `src/lib.rs:140`, `src/session.rs:581`, and `src/file.rs:23`, without an EOU head, sentences finalize after **1.6 s of silence** (`Session`, 40 frames) or **3.0 s of silence** (`Transcription`, 75 frames). *(Double-check `models.asr.has_head()` at runtime once downloaded.)*

### 5.3 Auxiliary Models: `tinylid`, `tinypar`, `silero_vad`
- **`tinylid.bin.gz` (`3.70 MiB`, `TLID` v1, Whisper-tiny 4-layer `d=384` encoder, int4g32):**
  - **78 languages + `other`** (`79` classes in `checkpoints/float32/tinylid/config.json`). **Includes `bn` (sister `as`) and `en` (no sisters).**
  - Dequantizes weights to f32 on load (**~31 MB RAM**, `src/lid/mod.rs:7`).
  - Optional Silero VAD gating via `set_vad(&vad_bytes)` so `detect()` / `speech()` ignores music/noise/silence.
  - **Caveat:** Open issue [`#111`](https://github.com/dkaraush/tinyasr/issues/111) (`2026-12-30`, 0 comments) reports language detection failures on Indian languages including Hindi, Bengali, Hinglish, and Banglish — test before relying on `tinylid` for automatic `bn`/`en` routing.
- **`tinypar.tpar.gz` (`0.68 MiB`, `TPAR4`, 4-layer `d=160` Transformer, int4g64):**
  - Paragraph & line-break insertion (`0 = space`, `1 = \n`, `2 = \n\n`) only when total transcript >= **`300` Unicode chars** (`MIN_PARA_CHARS`, `src/tinypar.rs:25`).
  - **`lang_list` has `126` languages and explicitly includes `"bn"` and `"en"`** ([`tinypar/config.json`](https://huggingface.co/TelegramMessenger/TinyASR/resolve/0b8ad96c026b90e3d47e20fa2b3d7b0c87a68239/checkpoints/float32/tinypar/config.json)), and `is_sent_end()` in `src/tinypar.rs:697` **already recognizes Bengali `।` and `॥`**.
  - Note: in `Session`, `tinypar` emits `Event::Replace(Vec<Word>)` at `finish()` replacing all committed words; in `Transcription`, it buffers ~4 upcoming pieces for lookahead (`src/file.rs:220-240`).
- **Context biasing (hotwords / Custom Vocabulary):**
  - `Session::set_context` / `set_context_phrases` and `Transcription::set_context` / `set_context_phrases` implement Aho-Corasick shallow fusion over BPE token IDs with full partial-match refund on fallback (`src/context.rs`).
  - Maps naturally to Kotha's **Custom Vocabulary** (filtering single-piece common words automatically and biasing multi-piece/OOV/CamelCase/acronym terms).

---

## 6. Published Benchmarks, Speed (RTF) & Memory Footprint

### 6.1 Bengali (`bn`) WER / CER (`benchmark.html`, `n=400` clips each)
Extracted verbatim from [`dkaraush/tinyasr/benchmark.html`](https://raw.githubusercontent.com/dkaraush/tinyasr/c2e03f26442ab2e4b9e14c3919a85eede2f86d84/benchmark.html) (`full beam=4`):

| Model (Size) | FLEURS (`bn`) | Common Voice 17 (`bn`) | Common Voice 27 (`bn`) | IndicVoices (`bn`) |
| :--- | :---: | :---: | :---: | :---: |
| **`tinyasr` (`bn.tzf.gz`, 34.2 MiB)** | **14.45% / 4.63%** | **9.86% / 2.62%** | **10.36% / 2.72%** | **15.96% / 6.91%** |
| `whisper_large_v3` (3.1 GB) | 75.32% / 30.79% *(n=399)* | 79.22% / 32.42% | 99.35% / 41.27% | 95.68% / 49.57% |
| `whisper_turbo` (1.6 GB) | 92.30% / 49.26% | 106.65% / 70.28% | 118.66% / 73.45% | 105.02% / 77.36% |
| `omniasr_ctc_300m` (1.2 GB) | 33.59% / 8.92% | 39.29% / 10.14% | 39.99% / 10.24% | 69.89% / 45.79% |
| `omniasr_7b` (29.1 GB) | 15.56% / 4.03% | 12.32% / 2.83% | 13.19% / 3.08% | 26.91% / 9.89% |
| `google chirp3` *(Cloud)* | 12.76% / 3.50% | 12.75% / 3.75% | 14.93% / 4.70% | 24.17% / 12.61% *(n=395)* |
| `voxtral3` *(Cloud)* | 11.68% / 2.83% | 11.38% / 2.83% | 11.89% / 3.03% | 19.20% / 9.32% |
| `mai_transcribe_2_5` *(Cloud)* | 10.89% / 2.57% | 8.67% / 1.87% | 8.68% / 1.90% | 14.98% / 5.17% |

For comparison with English (`en-es-it-pt` / `en-ru-uk`, `~31–32 MiB`) in `benchmark.html`: FLEURS `7.77% / 3.40%`, CV17 `13.48% / 6.63%`, CV27 `16.51% / 8.62%`, LibriSpeech other `8.30% / 3.45%`, VoxPopuli `9.49% / 5.01%`, **AMI (IHM conversational meetings) `27.70% / 19.97%`**.  
*(Notice: no Bangladeshi-specific dataset such as SUBAK.KO / Bengali.AI Kaggle private set and no Banglish code-switching dataset is included in `benchmark.html`.)*

### 6.2 Speed & RAM Claims (Note Primary-Source Discrepancies!)

| Metric | GitHub `README.md` (`c2e03f26...`) | HF `README.md` (`0b8ad96c...`) | `benchmark.html` (`c2e03f26...`) |
| :--- | :--- | :--- | :--- |
| Model RAM | `around 120 MiB` | `~100 MiB` | Not listed |
| Audio RAM (`Transcription`) | `~2–3 MiB` constant sliding window | — | — |
| Fold7 speed (`beam=4`) | `~48×` realtime | `~39×` realtime | `38.7×` (`RTF=0.0259`) |
| Apple M5 Pro (4 threads, `beam=4`) | `~155×` realtime | `~120×` realtime | `120.3×` (`RTF=0.0083`) |
| Wasm M5 Pro | `~65×` (1T relaxed) / `~90×+` (4T Chrome) | `~60×` (4T Chrome) | — |
| RTX PRO 6000 Blackwell | — | — | `1316.8×` *(external CUDA/bf16 eval, NOT Rust crate)* |
| x86_64 Windows CPU | **Not reported** | **Not reported** | *(Community report in [#85](https://github.com/dkaraush/tinyasr/issues/85): Ryzen 7 8845H, `en-ru-uk`, ~6% avg CPU across 16 logical threads)* |

- **Live-session slow-device caveat:** Open issue [`#72`](https://github.com/dkaraush/tinyasr/issues/72) reports unbounded open-region growth / RAM bloat (1.1 GB after 5 min) in `Session` if decode RTF × multiplier approaches ≥ 1 (less likely on a fast desktop x86_64 CPU, still good to know).

---

## 7. Exact Public Rust API (`tinyasr` `c2e03f26...`)

### 7.1 Constants, Types & Audio Contract (`src/lib.rs`)
- **Audio format:** **16 kHz (`SAMPLE_RATE = 16_000`), mono `f32` in `[-1.0, 1.0]`** (note: `lid::Model::predict_resampled` also accepts `RATES` in 1–768 kHz; ASR does not resample).
- `pub const DEFAULT_BEAM: usize = 4;` (`1` = greedy)
- `pub const DEFAULT_CONTEXT_SCORE: f32 = 1.3;` *(Note doc mismatch: `include/tinyasr.h:148` and `src/ffi.rs:471,519` comments claim default `1.5`, while `src/context.rs:18` actually uses `1.3`.)*
- `pub fn version() -> u32` (returns `10` at `c2e03f26...`)
- `pub struct Word { pub text: String, pub start: f32, pub end: f32, pub join: bool }`
- `pub enum Event { Commit(Vec<Word>), Replace(Vec<Word>), Partial { open: Vec<Word>, tail: Vec<Word> }, Eou { at: f32, p: f32 } }`
- `pub struct Files<'a> { pub asr: &'a [u8], pub vad: &'a [u8] }` *(both uncompressed)*
- `pub struct Options { pub clock: Option<Box<dyn Fn() -> f64>>, pub decode_rtf: f32, pub beam: usize, pub low_cpu: bool }`

### 7.2 Main Entry Points
- **`Models`** (`src/lib.rs:147-249`, immutable after setup; thread-safe sharing across sessions/transcriptions):
  - `Models::load(f: Files) -> Result<Models, &'static str>`
  - `Models::load_file(asr: impl AsRef<Path>, vad: impl AsRef<Path>) -> Result<Models, &'static str>` *(streams `.tzf` tensor-by-tensor)*
  - `set_para(&mut self, para: Option<&[u8]>)` / `set_para_file(&mut self, para: Option<&Path>)`
  - `set_threads(&mut self, threads: usize)` / `set_parallel_for(&mut self, threads: usize, f: ...)`
  - `langs(&self) -> Vec<&str>`, `chunk_ms(&self) -> u32`
- **`Session<'m>`** — Live streaming (320 ms chunks) + periodic full-context re-decode (`src/session.rs`):
  - `Session::new(m: &'m Models, lang: &str, opt: Options) -> Result<Session<'m>, String>` — **errors if `lang` is empty, missing from model, or a list** (e.g. `"en,bn"`).
  - `set_context(&mut self, sources: &[(&str, f32)], score: f32)` / `set_context_phrases(&mut self, phrases: &[&str], score: f32)`
  - `push(&mut self, x: &[f32]) -> Vec<Event>`, `finish(&mut self) -> Vec<Event>`, `lang(&self) -> &str`
- **`Transcription<'m>`** — Chunked offline file mode (full-context pass only, ~2–3 MiB sliding window, `src/file.rs`):
  - `Transcription::new(m: &'m Models, lang: &str, beam: usize) -> Result<Transcription<'m>, String>`
  - `set_context(...)` / `set_context_phrases(...)`
  - `push(&mut self, pcm: &[f32])`, `finish(&mut self)`, implements `Iterator<Item = Vec<Word>>`
  - `lang(&self) -> &str`, `duration(&self) -> f32`, `position(&self) -> f32`
- **`lid::Model`** (`src/lid/mod.rs`, `include/tinylid.h`):
  - `from_bytes(&[u8])` / `from_file(path)`, `set_vad(&mut self, silero_onnx: &[u8])`, `set_threads(usize)`, `set_parallel_for(...)`
  - `languages(&self) -> &[String]`, `detect(&self, audio: &[f32], candidates: &[&str]) -> Option<(String, f32)>`
  - `predict(&self, audio: &[f32], mode: Mode) -> Vec<f32>`, `predict_parallel(...)`, `predict_resampled(...)`, `restrict(...)`, `top(...)`, `speech_ranges(...)`, `speech(...)`
- **Built-in Silero VAD:** `pub use vad::{Vad, VadState};` (`Vad::from_onnx`, `Vad::chunk` on 512-sample / 32 ms chunks).
- **Clean unloading:** Dropping `Models` drops all packed tensors, joins worker threads in `Pool::drop`, and `pool::clear()` frees scratch buffers after every call (`src/lib.rs:218`). No GPU memory, no global threads, no memory-mapped files.

---

## 8. Conflicts, Risks & Unresolved Questions (Must Verify in a Prototype)

1. **Secondary-source conflicts resolved:**
   - **License (`GPL-3.0-or-later` vs `Apache-2.0`):** Both are historically true — `crates.io 0.1.0` (`2026-12-16`) is still **GPL-3.0-or-later**, while GitHub `main` (`ded454fb...`) and HF `main` (`044d057f...`) switched to **Apache-2.0** on `2026-12-29`.
   - **Speed/RAM numbers:** GH `README.md` (`~48×` Fold7 / `~155×` M5 Pro / `~120 MiB` RAM) differs from HF `README.md` (`~39×` / `~120×` / `~100 MiB`) and `benchmark.html` (`38.7×` / `120.3×`).
   - **Default context-biasing score:** `tinyasr.h` / `src/ffi.rs` docs say `1.5`, actual code `src/context.rs:18` uses `1.3`.
   - **Bengali `।` handling:** `tinypar.rs:697` treats `।` as sentence-end, but `text.rs:219` `is_end()` does not and `bn/config.json` omits `lang.0.full_stop`/`lang.0.ends` (open PR `#114`).
2. **Unresolved questions requiring a real Windows prototype:**
   - **Bangladeshi Banglish code-switching WER:** `bn.tzf.gz` *can* emit Latin English (`132` tokens covering `a-z`/`A-Z` + common English merges), and `gu-bn-pa-si-or-as.tzf.gz` has `290` Latin tokens, **but neither has published Bangladeshi accent or Banglish code-switching benchmarks.** Test both against `bengaliai-whisper-medium-q5_0` and `large-v3-turbo-q5_0` on real Kotha dictation clips (with and without `set_context_phrases`!).
   - **`bn.tzf.gz` vs `gu-bn-pa-si-or-as.tzf.gz`:** Compare actual Bengali WER, Latin English recall, and `।` emission on real speech.
   - **Exact `bn.tzf` uncompressed size, peak RSS, and x86_64 Windows CPU RTF** (1T vs 4T on Zephyrus G14).
   - **Actual `cargo check --target x86_64-pc-windows-msvc`** build verification (plus verifying whether `RUSTFLAGS="-D warnings"` interacts cleanly with the git dependency).
   - **Confirm `models.asr.has_head()` on `bn.tzf`** (expected `false` from `checkpoints/README.md` + safetensors header scan) and evaluate 1.6 s silence cutoff feel in live dictation.
   - **`tinylid` accuracy on Bangladeshi Bengali / English / Banglish** (given open issue `#111`).

---

## 9. Windows MSVC Prototype Benchmark Results (`prototype/tinyasr`, 2026-12-30)

Tested on **AMD Ryzen 7 5800HS** (8C / 16T, Zen 3 — `AVX2`, no `AVX-512` / no `AVX-VNNI`), `rustc 1.101.0` (`x86_64-pc-windows-msvc`), release build via `prototypes/tinyasr/`. Public test clips: 4 Bangladeshi Bengali clips (`SUST-CSE-Speech/SUBAK.KO` test rows `0`–`3`), 2 English clips (`openslr/librispeech_asr` clean test rows `0`–`1`), 2 stitched mixed clips (`subakko_3` + 0.35s silence + `libri_0` in both orders), and a 46.9s concatenated file clip. Unquantized `bn-f32.tzf` was exported from `checkpoints/float32/bn/model.safetensors` with zero PyTorch (`numpy` + `safetensors`); all 4 `encoder.encoders.*.proj.weight` scale ratios matched `(k^-0.5) / 0.3` to 4 decimal places.

### 9.1 Critical Build & CI Findings
1. **Upstream git repo is `2.02 GB` (`size: 2023610` KB via `gh api`):** Binary models were committed to git history. A raw Cargo `git = "https://github.com/dkaraush/tinyasr"` dependency stalled at `9.2 MB` after 3+ minutes and is unusable for dev checkouts / CI. Production must either **vendor the Apache-2.0 `src/` crate** (`28` files via sparse clone, `< 2 MB` incl. git metadata, `11 s`) or wait for an Apache-2.0 `crates.io` release ([#106](https://github.com/dkaraush/tinyasr/issues/106)).
2. **Windows x86_64 MSVC build:** Compiled cleanly on first release build with **zero Windows/MSVC/SIMD errors**.
3. **CI `RUSTFLAGS="-D warnings"` lint hit:** Only **1 warning** in the entire crate — `dead_code` on `LangInfo.code0` (`src/model.rs:1361`). Vendored `path` builds fail under `-D warnings` unless that single field gets `#[allow(dead_code)]` (or lints are capped).

### 9.2 Verified Uncompressed Disk Sizes (`.gz` Inflated via Python `gzip`)

| Artifact | Compressed (`.gz`) | Uncompressed | Ratio | Verified Inner Magic |
| :--- | ---: | ---: | ---: | :--- |
| `bn.tzf` (INT4) | `35,834,382` B (`34.17 MiB`) | **`40,115,488` B (`38.26 MiB`)** | `1.12×` | `TZF7` |
| `gu-bn-pa-si-or-as.tzf` (INT4) | `38,290,793` B (`36.52 MiB`) | **`42,788,832` B (`40.81 MiB`)** | `1.12×` | `TZF7` |
| `en-es-it-pt.tzf` (INT4) | `32,201,841` B (`30.71 MiB`) | **`36,923,569` B (`35.21 MiB`)** | `1.15×` | `TZF3` |
| `silero_vad.onnx` | `1,936,861` B (`1.85 MiB`) | **`2,204,103` B (`2.10 MiB`)** | `1.14×` | ONNX (`ir_version=8`, `"silero"`) |
| `tinylid.bin` | `3,877,996` B (`3.70 MiB`) | **`4,443,098` B (`4.24 MiB`)** | `1.15×` | `TLID\x01\0\0\0` |
| `tinypar.tpar` | `714,826` B (`0.68 MiB`) | **`809,036` B (`0.77 MiB`)** | `1.13×` | `TPAR4\0\0\0` |
| `bn-f32.tzf` (exported unquantized) | — | **`253,435,672` B (`241.70 MiB`)** | `6.32×` vs INT4 | `TZF7` (`570` f32 tensors) |

### 9.3 Accuracy, Speed & Memory (`beam=4`)

| Workload / Mode | Model | Avg WER / CER | Speed (`×` realtime) | Load ms | Peak RSS | Notes |
| :--- | :--- | :---: | :---: | :---: | :---: | :--- |
| `SUBAK.KO` (4 clips, `file`, 4T) | `bn-int4` | `16.53% / 3.15%` | `14.9×` (`RTF 0.0669`) | `294–325` | `95.9 MiB` | `subakko_0` WER 35% is compound spacing (`CER 2.7%`) |
| `SUBAK.KO` (4 clips, `file`, 4T) | `bn-f32` | `17.49% / 3.36%` | `10.1×` (`RTF 0.0987`) | `384–421` | `297.0 MiB` | Slightly worse than QAT `bn-int4`, 3.1× peak RAM |
| `SUBAK.KO` (4 clips, `file`, 4T) | `indic-int4` | **`15.08% / 2.62%`** | `14.5×` (`RTF 0.0688`) | `310–351` | `98.8 MiB` | **Best pure BN** (`0.0%` WER on `subakko_3`) |
| `SUBAK.KO` (`live` `Session`, 4T) | `bn-int4` | `27.1%` *(2 clips)* | **`1.3–1.5×`** | — | — | `eou=[]`, `danda_dot=False` |
| `SUBAK.KO` (`live` `Session`, 4T) | `bn-f32` | `29.1%` *(2 clips)* | **`1.1×`** | — | — | **Near real-time stall risk (issue `#72`)** |
| `SUBAK.KO` (`live` `Session`, 4T) | `indic-int4` | `23.3%` *(2 clips)* | **`1.3–1.4×`** | — | — | `eou=[]`, `danda_dot=False` |
| `LibriSpeech` (2 clips, `file`/`live`, 4T) | `en-es-it-pt` | `0.0–4.7% / 0.0–3.9%` | `15.6–23.2×` file / `2.3–3.4×` live | — | `77.2–93.5 MiB` | **EOU head confirmed:** `p=0.81–0.85` |

### 9.4 Thread Scaling (`subakko_long_47s.wav`, `46.9 s`, `file` mode, `beam=4`)

| Model | `1T` (RTF / `×` / Peak) | `2T` (RTF / `×` / Peak) | `4T` (RTF / `×` / Peak) | Steady RSS |
| :--- | :---: | :---: | :---: | :---: |
| `bn-int4` | `7,196 ms` (`0.153` / `6.5×` / `103.8 MiB`) | `4,887 ms` (`0.104` / `9.6×` / `125.3 MiB`) | `3,848 ms` (`0.082` / `12.2×` / `165.1 MiB`) | `56.3 → 61.8 MiB` |
| `bn-f32` | `8,998 ms` (`0.192` / `5.2×` / `305.6 MiB`) | `5,831 ms` (`0.124` / `8.0×` / `326.3 MiB`) | `4,275 ms` (`0.091` / `11.0×` / `365.9 MiB`) | `258.1 → 263.7 MiB` |
| `indic-int4` | `7,223 ms` (`0.154` / `6.5×` / `108.4 MiB`) | `4,684 ms` (`0.100` / `10.0×` / `129.5 MiB`) | `3,443 ms` (`0.073` / `13.6×` / `170.0 MiB`) | `60.2 → 65.2 MiB` |

*(Note: `1T` on Zen 3 is still `5.2–6.5×` realtime in file mode — plenty fast for Battery Saver — and uses ~60 MiB less peak scratch RAM than `4T`.)*

### 9.5 Stitched Code-Switching, Context Biasing & `tinylid`
- **Code-switching surprise (`stitched_bn_en.wav` & `stitched_en_bn.wav`):**
  - **`bn-int4` (`bn.tzf`, `lang="bn"`) preserved BOTH Bengali and English in native script** in both orders (e.g., `"Concord return to its place emits the tense. তোমার খালা হয় না..."` / `"...। Caroncord return to its place emits the tanch."`).
  - **`bn-f32` (`bn-f32.tzf`, `lang="bn"`)** behaved identically (`"amids the tanch"`).
  - **`gu-bn-pa-si-or-as` (`indic-int4`, `lang="bn"`) DROPPED the English segment completely in both orders** (and even clipped the first half of Bengali in `stitched_en_bn.wav`).
  - **`en-es-it-pt` (`en-int4`, `lang="en"`)** dropped Bengali completely and transcribed English accurately.
- **Context biasing (`set_context_phrases`):** Supplying `"পানাম নগরের,সোনারগাঁও,বিলাতি"` on `subakko_0.wav` directly corrected `পানামনগরের` → `পানাম নগরের`!
- **`tinylid` (`Mode::Fast`, 1T, `20.1–35.5 MiB` peak RSS, `95–618 ms`):**
  - Pure Bangladeshi Bengali (`SUBAK.KO`): **4/4 `bn`** (`p = 0.809–0.982`).
  - Pure English (`LibriSpeech`): **2/2 `en`** (`p = 0.973–0.981`).
  - Stitched mixed (`bn+en` / `en+bn`): picked `bn` (`0.847` / `0.595`), which routes to `bn.tzf` (safe) rather than `en-es-it-pt` (which would drop Bengali).
- **EOU & `।.`:** Confirmed `eou=[]` (no EOU head) on `bn-int4`, `bn-f32`, and `indic-int4`, vs. real EOU events (`p=0.81–0.85`) on `en-es-it-pt`. `।.` did not occur on these 2 live clips, though keeping a cheap dedupe guard until PR `#114` merges remains good insurance.

### 9.6 Real-World Bangladeshi Banglish YouTube Benchmark (`Learn with Sumit`, `gFicda3xgKc`)
Downloaded two 25s excerpts (`0:35–1:00` and `2:10–2:35`) from *১০ মিনিটে React — A top level overview of React JS in Bangla* (`Learn with Sumit - LWS - Bangladesh`, real conversational Bangladeshi Bengali + software engineering English code-switching):

| Model | Clip 1 (`0:35–1:00`, 25s) | Clip 2 (`2:10–2:35`, 25s) | Speed / Peak RSS | Verdict |
| :--- | :--- | :--- | :---: | :--- |
| **`indic-int4`** (`gu-bn-pa-si-or-as.tzf`) | **100% recall** — emitted `most loved frameworks`, `view JSF`, `2020`, `রিঅ্যাক্টের পপুলারিটি`, `অ্যাঙ্গুলারের`, `ভিউ জেসের ডিফারেন্স` | **100% recall** — literally emitted **`index file`**, **`ES6`**, and **`JSX`** in Latin script inside fluent Bangladeshi Bangla! | `5.9–12.7×` / `133–162 MiB` | **Clear winner** for real Bangladeshi Banglish AND pure `SUBAK.KO` (`15.08%` WER) |
| **`bn-int4`** (`bn.tzf`) | Dropped ~80% of clip (12 words only) | Dropped first ~10s; wrote `"জে সেক্স"` instead of `JSX`, `"রিয়াক্টেড"` instead of `রিয়াক্টের` | `14.8–20.2×` / `129 MiB` | Better on clean studio/stitched English, drops segments on fast conversational YouTube Banglish |
| **`bn-int4 + ctx`** *(12 React/JS terms)* | Rescued most of clip (`statistics`, `Reacted`, `popularity`, `survey`, `Frameworks`) | Still dropped first ~10s; injected `library`, still `"জে সেক্স"` | `11.6–14.6×` / `129–134 MiB` | Context biasing helps recall, still behind `indic-int4` |
| **`bn-f32`** *(unquantized export)* | Dropped ~90% of clip (7 words only) | Dropped first ~65% of clip | `12.9–16.7×` / `331 MiB` | Strictly worse than QAT INT4 (`bn` was QAT-trained); 3× RAM, 6.3× disk |
| **`en-int4`** (`en-es-it-pt.tzf`) | `"Statistics reacted."` | `"Index.js file pubent, jet six input syntax use code,"` | `28.6–31.3×` / `103–112 MiB` | Strictly English-only |
| **`tinylid`** (`Mode::Fast`, 1T) | `bn` (`p = 0.996`) | `bn` (`p = 0.991`) | `1.5 s` / `~30 MiB` | Correctly detects Banglish as `bn` |
