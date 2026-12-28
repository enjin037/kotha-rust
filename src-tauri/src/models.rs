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

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ModelInferenceProfile {
    pub role: ModelRole,
    pub language: Option<&'static str>,
    pub supports_timestamps: bool,
    pub normalize_nfc: bool,
    pub default_prompt: Option<&'static str>,
}

impl ModelInferenceProfile {
    pub const fn no_timestamps(&self) -> bool {
        !self.supports_timestamps
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResolvedLocalModel {
    pub id: String,
    pub name: String,
    pub path: PathBuf,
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

struct CatalogSpec {
    id: &'static str,
    name: &'static str,
    filename: &'static str,
    size_label: &'static str,
    description: &'static str,
    download_url: &'static str,
    recommended: bool,
    inference: ModelInferenceProfile,
}

const CODE_SWITCH_INFERENCE: ModelInferenceProfile = ModelInferenceProfile {
    role: ModelRole::CodeSwitch,
    language: None,
    supports_timestamps: true,
    normalize_nfc: false,
    default_prompt: Some("English and বাংলা mixed speech."),
};

const BENGALIAI_INFERENCE: ModelInferenceProfile = ModelInferenceProfile {
    role: ModelRole::BanglaOnly,
    language: Some("bn"),
    supports_timestamps: false,
    normalize_nfc: true,
    default_prompt: None,
};

const ENGLISH_INFERENCE: ModelInferenceProfile = ModelInferenceProfile {
    role: ModelRole::EnglishOnly,
    language: Some("en"),
    supports_timestamps: true,
    normalize_nfc: false,
    default_prompt: None,
};

const CATALOG: &[CatalogSpec] = &[
    CatalogSpec {
        id: "large-v3-turbo-q5_0",
        name: "Whisper Large v3 Turbo (Q5_0)",
        filename: "ggml-large-v3-turbo-q5_0.bin",
        size_label: "~574 MB",
        description: "Fastest Vulkan GPU speed with Bangladeshi বাংলা + English code-switching.",
        download_url:
            "https://huggingface.co/ggerganov/whisper.cpp/resolve/main/ggml-large-v3-turbo-q5_0.bin",
        recommended: true,
        inference: CODE_SWITCH_INFERENCE,
    },
    CatalogSpec {
        id: "large-v3-q5_0",
        name: "Whisper Large v3 (Q5_0)",
        filename: "ggml-large-v3-q5_0.bin",
        size_label: "~1.08 GB",
        description: "Highest multilingual accuracy for complex Bengali + English meetings.",
        download_url:
            "https://huggingface.co/ggerganov/whisper.cpp/resolve/main/ggml-large-v3-q5_0.bin",
        recommended: false,
        inference: CODE_SWITCH_INFERENCE,
    },
    CatalogSpec {
        id: "bengaliai-whisper-medium",
        name: "Bengali.AI Whisper Medium (Q8_0)",
        filename: "bengaliai-whisper-medium.bin",
        size_label: "~823 MB",
        description: "Near-lossless conversational Bangladeshi বাংলা fine-tune (dictation only; Bangla script).",
        download_url:
            "https://huggingface.co/SayedShaun/bengali-whisper-medium-ggml/resolve/main/ggml-model-q8_0.bin",
        recommended: false,
        inference: BENGALIAI_INFERENCE,
    },
    CatalogSpec {
        id: "bengaliai-whisper-medium-f16",
        name: "Bengali.AI Whisper Medium (FP16)",
        filename: "bengaliai-whisper-medium-f16.bin",
        size_label: "~1.53 GB",
        description: "Unquantized FP16 conversational Bangladeshi বাংলা fine-tune (dictation only; Bangla script).",
        download_url:
            "https://huggingface.co/SayedShaun/bengali-whisper-medium-ggml/resolve/main/ggml-model-f16.bin",
        recommended: false,
        inference: BENGALIAI_INFERENCE,
    },
    CatalogSpec {
        id: "distil-large-v3.5",
        name: "Distil-Whisper Large v3.5 (FP16)",
        filename: "ggml-distil-large-v3.5.bin",
        size_label: "~1.52 GB",
        description: "Fastest high-accuracy conversational English on Vulkan GPU (2 decoder layers).",
        download_url:
            "https://huggingface.co/distil-whisper/distil-large-v3.5-ggml/resolve/main/ggml-model.bin",
        recommended: false,
        inference: ENGLISH_INFERENCE,
    },
    CatalogSpec {
        id: "small-en-q5_1",
        name: "Whisper Small.en (Q5_1)",
        filename: "ggml-small.en-q5_1.bin",
        size_label: "~190 MB",
        description: "Lightweight fast English model for CPU or low-VRAM machines.",
        download_url:
            "https://huggingface.co/ggerganov/whisper.cpp/resolve/main/ggml-small.en-q5_1.bin",
        recommended: false,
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

pub fn resolve_dictation_model(
    data_dir: &Path,
    model_id: &str,
) -> Result<ResolvedLocalModel, String> {
    let spec = find_spec(model_id).ok_or_else(|| {
        format!(
            "Local Whisper model '{model_id}' is not in the catalog. Select a model in Settings → Local Offline Models."
        )
    })?;
    let path = models_dir(data_dir).join(spec.filename);
    if !path.is_file() {
        return Err(format!(
            "Local model '{}' is not downloaded yet. Open Settings → Local Offline Models to download it.",
            spec.name
        ));
    }
    Ok(ResolvedLocalModel {
        id: spec.id.to_string(),
        name: spec.name.to_string(),
        path,
        inference: spec.inference,
    })
}

pub fn resolve_meeting_model(
    data_dir: &Path,
    model_id: &str,
) -> Result<ResolvedLocalModel, String> {
    let spec = find_spec(model_id).ok_or_else(|| {
        format!(
            "Local Whisper model '{model_id}' is not in the catalog. Select a model in Settings → Local Offline Models."
        )
    })?;
    if !spec.inference.supports_timestamps {
        return Err(format!(
            "{} does not support segment timestamps required for Meeting Sessions. Switch to Whisper Large v3 Turbo (Q5_0) or Whisper Large v3 (Q5_0) in Settings.",
            spec.name
        ));
    }
    resolve_dictation_model(data_dir, model_id)
}

pub fn list_models(data_dir: &Path) -> Vec<ModelCatalogEntry> {
    let dir = models_dir(data_dir);
    CATALOG
        .iter()
        .map(|spec| {
            let path = dir.join(spec.filename);
            let meta = fs::metadata(&path).ok();
            let installed = meta.as_ref().is_some_and(|m| m.is_file() && m.len() > 0);
            ModelCatalogEntry {
                id: spec.id.to_string(),
                name: spec.name.to_string(),
                filename: spec.filename.to_string(),
                size_label: spec.size_label.to_string(),
                description: spec.description.to_string(),
                download_url: spec.download_url.to_string(),
                role: spec.inference.role,
                supports_timestamps: spec.inference.supports_timestamps,
                recommended: spec.recommended,
                installed,
                file_size_bytes: meta.map(|m| m.len()),
            }
        })
        .collect()
}

pub fn delete_model(data_dir: &Path, model_id: &str) -> Result<(), String> {
    let spec =
        find_spec(model_id).ok_or_else(|| format!("Unknown model id '{model_id}'."))?;
    let path = models_dir(data_dir).join(spec.filename);
    if path.exists() {
        fs::remove_file(&path)
            .map_err(|err| format!("Failed to delete {}: {err}", path.display()))?;
    }
    Ok(())
}

pub async fn download_model<F>(
    data_dir: &Path,
    model_id: &str,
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

    let final_path = dir.join(spec.filename);
    let part_path = dir.join(format!("{}.part", spec.filename));

    let client = reqwest::Client::builder()
        .user_agent("Kotha/0.3")
        .build()
        .map_err(|err| format!("Failed to build download client: {err}"))?;

    let response = client
        .get(spec.download_url)
        .send()
        .await
        .map_err(|err| format!("Model download request failed: {err}"))?;

    if !response.status().is_success() {
        return Err(format!(
            "Model download failed with HTTP {}",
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

    #[test]
    fn every_catalog_model_is_directly_downloadable_with_explicit_role() {
        let dir = unique_temp_dir("catalog");
        let entries = list_models(&dir);
        assert_eq!(entries.len(), 6);
        assert!(entries
            .iter()
            .all(|m| m.download_url.starts_with("https://huggingface.co/")));

        let ids: Vec<&str> = entries.iter().map(|m| m.id.as_str()).collect();
        assert!(ids.contains(&"large-v3-turbo-q5_0"));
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

        let initial = list_models(&dir);
        assert!(initial.iter().all(|m| !m.installed));

        let fake_model = mdir.join("ggml-large-v3-turbo-q5_0.bin");
        fs::write(&fake_model, b"ggml-fake").unwrap();

        let after = list_models(&dir);
        let turbo = after
            .iter()
            .find(|m| m.id == "large-v3-turbo-q5_0")
            .expect("turbo model in catalog");
        assert!(turbo.installed);
        assert_eq!(turbo.file_size_bytes, Some(9));

        let resolved = resolve_dictation_model(&dir, "large-v3-turbo-q5_0").unwrap();
        assert_eq!(resolved.path, fake_model);
        assert_eq!(resolved.inference.role, ModelRole::CodeSwitch);
        assert!(!resolved.inference.no_timestamps());
        assert!(resolved.inference.supports_timestamps);

        delete_model(&dir, "large-v3-turbo-q5_0").unwrap();
        assert!(resolve_dictation_model(&dir, "large-v3-turbo-q5_0").is_err());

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
            assert!(uninstalled_meeting_err.contains("Whisper Large v3 Turbo"));

            fs::write(mdir.join(filename), b"ggml-bn").unwrap();

            let dictation_model = resolve_dictation_model(&dir, id).unwrap();
            assert_eq!(dictation_model.inference.role, ModelRole::BanglaOnly);
            assert_eq!(dictation_model.inference.language, Some("bn"));
            assert!(dictation_model.inference.no_timestamps());
            assert!(!dictation_model.inference.supports_timestamps);
            assert!(dictation_model.inference.normalize_nfc);
            assert_eq!(dictation_model.build_initial_prompt(&[]), None);

            let meeting_err = resolve_meeting_model(&dir, id).unwrap_err();
            assert!(meeting_err.contains("timestamps"));
            assert!(meeting_err.contains("Whisper Large v3 Turbo"));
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

        let code_switch = resolve_dictation_model(&dir, "large-v3-turbo-q5_0").unwrap();
        assert_eq!(
            code_switch.build_initial_prompt(&[]),
            Some("English and বাংলা mixed speech.".to_string())
        );
        assert_eq!(
            code_switch.build_initial_prompt(&["Kotha".to_string(), "বিএনপি".to_string()]),
            Some("English and বাংলা mixed speech. Kotha, বিএনপি".to_string())
        );

        let english = resolve_dictation_model(&dir, "distil-large-v3.5").unwrap();
        assert_eq!(english.inference.language, Some("en"));
        assert_eq!(english.build_initial_prompt(&[]), None);
        assert_eq!(
            english.build_initial_prompt(&["Tauri".to_string()]),
            Some("Tauri".to_string())
        );

        let _ = fs::remove_dir_all(&dir);
    }
}
