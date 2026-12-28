use crate::llama_worker;
use crate::settings::GpuBackend;
use futures_util::StreamExt;
use serde::{Deserialize, Serialize};
use std::fs::{self, File};
use std::io::Write;
use std::path::{Path, PathBuf};

pub const DEFAULT_LOCAL_MODEL_ID: &str = "large-v3-turbo-q5_0";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum ModelRole {
    CodeSwitch,
    BanglaOnly,
    EnglishOnly,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum ModelEngine {
    Whisper,
    Gemma4Audio,
    DualPassWhisperLlama,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ModelInferenceProfile {
    pub role: ModelRole,
    pub engine: ModelEngine,
    pub language: Option<&'static str>,
    pub supports_timestamps: bool,
    pub normalize_nfc: bool,
    pub default_prompt: Option<&'static str>,
}

impl ModelInferenceProfile {
    pub const fn no_timestamps(&self) -> bool {
        !self.supports_timestamps
    }

    pub const fn requires_llama_runtime(&self) -> bool {
        matches!(
            self.engine,
            ModelEngine::Gemma4Audio | ModelEngine::DualPassWhisperLlama
        )
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResolvedLocalModel {
    pub id: String,
    pub name: String,
    pub path: PathBuf,
    aux_paths: Vec<PathBuf>,
    pub inference: ModelInferenceProfile,
}

impl ResolvedLocalModel {
    pub fn build_initial_prompt(&self, custom_vocabulary: &[String]) -> Option<String> {
        let vocab = custom_vocabulary
            .iter()
            .map(|term| term.trim())
            .filter(|term| !term.is_empty())
            .collect::<Vec<_>>()
            .join(", ");

        match (self.inference.default_prompt, vocab.is_empty()) {
            (Some(base), true) => Some(base.to_string()),
            (Some(base), false) => Some(format!("{base} {vocab}")),
            (None, true) => None,
            (None, false) => Some(vocab),
        }
    }

    /// Returns `(model_gguf_path, mmproj_gguf_path)` for `Gemma4Audio` profiles.
    pub fn gemma4_paths(&self) -> Option<(&Path, &Path)> {
        if self.inference.engine != ModelEngine::Gemma4Audio {
            return None;
        }
        let mmproj = self.aux_paths.first()?;
        Some((self.path.as_path(), mmproj.as_path()))
    }

    /// Returns `(bangla_whisper, english_whisper, fuser_gguf_path)` for `DualPassWhisperLlama`.
    pub fn dual_pass_components(&self) -> Option<(ResolvedLocalModel, ResolvedLocalModel, &Path)> {
        if self.inference.engine != ModelEngine::DualPassWhisperLlama {
            return None;
        }
        let en_path = self.aux_paths.first()?;
        let fuser_path = self.aux_paths.get(1)?;
        let bn_model = ResolvedLocalModel {
            id: "bengaliai-whisper-medium".to_string(),
            name: "bengali.ai whisper medium (q8_0)".to_string(),
            path: self.path.clone(),
            aux_paths: Vec::new(),
            inference: BENGALIAI_INFERENCE,
        };
        let en_model = ResolvedLocalModel {
            id: "large-v3-turbo-q5_0".to_string(),
            name: "whisper large v3 turbo (q5_0)".to_string(),
            path: en_path.clone(),
            aux_paths: Vec::new(),
            inference: CODE_SWITCH_INFERENCE,
        };
        Some((bn_model, en_model, fuser_path.as_path()))
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ModelCatalogEntry {
    pub id: String,
    pub name: String,
    pub filename: String,
    pub size_label: String,
    pub description: String,
    pub download_url: String,
    pub role: ModelRole,
    pub engine: ModelEngine,
    pub supports_timestamps: bool,
    pub recommended: bool,
    pub installed: bool,
    pub file_size_bytes: Option<u64>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ModelDownloadProgress {
    pub model_id: String,
    pub downloaded_bytes: u64,
    pub total_bytes: Option<u64>,
    pub percent: Option<u8>,
}

struct ArtifactSpec {
    filename: &'static str,
    url: &'static str,
    /// Shared artifacts (e.g. Whisper weights reused by Dual-Pass) are preserved when deleting a composite profile.
    shared: bool,
}

struct CatalogSpec {
    id: &'static str,
    name: &'static str,
    size_label: &'static str,
    description: &'static str,
    recommended: bool,
    artifacts: &'static [ArtifactSpec],
    inference: ModelInferenceProfile,
}

const CODE_SWITCH_INFERENCE: ModelInferenceProfile = ModelInferenceProfile {
    role: ModelRole::CodeSwitch,
    engine: ModelEngine::Whisper,
    language: None,
    supports_timestamps: true,
    normalize_nfc: false,
    default_prompt: Some("English and বাংলা mixed speech."),
};

const BENGALIAI_INFERENCE: ModelInferenceProfile = ModelInferenceProfile {
    role: ModelRole::BanglaOnly,
    engine: ModelEngine::Whisper,
    language: Some("bn"),
    supports_timestamps: false,
    normalize_nfc: true,
    default_prompt: None,
};

const ENGLISH_INFERENCE: ModelInferenceProfile = ModelInferenceProfile {
    role: ModelRole::EnglishOnly,
    engine: ModelEngine::Whisper,
    language: Some("en"),
    supports_timestamps: true,
    normalize_nfc: false,
    default_prompt: None,
};

const GEMMA4_AUDIO_INFERENCE: ModelInferenceProfile = ModelInferenceProfile {
    role: ModelRole::CodeSwitch,
    engine: ModelEngine::Gemma4Audio,
    language: None,
    supports_timestamps: false,
    normalize_nfc: true,
    default_prompt: None,
};

const DUAL_PASS_MIXED_SCRIPT_INFERENCE: ModelInferenceProfile = ModelInferenceProfile {
    role: ModelRole::CodeSwitch,
    engine: ModelEngine::DualPassWhisperLlama,
    language: None,
    supports_timestamps: false,
    normalize_nfc: true,
    default_prompt: None,
};

const TURBO_Q5_ARTIFACTS: &[ArtifactSpec] = &[ArtifactSpec {
    filename: "ggml-large-v3-turbo-q5_0.bin",
    url: "https://huggingface.co/ggerganov/whisper.cpp/resolve/main/ggml-large-v3-turbo-q5_0.bin",
    shared: false,
}];

const LARGE_V3_Q5_ARTIFACTS: &[ArtifactSpec] = &[ArtifactSpec {
    filename: "ggml-large-v3-q5_0.bin",
    url: "https://huggingface.co/ggerganov/whisper.cpp/resolve/main/ggml-large-v3-q5_0.bin",
    shared: false,
}];

const BENGALIAI_Q8_ARTIFACTS: &[ArtifactSpec] = &[ArtifactSpec {
    filename: "bengaliai-whisper-medium.bin",
    url: "https://huggingface.co/SayedShaun/bengali-whisper-medium-ggml/resolve/main/ggml-model-q8_0.bin",
    shared: false,
}];

const BENGALIAI_F16_ARTIFACTS: &[ArtifactSpec] = &[ArtifactSpec {
    filename: "bengaliai-whisper-medium-f16.bin",
    url: "https://huggingface.co/SayedShaun/bengali-whisper-medium-ggml/resolve/main/ggml-model-f16.bin",
    shared: false,
}];

const DISTIL_V35_ARTIFACTS: &[ArtifactSpec] = &[ArtifactSpec {
    filename: "ggml-distil-large-v3.5.bin",
    url: "https://huggingface.co/distil-whisper/distil-large-v3.5-ggml/resolve/main/ggml-model.bin",
    shared: false,
}];

const SMALL_EN_ARTIFACTS: &[ArtifactSpec] = &[ArtifactSpec {
    filename: "ggml-small.en-q5_1.bin",
    url: "https://huggingface.co/ggerganov/whisper.cpp/resolve/main/ggml-small.en-q5_1.bin",
    shared: false,
}];

const GEMMA4_E2B_ARTIFACTS: &[ArtifactSpec] = &[
    ArtifactSpec {
        filename: "gemma-4-E2B-it-Q4_0.gguf",
        url: "https://huggingface.co/ggml-org/gemma-4-E2B-it-GGUF/resolve/main/gemma-4-E2B-it-Q4_0.gguf",
        shared: false,
    },
    ArtifactSpec {
        filename: "mmproj-gemma-4-E2B-it-Q8_0.gguf",
        url: "https://huggingface.co/ggml-org/gemma-4-E2B-it-GGUF/resolve/main/mmproj-gemma-4-E2B-it-Q8_0.gguf",
        shared: false,
    },
];

const DUAL_PASS_MIXED_SCRIPT_ARTIFACTS: &[ArtifactSpec] = &[
    ArtifactSpec {
        filename: "bengaliai-whisper-medium.bin",
        url: "https://huggingface.co/SayedShaun/bengali-whisper-medium-ggml/resolve/main/ggml-model-q8_0.bin",
        shared: true,
    },
    ArtifactSpec {
        filename: "ggml-large-v3-turbo-q5_0.bin",
        url: "https://huggingface.co/ggerganov/whisper.cpp/resolve/main/ggml-large-v3-turbo-q5_0.bin",
        shared: true,
    },
    ArtifactSpec {
        filename: "Qwen3-1.7B-Q4_K_M.gguf",
        url: "https://huggingface.co/ggml-org/Qwen3-1.7B-GGUF/resolve/main/Qwen3-1.7B-Q4_K_M.gguf",
        shared: false,
    },
];

const CATALOG: &[CatalogSpec] = &[
    CatalogSpec {
        id: "large-v3-turbo-q5_0",
        name: "whisper large v3 turbo (q5_0)",
        size_label: "~574 mb",
        description: "fastest vulkan gpu speed with bangladeshi বাংলা + english code-switching.",
        recommended: true,
        artifacts: TURBO_Q5_ARTIFACTS,
        inference: CODE_SWITCH_INFERENCE,
    },
    CatalogSpec {
        id: "gemma-4-e2b-audio",
        name: "gemma 4 e2b-it (mixed-script speech-llm)",
        size_label: "~3.2 gb",
        description: "single-pass speech-llm (apache-2.0) for promptable বাংলা + english mixed-script dictation with punctuation via on-demand llama-server vulkan.",
        recommended: false,
        artifacts: GEMMA4_E2B_ARTIFACTS,
        inference: GEMMA4_AUDIO_INFERENCE,
    },
    CatalogSpec {
        id: "dual-pass-mixed-script",
        name: "dual-pass mixed-script (bengali.ai + turbo + qwen3)",
        size_label: "~2.6 gb",
        description: "combines bengali.ai (bangla) + whisper turbo (english) and fuses both drafts with qwen3-1.7b into punctuated mixed-script dictation.",
        recommended: false,
        artifacts: DUAL_PASS_MIXED_SCRIPT_ARTIFACTS,
        inference: DUAL_PASS_MIXED_SCRIPT_INFERENCE,
    },
    CatalogSpec {
        id: "large-v3-q5_0",
        name: "whisper large v3 (q5_0)",
        size_label: "~1.08 gb",
        description: "highest multilingual accuracy for complex bengali + english meetings.",
        recommended: false,
        artifacts: LARGE_V3_Q5_ARTIFACTS,
        inference: CODE_SWITCH_INFERENCE,
    },
    CatalogSpec {
        id: "bengaliai-whisper-medium",
        name: "bengali.ai whisper medium (q8_0)",
        size_label: "~823 mb",
        description: "near-lossless conversational bangladeshi বাংলা fine-tune (dictation only; bangla script).",
        recommended: false,
        artifacts: BENGALIAI_Q8_ARTIFACTS,
        inference: BENGALIAI_INFERENCE,
    },
    CatalogSpec {
        id: "bengaliai-whisper-medium-f16",
        name: "bengali.ai whisper medium (fp16)",
        size_label: "~1.53 gb",
        description: "unquantized fp16 conversational bangladeshi বাংলা fine-tune (dictation only; bangla script).",
        recommended: false,
        artifacts: BENGALIAI_F16_ARTIFACTS,
        inference: BENGALIAI_INFERENCE,
    },
    CatalogSpec {
        id: "distil-large-v3.5",
        name: "distil-whisper large v3.5 (fp16)",
        size_label: "~1.52 gb",
        description: "fastest high-accuracy conversational english on vulkan gpu (2 decoder layers).",
        recommended: false,
        artifacts: DISTIL_V35_ARTIFACTS,
        inference: ENGLISH_INFERENCE,
    },
    CatalogSpec {
        id: "small-en-q5_1",
        name: "whisper small.en (q5_1)",
        size_label: "~190 mb",
        description: "lightweight fast english model for cpu or low-vram machines.",
        recommended: false,
        artifacts: SMALL_EN_ARTIFACTS,
        inference: ENGLISH_INFERENCE,
    },
];

pub fn models_dir(data_dir: &Path) -> PathBuf {
    data_dir.join("models")
}

fn find_spec(model_id: &str) -> Option<&'static CatalogSpec> {
    CATALOG.iter().find(|spec| spec.id == model_id)
}

pub fn is_known_model_id(model_id: &str) -> bool {
    find_spec(model_id).is_some()
}

fn check_spec_installed(
    data_dir: &Path,
    spec: &CatalogSpec,
    gpu_backend: GpuBackend,
) -> (bool, Option<u64>) {
    let dir = models_dir(data_dir);
    let mut total_bytes = 0u64;
    let mut all_files_present = true;

    for artifact in spec.artifacts {
        let path = dir.join(artifact.filename);
        match fs::metadata(&path) {
            Ok(meta) if meta.is_file() && meta.len() > 0 => {
                total_bytes = total_bytes.saturating_add(meta.len());
            }
            _ => {
                all_files_present = false;
            }
        }
    }

    let runtime_ok = !spec.inference.requires_llama_runtime()
        || llama_worker::llama_server_binary(data_dir, gpu_backend).is_some();

    let installed = all_files_present && runtime_ok;
    let size = if total_bytes > 0 { Some(total_bytes) } else { None };
    (installed, size)
}

pub fn resolve_dictation_model(
    data_dir: &Path,
    model_id: &str,
    gpu_backend: GpuBackend,
) -> Result<ResolvedLocalModel, String> {
    let spec = find_spec(model_id).ok_or_else(|| {
        format!(
            "local model '{model_id}' is not in the catalog. select a model in settings → local offline models."
        )
    })?;

    let (installed, _) = check_spec_installed(data_dir, spec, gpu_backend);
    if !installed {
        return Err(format!(
            "local model '{}' is not downloaded yet for the selected gpu backend. open settings → local offline models to download it.",
            spec.name
        ));
    }

    let dir = models_dir(data_dir);
    let primary = dir.join(spec.artifacts[0].filename);
    let aux_paths = spec.artifacts[1..]
        .iter()
        .map(|a| dir.join(a.filename))
        .collect();

    Ok(ResolvedLocalModel {
        id: spec.id.to_string(),
        name: spec.name.to_string(),
        path: primary,
        aux_paths,
        inference: spec.inference,
    })
}

pub fn resolve_meeting_model(
    data_dir: &Path,
    model_id: &str,
) -> Result<ResolvedLocalModel, String> {
    let spec = find_spec(model_id).ok_or_else(|| {
        format!(
            "local model '{model_id}' is not in the catalog. select a model in settings → local offline models."
        )
    })?;
    if !spec.inference.supports_timestamps {
        return Err(format!(
            "{} does not support segment timestamps required for meeting sessions. switch to whisper large v3 turbo (q5_0) or whisper large v3 (q5_0) in settings.",
            spec.name
        ));
    }
    resolve_dictation_model(data_dir, model_id, GpuBackend::Vulkan)
}

pub fn list_models(data_dir: &Path, gpu_backend: GpuBackend) -> Vec<ModelCatalogEntry> {
    CATALOG
        .iter()
        .map(|spec| {
            let (installed, file_size_bytes) = check_spec_installed(data_dir, spec, gpu_backend);
            ModelCatalogEntry {
                id: spec.id.to_string(),
                name: spec.name.to_string(),
                filename: spec.artifacts[0].filename.to_string(),
                size_label: spec.size_label.to_string(),
                description: spec.description.to_string(),
                download_url: spec.artifacts[0].url.to_string(),
                role: spec.inference.role,
                engine: spec.inference.engine,
                supports_timestamps: spec.inference.supports_timestamps,
                recommended: spec.recommended,
                installed,
                file_size_bytes,
            }
        })
        .collect()
}

pub fn delete_model(data_dir: &Path, model_id: &str) -> Result<(), String> {
    let spec =
        find_spec(model_id).ok_or_else(|| format!("Unknown model id '{model_id}'."))?;
    let dir = models_dir(data_dir);
    for artifact in spec.artifacts {
        if artifact.shared {
            continue;
        }
        let path = dir.join(artifact.filename);
        if path.exists() {
            fs::remove_file(&path)
                .map_err(|err| format!("Failed to delete {}: {err}", path.display()))?;
        }
    }
    Ok(())
}

async fn download_single_artifact<F>(
    client: &reqwest::Client,
    dir: &Path,
    model_id: &str,
    artifact: &ArtifactSpec,
    on_progress: &F,
) -> Result<PathBuf, String>
where
    F: Fn(ModelDownloadProgress) + Send + Sync + 'static,
{
    let final_path = dir.join(artifact.filename);
    if fs::metadata(&final_path).is_ok_and(|m| m.is_file() && m.len() > 0) {
        return Ok(final_path);
    }

    let part_path = dir.join(format!("{}.part", artifact.filename));
    let response = client
        .get(artifact.url)
        .send()
        .await
        .map_err(|err| format!("Model download request failed ({}): {err}", artifact.filename))?;

    if !response.status().is_success() {
        return Err(format!(
            "Model download failed ({}) with HTTP {}",
            artifact.filename,
            response.status()
        ));
    }

    let total_bytes = response.content_length();
    let mut file = File::create(&part_path)
        .map_err(|err| format!("Failed to create {}: {err}", part_path.display()))?;

    let mut stream = response.bytes_stream();
    let mut downloaded: u64 = 0;
    let mut last_percent: Option<u8> = None;

    while let Some(chunk_res) = stream.next().await {
        let chunk = chunk_res.map_err(|err| format!("Download stream error: {err}"))?;
        file.write_all(&chunk)
            .map_err(|err| format!("Failed writing model data: {err}"))?;
        downloaded += chunk.len() as u64;

        let percent = total_bytes
            .filter(|&t| t > 0)
            .map(|t| ((downloaded.saturating_mul(100)) / t).min(100) as u8);

        if percent != last_percent || downloaded == total_bytes.unwrap_or(0) {
            last_percent = percent;
            on_progress(ModelDownloadProgress {
                model_id: model_id.to_string(),
                downloaded_bytes: downloaded,
                total_bytes,
                percent,
            });
        }
    }

    file.flush()
        .map_err(|err| format!("Failed flushing model file: {err}"))?;
    drop(file);

    if final_path.exists() {
        let _ = fs::remove_file(&final_path);
    }
    fs::rename(&part_path, &final_path).map_err(|err| {
        format!(
            "Failed finalizing downloaded model {}: {err}",
            final_path.display()
        )
    })?;

    Ok(final_path)
}

pub async fn download_model<F>(
    data_dir: &Path,
    model_id: &str,
    gpu_backend: GpuBackend,
    on_progress: F,
) -> Result<PathBuf, String>
where
    F: Fn(ModelDownloadProgress) + Send + Sync + 'static,
{
    let spec =
        find_spec(model_id).ok_or_else(|| format!("Unknown model id '{model_id}'."))?;

    let dir = models_dir(data_dir);
    fs::create_dir_all(&dir)
        .map_err(|err| format!("Failed to create models dir {}: {err}", dir.display()))?;

    let needs_runtime = spec.inference.requires_llama_runtime()
        && llama_worker::llama_server_binary(data_dir, gpu_backend).is_none();
    let missing_artifacts: Vec<&ArtifactSpec> = spec
        .artifacts
        .iter()
        .filter(|a| !fs::metadata(dir.join(a.filename)).is_ok_and(|m| m.is_file() && m.len() > 0))
        .collect();

    let total_steps = ((needs_runtime as usize) + missing_artifacts.len()).max(1);
    let mut completed_steps = 0usize;
    let on_progress = std::sync::Arc::new(on_progress);

    if needs_runtime {
        let model_id_owned = model_id.to_string();
        let cb = on_progress.clone();
        let step_base = completed_steps;
        llama_worker::ensure_llama_runtime(data_dir, gpu_backend, move |downloaded, total| {
            let step_pct = total
                .filter(|&t| t > 0)
                .map(|t| ((downloaded.saturating_mul(100)) / t).min(100) as usize)
                .unwrap_or(0);
            let agg_pct = ((step_base * 100 + step_pct) / total_steps).min(100) as u8;
            cb(ModelDownloadProgress {
                model_id: model_id_owned.clone(),
                downloaded_bytes: downloaded,
                total_bytes: total,
                percent: Some(agg_pct),
            });
        })
        .await?;
        completed_steps += 1;
    }

    let client = reqwest::Client::builder()
        .user_agent("kotha/0.4")
        .build()
        .map_err(|err| format!("Failed to build download client: {err}"))?;

    for artifact in missing_artifacts {
        let cb = on_progress.clone();
        let step_base = completed_steps;
        download_single_artifact(&client, &dir, model_id, artifact, &move |mut p| {
            if let Some(step_pct) = p.percent {
                let agg_pct = ((step_base * 100 + step_pct as usize) / total_steps).min(100) as u8;
                p.percent = Some(agg_pct);
            }
            cb(p);
        })
        .await?;
        completed_steps += 1;
    }

    Ok(dir.join(spec.artifacts[0].filename))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{SystemTime, UNIX_EPOCH};

    fn unique_temp_dir(name: &str) -> PathBuf {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        std::env::temp_dir().join(format!("kotha_models_test_{name}_{nanos}"))
    }

    fn write_fake_llama_runtime(dir: &Path) {
        let rdir = llama_worker::llama_runtime_dir(dir, GpuBackend::Vulkan);
        fs::create_dir_all(&rdir).unwrap();
        let name = if cfg!(windows) {
            "llama-server.exe"
        } else {
            "llama-server"
        };
        fs::write(rdir.join(name), b"llama-bin").unwrap();
    }

    #[test]
    fn every_catalog_model_is_directly_downloadable_with_explicit_role() {
        let dir = unique_temp_dir("catalog");
        let entries = list_models(&dir, GpuBackend::Vulkan);
        assert_eq!(entries.len(), 8);
        assert!(entries
            .iter()
            .all(|m| m.download_url.starts_with("https://huggingface.co/")));
        for entry in &entries {
            assert!(
                !entry.name.chars().any(|c| c.is_ascii_uppercase()),
                "model name must be lowercase: {}",
                entry.name
            );
            assert!(
                !entry.size_label.chars().any(|c| c.is_ascii_uppercase()),
                "model size_label must be lowercase: {}",
                entry.size_label
            );
            assert!(
                !entry.description.chars().any(|c| c.is_ascii_uppercase()),
                "model description must be lowercase: {}",
                entry.description
            );
        }

        let ids: Vec<&str> = entries.iter().map(|m| m.id.as_str()).collect();
        assert!(ids.contains(&"large-v3-turbo-q5_0"));
        assert!(ids.contains(&"gemma-4-e2b-audio"));
        assert!(ids.contains(&"dual-pass-mixed-script"));
        assert!(ids.contains(&"large-v3-q5_0"));
        assert!(ids.contains(&"bengaliai-whisper-medium"));
        assert!(ids.contains(&"bengaliai-whisper-medium-f16"));
        assert!(ids.contains(&"distil-large-v3.5"));
        assert!(ids.contains(&"small-en-q5_1"));
    }

    #[test]
    fn lists_catalog_and_detects_installed_model() {
        let dir = unique_temp_dir("installed");
        let mdir = models_dir(&dir);
        fs::create_dir_all(&mdir).unwrap();

        let initial = list_models(&dir, GpuBackend::Vulkan);
        assert!(initial.iter().all(|m| !m.installed));

        let fake_model = mdir.join("ggml-large-v3-turbo-q5_0.bin");
        fs::write(&fake_model, b"ggml-fake").unwrap();

        let after = list_models(&dir, GpuBackend::Vulkan);
        let turbo = after
            .iter()
            .find(|m| m.id == "large-v3-turbo-q5_0")
            .expect("turbo model in catalog");
        assert!(turbo.installed);
        assert_eq!(turbo.file_size_bytes, Some(9));

        let resolved =
            resolve_dictation_model(&dir, "large-v3-turbo-q5_0", GpuBackend::Vulkan).unwrap();
        assert_eq!(resolved.path, fake_model);
        assert_eq!(resolved.inference.role, ModelRole::CodeSwitch);
        assert!(!resolved.inference.no_timestamps());
        assert!(resolved.inference.supports_timestamps);

        delete_model(&dir, "large-v3-turbo-q5_0").unwrap();
        assert!(resolve_dictation_model(&dir, "large-v3-turbo-q5_0", GpuBackend::Vulkan).is_err());

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn gemma4_and_dual_pass_require_all_artifacts_and_llama_runtime() {
        let dir = unique_temp_dir("llama_profiles");
        let mdir = models_dir(&dir);
        fs::create_dir_all(&mdir).unwrap();

        // Gemma 4 artifacts without llama-server runtime -> not installed
        fs::write(mdir.join("gemma-4-E2B-it-Q4_0.gguf"), b"g4").unwrap();
        fs::write(mdir.join("mmproj-gemma-4-E2B-it-Q8_0.gguf"), b"mm").unwrap();
        assert!(resolve_dictation_model(&dir, "gemma-4-e2b-audio", GpuBackend::Vulkan).is_err());

        // Add llama-server runtime -> Gemma 4 resolves cleanly
        write_fake_llama_runtime(&dir);
        let g4 = resolve_dictation_model(&dir, "gemma-4-e2b-audio", GpuBackend::Vulkan).unwrap();
        assert_eq!(g4.inference.engine, ModelEngine::Gemma4Audio);
        let (model_p, mmproj_p) = g4.gemma4_paths().expect("gemma4 paths");
        assert!(model_p.ends_with("gemma-4-E2B-it-Q4_0.gguf"));
        assert!(mmproj_p.ends_with("mmproj-gemma-4-E2B-it-Q8_0.gguf"));
        assert!(resolve_meeting_model(&dir, "gemma-4-e2b-audio").is_err());

        // Dual-Pass Mixed-Script requires BN Whisper + Turbo Whisper + Qwen3 fuser + runtime
        fs::write(mdir.join("bengaliai-whisper-medium.bin"), b"bn").unwrap();
        fs::write(mdir.join("ggml-large-v3-turbo-q5_0.bin"), b"en").unwrap();
        fs::write(mdir.join("Qwen3-1.7B-Q4_K_M.gguf"), b"q3").unwrap();

        let dp =
            resolve_dictation_model(&dir, "dual-pass-mixed-script", GpuBackend::Vulkan).unwrap();
        assert_eq!(dp.inference.engine, ModelEngine::DualPassWhisperLlama);
        let (bn_m, en_m, fuser_p) = dp.dual_pass_components().expect("dual pass components");
        assert_eq!(bn_m.inference.language, Some("bn"));
        assert!(bn_m.inference.no_timestamps());
        assert_eq!(en_m.inference.role, ModelRole::CodeSwitch);
        assert!(fuser_p.ends_with("Qwen3-1.7B-Q4_K_M.gguf"));
        assert!(resolve_meeting_model(&dir, "dual-pass-mixed-script").is_err());

        // Deleting dual-pass preserves shared Whisper models
        delete_model(&dir, "dual-pass-mixed-script").unwrap();
        assert!(!mdir.join("Qwen3-1.7B-Q4_K_M.gguf").exists());
        assert!(mdir.join("bengaliai-whisper-medium.bin").is_file());
        assert!(mdir.join("ggml-large-v3-turbo-q5_0.bin").is_file());

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn bengaliai_models_enforce_dictation_guardrails_and_block_meetings() {
        let dir = unique_temp_dir("bengaliai");
        let mdir = models_dir(&dir);
        fs::create_dir_all(&mdir).unwrap();

        for (id, filename) in [
            ("bengaliai-whisper-medium", "bengaliai-whisper-medium.bin"),
            (
                "bengaliai-whisper-medium-f16",
                "bengaliai-whisper-medium-f16.bin",
            ),
        ] {
            // Even before downloading, Meeting Sessions must reject non-timestamped models up front.
            let uninstalled_meeting_err = resolve_meeting_model(&dir, id).unwrap_err();
            assert!(uninstalled_meeting_err.contains("timestamps"));
            assert!(uninstalled_meeting_err.contains("whisper large v3 turbo"));

            fs::write(mdir.join(filename), b"ggml-bn").unwrap();

            let dictation_model =
                resolve_dictation_model(&dir, id, GpuBackend::Vulkan).unwrap();
            assert_eq!(dictation_model.inference.role, ModelRole::BanglaOnly);
            assert_eq!(dictation_model.inference.language, Some("bn"));
            assert!(dictation_model.inference.no_timestamps());
            assert!(!dictation_model.inference.supports_timestamps);
            assert!(dictation_model.inference.normalize_nfc);
            assert_eq!(dictation_model.build_initial_prompt(&[]), None);

            let meeting_err = resolve_meeting_model(&dir, id).unwrap_err();
            assert!(meeting_err.contains("timestamps"));
            assert!(meeting_err.contains("whisper large v3 turbo"));
        }

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn build_initial_prompt_anchors_code_switching_and_merges_vocabulary() {
        let dir = unique_temp_dir("prompt");
        let mdir = models_dir(&dir);
        fs::create_dir_all(&mdir).unwrap();
        fs::write(mdir.join("ggml-large-v3-turbo-q5_0.bin"), b"x").unwrap();
        fs::write(mdir.join("ggml-distil-large-v3.5.bin"), b"x").unwrap();

        let code_switch =
            resolve_dictation_model(&dir, "large-v3-turbo-q5_0", GpuBackend::Vulkan).unwrap();
        assert_eq!(
            code_switch.build_initial_prompt(&[]),
            Some("English and বাংলা mixed speech.".to_string())
        );
        assert_eq!(
            code_switch.build_initial_prompt(&["kotha".to_string(), "বিএনপি".to_string()]),
            Some("English and বাংলা mixed speech. kotha, বিএনপি".to_string())
        );

        let english =
            resolve_dictation_model(&dir, "distil-large-v3.5", GpuBackend::Vulkan).unwrap();
        assert_eq!(english.inference.language, Some("en"));
        assert_eq!(english.build_initial_prompt(&[]), None);
        assert_eq!(
            english.build_initial_prompt(&["Tauri".to_string()]),
            Some("Tauri".to_string())
        );

        let _ = fs::remove_dir_all(&dir);
    }
}
