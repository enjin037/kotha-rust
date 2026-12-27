use futures_util::StreamExt;
use serde::{Deserialize, Serialize};
use std::fs::{self, File};
use std::io::Write;
use std::path::{Path, PathBuf};

pub const DEFAULT_LOCAL_MODEL_ID: &str = "large-v3-turbo-q5_0";

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ModelCatalogEntry {
    pub id: String,
    pub name: String,
    pub filename: String,
    pub size_label: String,
    pub description: String,
    pub download_url: Option<String>,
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
    download_url: Option<&'static str>,
    recommended: bool,
}

const CATALOG: &[CatalogSpec] = &[
    CatalogSpec {
        id: "large-v3-turbo-q5_0",
        name: "Whisper Large v3 Turbo (Q5_0)",
        filename: "ggml-large-v3-turbo-q5_0.bin",
        size_label: "~574 MB",
        description: "Fastest Vulkan GPU speed with strong Bangladeshi বাংলা + English code-switching.",
        download_url: Some(
            "https://huggingface.co/ggerganov/whisper.cpp/resolve/main/ggml-large-v3-turbo-q5_0.bin",
        ),
        recommended: true,
    },
    CatalogSpec {
        id: "large-v3-turbo",
        name: "Whisper Large v3 Turbo (FP16)",
        filename: "ggml-large-v3-turbo.bin",
        size_label: "~1.62 GB",
        description: "Full-precision turbo model for maximum local quality on 6 GB+ GPUs.",
        download_url: Some(
            "https://huggingface.co/ggerganov/whisper.cpp/resolve/main/ggml-large-v3-turbo.bin",
        ),
        recommended: false,
    },
    CatalogSpec {
        id: "large-v3-q5_0",
        name: "Whisper Large v3 (Q5_0)",
        filename: "ggml-large-v3-q5_0.bin",
        size_label: "~1.08 GB",
        description: "Highest multilingual accuracy for complex Bengali + English meetings.",
        download_url: Some(
            "https://huggingface.co/ggerganov/whisper.cpp/resolve/main/ggml-large-v3-q5_0.bin",
        ),
        recommended: false,
    },
    CatalogSpec {
        id: "medium-q5_0",
        name: "Whisper Medium (Q5_0)",
        filename: "ggml-medium-q5_0.bin",
        size_label: "~539 MB",
        description: "Lighter multilingual fallback for CPU or low-VRAM machines.",
        download_url: Some(
            "https://huggingface.co/ggerganov/whisper.cpp/resolve/main/ggml-medium-q5_0.bin",
        ),
        recommended: false,
    },
    CatalogSpec {
        id: "bengaliai-whisper-medium",
        name: "Bengali.AI Whisper Medium (Custom GGML)",
        filename: "bengaliai-whisper-medium.bin",
        size_label: "Custom",
        description: "Drop a GGML-converted tugstugi_bengaliai-asr_whisper-medium .bin file into Kotha's models folder.",
        download_url: None,
        recommended: false,
    },
];

pub fn models_dir(data_dir: &Path) -> PathBuf {
    data_dir.join("models")
}

fn find_spec(model_id: &str) -> Option<&'static CatalogSpec> {
    CATALOG.iter().find(|spec| spec.id == model_id)
}

pub fn resolve_model_path(data_dir: &Path, model_id: &str) -> Option<PathBuf> {
    let spec = find_spec(model_id)?;
    let path = models_dir(data_dir).join(spec.filename);
    if path.is_file() {
        Some(path)
    } else {
        None
    }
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
                download_url: spec.download_url.map(str::to_string),
                recommended: spec.recommended,
                installed,
                file_size_bytes: meta.map(|m| m.len()),
            }
        })
        .collect()
}

pub fn delete_model(data_dir: &Path, model_id: &str) -> Result<(), String> {
    let spec = find_spec(model_id)
        .ok_or_else(|| format!("Unknown model id '{model_id}'."))?;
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
    let spec = find_spec(model_id)
        .ok_or_else(|| format!("Unknown model id '{model_id}'."))?;
    let url = spec.download_url.ok_or_else(|| {
        format!(
            "{} is a custom local model — copy {} into {} manually.",
            spec.name,
            spec.filename,
            models_dir(data_dir).display()
        )
    })?;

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
        .get(url)
        .send()
        .await
        .map_err(|err| format!("Model download request failed: {err}"))?;

    if !response.status().is_success() {
        return Err(format!("Model download failed with HTTP {}", response.status()));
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

    #[test]
    fn lists_catalog_and_detects_installed_model() {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let dir = std::env::temp_dir().join(format!("kotha_models_test_{nanos}"));
        let mdir = models_dir(&dir);
        fs::create_dir_all(&mdir).unwrap();

        let initial = list_models(&dir);
        assert!(initial.len() >= 4);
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
        assert_eq!(resolve_model_path(&dir, "large-v3-turbo-q5_0"), Some(fake_model));

        delete_model(&dir, "large-v3-turbo-q5_0").unwrap();
        assert_eq!(resolve_model_path(&dir, "large-v3-turbo-q5_0"), None);

        let _ = fs::remove_dir_all(&dir);
    }
}
