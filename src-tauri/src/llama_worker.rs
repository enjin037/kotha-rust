use crate::dictation_policy::{style_and_cursor_directives, CursorAppCategory};
use crate::downloader::{ArtifactDownloader, DownloadOptions};
use crate::settings::{GpuBackend, OutputStyle};
use crate::worker_runtime::{
    open_rolling_worker_log, LlamaLaunchError, LlamaLaunchMode, LlamaProcess, LlamaProcessAdapter,
    LlamaServerConfig, RuntimeFuture,
};
use base64::engine::general_purpose::STANDARD as BASE64;
use base64::Engine;
use serde::Deserialize;
use std::fs::{self, File};
use std::io::{self, Write};
use std::net::TcpListener;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

fn shared_llama_http_client() -> &'static reqwest::Client {
    static CLIENT: OnceLock<reqwest::Client> = OnceLock::new();
    CLIENT.get_or_init(|| {
        reqwest::Client::builder()
            .pool_idle_timeout(Duration::from_secs(90))
            .tcp_keepalive(Duration::from_secs(30))
            .build()
            .expect("failed to build shared llama reqwest client")
    })
}
use unicode_normalization::UnicodeNormalization;

#[cfg(windows)]
use std::os::windows::process::CommandExt;

#[cfg(windows)]
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

/// Pinned official `ggml-org/llama.cpp` Windows releases with Gemma 4 audio (`gemma4a`) support.
pub const LLAMA_CPP_RELEASE_TAG: &str = "b13740";
pub const LLAMA_CPP_WIN_VULKAN_URL: &str =
    "https://github.com/ggml-org/llama.cpp/releases/download/b13740/llama-b13740-bin-win-vulkan-x64.zip";
pub const LLAMA_CPP_WIN_CUDA_URL: &str =
    "https://github.com/ggml-org/llama.cpp/releases/download/b13740/llama-b13740-bin-win-cuda-12.4-x64.zip";
pub const LLAMA_CPP_WIN_CUDART_URL: &str =
    "https://github.com/ggml-org/llama.cpp/releases/download/b13740/cudart-llama-bin-win-cuda-12.4-x64.zip";

const HEALTH_POLL_TIMEOUT: Duration = Duration::from_secs(90);
const INFERENCE_TIMEOUT: Duration = Duration::from_secs(45);
/// Offload mmproj to CPU on <=6.5 GiB free VRAM GPUs (e.g. RTX 3060 Laptop 6 GB) to prevent Vulkan/CUDA VRAM spillover.
const MMPROJ_OFFLOAD_MIN_FREE_MIB: u64 = 6656;

#[derive(Debug, Clone, PartialEq, Eq)]
struct DetectedGpuDevice {
    id: String,
    name: String,
    free_mib: u64,
    is_discrete: bool,
}

pub struct RealLlamaProcess {
    child: Mutex<Option<Child>>,
    port: u16,
    device: String,
}

pub struct RealLlamaProcessAdapter;

pub fn llama_runtime_dir(data_dir: &Path, backend: GpuBackend) -> PathBuf {
    let sub = match backend {
        GpuBackend::Vulkan => "llama-vulkan",
        GpuBackend::Cuda => "llama-cuda",
    };
    data_dir.join("runtime").join(sub)
}

fn llama_server_filename() -> &'static str {
    if cfg!(windows) {
        "llama-server.exe"
    } else {
        "llama-server"
    }
}

pub fn llama_server_binary(data_dir: &Path, backend: GpuBackend) -> Option<PathBuf> {
    let candidate = llama_runtime_dir(data_dir, backend).join(llama_server_filename());
    if fs::metadata(&candidate).is_ok_and(|m| m.is_file() && m.len() > 0) {
        Some(candidate)
    } else {
        None
    }
}

/// Returns true if the archive entry filename should be extracted for `llama-server`.
fn should_extract_runtime_entry(file_name: &str) -> bool {
    let lower = file_name.to_ascii_lowercase();
    lower == "llama-server.exe"
        || lower == "llama-server"
        || lower.ends_with(".dll")
        || lower.ends_with(".so")
}

