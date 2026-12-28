use crate::whisper_worker::WorkerStatusInfo;
use base64::engine::general_purpose::STANDARD as BASE64;
use base64::Engine;
use futures_util::StreamExt;
use serde::Deserialize;
use std::fs::{self, File};
use std::io::{self, Write};
use std::net::TcpListener;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use unicode_normalization::UnicodeNormalization;

#[cfg(windows)]
use std::os::windows::process::CommandExt;

#[cfg(windows)]
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

/// Pinned official `ggml-org/llama.cpp` Windows Vulkan x64 release with Gemma 4 audio (`gemma4a`) support.
pub const LLAMA_CPP_RELEASE_TAG: &str = "b13740";
pub const LLAMA_CPP_WIN_VULKAN_URL: &str =
    "https://github.com/ggml-org/llama.cpp/releases/download/b13740/llama-b13740-bin-win-vulkan-x64.zip";

const HEALTH_POLL_TIMEOUT: Duration = Duration::from_secs(90);
const INFERENCE_TIMEOUT: Duration = Duration::from_secs(45);

#[derive(Debug, Clone, PartialEq, Eq)]
struct LlamaServerConfig {
    model_path: PathBuf,
    mmproj_path: Option<PathBuf>,
}

struct RunningLlamaServer {
    child: Child,
    port: u16,
    device: String,
    config: LlamaServerConfig,
    last_used: Instant,
}

