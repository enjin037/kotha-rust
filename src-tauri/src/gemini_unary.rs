use base64::engine::general_purpose::STANDARD as BASE64;
use base64::Engine;
use serde_json::{json, Value};
use std::time::Duration;

pub const DEFAULT_UNARY_MODEL: &str = "gemini-transcribe-1";
const INTERACTIONS_URL: &str = "https://generativelanguage.googleapis.com/v1beta/interactions";
const UNARY_TIMEOUT_SECS: u64 = 20;

/// Build the `POST /v1beta/interactions` JSON payload for `gemini-transcribe-1`.
pub fn build_unary_request_body(
    model: &str,
    wav_bytes: &[u8],
    custom_vocabulary: &[String],
) -> Value {
    let mut transcription_config = json!({
        "mode": "smart"
    });
    if !custom_vocabulary.is_empty() {
        let capped: Vec<&String> = custom_vocabulary.iter().take(1000).collect();
        transcription_config["custom_vocabulary"] = json!(capped);
    }

    json!({
        "model": model,
        "input": [
            {
                "type": "audio",
                "data": BASE64.encode(wav_bytes),
                "mime_type": "audio/wav"
            }
        ],
        "generation_config": {
            "transcription_config": transcription_config
        },
        "store": false
    })
}

/// Extract the transcribed text from a `v1beta` Interactions response.
/// Supports both the modern `steps` schema and legacy `outputs` schema.
pub fn extract_interaction_text(body: &Value) -> String {
    let mut parts: Vec<&str> = Vec::new();

    if let Some(steps) = body.get("steps").and_then(|v| v.as_array()) {
        for step in steps {
            let step_type = step.get("type").and_then(|v| v.as_str()).unwrap_or("");
            if step_type == "user_input" || step_type == "thought" {
                continue;
            }
            if let Some(content) = step.get("content").and_then(|v| v.as_array()) {
                for item in content {
                    if item.get("type").and_then(|v| v.as_str()) == Some("text") {
                        if let Some(text) = item.get("text").and_then(|v| v.as_str()) {
                            let trimmed = text.trim();
                            if !trimmed.is_empty() {
                                parts.push(trimmed);
                            }
                        }
                    }
                }
            }
        }
    }

    if parts.is_empty() {
        if let Some(outputs) = body.get("outputs").and_then(|v| v.as_array()) {
            for item in outputs {
                if let Some(text) = item.get("text").and_then(|v| v.as_str()) {
                    let trimmed = text.trim();
                    if !trimmed.is_empty() {
                        parts.push(trimmed);
                    }
                }
            }
        }
    }

    if parts.is_empty() {
        if let Some(text) = body.get("output_text").and_then(|v| v.as_str()) {
            return text.trim().to_string();
        }
    }

    parts.join(" ").trim().to_string()
}

/// Transcribe an in-memory WAV buffer using `gemini-transcribe-1` (`v1beta`, 20s timeout, `store: false`).
pub async fn transcribe_wav_unary(
    api_key: &str,
    wav_bytes: &[u8],
    custom_vocabulary: &[String],
) -> Result<String, String> {
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(UNARY_TIMEOUT_SECS))
        .build()
        .map_err(|err| format!("Failed to construct HTTP client: {err}"))?;

    let payload = build_unary_request_body(DEFAULT_UNARY_MODEL, wav_bytes, custom_vocabulary);

    let response = client
        .post(INTERACTIONS_URL)
        .header("x-goog-api-key", api_key)
        .json(&payload)
        .send()
        .await
        .map_err(|err| format!("Gemini unary request failed: {err}"))?;

    let status = response.status();
    let body_text = response
        .text()
        .await
        .map_err(|err| format!("Failed to read Gemini unary response: {err}"))?;

    if !status.is_success() {
        return Err(format!("Gemini unary HTTP {status}: {body_text}"));
    }

    let json_body: Value = serde_json::from_str(&body_text)
        .map_err(|err| format!("Failed to parse Gemini unary JSON: {err}"))?;

    Ok(extract_interaction_text(&json_body))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn builds_unary_payload_with_store_false_and_smart_mode() {
        let body = build_unary_request_body(
            DEFAULT_UNARY_MODEL,
            b"RIFFtest",
            &["কথা".to_string()],
        );
        assert_eq!(body["model"], "gemini-transcribe-1");
        assert_eq!(body["store"], false);
        assert_eq!(body["input"][0]["mime_type"], "audio/wav");
        assert_eq!(body["generation_config"]["transcription_config"]["mode"], "smart");
        assert_eq!(
            body["generation_config"]["transcription_config"]["custom_vocabulary"],
            json!(["কথা"])
        );
    }

    #[test]
    fn extracts_text_from_modern_steps_and_legacy_outputs() {
        let modern = json!({
            "steps": [
                {
                    "type": "model_output",
                    "content": [
                        { "type": "text", "text": "আজকের meeting ভালো ছিল।" }
                    ]
                }
            ]
        });
        assert_eq!(extract_interaction_text(&modern), "আজকের meeting ভালো ছিল।");

        let legacy = json!({
            "outputs": [
                { "type": "text", "text": "Hello বাংলা" }
            ]
        });
        assert_eq!(extract_interaction_text(&legacy), "Hello বাংলা");
    }
}