fn extract_runtime_zips(zip_paths: &[&Path], dest_dir: &Path) -> Result<PathBuf, String> {
    fs::create_dir_all(dest_dir).map_err(|err| {
        format!(
            "Failed creating llama runtime dir {}: {err}",
            dest_dir.display()
        )
    })?;

    let staging_dir = dest_dir.join(".staging");
    let _ = fs::remove_dir_all(&staging_dir);
    fs::create_dir_all(&staging_dir)
        .map_err(|err| format!("Failed creating staging dir {}: {err}", staging_dir.display()))?;

    let mut staged_dlls: Vec<String> = Vec::new();
    let mut staged_server_name: Option<String> = None;

    for zip_path in zip_paths {
        let file = File::open(zip_path).map_err(|err| {
            format!(
                "Failed opening llama runtime archive {}: {err}",
                zip_path.display()
            )
        })?;
        let mut archive = zip::ZipArchive::new(file)
            .map_err(|err| format!("Invalid llama runtime zip archive: {err}"))?;

        for i in 0..archive.len() {
            let mut entry = archive
                .by_index(i)
                .map_err(|err| format!("Failed reading zip entry #{i}: {err}"))?;
            if entry.is_dir() {
                continue;
            }
            let Some(enclosed) = entry.enclosed_name() else {
                continue;
            };
            let Some(file_name) = enclosed.file_name().and_then(|n| n.to_str()) else {
                continue;
            };
            if !should_extract_runtime_entry(file_name) {
                continue;
            }

            let staged_path = staging_dir.join(file_name);
            let mut out_file = File::create(&staged_path)
                .map_err(|err| format!("Failed creating {}: {err}", staged_path.display()))?;
            io::copy(&mut entry, &mut out_file)
                .map_err(|err| format!("Failed extracting {}: {err}", staged_path.display()))?;
            out_file
                .flush()
                .map_err(|err| format!("Failed flushing {}: {err}", staged_path.display()))?;

            let lower = file_name.to_ascii_lowercase();
            if lower == "llama-server.exe" || lower == "llama-server" {
                staged_server_name = Some(file_name.to_string());
            } else if !staged_dlls.iter().any(|d| d.eq_ignore_ascii_case(file_name)) {
                staged_dlls.push(file_name.to_string());
            }
        }
    }

    let Some(server_name) = staged_server_name else {
        let _ = fs::remove_dir_all(&staging_dir);
        return Err(
            "Downloaded llama.cpp archive did not contain llama-server binary.".to_string(),
        );
    };

    // Move all DLLs into dest_dir BEFORE moving llama-server.exe so a partial extraction never looks installed.
    for dll_name in staged_dlls {
        let from = staging_dir.join(&dll_name);
        let to = dest_dir.join(&dll_name);
        if to.exists() {
            let _ = fs::remove_file(&to);
        }
        fs::rename(&from, &to)
            .map_err(|err| format!("Failed finalizing {}: {err}", to.display()))?;
    }

    let server_from = staging_dir.join(&server_name);
    let server_to = dest_dir.join(&server_name);
    if server_to.exists() {
        let _ = fs::remove_file(&server_to);
    }
    fs::rename(&server_from, &server_to)
        .map_err(|err| format!("Failed finalizing {}: {err}", server_to.display()))?;
    let _ = fs::remove_dir_all(&staging_dir);

    Ok(server_to)
}

async fn download_zip_to<F>(url: &str, dest_path: &Path, on_progress: &F) -> Result<(), String>
where
    F: Fn(u64, Option<u64>) + Send + Sync,
{
    let opts = DownloadOptions::default().with_context_label("llama-server runtime download");
    ArtifactDownloader::shared()
        .download_to_file(url, dest_path, opts, |p| {
            on_progress(p.downloaded_bytes, p.total_bytes);
        })
        .await?;
    Ok(())
}

