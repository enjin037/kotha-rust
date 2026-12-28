use crate::models::DEFAULT_LOCAL_MODEL_ID;
use serde::{Deserialize, Serialize};
use std::fs;
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum TranscriptionMode {
    Auto,
    Cloud,
    Local,
}

impl Default for TranscriptionMode {
    fn default() -> Self {
        Self::Auto
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum GpuBackend {
    Vulkan,
    Cuda,
}

impl Default for GpuBackend {
    fn default() -> Self {
        Self::Vulkan
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AppSettings {
    #[serde(default)]
    pub mode: TranscriptionMode,
    #[serde(default)]
    pub custom_vocabulary: Vec<String>,
    #[serde(default = "default_hotkey")]
    pub hotkey: String,
    #[serde(default = "default_true")]
    pub auto_paste: bool,
    #[serde(default = "default_true")]
    pub restore_clipboard: bool,
    #[serde(default = "default_local_model_id")]
    pub local_model_id: String,
    #[serde(default)]
    pub gpu_backend: GpuBackend,
    #[serde(default = "default_idle_unload_secs")]
    pub worker_idle_unload_secs: u64,
}

fn default_hotkey() -> String {
    "Ctrl+Alt+Space".to_string()
}

fn default_true() -> bool {
    true
}

fn default_local_model_id() -> String {
    DEFAULT_LOCAL_MODEL_ID.to_string()
}

fn default_idle_unload_secs() -> u64 {
    300
}

impl Default for AppSettings {
    fn default() -> Self {
        Self {
            mode: TranscriptionMode::Auto,
            custom_vocabulary: Vec::new(),
            hotkey: default_hotkey(),
            auto_paste: true,
            restore_clipboard: true,
            local_model_id: default_local_model_id(),
            gpu_backend: GpuBackend::Vulkan,
            worker_idle_unload_secs: default_idle_unload_secs(),
        }
    }
}

impl AppSettings {
    pub fn sanitized(mut self) -> Self {
        self.custom_vocabulary = self
            .custom_vocabulary
            .into_iter()
            .map(|term| term.trim().to_string())
            .filter(|term| !term.is_empty())
            .collect();
        if self.hotkey.trim().is_empty() {
            self.hotkey = default_hotkey();
        }
        if !crate::models::is_known_model_id(self.local_model_id.trim()) {
            self.local_model_id = default_local_model_id();
        } else {
            self.local_model_id = self.local_model_id.trim().to_string();
        }
        if self.worker_idle_unload_secs < 30 {
            self.worker_idle_unload_secs = 30;
        }
        self
    }
}

pub fn settings_path(config_dir: &Path) -> PathBuf {
    config_dir.join("settings.json")
}

pub fn load_settings(config_dir: &Path) -> Result<AppSettings, String> {
    let path = settings_path(config_dir);
    if !path.exists() {
        return Ok(AppSettings::default());
    }
    let raw = fs::read_to_string(&path)
        .map_err(|err| format!("Failed to read settings from {}: {err}", path.display()))?;
    let parsed: AppSettings = serde_json::from_str(&raw)
        .map_err(|err| format!("Failed to parse settings JSON: {err}"))?;
    Ok(parsed.sanitized())
}

pub fn save_settings(config_dir: &Path, settings: AppSettings) -> Result<AppSettings, String> {
    fs::create_dir_all(config_dir)
        .map_err(|err| format!("Failed to create config dir {}: {err}", config_dir.display()))?;
    let clean = settings.sanitized();
    let serialized = serde_json::to_string_pretty(&clean)
        .map_err(|err| format!("Failed to serialize settings: {err}"))?;
    let path = settings_path(config_dir);
    fs::write(&path, serialized)
        .map_err(|err| format!("Failed to write settings to {}: {err}", path.display()))?;
    Ok(clean)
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
        std::env::temp_dir().join(format!("kotha_test_{name}_{nanos}"))
    }

    #[test]
    fn round_trips_settings_with_bengali_vocabulary_and_no_secret_fields() {
        let dir = unique_temp_dir("roundtrip");
        let input = AppSettings {
            mode: TranscriptionMode::Cloud,
            custom_vocabulary: vec![
                "  কথা ".to_string(),
                "".to_string(),
                "বিএনপি".to_string(),
                "Tauri".to_string(),
            ],
            hotkey: "Ctrl+Alt+Space".to_string(),
            auto_paste: true,
            restore_clipboard: false,
            local_model_id: "large-v3-q5_0".to_string(),
            gpu_backend: GpuBackend::Cuda,
            worker_idle_unload_secs: 300,
        };

        let saved = save_settings(&dir, input).expect("save should succeed");
        assert_eq!(saved.custom_vocabulary, vec!["কথা", "বিএনপি", "Tauri"]);
        assert!(saved.auto_paste);
        assert!(!saved.restore_clipboard);
        assert_eq!(saved.local_model_id, "large-v3-q5_0");
        assert_eq!(saved.gpu_backend, GpuBackend::Cuda);

        let raw = fs::read_to_string(settings_path(&dir)).expect("file should exist");
        assert!(!raw.contains("apiKey"));
        assert!(!raw.contains("api_key"));

        let loaded = load_settings(&dir).expect("load should succeed");
        assert_eq!(loaded, saved);

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn returns_default_when_missing() {
        let dir = unique_temp_dir("missing");
        let loaded = load_settings(&dir).expect("missing file should yield defaults");
        assert_eq!(loaded, AppSettings::default());
    }

    #[test]
    fn unknown_removed_model_id_falls_back_to_default() {
        let settings = AppSettings {
            local_model_id: "medium-q5_0".to_string(),
            ..AppSettings::default()
        }
        .sanitized();
        assert_eq!(settings.local_model_id, DEFAULT_LOCAL_MODEL_ID);
    }
}