impl RunningLlamaServer {
    fn shutdown(mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

#[derive(Clone, Default)]
pub struct LlamaWorkerManager {
    inner: Arc<Mutex<Option<RunningLlamaServer>>>,
}

pub fn llama_runtime_dir(data_dir: &Path) -> PathBuf {
    data_dir.join("runtime").join("llama-vulkan")
}

fn llama_server_filename() -> &'static str {
    if cfg!(windows) {
        "llama-server.exe"
    } else {
        "llama-server"
    }
}

pub fn llama_server_binary(data_dir: &Path) -> Option<PathBuf> {
    let candidate = llama_runtime_dir(data_dir).join(llama_server_filename());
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

fn extract_llama_server_zip(zip_path: &Path, dest_dir: &Path) -> Result<PathBuf, String> {
    fs::create_dir_all(dest_dir)
        .map_err(|err| format!("Failed creating llama runtime dir {}: {err}", dest_dir.display()))?;

    let staging_dir = dest_dir.join(".staging");
    let _ = fs::remove_dir_all(&staging_dir);
    fs::create_dir_all(&staging_dir)
        .map_err(|err| format!("Failed creating staging dir {}: {err}", staging_dir.display()))?;

    let file = File::open(zip_path)
        .map_err(|err| format!("Failed opening llama runtime archive {}: {err}", zip_path.display()))?;
    let mut archive = zip::ZipArchive::new(file)
        .map_err(|err| format!("Invalid llama runtime zip archive: {err}"))?;

    let mut staged_dlls: Vec<String> = Vec::new();
    let mut staged_server_name: Option<String> = None;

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
        } else {
            staged_dlls.push(file_name.to_string());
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

/// Download and extract the pinned Windows Vulkan `llama-server` runtime on demand.
pub async fn ensure_llama_runtime<F>(
    data_dir: &Path,
    on_progress: F,
) -> Result<PathBuf, String>
where
    F: Fn(u64, Option<u64>) + Send + Sync + 'static,
{
    if let Some(existing) = llama_server_binary(data_dir) {
        return Ok(existing);
    }

    let runtime_dir = llama_runtime_dir(data_dir);
    fs::create_dir_all(&runtime_dir)
        .map_err(|err| format!("Failed creating runtime dir {}: {err}", runtime_dir.display()))?;

    let zip_path = runtime_dir.join(format!("llama-{LLAMA_CPP_RELEASE_TAG}-win-vulkan-x64.zip.part"));

    let client = reqwest::Client::builder()
        .user_agent("kotha/0.4")
        .build()
        .map_err(|err| format!("Failed to build llama runtime download client: {err}"))?;

    let response = client
        .get(LLAMA_CPP_WIN_VULKAN_URL)
        .send()
        .await
        .map_err(|err| format!("llama-server runtime download failed: {err}"))?;

    if !response.status().is_success() {
        return Err(format!(
            "llama-server runtime download failed with HTTP {}",
            response.status()
        ));
    }

    let total_bytes = response.content_length();
    let mut file = File::create(&zip_path)
        .map_err(|err| format!("Failed creating {}: {err}", zip_path.display()))?;

    let mut stream = response.bytes_stream();
    let mut downloaded: u64 = 0;
    let mut last_percent: Option<u8> = None;
    while let Some(chunk_res) = stream.next().await {
        let chunk = chunk_res.map_err(|err| format!("llama-server download stream error: {err}"))?;
        file.write_all(&chunk)
            .map_err(|err| format!("Failed writing llama-server zip: {err}"))?;
        downloaded += chunk.len() as u64;
        let percent = total_bytes
            .filter(|&t| t > 0)
            .map(|t| ((downloaded.saturating_mul(100)) / t).min(100) as u8);
        if percent != last_percent || downloaded == total_bytes.unwrap_or(0) {
            last_percent = percent;
            on_progress(downloaded, total_bytes);
        }
    }
    file.flush()
        .map_err(|err| format!("Failed flushing llama-server zip: {err}"))?;
    drop(file);

    let extract_res = extract_llama_server_zip(&zip_path, &runtime_dir);
    let _ = fs::remove_file(&zip_path);
    extract_res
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

fn build_gemma4_audio_payload(wav_bytes: &[u8], custom_vocabulary: &[String]) -> serde_json::Value {
    let mut instruction = String::from(
        "Transcribe the spoken audio verbatim. Preserve Bangladeshi Bengali in native বাংলা script and English words in Latin script (Mixed-Script Output). Restore natural punctuation. Output ONLY the transcript with no explanation or translation.",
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

fn build_dual_pass_fusion_payload(
    draft_bn: &str,
    draft_en: &str,
    custom_vocabulary: &[String],
) -> serde_json::Value {
    let vocab = custom_vocabulary
        .iter()
        .map(|s| s.trim())
        .filter(|s| !s.is_empty())
        .collect::<Vec<_>>()
        .join(", ");

    let mut system_prompt = String::from(
        "You fuse two ASR transcripts of the SAME Bangladeshi Bengali + English utterance into one clean Mixed-Script transcript.\n\
Rules:\n\
1. Trust Draft_BN for Bengali words (native বাংলা script).\n\
2. Trust Draft_EN for English words, technical terms, and numbers (Latin script).\n\
3. Restore natural punctuation (।, ?, ,) without translating or paraphrasing.\n\
4. Output ONLY the final fused transcript.\n\
Example:\n\
Draft_BN: আজকের ডিপ্লয়মেন্ট টা প্রোডাকশন এ পুশ করেছি\n\
Draft_EN: ajker deployment ta production e push korechi\n\
Output: আজকের deployment টা production এ push করেছি।",
    );
    if !vocab.is_empty() {
        system_prompt.push_str(&format!("\nCustom vocabulary: {vocab}"));
    }

    let user_msg = format!("Draft_BN: {draft_bn}\nDraft_EN: {draft_en}\nOutput:");
    let max_tokens = ((draft_bn.chars().count().max(draft_en.chars().count()) * 2).clamp(128, 512)) as u32;

    serde_json::json!({
        "model": "qwen3-fuser",
        "temperature": 0.0,
        "max_tokens": max_tokens,
        "chat_template_kwargs": {
            "enable_thinking": false
        },
        "messages": [
            { "role": "system", "content": system_prompt },
            { "role": "user", "content": user_msg }
        ]
    })
}

fn trim_prefix_output(s: &str) -> &str {
    s.strip_prefix("Output:")
        .or_else(|| s.strip_prefix("Transcript:"))
        .unwrap_or(s)
        .trim()
}

fn clean_llm_output(raw: &str, normalize_nfc: bool) -> String {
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

fn sanitize_fused_output(raw: &str, draft_bn: &str, draft_en: &str, normalize_nfc: bool) -> String {
    let cleaned = clean_llm_output(raw, normalize_nfc);
    let max_draft_len = draft_bn.chars().count().max(draft_en.chars().count()).max(16);
    if cleaned.is_empty() || cleaned.chars().count() > (max_draft_len * 3) {
        let fallback = if !draft_en.trim().is_empty() {
            draft_en.trim()
        } else {
            draft_bn.trim()
        };
        return if normalize_nfc {
            fallback.nfc().collect()
        } else {
            fallback.to_string()
        };
    }
    cleaned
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

impl LlamaWorkerManager {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn status(&self) -> WorkerStatusInfo {
        let guard = self.inner.lock().expect("llama worker mutex poisoned");
        match guard.as_ref() {
            Some(w) => WorkerStatusInfo {
                running: true,
                device: Some(format!("{} · llama", w.device)),
                model_path: Some(w.config.model_path.display().to_string()),
            },
            None => WorkerStatusInfo {
                running: false,
                device: None,
                model_path: None,
            },
        }
    }

    /// Unload llama-server if it is currently holding a different model (e.g. Gemma 4 before Dual-Pass Whisper).
    pub fn unload_if_model_differs(&self, expected_model_path: &Path) {
        let server = {
            let mut guard = self.inner.lock().expect("llama worker mutex poisoned");
            let differs = guard
                .as_ref()
                .is_some_and(|w| w.config.model_path != expected_model_path || w.config.mmproj_path.is_some());
            if differs {
                guard.take()
            } else {
                None
            }
        };
        if let Some(s) = server {
            s.shutdown();
            eprintln!("[kotha LLM Worker] Unloaded prior llama-server model to free VRAM.");
        }
    }

    pub fn unload(&self) {
        let server = {
            let mut guard = self.inner.lock().expect("llama worker mutex poisoned");
            guard.take()
        };
        if let Some(s) = server {
            s.shutdown();
            eprintln!("[kotha LLM Worker] Unloaded llama-server (0 MB VRAM).");
        }
    }

    pub fn unload_if_idle(&self, idle_timeout: Duration) -> bool {
        let server = {
            let mut guard = self.inner.lock().expect("llama worker mutex poisoned");
            let should_unload = guard
                .as_ref()
                .is_some_and(|w| w.last_used.elapsed() >= idle_timeout);
            if should_unload {
                guard.take()
            } else {
                None
            }
        };
        if let Some(s) = server {
            s.shutdown();
            eprintln!(
                "[kotha LLM Worker] Idle timeout ({}s) reached — terminated llama-server for 0 MB VRAM D3cold sleep.",
                idle_timeout.as_secs()
            );
            return true;
        }
        false
    }

    async fn spawn_and_wait_ready(
        server_bin: &Path,
        config: &LlamaServerConfig,
        gpu_layers: u32,
    ) -> Result<(Child, u16), String> {
        let port = allocate_ephemeral_port()?;

        let mut cmd = Command::new(server_bin);
        cmd.arg("--model")
            .arg(&config.model_path)
            .arg("--host")
            .arg("127.0.0.1")
            .arg("--port")
            .arg(port.to_string())
            .arg("--ctx-size")
            .arg("2048")
            .arg("--cache-type-k")
            .arg("q8_0")
            .arg("--cache-type-v")
            .arg("q8_0")
            .arg("--n-gpu-layers")
            .arg(gpu_layers.to_string())
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::inherit());

        if let Some(mmproj) = &config.mmproj_path {
            cmd.arg("--mmproj").arg(mmproj);
        }

        #[cfg(windows)]
        cmd.creation_flags(CREATE_NO_WINDOW);

        let mut child = cmd
            .spawn()
            .map_err(|err| format!("Failed spawning {}: {err}", server_bin.display()))?;

        let client = reqwest::Client::builder()
            .timeout(Duration::from_secs(2))
            .build()
            .map_err(|err| format!("Failed building health client: {err}"))?;
        let health_url = format!("http://127.0.0.1:{port}/health");
        let deadline = Instant::now() + HEALTH_POLL_TIMEOUT;

        loop {
            if let Ok(Some(exit_status)) = child.try_wait() {
                return Err(format!(
                    "llama-server exited early ({exit_status}) while loading {}.",
                    config.model_path.display()
                ));
            }
            if let Ok(resp) = client.get(&health_url).send().await {
                if resp.status().is_success() {
                    return Ok((child, port));
                }
            }
            if Instant::now() >= deadline {
                let _ = child.kill();
                let _ = child.wait();
                return Err("Timed out waiting for llama-server to become ready.".to_string());
            }
            tokio::time::sleep(Duration::from_millis(200)).await;
        }
    }

    async fn ensure_server(
        &self,
        data_dir: &Path,
        config: LlamaServerConfig,
    ) -> Result<(u16, String), String> {
        {
            let mut guard = self.inner.lock().expect("llama worker mutex poisoned");
            if let Some(running) = guard.as_mut() {
                let alive = running.child.try_wait().ok().flatten().is_none();
                if alive && running.config == config {
                    running.last_used = Instant::now();
                    return Ok((running.port, running.device.clone()));
                }
                if let Some(old) = guard.take() {
                    old.shutdown();
                }
            }
        }

        let server_bin = llama_server_binary(data_dir).ok_or_else(|| {
            "llama-server Vulkan runtime is not installed yet. Download this Model Profile in Settings first."
                .to_string()
        })?;

        // Try Vulkan GPU offload first; fall back non-mutatingly to CPU if Vulkan init/VRAM fails.
        let (child, port, device) = match Self::spawn_and_wait_ready(&server_bin, &config, 99).await {
            Ok((child, port)) => (child, port, "vulkan".to_string()),
            Err(gpu_err) => {
                eprintln!("[kotha LLM Worker] Vulkan startup failed ({gpu_err}); retrying on CPU...");
                let (child, port) = Self::spawn_and_wait_ready(&server_bin, &config, 0)
                    .await
                    .map_err(|cpu_err| {
                        format!("llama-server failed on Vulkan ({gpu_err}) and CPU ({cpu_err})")
                    })?;
                (child, port, "cpu".to_string())
            }
        };

        let mut guard = self.inner.lock().expect("llama worker mutex poisoned");
        if let Some(old) = guard.take() {
            old.shutdown();
        }
        *guard = Some(RunningLlamaServer {
            child,
            port,
            device: device.clone(),
            config,
            last_used: Instant::now(),
        });
        Ok((port, device))
    }

    async fn post_completion(
        &self,
        port: u16,
        payload: &serde_json::Value,
    ) -> Result<String, String> {
        let client = reqwest::Client::builder()
            .timeout(INFERENCE_TIMEOUT)
            .build()
            .map_err(|err| format!("Failed building llama HTTP client: {err}"))?;
        let url = format!("http://127.0.0.1:{port}/v1/chat/completions");

        let resp = client
            .post(&url)
            .json(payload)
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

        let mut guard = self.inner.lock().expect("llama worker mutex poisoned");
        if let Some(running) = guard.as_mut() {
            running.last_used = Instant::now();
        }

        let text = parsed
            .choices
            .into_iter()
            .next()
            .and_then(|c| c.message.content)
            .unwrap_or_default();
        Ok(text)
    }

    pub async fn transcribe_gemma4_audio(
        &self,
        data_dir: &Path,
        model_path: &Path,
        mmproj_path: &Path,
        wav_bytes: &[u8],
        custom_vocabulary: &[String],
        normalize_nfc: bool,
    ) -> Result<(String, String), String> {
        let (port, device) = self
            .ensure_server(
                data_dir,
                LlamaServerConfig {
                    model_path: model_path.to_path_buf(),
                    mmproj_path: Some(mmproj_path.to_path_buf()),
                },
            )
            .await?;

        let payload = build_gemma4_audio_payload(wav_bytes, custom_vocabulary);
        let raw = self.post_completion(port, &payload).await?;
        Ok((
            clean_llm_output(&raw, normalize_nfc),
            format!("{device} · gemma-4-e2b"),
        ))
    }

    pub async fn fuse_dual_pass_transcript(
        &self,
        data_dir: &Path,
        fuser_model_path: &Path,
        draft_bn: &str,
        draft_en: &str,
        custom_vocabulary: &[String],
        normalize_nfc: bool,
    ) -> Result<(String, String), String> {
        let (port, device) = self
            .ensure_server(
                data_dir,
                LlamaServerConfig {
                    model_path: fuser_model_path.to_path_buf(),
                    mmproj_path: None,
                },
            )
            .await?;

        let payload = build_dual_pass_fusion_payload(draft_bn, draft_en, custom_vocabulary);
        let raw = self.post_completion(port, &payload).await?;
        let fused = sanitize_fused_output(&raw, draft_bn, draft_en, normalize_nfc);
        Ok((fused, format!("{device} · dual-pass + qwen3")))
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
        let server_path = extract_llama_server_zip(&zip_path, &out_dir).unwrap();
        assert_eq!(server_path, out_dir.join("llama-server.exe"));
        assert!(out_dir.join("llama-server.exe").is_file());
        assert!(out_dir.join("ggml-vulkan.dll").is_file());
        assert!(!out_dir.join("llama-bench.exe").exists());

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn gemma4_audio_payload_places_text_before_audio_and_disables_thinking() {
        let payload = build_gemma4_audio_payload(b"RIFFdemo", &["kotha".to_string()]);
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
    fn sanitizes_fused_output_strips_think_tags_and_normalizes_nfc() {
        let out = sanitize_fused_output(
            "<think>reasoning</think>\nOutput: আজকের deployment টা production এ \u{09AF}\u{09BC} push করেছি।",
            "আজকের ডিপ্লয়মেন্ট টা প্রোডাকশন এ পুশ করেছি",
            "ajker deployment ta production e push korechi",
            true,
        );
        assert_eq!(out, "আজকের deployment টা production এ য় push করেছি।");

        // Runaway commentary falls back cleanly to English draft
        let runaway = "Explanation: ".repeat(40);
        let fallback = sanitize_fused_output(&runaway, "বাংলা", "deployment push", true);
        assert_eq!(fallback, "deployment push");
    }

    #[test]
    fn fresh_llama_manager_reports_unloaded_status() {
        let mgr = LlamaWorkerManager::new();
        let st = mgr.status();
        assert!(!st.running);
        assert!(st.device.is_none());
        assert!(!mgr.unload_if_idle(Duration::from_secs(300)));
    }
}