/// Download and extract the pinned Windows Vulkan or CUDA 12.4 `llama-server` runtime on demand.
pub async fn ensure_llama_runtime<F>(
    data_dir: &Path,
    backend: GpuBackend,
    on_progress: F,
) -> Result<PathBuf, String>
where
    F: Fn(u64, Option<u64>) + Send + Sync + 'static,
{
    if let Some(existing) = llama_server_binary(data_dir, backend) {
        return Ok(existing);
    }

    let runtime_dir = llama_runtime_dir(data_dir, backend);
    fs::create_dir_all(&runtime_dir)
        .map_err(|err| format!("Failed creating runtime dir {}: {err}", runtime_dir.display()))?;

    match backend {
        GpuBackend::Vulkan => {
            let zip_path =
                runtime_dir.join(format!("llama-{LLAMA_CPP_RELEASE_TAG}-win-vulkan-x64.zip"));
            download_zip_to(LLAMA_CPP_WIN_VULKAN_URL, &zip_path, &on_progress).await?;
            let extract_res = extract_runtime_zips(&[zip_path.as_path()], &runtime_dir);
            let _ = fs::remove_file(&zip_path);
            extract_res
        }
        GpuBackend::Cuda => {
            let cudart_zip =
                runtime_dir.join(format!("cudart-{LLAMA_CPP_RELEASE_TAG}-win-cuda-12.4.zip"));
            let server_zip =
                runtime_dir.join(format!("llama-{LLAMA_CPP_RELEASE_TAG}-win-cuda-12.4.zip"));
            download_zip_to(LLAMA_CPP_WIN_CUDART_URL, &cudart_zip, &on_progress).await?;
            if let Err(err) = download_zip_to(LLAMA_CPP_WIN_CUDA_URL, &server_zip, &on_progress).await {
                let _ = fs::remove_file(&cudart_zip);
                return Err(err);
            }
            let extract_res =
                extract_runtime_zips(&[cudart_zip.as_path(), server_zip.as_path()], &runtime_dir);
            let _ = fs::remove_file(&cudart_zip);
            let _ = fs::remove_file(&server_zip);
            extract_res
        }
    }
}

fn parse_list_devices_output(stdout: &str) -> Option<DetectedGpuDevice> {
    let mut candidates = Vec::new();
    for line in stdout.lines() {
        let trimmed = line.trim();
        let Some((id, rest)) = trimmed.split_once(':') else {
            continue;
        };
        let id = id.trim();
        if !id.starts_with("Vulkan") && !id.starts_with("CUDA") && !id.starts_with("ROCm") {
            continue;
        }
        let name = rest
            .split('(')
            .next()
            .unwrap_or(rest)
            .trim()
            .to_string();
        let free_mib = rest
            .rsplit_once(',')
            .and_then(|(_, tail)| {
                tail.split_whitespace()
                    .find_map(|tok| tok.parse::<u64>().ok())
            })
            .unwrap_or(0);

        let lower = name.to_ascii_lowercase();
        let is_integrated = lower.contains("radeon(tm) graphics")
            || lower.contains("intel(r) uhd")
            || lower.contains("intel(r) iris")
            || lower.contains("microsoft basic");
        let is_discrete = !is_integrated
            && (lower.contains("nvidia")
                || lower.contains("geforce")
                || lower.contains("rtx")
                || lower.contains("gtx")
                || lower.contains("quadro")
                || lower.contains("rx ")
                || lower.contains("arc "));

        candidates.push(DetectedGpuDevice {
            id: id.to_string(),
            name,
            free_mib,
            is_discrete,
        });
    }

    candidates
        .into_iter()
        .max_by_key(|d| (d.is_discrete, d.free_mib))
}

