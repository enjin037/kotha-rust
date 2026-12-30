use crate::downloader::{ArtifactDownloader, DownloadOptions};
use crate::llama_worker;
use crate::settings::GpuBackend;
use serde::{Deserialize, Serialize};
use std::fs::{self, File};
use std::io::Read;
use std::path::{Path, PathBuf};

pub const DEFAULT_LOCAL_MODEL_ID: &str = "large-v3-turbo-q5_0";
pub const CUSTOM_MODEL_PREFIX: &str = "custom:";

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
    TinyAsr,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ModelInferenceProfile {
    pub role: ModelRole,
    pub engine: ModelEngine,
    pub language: Option<&'static str>,
    pub supports_timestamps: bool,
    pub supports_live_streaming: bool,
    pub normalize_nfc: bool,
    pub default_prompt: Option<&'static str>,
}

impl ModelInferenceProfile {
    pub const fn no_timestamps(&self) -> bool {
        !self.supports_timestamps
    }

    pub const fn requires_llama_runtime(&self) -> bool {
        matches!(self.engine, ModelEngine::Gemma4Audio)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResolvedLocalModel {
    pub id: String,
    pub name: String,
    pub path: PathBuf,
    pub(crate) aux_paths: Vec<PathBuf>,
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

    /// Returns `(asr_tzf_path, silero_vad_onnx_path, optional_tinypar_tpar_path)` for `TinyAsr` profiles.
    pub fn tinyasr_paths(&self) -> Option<(&Path, &Path, Option<&Path>)> {
        if self.inference.engine != ModelEngine::TinyAsr {
            return None;
        }
        let vad = self.aux_paths.first()?;
        let para = self.aux_paths.get(1).map(|p| p.as_path());
        Some((self.path.as_path(), vad.as_path(), para))
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum CustomModelSource {
    LocalPath,
    UrlDownload,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CustomModelRecord {
    pub id: String,
    pub name: String,
    pub role: ModelRole,
    pub engine: ModelEngine,
    pub supports_timestamps: bool,
    pub source: CustomModelSource,
    pub file_path: String,
    #[serde(default)]
    pub mmproj_path: Option<String>,
    #[serde(default)]
    pub download_url: Option<String>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CustomLocalImportRequest {
    pub name: String,
    pub file_path: String,
    #[serde(default)]
    pub mmproj_path: Option<String>,
    pub role: ModelRole,
    #[serde(default)]
    pub supports_timestamps: Option<bool>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CustomUrlImportRequest {
    pub name: String,
    pub url: String,
    #[serde(default)]
    pub mmproj_url: Option<String>,
    pub role: ModelRole,
    #[serde(default)]
    pub supports_timestamps: Option<bool>,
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
    #[serde(default)]
    pub is_custom: bool,
    #[serde(default)]
    pub custom_source: Option<CustomModelSource>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ModelDownloadProgress {
    pub model_id: String,
    pub downloaded_bytes: u64,
    pub total_bytes: Option<u64>,
    pub percent: Option<u8>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ArtifactFormat {
    RawModel,
    GzipTinyAsrTzf,
    GzipSileroVad,
    GzipTinyPar,
}

impl ArtifactFormat {
    const fn is_gzip(self) -> bool {
        !matches!(self, Self::RawModel)
    }

    fn validate_header(self, header: &[u8]) -> Result<(), String> {
        match self {
            Self::RawModel => validate_model_header_bytes(header).map(|_| ()),
            Self::GzipTinyAsrTzf => validate_tinyasr_tzf_bytes(header),
            Self::GzipSileroVad => validate_silero_vad_onnx_bytes(header),
            Self::GzipTinyPar => validate_tinypar_bytes(header),
        }
    }
}

struct ArtifactSpec {
    filename: &'static str,
    url: &'static str,
    format: ArtifactFormat,
    shared: bool,
}

impl ArtifactSpec {
    const fn raw(filename: &'static str, url: &'static str) -> Self {
        Self {
            filename,
            url,
            format: ArtifactFormat::RawModel,
            shared: false,
        }
    }
}

struct CatalogSpec {
    id: &'static str,
    name: &'static str,
    size_label: &'static str,
    description: &'static str,
    recommended: bool,
    estimated_vram_mb: u32,
    heavy_on_battery: bool,
    artifacts: &'static [ArtifactSpec],
    inference: ModelInferenceProfile,
}

const CODE_SWITCH_INFERENCE: ModelInferenceProfile = ModelInferenceProfile {
    role: ModelRole::CodeSwitch,
    engine: ModelEngine::Whisper,
    language: None,
    supports_timestamps: true,
    supports_live_streaming: false,
    normalize_nfc: false,
    default_prompt: Some("English and বাংলা mixed speech."),
};

const CODE_SWITCH_DICTATION_INFERENCE: ModelInferenceProfile = ModelInferenceProfile {
    role: ModelRole::CodeSwitch,
    engine: ModelEngine::Whisper,
    language: None,
    supports_timestamps: false,
    supports_live_streaming: false,
    normalize_nfc: true,
    default_prompt: Some("English and বাংলা mixed speech."),
};

const BENGALIAI_INFERENCE: ModelInferenceProfile = ModelInferenceProfile {
    role: ModelRole::BanglaOnly,
    engine: ModelEngine::Whisper,
    language: Some("bn"),
    supports_timestamps: false,
    supports_live_streaming: false,
    normalize_nfc: true,
    default_prompt: None,
};

const ENGLISH_INFERENCE: ModelInferenceProfile = ModelInferenceProfile {
    role: ModelRole::EnglishOnly,
    engine: ModelEngine::Whisper,
    language: Some("en"),
    supports_timestamps: true,
    supports_live_streaming: false,
    normalize_nfc: false,
    default_prompt: None,
};

const GEMMA4_AUDIO_INFERENCE: ModelInferenceProfile = ModelInferenceProfile {
    role: ModelRole::CodeSwitch,
    engine: ModelEngine::Gemma4Audio,
    language: None,
    supports_timestamps: false,
    supports_live_streaming: false,
    normalize_nfc: true,
    default_prompt: None,
};

const TINYASR_INDIC_BN_INFERENCE: ModelInferenceProfile = ModelInferenceProfile {
    role: ModelRole::CodeSwitch,
    engine: ModelEngine::TinyAsr,
    language: Some("bn"),
    supports_timestamps: true,
    supports_live_streaming: true,
    normalize_nfc: true,
    default_prompt: None,
};

const TINYASR_BN_INFERENCE: ModelInferenceProfile = ModelInferenceProfile {
    role: ModelRole::BanglaOnly,
    engine: ModelEngine::TinyAsr,
    language: Some("bn"),
    supports_timestamps: true,
    supports_live_streaming: true,
    normalize_nfc: true,
    default_prompt: None,
};

const TINYASR_EN_INFERENCE: ModelInferenceProfile = ModelInferenceProfile {
    role: ModelRole::EnglishOnly,
    engine: ModelEngine::TinyAsr,
    language: Some("en"),
    supports_timestamps: true,
    supports_live_streaming: true,
    normalize_nfc: false,
    default_prompt: None,
};

const TINYASR_INDIC_F32_INFERENCE: ModelInferenceProfile = ModelInferenceProfile {
    role: ModelRole::CodeSwitch,
    engine: ModelEngine::TinyAsr,
    language: Some("bn"),
    supports_timestamps: true,
    supports_live_streaming: false,
    normalize_nfc: true,
    default_prompt: None,
};

const SILERO_VAD_ARTIFACT: ArtifactSpec = ArtifactSpec {
    filename: "silero_vad.onnx",
    url: "https://huggingface.co/TelegramMessenger/TinyASR/resolve/main/models/silero_vad.onnx.gz",
    format: ArtifactFormat::GzipSileroVad,
    shared: true,
};

const TINYPAR_ARTIFACT: ArtifactSpec = ArtifactSpec {
    filename: "tinypar.tpar",
    url: "https://huggingface.co/TelegramMessenger/TinyASR/resolve/main/models/tinypar.tpar.gz",
    format: ArtifactFormat::GzipTinyPar,
    shared: true,
};

const TURBO_Q5_ARTIFACTS: &[ArtifactSpec] = &[ArtifactSpec::raw(
    "ggml-large-v3-turbo-q5_0.bin",
    "https://huggingface.co/ggerganov/whisper.cpp/resolve/main/ggml-large-v3-turbo-q5_0.bin",
)];

const BN_EN_CS_Q8_ARTIFACTS: &[ArtifactSpec] = &[ArtifactSpec::raw(
    "ggml-whisper-medium-bn-en-cs-q8_0.bin",
    "https://github.com/enjin037/kotha-rust/releases/download/v0.6.0/ggml-whisper-medium-bn-en-cs-q8_0.bin",
)];

const LARGE_V3_Q5_ARTIFACTS: &[ArtifactSpec] = &[ArtifactSpec::raw(
    "ggml-large-v3-q5_0.bin",
    "https://huggingface.co/ggerganov/whisper.cpp/resolve/main/ggml-large-v3-q5_0.bin",
)];

const BENGALIAI_Q8_ARTIFACTS: &[ArtifactSpec] = &[ArtifactSpec::raw(
    "bengaliai-whisper-medium.bin",
    "https://huggingface.co/SayedShaun/bengali-whisper-medium-ggml/resolve/main/ggml-model-q8_0.bin",
)];

const BENGALIAI_F16_ARTIFACTS: &[ArtifactSpec] = &[ArtifactSpec::raw(
    "bengaliai-whisper-medium-f16.bin",
    "https://huggingface.co/SayedShaun/bengali-whisper-medium-ggml/resolve/main/ggml-model-f16.bin",
)];

const DISTIL_V35_ARTIFACTS: &[ArtifactSpec] = &[ArtifactSpec::raw(
    "ggml-distil-large-v3.5.bin",
    "https://huggingface.co/distil-whisper/distil-large-v3.5-ggml/resolve/main/ggml-model.bin",
)];

const SMALL_EN_ARTIFACTS: &[ArtifactSpec] = &[ArtifactSpec::raw(
    "ggml-small.en-q5_1.bin",
    "https://huggingface.co/ggerganov/whisper.cpp/resolve/main/ggml-small.en-q5_1.bin",
)];

const GEMMA4_E2B_ARTIFACTS: &[ArtifactSpec] = &[
    ArtifactSpec::raw(
        "gemma-4-E2B-it-Q4_0.gguf",
        "https://huggingface.co/ggml-org/gemma-4-E2B-it-GGUF/resolve/main/gemma-4-E2B-it-Q4_0.gguf",
    ),
    ArtifactSpec::raw(
        "mmproj-gemma-4-E2B-it-Q8_0.gguf",
        "https://huggingface.co/ggml-org/gemma-4-E2B-it-GGUF/resolve/main/mmproj-gemma-4-E2B-it-Q8_0.gguf",
    ),
];

const TINYASR_INDIC_BN_ARTIFACTS: &[ArtifactSpec] = &[
    ArtifactSpec {
        filename: "tinyasr-gu-bn-pa-si-or-as.tzf",
        url: "https://huggingface.co/TelegramMessenger/TinyASR/resolve/main/models/gu-bn-pa-si-or-as.tzf.gz",
        format: ArtifactFormat::GzipTinyAsrTzf,
        shared: false,
    },
    SILERO_VAD_ARTIFACT,
    TINYPAR_ARTIFACT,
];

const TINYASR_BN_ARTIFACTS: &[ArtifactSpec] = &[
    ArtifactSpec {
        filename: "tinyasr-bn.tzf",
        url: "https://huggingface.co/TelegramMessenger/TinyASR/resolve/main/models/bn.tzf.gz",
        format: ArtifactFormat::GzipTinyAsrTzf,
        shared: false,
    },
    SILERO_VAD_ARTIFACT,
    TINYPAR_ARTIFACT,
];

const TINYASR_EN_ARTIFACTS: &[ArtifactSpec] = &[
    ArtifactSpec {
        filename: "tinyasr-en-es-it-pt.tzf",
        url: "https://huggingface.co/TelegramMessenger/TinyASR/resolve/main/models/en-es-it-pt.tzf.gz",
        format: ArtifactFormat::GzipTinyAsrTzf,
        shared: false,
    },
    SILERO_VAD_ARTIFACT,
    TINYPAR_ARTIFACT,
];

const TINYASR_INDIC_F32_ARTIFACTS: &[ArtifactSpec] = &[
    ArtifactSpec {
        filename: "tinyasr-gu-bn-pa-si-or-as-f32.tzf",
        url: "https://github.com/enjin037/kotha-rust/releases/download/v0.7.0/tinyasr-gu-bn-pa-si-or-as-f32.tzf.gz",
        format: ArtifactFormat::GzipTinyAsrTzf,
        shared: false,
    },
    SILERO_VAD_ARTIFACT,
    TINYPAR_ARTIFACT,
];

const CATALOG: &[CatalogSpec] = &[
    CatalogSpec {
        id: "large-v3-turbo-q5_0",
        name: "whisper large v3 turbo (q5_0)",
        size_label: "~574 mb",
        description: "fastest vulkan gpu speed with bangladeshi বাংলা + english code-switching.",
        recommended: true,
        estimated_vram_mb: 950,
        heavy_on_battery: false,
        artifacts: TURBO_Q5_ARTIFACTS,
        inference: CODE_SWITCH_INFERENCE,
    },
    CatalogSpec {
        id: "whisper-medium-bn-en-cs-q8_0",
        name: "whisper medium bn-en-cs (q8_0)",
        size_label: "~785 mb",
        description: "bangladeshi বাংলা + english code-switching fine-tune (apache-2.0, dictation only, pairs with spell corrector).",
        recommended: true,
        estimated_vram_mb: 1200,
        heavy_on_battery: false,
        artifacts: BN_EN_CS_Q8_ARTIFACTS,
        inference: CODE_SWITCH_DICTATION_INFERENCE,
    },
    CatalogSpec {
        id: "gemma-4-e2b-audio",
        name: "gemma 4 e2b-it (mixed-script speech-llm)",
        size_label: "~3.2 gb",
        description: "single-pass speech-llm (apache-2.0) for promptable বাংলা + english mixed-script dictation with punctuation via on-demand llama-server vulkan.",
        recommended: false,
        estimated_vram_mb: 3800,
        heavy_on_battery: true,
        artifacts: GEMMA4_E2B_ARTIFACTS,
        inference: GEMMA4_AUDIO_INFERENCE,
    },
    CatalogSpec {
        id: "large-v3-q5_0",
        name: "whisper large v3 (q5_0)",
        size_label: "~1.08 gb",
        description: "highest multilingual accuracy for complex bengali + english meetings.",
        recommended: false,
        estimated_vram_mb: 1550,
        heavy_on_battery: true,
        artifacts: LARGE_V3_Q5_ARTIFACTS,
        inference: CODE_SWITCH_INFERENCE,
    },
    CatalogSpec {
        id: "bengaliai-whisper-medium",
        name: "bengali.ai whisper medium (q8_0)",
        size_label: "~823 mb",
        description: "near-lossless conversational bangladeshi বাংলা fine-tune (dictation only; bangla script).",
        recommended: false,
        estimated_vram_mb: 1200,
        heavy_on_battery: false,
        artifacts: BENGALIAI_Q8_ARTIFACTS,
        inference: BENGALIAI_INFERENCE,
    },
    CatalogSpec {
        id: "bengaliai-whisper-medium-f16",
        name: "bengali.ai whisper medium (fp16)",
        size_label: "~1.53 gb",
        description: "unquantized fp16 conversational bangladeshi বাংলা fine-tune (dictation only; bangla script).",
        recommended: false,
        estimated_vram_mb: 2000,
        heavy_on_battery: true,
        artifacts: BENGALIAI_F16_ARTIFACTS,
        inference: BENGALIAI_INFERENCE,
    },
    CatalogSpec {
        id: "distil-large-v3.5",
        name: "distil-whisper large v3.5 (fp16)",
        size_label: "~1.52 gb",
        description: "fastest high-accuracy conversational english on vulkan gpu (2 decoder layers).",
        recommended: false,
        estimated_vram_mb: 1950,
        heavy_on_battery: true,
        artifacts: DISTIL_V35_ARTIFACTS,
        inference: ENGLISH_INFERENCE,
    },
    CatalogSpec {
        id: "small-en-q5_1",
        name: "whisper small.en (q5_1)",
        size_label: "~190 mb",
        description: "lightweight fast english model for cpu or low-vram machines.",
        recommended: false,
        estimated_vram_mb: 420,
        heavy_on_battery: false,
        artifacts: SMALL_EN_ARTIFACTS,
        inference: ENGLISH_INFERENCE,
    },
    CatalogSpec {
        id: "tinyasr-indic-bn",
        name: "tinyasr indic bn (int4 cpu)",
        size_label: "~37 mb",
        description: "lightweight 0 mb vram cpu option for bangladeshi বাংলা + english mixed-script output (live local streaming, single-language bn mode).",
        recommended: false,
        estimated_vram_mb: 0,
        heavy_on_battery: false,
        artifacts: TINYASR_INDIC_BN_ARTIFACTS,
        inference: TINYASR_INDIC_BN_INFERENCE,
    },
    CatalogSpec {
        id: "tinyasr-bn",
        name: "tinyasr bangla (int4 cpu)",
        size_label: "~34 mb",
        description: "compact 0 mb vram cpu option dedicated to clean বাংলা speech (live local streaming, single-language bn mode).",
        recommended: false,
        estimated_vram_mb: 0,
        heavy_on_battery: false,
        artifacts: TINYASR_BN_ARTIFACTS,
        inference: TINYASR_BN_INFERENCE,
    },
    CatalogSpec {
        id: "tinyasr-en",
        name: "tinyasr english (int4 cpu)",
        size_label: "~31 mb",
        description: "fast 0 mb vram cpu english option with end-of-utterance detection (live local streaming).",
        recommended: false,
        estimated_vram_mb: 0,
        heavy_on_battery: false,
        artifacts: TINYASR_EN_ARTIFACTS,
        inference: TINYASR_EN_INFERENCE,
    },
    CatalogSpec {
        id: "tinyasr-indic-f32",
        name: "tinyasr indic bn (f32 cpu)",
        size_label: "~245 mb",
        description: "opt-in unquantized f32 0 mb vram cpu build for বাংলা + english mixed-script output (full-utterance decode on stop).",
        recommended: false,
        estimated_vram_mb: 0,
        heavy_on_battery: true,
        artifacts: TINYASR_INDIC_F32_ARTIFACTS,
        inference: TINYASR_INDIC_F32_INFERENCE,
    },
];

pub fn models_dir(data_dir: &Path) -> PathBuf {
    data_dir.join("models")
}

pub fn custom_models_dir(data_dir: &Path) -> PathBuf {
    models_dir(data_dir).join("custom")
}

fn custom_models_registry_path(data_dir: &Path) -> PathBuf {
    data_dir.join("custom_models.json")
}

pub fn load_custom_models(data_dir: &Path) -> Vec<CustomModelRecord> {
    let path = custom_models_registry_path(data_dir);
    let Ok(raw) = fs::read_to_string(&path) else {
        return Vec::new();
    };
    serde_json::from_str::<Vec<CustomModelRecord>>(&raw).unwrap_or_default()
}

fn save_custom_models(data_dir: &Path, records: &[CustomModelRecord]) -> Result<(), String> {
    fs::create_dir_all(data_dir)
        .map_err(|err| format!("failed to create app data dir {}: {err}", data_dir.display()))?;
    let path = custom_models_registry_path(data_dir);
    let json = serde_json::to_string_pretty(records)
        .map_err(|err| format!("failed to serialize custom models: {err}"))?;
    fs::write(&path, json)
        .map_err(|err| format!("failed to write custom models registry {}: {err}", path.display()))
}

/// Validate raw header bytes (at least 4 bytes, up to 16) for Whisper GGML (`ggml`/`lmgg`)
/// or Speech-LLM GGUF (`GGUF`) magic headers — used both on local import and on the first
/// stream chunk of URL downloads so bad links abort in < 1 KB.
pub fn validate_model_header_bytes(header: &[u8]) -> Result<ModelEngine, String> {
    if header.len() < 4 {
        return Err("model file is too small or empty to be a valid ggml/gguf model.".to_string());
    }

    let magic = &header[..4];
    if magic == b"ggml" || magic == b"lmgg" {
        return Ok(ModelEngine::Whisper);
    }
    if magic == b"GGUF" {
        return Ok(ModelEngine::Gemma4Audio);
    }

    let prefix_ascii = String::from_utf8_lossy(header).to_ascii_lowercase();
    if prefix_ascii.starts_with("<!do")
        || prefix_ascii.starts_with("<htm")
        || prefix_ascii.starts_with("<?xm")
    {
        return Err(
            "file appears to be an html page (check the download url or use a huggingface /resolve/ link)."
                .to_string(),
        );
    }
    if magic == b"PK\x03\x04" {
        return Err(
            "file is a zip archive — extract the .bin (whisper ggml) or .gguf file before importing."
                .to_string(),
        );
    }

    Err(
        "unrecognized model header (expected whisper ggml 'ggml'/'lmgg' or 'GGUF' magic bytes; ctranslate2 model.bin files are not supported)."
            .to_string(),
    )
}

/// Validate decompressed TinyASR Zapformer/Zipformer header (`TZF1`..=`TZF7`).
pub fn validate_tinyasr_tzf_bytes(header: &[u8]) -> Result<(), String> {
    if header.len() >= 4 && &header[..3] == b"TZF" && (b'1'..=b'7').contains(&header[3]) {
        return Ok(());
    }
    Err("invalid tinyasr model header (expected TZF1..TZF7 magic bytes).".to_string())
}

/// Validate decompressed `tinypar.tpar` header (`TPAR4\0\0\0`).
pub fn validate_tinypar_bytes(header: &[u8]) -> Result<(), String> {
    if header.len() >= 8 && &header[..8] == b"TPAR4\0\0\0" {
        return Ok(());
    }
    Err("invalid tinypar header (expected TPAR4 magic bytes).".to_string())
}

/// Validate decompressed `tinylid.bin` header (`TLID\x01\0\0\0`).
// Reserved for future tinylid language-routing profile (deferred from v1 catalog per ADR 0007).
#[allow(dead_code)]
pub fn validate_tinylid_bytes(header: &[u8]) -> Result<(), String> {
    if header.len() >= 8 && &header[..8] == b"TLID\x01\0\0\0" {
        return Ok(());
    }
    Err("invalid tinylid header (expected TLID v1 magic bytes).".to_string())
}

/// Validate decompressed Silero VAD ONNX header (`ir_version=8`, producer `"silero"`).
pub fn validate_silero_vad_onnx_bytes(header: &[u8]) -> Result<(), String> {
    if header.len() >= 10
        && &header[..2] == b"\x08\x08"
        && header.windows(6).any(|w| w == b"silero")
    {
        return Ok(());
    }
    Err("invalid silero vad onnx header (expected onnx ir v8 silero producer bytes).".to_string())
}

/// Inspect the first 16 bytes of a model binary on disk.
pub fn validate_model_header(path: &Path) -> Result<ModelEngine, String> {
    let mut file = File::open(path)
        .map_err(|err| format!("could not open model file {}: {err}", path.display()))?;
    let mut header = [0u8; 16];
    let read = file
        .read(&mut header)
        .map_err(|err| format!("could not read model header {}: {err}", path.display()))?;
    validate_model_header_bytes(&header[..read])
}

/// Validate and normalize a user-supplied HTTPS model download URL, converting
/// HuggingFace `/blob/` web links into direct `/resolve/` download URLs.
pub fn normalize_model_download_url(raw: &str) -> Result<String, String> {
    let trimmed = raw.trim();
    if !trimmed.starts_with("https://") {
        return Err("model download url must start with https://.".to_string());
    }
    if trimmed.chars().any(|c| c.is_whitespace() || c.is_control()) {
        return Err("model download url contains invalid whitespace or control characters.".to_string());
    }
    if trimmed.starts_with("https://huggingface.co/") && trimmed.contains("/blob/") {
        return Ok(trimmed.replacen("/blob/", "/resolve/", 1));
    }
    Ok(trimmed.to_string())
}

fn default_supports_timestamps_for_role(role: ModelRole) -> bool {
    !matches!(role, ModelRole::BanglaOnly)
}

fn inference_profile_for_custom(record: &CustomModelRecord) -> ModelInferenceProfile {
    let (language, normalize_nfc, default_prompt) = match record.role {
        ModelRole::CodeSwitch => (
            None,
            matches!(record.engine, ModelEngine::Gemma4Audio),
            if matches!(record.engine, ModelEngine::Whisper) {
                Some("English and বাংলা mixed speech.")
            } else {
                None
            },
        ),
        ModelRole::BanglaOnly => (Some("bn"), true, None),
        ModelRole::EnglishOnly => (Some("en"), false, None),
    };

    ModelInferenceProfile {
        role: record.role,
        engine: record.engine,
        language,
        supports_timestamps: record.supports_timestamps
            && !matches!(record.engine, ModelEngine::Gemma4Audio),
        supports_live_streaming: false,
        normalize_nfc,
        default_prompt,
    }
}

fn slugify_custom_id(name: &str, existing: &[CustomModelRecord]) -> String {
    let mut slug = String::new();
    let mut prev_dash = false;
    for ch in name.trim().to_ascii_lowercase().chars() {
        if ch.is_ascii_alphanumeric() {
            slug.push(ch);
            prev_dash = false;
        } else if !prev_dash && !slug.is_empty() {
            slug.push('-');
            prev_dash = true;
        }
    }
    let trimmed = slug.trim_matches('-');
    let base = if trimmed.is_empty() { "model" } else { trimmed };
    let candidate = format!("custom:{base}");
    if !existing.iter().any(|r| r.id == candidate) {
        return candidate;
    }
    let mut idx = 2usize;
    loop {
        let next = format!("custom:{base}-{idx}");
        if !existing.iter().any(|r| r.id == next) {
            return next;
        }
        idx += 1;
    }
}

fn safe_filename_from_url(url: &str, fallback: &str) -> String {
    let without_query = url.split(['?', '#']).next().unwrap_or(url);
    let last_seg = without_query.rsplit('/').next().unwrap_or(fallback);
    let cleaned: String = last_seg
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-'))
        .collect();
    if cleaned.is_empty() || cleaned.starts_with('.') || cleaned.contains("..") {
        fallback.to_string()
    } else {
        cleaned
    }
}

fn format_size_label(bytes: u64) -> String {
    if bytes < 1024 * 1024 {
        format!("~{} kb", (bytes / 1024).max(1))
    } else if bytes < 1024 * 1024 * 1024 {
        format!("~{} mb", (bytes / (1024 * 1024)).max(1))
    } else {
        format!("~{:.2} gb", (bytes as f64) / (1024.0 * 1024.0 * 1024.0))
    }
}

pub fn import_custom_local_model(
    data_dir: &Path,
    req: CustomLocalImportRequest,
) -> Result<CustomModelRecord, String> {
    let display_name = req.name.trim();
    if display_name.is_empty() {
        return Err("enter a display name for the custom model.".to_string());
    }
    let model_path = PathBuf::from(req.file_path.trim());
    if !model_path.is_file() {
        return Err(format!("selected model file does not exist: {}", model_path.display()));
    }
    let engine = validate_model_header(&model_path)?;

    let mmproj_path = req
        .mmproj_path
        .map(|p| p.trim().to_string())
        .filter(|p| !p.is_empty());

    if engine == ModelEngine::Gemma4Audio {
        let Some(ref mm) = mmproj_path else {
            return Err(
                "gguf speech-llm models require an mmproj.gguf audio projector file.".to_string(),
            );
        };
        let mm_path = Path::new(mm);
        if !mm_path.is_file() {
            return Err(format!("selected mmproj file does not exist: {}", mm_path.display()));
        }
        let mm_engine = validate_model_header(mm_path)?;
        if mm_engine != ModelEngine::Gemma4Audio {
            return Err("mmproj file must have a valid GGUF header.".to_string());
        }
    }

    let mut records = load_custom_models(data_dir);
    let id = slugify_custom_id(display_name, &records);
    let supports_timestamps = req
        .supports_timestamps
        .unwrap_or_else(|| default_supports_timestamps_for_role(req.role))
        && engine == ModelEngine::Whisper;

    let record = CustomModelRecord {
        id,
        name: display_name.to_lowercase(),
        role: req.role,
        engine,
        supports_timestamps,
        source: CustomModelSource::LocalPath,
        file_path: model_path.display().to_string(),
        mmproj_path,
        download_url: None,
    };

    records.push(record.clone());
    save_custom_models(data_dir, &records)?;
    Ok(record)
}

pub async fn ensure_runtime_for_custom_model<F>(
    data_dir: &Path,
    record: &CustomModelRecord,
    gpu_backend: GpuBackend,
    on_progress: F,
) -> Result<(), String>
where
    F: Fn(ModelDownloadProgress) + Send + Sync + 'static,
{
    if record.engine != ModelEngine::Gemma4Audio
        || llama_worker::llama_server_binary(data_dir, gpu_backend).is_some()
    {
        return Ok(());
    }
    let model_id = record.id.clone();
    llama_worker::ensure_llama_runtime(data_dir, gpu_backend, move |downloaded, total| {
        let percent = total
            .filter(|&t| t > 0)
            .map(|t| ((downloaded.saturating_mul(100)) / t).min(100) as u8);
        on_progress(ModelDownloadProgress {
            model_id: model_id.clone(),
            downloaded_bytes: downloaded,
            total_bytes: total,
            percent,
        });
    })
    .await?;
    Ok(())
}

pub async fn download_custom_url_model<F>(
    data_dir: &Path,
    req: CustomUrlImportRequest,
    gpu_backend: GpuBackend,
    on_progress: F,
) -> Result<CustomModelRecord, String>
where
    F: Fn(ModelDownloadProgress) + Send + Sync + 'static,
{
    let display_name = req.name.trim();
    if display_name.is_empty() {
        return Err("enter a display name for the custom model.".to_string());
    }
    let normalized_url = normalize_model_download_url(&req.url)?;
    let normalized_mmproj_url = match req.mmproj_url.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
        Some(raw) => Some(normalize_model_download_url(raw)?),
        None => None,
    };

    let custom_dir = custom_models_dir(data_dir);
    fs::create_dir_all(&custom_dir).map_err(|err| {
        format!(
            "failed to create custom models dir {}: {err}",
            custom_dir.display()
        )
    })?;

    let mut records = load_custom_models(data_dir);
    let id = slugify_custom_id(display_name, &records);
    let slug_prefix = id.strip_prefix(CUSTOM_MODEL_PREFIX).unwrap_or("model");

    let primary_name = format!(
        "{slug_prefix}-{}",
        safe_filename_from_url(&normalized_url, "model.bin")
    );

    let expects_gguf = normalized_url.to_ascii_lowercase().contains(".gguf");
    let needs_runtime =
        expects_gguf && llama_worker::llama_server_binary(data_dir, gpu_backend).is_none();
    let total_steps =
        1 + usize::from(normalized_mmproj_url.is_some()) + usize::from(needs_runtime);
    let on_progress = std::sync::Arc::new(on_progress);

    let cb0 = on_progress.clone();
    let primary_path = download_url_to_file_validated(
        &custom_dir,
        &id,
        &primary_name,
        &normalized_url,
        &move |mut p| {
            if let Some(step_pct) = p.percent {
                p.percent = Some(((step_pct as usize) / total_steps).min(100) as u8);
            }
            cb0(p);
        },
    )
    .await?;

    let engine = match validate_model_header(&primary_path) {
        Ok(e) => e,
        Err(err) => {
            let _ = fs::remove_file(&primary_path);
            return Err(err);
        }
    };

    let mmproj_path = if engine == ModelEngine::Gemma4Audio {
        let Some(ref mm_url) = normalized_mmproj_url else {
            let _ = fs::remove_file(&primary_path);
            return Err(
                "gguf speech-llm models require an mmproj.gguf download url.".to_string(),
            );
        };
        let mm_name = format!(
            "{slug_prefix}-{}",
            safe_filename_from_url(mm_url, "mmproj.gguf")
        );
        let cb1 = on_progress.clone();
        let mm_file = match download_url_to_file_validated(
            &custom_dir,
            &id,
            &mm_name,
            mm_url,
            &move |mut p| {
                if let Some(step_pct) = p.percent {
                    p.percent =
                        Some(((100 + step_pct as usize) / total_steps).min(100) as u8);
                }
                cb1(p);
            },
        )
        .await
        {
            Ok(p) => p,
            Err(err) => {
                let _ = fs::remove_file(&primary_path);
                return Err(err);
            }
        };
        if validate_model_header(&mm_file).ok() != Some(ModelEngine::Gemma4Audio) {
            let _ = fs::remove_file(&primary_path);
            let _ = fs::remove_file(&mm_file);
            return Err("downloaded mmproj file does not have a valid GGUF header.".to_string());
        }
        if llama_worker::llama_server_binary(data_dir, gpu_backend).is_none() {
            let cb2 = on_progress.clone();
            let id_for_rt = id.clone();
            if let Err(err) =
                llama_worker::ensure_llama_runtime(data_dir, gpu_backend, move |downloaded, total| {
                    let step_pct = total
                        .filter(|&t| t > 0)
                        .map(|t| ((downloaded.saturating_mul(100)) / t).min(100) as usize)
                        .unwrap_or(0);
                    let agg_pct = ((200 + step_pct) / total_steps.max(3)).min(100) as u8;
                    cb2(ModelDownloadProgress {
                        model_id: id_for_rt.clone(),
                        downloaded_bytes: downloaded,
                        total_bytes: total,
                        percent: Some(agg_pct),
                    });
                })
                .await
            {
                let _ = fs::remove_file(&primary_path);
                let _ = fs::remove_file(&mm_file);
                return Err(err);
            }
        }
        Some(mm_file.display().to_string())
    } else {
        None
    };

    let supports_timestamps = req
        .supports_timestamps
        .unwrap_or_else(|| default_supports_timestamps_for_role(req.role))
        && engine == ModelEngine::Whisper;

    let record = CustomModelRecord {
        id,
        name: display_name.to_lowercase(),
        role: req.role,
        engine,
        supports_timestamps,
        source: CustomModelSource::UrlDownload,
        file_path: primary_path.display().to_string(),
        mmproj_path,
        download_url: Some(normalized_url),
    };

    records.push(record.clone());
    save_custom_models(data_dir, &records)?;
    Ok(record)
}

fn find_spec(model_id: &str) -> Option<&'static CatalogSpec> {
    CATALOG.iter().find(|spec| spec.id == model_id)
}

pub fn is_known_model_id(model_id: &str) -> bool {
    find_spec(model_id).is_some()
}

pub fn is_custom_model_id(model_id: &str) -> bool {
    model_id
        .strip_prefix(CUSTOM_MODEL_PREFIX)
        .is_some_and(|slug| !slug.is_empty())
}

pub fn is_valid_model_id(model_id: &str) -> bool {
    is_known_model_id(model_id) || is_custom_model_id(model_id)
}

pub fn estimated_vram_mb(model_id: &str) -> u32 {
    find_spec(model_id)
        .map(|spec| spec.estimated_vram_mb)
        .unwrap_or(1100)
}

/// Resolve a lighter installed local model for Battery Saver without violating `ModelRole`:
/// Bangla/CodeSwitch profiles never fall back to English-only `small-en-q5_1`.
pub fn lighter_battery_fallback(
    current_model_id: &str,
    installed_ids: &[String],
) -> Option<String> {
    let spec = find_spec(current_model_id)?;
    if !spec.heavy_on_battery {
        return None;
    }

    let candidates: &[&str] = match spec.inference.role {
        ModelRole::EnglishOnly => &["tinyasr-en", "small-en-q5_1", "large-v3-turbo-q5_0"],
        ModelRole::CodeSwitch => &[
            "large-v3-turbo-q5_0",
            "tinyasr-indic-bn",
            "whisper-medium-bn-en-cs-q8_0",
            "bengaliai-whisper-medium",
        ],
        ModelRole::BanglaOnly => &[
            "tinyasr-indic-bn",
            "tinyasr-bn",
            "bengaliai-whisper-medium",
            "large-v3-turbo-q5_0",
        ],
    };

    candidates
        .iter()
        .find(|&&cand| cand != current_model_id && installed_ids.iter().any(|id| id == cand))
        .map(|&cand| cand.to_string())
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
    if let Some(custom) = load_custom_models(data_dir)
        .into_iter()
        .find(|r| r.id == model_id)
    {
        let primary = PathBuf::from(&custom.file_path);
        if !primary.is_file() {
            return Err(format!(
                "custom model '{}' file was moved or deleted ({}). remove and re-import it in settings.",
                custom.name,
                primary.display()
            ));
        }
        let mut aux_paths = Vec::new();
        if let Some(ref mm) = custom.mmproj_path {
            let mm_path = PathBuf::from(mm);
            if !mm_path.is_file() {
                return Err(format!(
                    "custom model '{}' mmproj file is missing ({}).",
                    custom.name,
                    mm_path.display()
                ));
            }
            aux_paths.push(mm_path);
        }
        let inference = inference_profile_for_custom(&custom);
        if inference.requires_llama_runtime()
            && llama_worker::llama_server_binary(data_dir, gpu_backend).is_none()
        {
            return Err(format!(
                "custom speech-llm '{}' requires the llama-server runtime for the selected gpu backend.",
                custom.name
            ));
        }
        return Ok(ResolvedLocalModel {
            id: custom.id,
            name: custom.name,
            path: primary,
            aux_paths,
            inference,
        });
    }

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
    if let Some(custom) = load_custom_models(data_dir)
        .into_iter()
        .find(|r| r.id == model_id)
    {
        let inference = inference_profile_for_custom(&custom);
        if !inference.supports_timestamps {
            return Err(format!(
                "{} does not support segment timestamps required for meeting sessions. switch to whisper large v3 turbo (q5_0) or whisper large v3 (q5_0) in settings.",
                custom.name
            ));
        }
        return resolve_dictation_model(data_dir, model_id, GpuBackend::Vulkan);
    }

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
    let mut entries: Vec<ModelCatalogEntry> = CATALOG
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
                is_custom: false,
                custom_source: None,
            }
        })
        .collect();

    for custom in load_custom_models(data_dir) {
        let primary = Path::new(&custom.file_path);
        let primary_meta = fs::metadata(primary).ok().filter(|m| m.is_file() && m.len() > 0);
        let mm_ok = custom
            .mmproj_path
            .as_deref()
            .map(|p| fs::metadata(p).is_ok_and(|m| m.is_file() && m.len() > 0))
            .unwrap_or(true);
        let inference = inference_profile_for_custom(&custom);
        let runtime_ok = !inference.requires_llama_runtime()
            || llama_worker::llama_server_binary(data_dir, gpu_backend).is_some();
        let bytes = primary_meta.as_ref().map(|m| m.len());
        let installed = primary_meta.is_some() && mm_ok && runtime_ok;
        let filename = primary
            .file_name()
            .map(|n| n.to_string_lossy().to_string())
            .unwrap_or_else(|| custom.file_path.clone());
        let size_label = bytes.map(format_size_label).unwrap_or_else(|| "missing".to_string());
        let description = match custom.source {
            CustomModelSource::LocalPath => {
                format!("custom local file ({})", primary.display()).to_lowercase()
            }
            CustomModelSource::UrlDownload => format!(
                "custom downloaded model ({})",
                custom.download_url.as_deref().unwrap_or(&filename)
            )
            .to_lowercase(),
        };

        entries.push(ModelCatalogEntry {
            id: custom.id,
            name: custom.name,
            filename,
            size_label,
            description,
            download_url: custom.download_url.unwrap_or_default(),
            role: custom.role,
            engine: custom.engine,
            supports_timestamps: inference.supports_timestamps,
            recommended: false,
            installed,
            file_size_bytes: bytes,
            is_custom: true,
            custom_source: Some(custom.source),
        });
    }

    entries
}

pub fn delete_model(data_dir: &Path, model_id: &str) -> Result<(), String> {
    let mut customs = load_custom_models(data_dir);
    if let Some(pos) = customs.iter().position(|r| r.id == model_id) {
        let removed = customs.remove(pos);
        // LocalPath imports NEVER delete the user's original file on disk.
        if removed.source == CustomModelSource::UrlDownload {
            let custom_dir = custom_models_dir(data_dir);
            for raw_path in std::iter::once(removed.file_path.as_str())
                .chain(removed.mmproj_path.as_deref())
            {
                let p = Path::new(raw_path);
                if p.starts_with(&custom_dir) && p.exists() {
                    let _ = fs::remove_file(p);
                }
            }
        }
        save_custom_models(data_dir, &customs)?;
        return Ok(());
    }

    let spec =
        find_spec(model_id).ok_or_else(|| format!("Unknown model id '{model_id}'."))?;
    let dir = models_dir(data_dir);
    for artifact in spec.artifacts.iter().filter(|a| !a.shared) {
        let path = dir.join(artifact.filename);
        if path.exists() {
            fs::remove_file(&path)
                .map_err(|err| format!("Failed to delete {}: {err}", path.display()))?;
        }
    }
    for artifact in spec.artifacts.iter().filter(|a| a.shared) {
        let still_referenced = CATALOG.iter().any(|other| {
            other.id != spec.id
                && other
                    .artifacts
                    .iter()
                    .any(|oa| oa.shared && oa.filename == artifact.filename)
                && other.artifacts.first().is_some_and(|primary| {
                    fs::metadata(dir.join(primary.filename)).is_ok_and(|m| m.is_file() && m.len() > 0)
                })
        });
        if !still_referenced {
            let path = dir.join(artifact.filename);
            if path.exists() {
                fs::remove_file(&path)
                    .map_err(|err| format!("Failed to delete {}: {err}", path.display()))?;
            }
        }
    }
    Ok(())
}

async fn download_url_to_file_validated<F>(
    dir: &Path,
    model_id: &str,
    filename: &str,
    url: &str,
    on_progress: &F,
) -> Result<PathBuf, String>
where
    F: Fn(ModelDownloadProgress) + Send + Sync + 'static,
{
    let final_path = dir.join(filename);
    let model_id_owned = model_id.to_string();
    let opts = DownloadOptions::default()
        .with_github_release_auth(true)
        .with_context_label(format!("Model download ({filename})"))
        .with_header_validator(|header| validate_model_header_bytes(header).map(|_| ()));

    ArtifactDownloader::shared()
        .download_to_file(url, &final_path, opts, move |p| {
            on_progress(ModelDownloadProgress {
                model_id: model_id_owned.clone(),
                downloaded_bytes: p.downloaded_bytes,
                total_bytes: p.total_bytes,
                percent: p.percent,
            });
        })
        .await
}

async fn download_single_artifact<F>(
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

    if artifact.format == ArtifactFormat::RawModel {
        return download_url_to_file_validated(
            dir,
            model_id,
            artifact.filename,
            artifact.url,
            on_progress,
        )
        .await;
    }

    let model_id_owned = model_id.to_string();
    let format = artifact.format;
    let opts = DownloadOptions::default()
        .with_github_release_auth(true)
        .with_gzip_inflate(format.is_gzip())
        .with_context_label(format!("Model download ({})", artifact.filename))
        .with_header_validator(move |header| format.validate_header(header));

    ArtifactDownloader::shared()
        .download_to_file(artifact.url, &final_path, opts, move |p| {
            on_progress(ModelDownloadProgress {
                model_id: model_id_owned.clone(),
                downloaded_bytes: p.downloaded_bytes,
                total_bytes: p.total_bytes,
                percent: p.percent,
            });
        })
        .await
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

    for artifact in missing_artifacts {
        let cb = on_progress.clone();
        let step_base = completed_steps;
        download_single_artifact(&dir, model_id, artifact, &move |mut p| {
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
    use crate::downloader::parse_kotha_github_release_download;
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
        assert_eq!(entries.len(), 12);
        assert_eq!(DEFAULT_LOCAL_MODEL_ID, "large-v3-turbo-q5_0");
        assert!(entries.iter().all(|m| {
            m.download_url.starts_with("https://huggingface.co/")
                || m.download_url
                    .starts_with("https://github.com/enjin037/kotha-rust/releases/download/")
        }));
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

        let recommended_ids: Vec<&str> = entries
            .iter()
            .filter(|m| m.recommended)
            .map(|m| m.id.as_str())
            .collect();
        assert_eq!(
            recommended_ids,
            vec!["large-v3-turbo-q5_0", "whisper-medium-bn-en-cs-q8_0"]
        );

        let ids: Vec<&str> = entries.iter().map(|m| m.id.as_str()).collect();
        assert!(ids.contains(&"large-v3-turbo-q5_0"));
        assert!(ids.contains(&"whisper-medium-bn-en-cs-q8_0"));
        assert!(ids.contains(&"gemma-4-e2b-audio"));
        assert!(!ids.contains(&"dual-pass-mixed-script"));
        assert!(ids.contains(&"large-v3-q5_0"));
        assert!(ids.contains(&"bengaliai-whisper-medium"));
        assert!(ids.contains(&"bengaliai-whisper-medium-f16"));
        assert!(ids.contains(&"distil-large-v3.5"));
        assert!(ids.contains(&"small-en-q5_1"));
        assert!(ids.contains(&"tinyasr-indic-bn"));
        assert!(ids.contains(&"tinyasr-bn"));
        assert!(ids.contains(&"tinyasr-en"));
        assert!(ids.contains(&"tinyasr-indic-f32"));

        for id in [
            "tinyasr-indic-bn",
            "tinyasr-bn",
            "tinyasr-en",
            "tinyasr-indic-f32",
        ] {
            let entry = entries.iter().find(|m| m.id == id).unwrap();
            assert!(!entry.recommended, "{id} must keep recommended: false");
            assert_eq!(entry.engine, ModelEngine::TinyAsr);
            assert!(entry.supports_timestamps);
            assert_eq!(estimated_vram_mb(id), 0);
        }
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
    fn gemma4_requires_all_artifacts_and_llama_runtime() {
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

    #[test]
    fn battery_fallback_respects_model_role_and_vram_estimates_match_catalog() {
        assert_eq!(estimated_vram_mb("small-en-q5_1"), 420);
        assert_eq!(estimated_vram_mb("large-v3-turbo-q5_0"), 950);
        assert_eq!(estimated_vram_mb("gemma-4-e2b-audio"), 3800);
        assert_eq!(estimated_vram_mb("unknown-model"), 1100);

        // Non-heavy models never trigger fallback
        let all_installed = vec![
            "small-en-q5_1".to_string(),
            "large-v3-turbo-q5_0".to_string(),
            "bengaliai-whisper-medium".to_string(),
        ];
        assert_eq!(
            lighter_battery_fallback("large-v3-turbo-q5_0", &all_installed),
            None
        );

        // CodeSwitch prefers turbo, then bengaliai-medium, NEVER small-en
        assert_eq!(
            lighter_battery_fallback("gemma-4-e2b-audio", &all_installed).as_deref(),
            Some("large-v3-turbo-q5_0")
        );
        assert_eq!(
            lighter_battery_fallback(
                "large-v3-q5_0",
                &[
                    "small-en-q5_1".to_string(),
                    "bengaliai-whisper-medium".to_string(),
                ]
            )
            .as_deref(),
            Some("bengaliai-whisper-medium")
        );
        assert_eq!(
            lighter_battery_fallback("large-v3-q5_0", &["small-en-q5_1".to_string()]),
            None
        );

        // BanglaOnly prefers bengaliai-medium, then turbo, NEVER small-en
        assert_eq!(
            lighter_battery_fallback("bengaliai-whisper-medium-f16", &all_installed).as_deref(),
            Some("bengaliai-whisper-medium")
        );
        assert_eq!(
            lighter_battery_fallback(
                "bengaliai-whisper-medium-f16",
                &[
                    "small-en-q5_1".to_string(),
                    "large-v3-turbo-q5_0".to_string(),
                ]
            )
            .as_deref(),
            Some("large-v3-turbo-q5_0")
        );
        assert_eq!(
            lighter_battery_fallback(
                "bengaliai-whisper-medium-f16",
                &["small-en-q5_1".to_string()]
            ),
            None
        );

        // EnglishOnly prefers small-en, then turbo
        assert_eq!(
            lighter_battery_fallback("distil-large-v3.5", &all_installed).as_deref(),
            Some("small-en-q5_1")
        );
        assert_eq!(
            lighter_battery_fallback("distil-large-v3.5", &["large-v3-turbo-q5_0".to_string()])
                .as_deref(),
            Some("large-v3-turbo-q5_0")
        );
    }

    #[test]
    fn validates_ggml_and_gguf_magic_headers_and_rejects_html_or_ctranslate2() {
        let dir = unique_temp_dir("magic");
        fs::create_dir_all(&dir).unwrap();

        let ggml_le = dir.join("whisper_le.bin");
        fs::write(&ggml_le, b"lmgg\x00\x01\x02\x03").unwrap();
        assert_eq!(validate_model_header(&ggml_le).unwrap(), ModelEngine::Whisper);

        let ggml_be = dir.join("whisper_be.bin");
        fs::write(&ggml_be, b"ggml\x00\x01\x02\x03").unwrap();
        assert_eq!(validate_model_header(&ggml_be).unwrap(), ModelEngine::Whisper);

        let gguf = dir.join("gemma.gguf");
        fs::write(&gguf, b"GGUF\x03\x00\x00\x00").unwrap();
        assert_eq!(validate_model_header(&gguf).unwrap(), ModelEngine::Gemma4Audio);

        let html = dir.join("404.bin");
        fs::write(&html, b"<!DOCTYPE html><html>404</html>").unwrap();
        let html_err = validate_model_header(&html).unwrap_err();
        assert!(html_err.contains("html"));

        let ctranslate2 = dir.join("ct2.bin");
        fs::write(&ctranslate2, b"\x06\x00\x00\x00CT2_MODEL").unwrap();
        let ct2_err = validate_model_header(&ctranslate2).unwrap_err();
        assert!(ct2_err.contains("ggml"));

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn normalizes_huggingface_blob_urls_and_parses_kotha_github_release_urls() {
        assert_eq!(
            normalize_model_download_url(
                "https://huggingface.co/ggerganov/whisper.cpp/blob/main/ggml-base.bin"
            )
            .unwrap(),
            "https://huggingface.co/ggerganov/whisper.cpp/resolve/main/ggml-base.bin"
        );
        assert!(normalize_model_download_url("http://huggingface.co/x/y.bin").is_err());
        assert!(normalize_model_download_url("https://example.com/a b.bin").is_err());

        assert_eq!(
            parse_kotha_github_release_download(
                "https://github.com/enjin037/kotha-rust/releases/download/v0.6.0/ggml-whisper-medium-bn-en-cs-q8_0.bin"
            ),
            Some((
                "v0.6.0".to_string(),
                "ggml-whisper-medium-bn-en-cs-q8_0.bin".to_string()
            ))
        );
        assert_eq!(
            parse_kotha_github_release_download("https://huggingface.co/other/model.bin"),
            None
        );
    }

    #[test]
    fn custom_local_import_stores_in_place_and_remove_never_deletes_user_file() {
        let dir = unique_temp_dir("custom_local");
        let external_dir = unique_temp_dir("external_user_model");
        fs::create_dir_all(&dir).unwrap();
        fs::create_dir_all(&external_dir).unwrap();

        let user_file = external_dir.join("my-bangla-whisper.bin");
        fs::write(&user_file, b"lmgg-valid-whisper-weights").unwrap();

        let record = import_custom_local_model(
            &dir,
            CustomLocalImportRequest {
                name: "My Bangla Whisper".to_string(),
                file_path: user_file.display().to_string(),
                mmproj_path: None,
                role: ModelRole::BanglaOnly,
                supports_timestamps: None,
            },
        )
        .expect("import should succeed");

        assert_eq!(record.id, "custom:my-bangla-whisper");
        assert_eq!(record.source, CustomModelSource::LocalPath);
        assert!(!record.supports_timestamps);

        // Listed in catalog and resolvable for dictation, blocked for meetings (no timestamps)
        let listed = list_models(&dir, GpuBackend::Vulkan);
        let entry = listed.iter().find(|m| m.id == record.id).expect("custom model listed");
        assert!(entry.is_custom);
        assert_eq!(entry.custom_source, Some(CustomModelSource::LocalPath));
        assert!(entry.installed);

        let resolved = resolve_dictation_model(&dir, &record.id, GpuBackend::Vulkan).unwrap();
        assert_eq!(resolved.path, user_file);
        assert!(resolve_meeting_model(&dir, &record.id).is_err());

        // Removing custom LocalPath model deletes ONLY registry entry — user's file stays intact!
        delete_model(&dir, &record.id).expect("remove should succeed");
        assert!(user_file.exists(), "user's original model file must never be deleted");
        assert!(load_custom_models(&dir).is_empty());

        let _ = fs::remove_dir_all(&dir);
        let _ = fs::remove_dir_all(&external_dir);
    }

    #[test]
    fn custom_url_download_delete_removes_both_registry_and_managed_file() {
        let dir = unique_temp_dir("custom_url_delete");
        let custom_dir = custom_models_dir(&dir);
        fs::create_dir_all(&custom_dir).unwrap();

        let managed_file = custom_dir.join("downloaded.bin");
        fs::write(&managed_file, b"lmgg-managed").unwrap();

        let record = CustomModelRecord {
            id: "custom:downloaded".to_string(),
            name: "downloaded".to_string(),
            role: ModelRole::CodeSwitch,
            engine: ModelEngine::Whisper,
            supports_timestamps: true,
            source: CustomModelSource::UrlDownload,
            file_path: managed_file.display().to_string(),
            mmproj_path: None,
            download_url: Some("https://huggingface.co/example/downloaded.bin".to_string()),
        };
        save_custom_models(&dir, &[record.clone()]).unwrap();

        assert!(resolve_meeting_model(&dir, &record.id).is_ok());

        delete_model(&dir, &record.id).unwrap();
        assert!(!managed_file.exists(), "managed custom file should be deleted");
        assert!(load_custom_models(&dir).is_empty());

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn tinyasr_magic_validators_accept_valid_headers_and_reject_bad_bytes() {
        for v in b'1'..=b'7' {
            let hdr = [b'T', b'Z', b'F', v, 0, 0, 0, 0];
            assert!(validate_tinyasr_tzf_bytes(&hdr).is_ok(), "TZF{v} should pass");
        }
        assert!(validate_tinyasr_tzf_bytes(b"TZF8\0\0\0\0").is_err());
        assert!(validate_tinyasr_tzf_bytes(b"<!DOCTYPE html>").is_err());

        assert!(validate_tinypar_bytes(b"TPAR4\0\0\0\x5e\x1b").is_ok());
        assert!(validate_tinypar_bytes(b"TPAR3\0\0\0").is_err());

        assert!(validate_tinylid_bytes(b"TLID\x01\0\0\0\x50\0").is_ok());
        assert!(validate_tinylid_bytes(b"TLID\x02\0\0\0").is_err());

        assert!(validate_silero_vad_onnx_bytes(b"\x08\x08\x12\x06silero\x1a\x02v5").is_ok());
        assert!(validate_silero_vad_onnx_bytes(b"<!DOCTYPE html>404").is_err());

        // Custom models stay strictly GGML/GGUF-only.
        assert!(validate_model_header_bytes(b"TZF7\0\0\0\0").is_err());
    }

    #[test]
    fn tinyasr_requires_shared_auxiliaries_and_ref_counts_delete() {
        let dir = unique_temp_dir("tinyasr_aux_refcount");
        let mdir = models_dir(&dir);
        fs::create_dir_all(&mdir).unwrap();

        let indic = mdir.join("tinyasr-gu-bn-pa-si-or-as.tzf");
        let bn = mdir.join("tinyasr-bn.tzf");
        let vad = mdir.join("silero_vad.onnx");
        let para = mdir.join("tinypar.tpar");

        // Primary .tzf without shared auxiliaries -> NOT installed
        fs::write(&indic, b"TZF7-indic").unwrap();
        assert!(resolve_dictation_model(&dir, "tinyasr-indic-bn", GpuBackend::Vulkan).is_err());

        // Add only VAD without tinypar -> still NOT installed
        fs::write(&vad, b"\x08\x08\x12\x06silero").unwrap();
        assert!(resolve_dictation_model(&dir, "tinyasr-indic-bn", GpuBackend::Vulkan).is_err());

        // Add tinypar -> installed and tinyasr_paths resolves all three
        fs::write(&para, b"TPAR4\0\0\0").unwrap();
        let resolved_indic =
            resolve_dictation_model(&dir, "tinyasr-indic-bn", GpuBackend::Vulkan).unwrap();
        let (p_asr, p_vad, p_para) = resolved_indic.tinyasr_paths().expect("tinyasr paths");
        assert_eq!(p_asr, indic.as_path());
        assert_eq!(p_vad, vad.as_path());
        assert_eq!(p_para, Some(para.as_path()));
        assert!(resolved_indic.inference.supports_live_streaming);
        assert!(resolve_meeting_model(&dir, "tinyasr-indic-bn").is_ok());

        // Install second TinyASR profile sharing the same auxiliaries
        fs::write(&bn, b"TZF7-bn").unwrap();
        assert!(resolve_dictation_model(&dir, "tinyasr-bn", GpuBackend::Vulkan).is_ok());

        // Deleting first profile removes only its .tzf and keeps shared auxiliaries
        delete_model(&dir, "tinyasr-indic-bn").unwrap();
        assert!(!indic.exists());
        assert!(vad.exists(), "shared silero_vad.onnx must stay while tinyasr-bn is installed");
        assert!(para.exists(), "shared tinypar.tpar must stay while tinyasr-bn is installed");
        assert!(resolve_dictation_model(&dir, "tinyasr-bn", GpuBackend::Vulkan).is_ok());

        // Deleting last TinyASR profile removes both .tzf and shared auxiliaries
        delete_model(&dir, "tinyasr-bn").unwrap();
        assert!(!bn.exists());
        assert!(!vad.exists(), "shared silero_vad.onnx must be removed after last TinyASR delete");
        assert!(!para.exists(), "shared tinypar.tpar must be removed after last TinyASR delete");

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn tinyasr_f32_disables_live_streaming_and_uses_role_safe_battery_fallbacks() {
        let dir = unique_temp_dir("tinyasr_f32");
        let mdir = models_dir(&dir);
        fs::create_dir_all(&mdir).unwrap();
        fs::write(mdir.join("tinyasr-gu-bn-pa-si-or-as-f32.tzf"), b"TZF7-f32").unwrap();
        fs::write(mdir.join("silero_vad.onnx"), b"\x08\x08\x12\x06silero").unwrap();
        fs::write(mdir.join("tinypar.tpar"), b"TPAR4\0\0\0").unwrap();

        let f32_model =
            resolve_dictation_model(&dir, "tinyasr-indic-f32", GpuBackend::Vulkan).unwrap();
        assert_eq!(f32_model.inference.engine, ModelEngine::TinyAsr);
        assert_eq!(f32_model.inference.role, ModelRole::CodeSwitch);
        assert_eq!(f32_model.inference.language, Some("bn"));
        assert!(!f32_model.inference.supports_live_streaming);
        assert!(f32_model.inference.supports_timestamps);
        assert!(resolve_meeting_model(&dir, "tinyasr-indic-f32").is_ok());

        let installed = vec![
            "tinyasr-en".to_string(),
            "tinyasr-bn".to_string(),
            "tinyasr-indic-bn".to_string(),
            "small-en-q5_1".to_string(),
            "large-v3-turbo-q5_0".to_string(),
            "bengaliai-whisper-medium".to_string(),
        ];

        assert_eq!(
            lighter_battery_fallback("distil-large-v3.5", &installed).as_deref(),
            Some("tinyasr-en")
        );
        assert_eq!(
            lighter_battery_fallback("bengaliai-whisper-medium-f16", &installed).as_deref(),
            Some("tinyasr-indic-bn")
        );
        assert_eq!(
            lighter_battery_fallback(
                "bengaliai-whisper-medium-f16",
                &["tinyasr-bn".to_string(), "bengaliai-whisper-medium".to_string()]
            )
            .as_deref(),
            Some("tinyasr-bn")
        );
        assert_eq!(
            lighter_battery_fallback("tinyasr-indic-f32", &installed).as_deref(),
            Some("large-v3-turbo-q5_0")
        );
        assert_eq!(
            lighter_battery_fallback(
                "tinyasr-indic-f32",
                &[
                    "tinyasr-indic-bn".to_string(),
                    "whisper-medium-bn-en-cs-q8_0".to_string(),
                ]
            )
            .as_deref(),
            Some("tinyasr-indic-bn")
        );

        let _ = fs::remove_dir_all(&dir);
    }
}
