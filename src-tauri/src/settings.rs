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

impl GpuBackend {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Vulkan => "vulkan",
            Self::Cuda => "cuda",
        }
    }
}

impl Default for GpuBackend {
    fn default() -> Self {
        Self::Vulkan
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum OutputStyle {
    MixedScript,
    CleanBangla,
    Romanized,
}

impl Default for OutputStyle {
    fn default() -> Self {
        Self::MixedScript
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum TriggerMode {
    Toggle,
    HoldToTalk,
}

impl Default for TriggerMode {
    fn default() -> Self {
        Self::Toggle
    }
}

pub const DEFAULT_BODY_FONT_PRESET: &str = "jakarta-siliguri";
pub const KNOWN_BODY_FONT_PRESETS: &[&str] = &[
    "jakarta-siliguri",
    "grotesk-siliguri",
    "outfit-anek",
    "teknaf-oishee",
    "nevera-oishee-b1",
    "system",
];

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AppSettings {
    #[serde(default)]
    pub mode: TranscriptionMode,
    #[serde(default)]
    pub custom_vocabulary: Vec<String>,
    #[serde(default = "default_hotkey")]
    pub hotkey: String,
    #[serde(default)]
    pub trigger_mode: TriggerMode,
    #[serde(default)]
    pub auto_stop_on_pause: bool,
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
    #[serde(default)]
    pub output_style: OutputStyle,
    #[serde(default)]
    pub cursor_mode_enabled: bool,
    #[serde(default)]
    pub active_vocab_packs: Vec<String>,
    #[serde(default)]
    pub battery_saver: bool,
    #[serde(default = "default_true")]
    pub english_spell_fix: bool,
    #[serde(default)]
    pub phonetic_keyboard_enabled: bool,
    #[serde(default = "default_phonetic_hotkey")]
    pub phonetic_hotkey: String,
    #[serde(default = "default_true")]
    pub phonetic_pause_in_code: bool,
    #[serde(default = "default_true")]
    pub phonetic_bangla_digits: bool,
    #[serde(default = "default_body_font_preset")]
    pub body_font_preset: String,
    #[serde(default)]
    pub custom_body_font: Option<String>,
    #[serde(default)]
    pub input_device_name: Option<String>,
    #[serde(default)]
    pub launch_on_login: bool,
    #[serde(default)]
    pub meeting_cloud: bool,
    #[serde(default = "default_true")]
    pub meeting_diarize: bool,
    #[serde(default)]
    pub meeting_polish: bool,
    #[serde(default)]
    pub meeting_output_dir: Option<String>,
}

pub const DEFAULT_DICTATION_HOTKEY: &str = "Ctrl+Alt+Space";

fn default_hotkey() -> String {
    DEFAULT_DICTATION_HOTKEY.to_string()
}

pub const DEFAULT_PHONETIC_HOTKEY: &str = "Ctrl+Alt+B";

fn default_phonetic_hotkey() -> String {
    DEFAULT_PHONETIC_HOTKEY.to_string()
}

fn default_body_font_preset() -> String {
    DEFAULT_BODY_FONT_PRESET.to_string()
}

fn sanitize_custom_body_font(raw: Option<String>) -> Option<String> {
    let raw = raw?;
    let filtered: String = raw
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || matches!(c, ' ' | '_' | '-'))
        .collect();
    let collapsed = filtered.split_whitespace().collect::<Vec<_>>().join(" ");
    let truncated: String = collapsed.chars().take(80).collect();
    if truncated.is_empty() {
        None
    } else {
        Some(truncated)
    }
}

fn normalized_hotkey(raw: &str) -> String {
    raw.split('+')
        .map(|part| part.trim().to_ascii_lowercase())
        .filter(|part| !part.is_empty())
        .collect::<Vec<_>>()
        .join("+")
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
            trigger_mode: TriggerMode::Toggle,
            auto_stop_on_pause: false,
            auto_paste: true,
            restore_clipboard: true,
            local_model_id: default_local_model_id(),
            gpu_backend: GpuBackend::Vulkan,
            worker_idle_unload_secs: default_idle_unload_secs(),
            output_style: OutputStyle::MixedScript,
            cursor_mode_enabled: false,
            active_vocab_packs: Vec::new(),
            battery_saver: false,
            english_spell_fix: true,
            phonetic_keyboard_enabled: false,
            phonetic_hotkey: default_phonetic_hotkey(),
            phonetic_pause_in_code: true,
            phonetic_bangla_digits: true,
            body_font_preset: default_body_font_preset(),
            custom_body_font: None,
            input_device_name: None,
            launch_on_login: false,
            meeting_cloud: false,
            meeting_diarize: true,
            meeting_polish: false,
            meeting_output_dir: None,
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
        let mut deduped_packs: Vec<String> = Vec::new();
        for raw_pack in self.active_vocab_packs {
            let normalized = raw_pack.trim().to_ascii_lowercase();
            if crate::dictation_policy::is_known_vocab_pack(&normalized)
                && !deduped_packs.iter().any(|p| p == &normalized)
            {
                deduped_packs.push(normalized);
            }
        }
        self.active_vocab_packs = deduped_packs;
        self.hotkey = self.hotkey.trim().to_string();
        if self.hotkey.is_empty() {
            self.hotkey = default_hotkey();
        }
        self.phonetic_hotkey = self.phonetic_hotkey.trim().to_string();
        if self.phonetic_hotkey.is_empty()
            || normalized_hotkey(&self.phonetic_hotkey) == normalized_hotkey(&self.hotkey)
        {
            self.phonetic_hotkey = if normalized_hotkey(DEFAULT_PHONETIC_HOTKEY)
                == normalized_hotkey(&self.hotkey)
            {
                "Ctrl+Shift+B".to_string()
            } else {
                default_phonetic_hotkey()
            };
        }
        let trimmed_model_id = self.local_model_id.trim();
        if !crate::models::is_valid_model_id(trimmed_model_id) {
            self.local_model_id = default_local_model_id();
        } else {
            self.local_model_id = trimmed_model_id.to_string();
        }
        if self.worker_idle_unload_secs < 30 {
            self.worker_idle_unload_secs = 30;
        }
        let preset_norm = self.body_font_preset.trim().to_ascii_lowercase();
        if KNOWN_BODY_FONT_PRESETS.contains(&preset_norm.as_str()) {
            self.body_font_preset = preset_norm;
        } else {
            self.body_font_preset = default_body_font_preset();
        }
        self.custom_body_font = sanitize_custom_body_font(self.custom_body_font);
        self.input_device_name = self
            .input_device_name
            .map(|name| name.trim().to_string())
            .filter(|name| !name.is_empty());
        self.meeting_output_dir = self
            .meeting_output_dir
            .map(|dir| dir.trim().to_string())
            .filter(|dir| !dir.is_empty());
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
            trigger_mode: TriggerMode::HoldToTalk,
            auto_stop_on_pause: true,
            auto_paste: true,
            restore_clipboard: false,
            local_model_id: "large-v3-q5_0".to_string(),
            gpu_backend: GpuBackend::Cuda,
            worker_idle_unload_secs: 300,
            output_style: OutputStyle::CleanBangla,
            cursor_mode_enabled: true,
            active_vocab_packs: vec![
                "tech_dev".to_string(),
                "  TECH_DEV ".to_string(),
                "invalid_pack".to_string(),
                "bd_proper_nouns".to_string(),
            ],
            battery_saver: true,
            english_spell_fix: false,
            phonetic_keyboard_enabled: true,
            phonetic_hotkey: "Ctrl+Shift+B".to_string(),
            phonetic_pause_in_code: false,
            phonetic_bangla_digits: false,
            body_font_preset: "outfit-anek".to_string(),
            custom_body_font: Some("  Inter\"; color:red; ".to_string()),
            input_device_name: Some("  USB Microphone  ".to_string()),
            launch_on_login: true,
            meeting_cloud: true,
            meeting_diarize: false,
            meeting_polish: true,
            meeting_output_dir: Some("  C:\\transcripts  ".to_string()),
        };

        let saved = save_settings(&dir, input).expect("save should succeed");
        assert_eq!(saved.custom_vocabulary, vec!["কথা", "বিএনপি", "Tauri"]);
        assert_eq!(saved.trigger_mode, TriggerMode::HoldToTalk);
        assert!(saved.auto_stop_on_pause);
        assert!(saved.auto_paste);
        assert!(!saved.restore_clipboard);
        assert_eq!(saved.local_model_id, "large-v3-q5_0");
        assert_eq!(saved.gpu_backend, GpuBackend::Cuda);
        assert_eq!(saved.output_style, OutputStyle::CleanBangla);
        assert!(saved.cursor_mode_enabled);
        assert_eq!(saved.active_vocab_packs, vec!["tech_dev", "bd_proper_nouns"]);
        assert!(saved.battery_saver);
        assert!(!saved.english_spell_fix);
        assert!(saved.phonetic_keyboard_enabled);
        assert!(!saved.phonetic_pause_in_code);
        assert!(!saved.phonetic_bangla_digits);
        assert_eq!(saved.body_font_preset, "outfit-anek");
        assert_eq!(saved.custom_body_font.as_deref(), Some("Inter colorred"));
        assert_eq!(saved.input_device_name.as_deref(), Some("USB Microphone"));
        assert!(saved.launch_on_login);
        assert!(saved.meeting_cloud);
        assert!(!saved.meeting_diarize);
        assert!(saved.meeting_polish);
        assert_eq!(saved.meeting_output_dir.as_deref(), Some("C:\\transcripts"));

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

    #[test]
    fn persisted_dual_pass_model_id_sanitizes_to_default() {
        let dir = unique_temp_dir("legacy_dual_pass");
        fs::create_dir_all(&dir).unwrap();
        let legacy_json = r#"{
            "mode": "local",
            "localModelId": "dual-pass-mixed-script",
            "gpuBackend": "vulkan"
        }"#;
        fs::write(settings_path(&dir), legacy_json).unwrap();

        let loaded = load_settings(&dir).expect("legacy dual-pass settings should load cleanly");
        assert_eq!(loaded.local_model_id, DEFAULT_LOCAL_MODEL_ID);

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn v042_settings_json_deserializes_with_v05_defaults() {
        let dir = unique_temp_dir("v042_compat");
        fs::create_dir_all(&dir).unwrap();
        let v042_json = r#"{
            "mode": "auto",
            "customVocabulary": ["ঢাকা"],
            "hotkey": "Ctrl+Alt+Space",
            "autoPaste": true,
            "restoreClipboard": true,
            "localModelId": "large-v3-turbo-q5_0",
            "gpuBackend": "vulkan",
            "workerIdleUnloadSecs": 300
        }"#;
        fs::write(settings_path(&dir), v042_json).unwrap();

        let loaded = load_settings(&dir).expect("v0.4.2 settings.json should deserialize cleanly");
        assert_eq!(loaded.output_style, OutputStyle::MixedScript);
        assert!(!loaded.cursor_mode_enabled);
        assert!(loaded.active_vocab_packs.is_empty());
        assert!(!loaded.battery_saver);
        assert!(!loaded.phonetic_keyboard_enabled);
        assert_eq!(loaded.phonetic_hotkey, DEFAULT_PHONETIC_HOTKEY);
        assert!(!loaded.meeting_cloud);
        assert!(loaded.meeting_diarize);
        assert!(!loaded.meeting_polish);
        assert_eq!(loaded.meeting_output_dir, None);
        assert_eq!(loaded.trigger_mode, TriggerMode::Toggle);
        assert!(!loaded.auto_stop_on_pause);
        assert!(loaded.english_spell_fix);
        assert!(loaded.phonetic_pause_in_code);
        assert!(loaded.phonetic_bangla_digits);
        assert_eq!(loaded.body_font_preset, DEFAULT_BODY_FONT_PRESET);
        assert_eq!(loaded.custom_body_font, None);
        assert_eq!(loaded.input_device_name, None);
        assert!(!loaded.launch_on_login);

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn unknown_body_font_preset_and_blank_device_sanitize_cleanly() {
        let cleaned = AppSettings {
            body_font_preset: "comic-sans".to_string(),
            custom_body_font: Some(";;;".to_string()),
            input_device_name: Some("   ".to_string()),
            local_model_id: "custom:my-bangla".to_string(),
            ..AppSettings::default()
        }
        .sanitized();
        assert_eq!(cleaned.body_font_preset, DEFAULT_BODY_FONT_PRESET);
        assert_eq!(cleaned.custom_body_font, None);
        assert_eq!(cleaned.input_device_name, None);
        assert_eq!(cleaned.local_model_id, "custom:my-bangla");
    }

    #[test]
    fn blank_meeting_output_dir_sanitizes_to_none() {
        let cleaned = AppSettings {
            meeting_output_dir: Some("   \t  ".to_string()),
            ..AppSettings::default()
        }
        .sanitized();
        assert_eq!(cleaned.meeting_output_dir, None);
    }

    #[test]
    fn blank_or_colliding_phonetic_hotkey_sanitizes_safely() {
        let blank = AppSettings {
            phonetic_hotkey: "   ".to_string(),
            ..AppSettings::default()
        }
        .sanitized();
        assert_eq!(blank.phonetic_hotkey, DEFAULT_PHONETIC_HOTKEY);

        let colliding = AppSettings {
            hotkey: "Ctrl+Alt+Space".to_string(),
            phonetic_hotkey: "ctrl + alt + space".to_string(),
            ..AppSettings::default()
        }
        .sanitized();
        assert_eq!(colliding.phonetic_hotkey, DEFAULT_PHONETIC_HOTKEY);

        let colliding_with_default = AppSettings {
            hotkey: "Ctrl+Alt+B".to_string(),
            phonetic_hotkey: "ctrl+alt+b".to_string(),
            ..AppSettings::default()
        }
        .sanitized();
        assert_ne!(
            colliding_with_default.phonetic_hotkey.to_ascii_lowercase(),
            colliding_with_default.hotkey.to_ascii_lowercase()
        );
    }
}