fn detect_best_gpu_device(server_bin: &Path) -> Option<DetectedGpuDevice> {
    let mut cmd = Command::new(server_bin);
    cmd.arg("--list-devices")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
    #[cfg(windows)]
    cmd.creation_flags(CREATE_NO_WINDOW);

    let output = cmd.output().ok()?;
    let stdout = String::from_utf8_lossy(&output.stdout);
    parse_list_devices_output(&stdout)
}

fn allocate_ephemeral_port() -> Result<u16, String> {
    let listener = TcpListener::bind("127.0.0.1:0")
        .map_err(|err| format!("Failed to allocate local port for llama-server: {err}"))?;
    let port = listener
        .local_addr()
        .map_err(|err| format!("Failed reading ephemeral port: {err}"))?
        .port();
    Ok(port)
}

pub struct Gemma4AudioRequest<'a> {
    pub data_dir: &'a Path,
    pub backend: GpuBackend,
    pub model_path: &'a Path,
    pub mmproj_path: &'a Path,
    pub wav_bytes: &'a [u8],
    pub custom_vocabulary: &'a [String],
    pub output_style: OutputStyle,
    pub cursor_category: CursorAppCategory,
    pub normalize_nfc: bool,
}

pub fn build_gemma4_audio_prompt(
    custom_vocabulary: &[String],
    output_style: OutputStyle,
    cursor_category: CursorAppCategory,
) -> String {
    let (style_directive, cursor_directive) =
        style_and_cursor_directives(output_style, cursor_category);
    let tone_directive = cursor_directive.unwrap_or("Restore natural punctuation.");

    let mut instruction = format!(
        "Transcribe the spoken audio verbatim. {style_directive} {tone_directive} Output ONLY the transcript with no explanation or translation."
    );

    let vocab = custom_vocabulary
        .iter()
        .map(|s| s.trim())
        .filter(|s| !s.is_empty())
        .collect::<Vec<_>>()
        .join(", ");
    if !vocab.is_empty() {
        instruction.push_str(&format!(" Prefer these spellings when heard: {vocab}."));
    }

    instruction
}

pub(crate) fn build_gemma4_audio_payload(
    wav_bytes: &[u8],
    custom_vocabulary: &[String],
    output_style: OutputStyle,
    cursor_category: CursorAppCategory,
) -> serde_json::Value {
    let instruction = build_gemma4_audio_prompt(custom_vocabulary, output_style, cursor_category);

    // Gemma 4 model card requires text instructions BEFORE the input_audio block.
    serde_json::json!({
        "model": "gemma-4-e2b",
        "temperature": 0.0,
        "max_tokens": 512,
        "chat_template_kwargs": {
            "enable_thinking": false
        },
        "messages": [
            {
                "role": "user",
                "content": [
                    {
                        "type": "text",
                        "text": instruction
                    },
                    {
                        "type": "input_audio",
                        "input_audio": {
                            "data": BASE64.encode(wav_bytes),
                            "format": "wav"
                        }
                    }
                ]
            }
        ]
    })
}

fn trim_prefix_output(s: &str) -> &str {
    s.strip_prefix("Output:")
        .or_else(|| s.strip_prefix("Transcript:"))
        .unwrap_or(s)
        .trim()
}

pub(crate) fn clean_llm_output(raw: &str, normalize_nfc: bool) -> String {
    let mut text = raw.trim().to_string();
    for (open, close) in [("<think>", "</think>"), ("<thought>", "</thought>")] {
        while let Some(start) = text.find(open) {
            if let Some(end_rel) = text[start + open.len()..].find(close) {
                let end = start + open.len() + end_rel + close.len();
                text.replace_range(start..end, "");
            } else {
                text.truncate(start);
                break;
            }
        }
    }
    let cleaned = trim_prefix_output(text.trim().trim_matches('"'));
    if normalize_nfc {
        cleaned.nfc().collect()
    } else {
        cleaned.to_string()
    }
}

#[derive(Debug, Deserialize)]
struct ChatCompletionResponse {
    choices: Vec<ChatChoice>,
}

#[derive(Debug, Deserialize)]
struct ChatChoice {
    message: ChatMessage,
}

#[derive(Debug, Deserialize)]
struct ChatMessage {
    content: Option<String>,
}

fn resolve_llama_binary(
    data_dir: &Path,
    backend: GpuBackend,
) -> Result<(PathBuf, GpuBackend), String> {
    if let Some(bin) = llama_server_binary(data_dir, backend) {
        return Ok((bin, backend));
    }
    if backend == GpuBackend::Cuda {
        if let Some(vk_bin) = llama_server_binary(data_dir, GpuBackend::Vulkan) {
            return Ok((vk_bin, GpuBackend::Vulkan));
        }
        return Err(
            "llama-server CUDA runtime is not installed yet. Re-download this Model Profile in Settings to install CUDA."
                .to_string(),
        );
    }
    Err(
        "llama-server Vulkan runtime is not installed yet. Download this Model Profile in Settings first."
            .to_string(),
    )
}

async fn spawn_and_wait_ready(
    data_dir: &Path,
    server_bin: &Path,
    config: &LlamaServerConfig,
    gpu_layers: u32,
    gpu_device: Option<&DetectedGpuDevice>,
) -> Result<(Child, u16), String> {
    let port = allocate_ephemeral_port()?;

    let mut cmd = Command::new(server_bin);
    cmd.arg("--model")
        .arg(&config.model_path)
        .arg("--host")
        .arg("127.0.0.1")
        .arg("--port")
        .arg(port.to_string())
        .arg("--parallel")
        .arg("1")
        .arg("--ctx-size")
        .arg("1024")
        .arg("--cache-type-k")
        .arg("q8_0")
        .arg("--cache-type-v")
        .arg("q8_0")
        .arg("--flash-attn")
        .arg("on")
        .arg("--n-gpu-layers")
        .arg(gpu_layers.to_string())
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(open_rolling_worker_log(data_dir, "llama-worker.log"));

    if gpu_layers > 0 {
        if let Some(dev) = gpu_device {
            cmd.arg("--device").arg(&dev.id);
        }
    }

    if let Some(mmproj) = &config.mmproj_path {
        cmd.arg("--mmproj").arg(mmproj);
        // Keep mmproj on CPU on <=6.5 GiB free VRAM GPUs (e.g. RTX 3060 6 GB) to prevent slow Vulkan/CUDA spillover.
        let should_skip_mmproj_gpu = gpu_layers == 0
            || gpu_device
                .is_some_and(|d| d.free_mib > 0 && d.free_mib <= MMPROJ_OFFLOAD_MIN_FREE_MIB);
        if should_skip_mmproj_gpu {
            cmd.arg("--no-mmproj-offload");
        }
    }

    #[cfg(windows)]
    cmd.creation_flags(CREATE_NO_WINDOW);

    let mut child = cmd
        .spawn()
        .map_err(|err| format!("Failed spawning {}: {err}", server_bin.display()))?;

    let client = shared_llama_http_client();
    let health_url = format!("http://127.0.0.1:{port}/health");
    let deadline = Instant::now() + HEALTH_POLL_TIMEOUT;

    loop {
        if let Ok(Some(exit_status)) = child.try_wait() {
            return Err(format!(
                "llama-server exited early ({exit_status}) while loading {}.",
                config.model_path.display()
            ));
        }
        if let Ok(resp) = client
            .get(&health_url)
            .timeout(Duration::from_secs(2))
            .send()
            .await
        {
            if resp.status().is_success() {
                return Ok((child, port));
            }
        }
        if Instant::now() >= deadline {
            let _ = child.kill();
            let _ = child.wait();
            return Err("Timed out waiting for llama-server to become ready.".to_string());
        }
        tokio::time::sleep(Duration::from_millis(150)).await;
    }
}

impl LlamaProcessAdapter for RealLlamaProcessAdapter {
    fn launch<'a>(
        &'a self,
        data_dir: &'a Path,
        config: &'a LlamaServerConfig,
        mode: LlamaLaunchMode,
    ) -> RuntimeFuture<'a, Result<Arc<dyn LlamaProcess>, LlamaLaunchError>> {
        Box::pin(async move {
            let (server_bin, active_backend) =
                resolve_llama_binary(data_dir, config.backend).map_err(LlamaLaunchError::Fatal)?;

            match mode {
                LlamaLaunchMode::Gpu => {
                    let detected_gpu = detect_best_gpu_device(&server_bin);
                    if let Some(ref gpu) = detected_gpu {
                        eprintln!(
                            "[kotha LLM Worker] Selected {} ({}, {} MiB free).",
                            gpu.id, gpu.name, gpu.free_mib
                        );
                    }
                    let backend_label = match active_backend {
                        GpuBackend::Vulkan => "vulkan",
                        GpuBackend::Cuda => "cuda",
                    };
                    let (child, port) = spawn_and_wait_ready(
                        data_dir,
                        &server_bin,
                        config,
                        99,
                        detected_gpu.as_ref(),
                    )
                    .await
                    .map_err(LlamaLaunchError::GpuInitFailed)?;

                    Ok(Arc::new(RealLlamaProcess {
                        child: Mutex::new(Some(child)),
                        port,
                        device: backend_label.to_string(),
                    }) as Arc<dyn LlamaProcess>)
                }
                LlamaLaunchMode::CpuFallback => {
                    let (child, port) =
                        spawn_and_wait_ready(data_dir, &server_bin, config, 0, None)
                            .await
                            .map_err(LlamaLaunchError::Fatal)?;
                    Ok(Arc::new(RealLlamaProcess {
                        child: Mutex::new(Some(child)),
                        port,
                        device: "cpu".to_string(),
                    }) as Arc<dyn LlamaProcess>)
                }
            }
        })
    }
}

impl LlamaProcess for RealLlamaProcess {
    fn device(&self) -> &str {
        &self.device
    }

    fn is_alive(&self) -> bool {
        let mut guard = self.child.lock().expect("llama child mutex poisoned");
        guard
            .as_mut()
            .is_some_and(|c| c.try_wait().ok().flatten().is_none())
    }

    fn complete<'a>(
        &'a self,
        payload: serde_json::Value,
    ) -> RuntimeFuture<'a, Result<String, String>> {
        let port = self.port;
        Box::pin(async move {
            let client = shared_llama_http_client();
            let url = format!("http://127.0.0.1:{port}/v1/chat/completions");

            let resp = client
                .post(&url)
                .timeout(INFERENCE_TIMEOUT)
                .json(&payload)
                .send()
                .await
                .map_err(|err| format!("llama-server request failed: {err}"))?;

            if !resp.status().is_success() {
                let status = resp.status();
                let body = resp.text().await.unwrap_or_default();
                return Err(format!("llama-server returned HTTP {status}: {body}"));
            }

            let parsed: ChatCompletionResponse = resp
                .json()
                .await
                .map_err(|err| format!("Failed parsing llama-server response: {err}"))?;

            let text = parsed
                .choices
                .into_iter()
                .next()
                .and_then(|c| c.message.content)
                .unwrap_or_default();
            Ok(text)
        })
    }

    fn shutdown(&self) {
        let child = {
            let mut guard = self.child.lock().expect("llama child mutex poisoned");
            guard.take()
        };
        if let Some(mut c) = child {
            let _ = c.kill();
            let _ = c.wait();
        }
    }
}

impl Drop for RealLlamaProcess {
    fn drop(&mut self) {
        self.shutdown();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{SystemTime, UNIX_EPOCH};
    use zip::write::SimpleFileOptions;

    fn unique_temp_dir(name: &str) -> PathBuf {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        std::env::temp_dir().join(format!("kotha_llama_test_{name}_{nanos}"))
    }

    #[test]
    fn prefers_discrete_nvidia_gpu_over_integrated_radeon_in_list_devices() {
        let sample = "\
Available devices:
  Vulkan0: NVIDIA GeForce RTX 3060 Laptop GPU (5994 MiB, 5226 MiB free)
  Vulkan1: AMD Radeon(TM) Graphics (8143 MiB, 7735 MiB free)
";
        let picked = parse_list_devices_output(sample).expect("device parsed");
        assert_eq!(picked.id, "Vulkan0");
        assert!(picked.is_discrete);
        assert_eq!(picked.free_mib, 5226);
    }

    #[test]
    fn extracts_only_llama_server_and_dlls_from_zip() {
        let dir = unique_temp_dir("zip");
        fs::create_dir_all(&dir).unwrap();
        let zip_path = dir.join("llama.zip");

        {
            let file = File::create(&zip_path).unwrap();
            let mut writer = zip::ZipWriter::new(file);
            let opts = SimpleFileOptions::default();
            writer.start_file("build/bin/llama-server.exe", opts).unwrap();
            writer.write_all(b"server-bin").unwrap();
            writer.start_file("build/bin/ggml-vulkan.dll", opts).unwrap();
            writer.write_all(b"vk-dll").unwrap();
            writer.start_file("build/bin/llama-bench.exe", opts).unwrap();
            writer.write_all(b"bench-ignored").unwrap();
            writer.finish().unwrap();
        }

        let out_dir = dir.join("extracted");
        let server_path = extract_runtime_zips(&[zip_path.as_path()], &out_dir).unwrap();
        assert_eq!(server_path, out_dir.join("llama-server.exe"));
        assert!(out_dir.join("llama-server.exe").is_file());
        assert!(out_dir.join("ggml-vulkan.dll").is_file());
        assert!(!out_dir.join("llama-bench.exe").exists());

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn gemma4_audio_payload_places_text_before_audio_and_disables_thinking() {
        let payload = build_gemma4_audio_payload(
            b"RIFFdemo",
            &["kotha".to_string()],
            OutputStyle::MixedScript,
            CursorAppCategory::General,
        );
        assert_eq!(payload["temperature"], 0.0);
        assert_eq!(payload["chat_template_kwargs"]["enable_thinking"], false);
        let content = payload["messages"][0]["content"].as_array().unwrap();
        assert_eq!(content.len(), 2);
        assert_eq!(content[0]["type"], "text");
        assert!(content[0]["text"].as_str().unwrap().contains("kotha"));
        assert_eq!(content[1]["type"], "input_audio");
        assert_eq!(content[1]["input_audio"]["format"], "wav");
    }

    #[test]
    fn gemma4_audio_prompt_adapts_output_style_and_cursor_category() {
        let clean_doc = build_gemma4_audio_prompt(
            &["ঢাকা".to_string()],
            OutputStyle::CleanBangla,
            CursorAppCategory::Document,
        );
        assert!(clean_doc.contains("pure native Bangladeshi বাংলা"));
        assert!(clean_doc.contains("structured sentences"));
        assert!(clean_doc.contains("ঢাকা"));

        let rom_chat = build_gemma4_audio_prompt(
            &[],
            OutputStyle::Romanized,
            CursorAppCategory::Chat,
        );
        assert!(rom_chat.contains("romanized Bengali"));
        assert!(rom_chat.contains("casual and concise"));

        let mixed_email = build_gemma4_audio_prompt(
            &[],
            OutputStyle::MixedScript,
            CursorAppCategory::Email,
        );
        assert!(mixed_email.contains("Mixed-Script Output"));
        assert!(mixed_email.contains("email"));
        assert!(mixed_email.contains("মানে"));
    }

    #[test]
    fn clean_llm_output_strips_think_tags_and_normalizes_nfc() {
        let out = clean_llm_output(
            "<think>reasoning</think>\nOutput: আজকের deployment টা production এ \u{09AF}\u{09BC} push করেছি।",
            true,
        );
        assert_eq!(out, "আজকের deployment টা production এ য় push করেছি।");
    }
}
