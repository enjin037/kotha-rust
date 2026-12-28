use crate::dictation_policy::{build_style_instruction, CursorAppCategory};
use crate::settings::OutputStyle;
use base64::engine::general_purpose::STANDARD as BASE64;
use base64::Engine;
use serde_json::{json, Value};
use std::sync::OnceLock;
use std::time::Duration;

pub const DEFAULT_UNARY_MODEL: &str = "gemini-transcribe-1";
pub const DEFAULT_FORMAT_MODEL: &str = "gemini-helium";
const INTERACTIONS_URL: &str = "https://generativelanguage.googleapis.com/v1beta/interactions";
const UNARY_TIMEOUT_SECS: u64 = 20;
const FORMAT_TIMEOUT_SECS: u64 = 6;

/// Shared pooled HTTP/2 client so repeated dictations reuse warm TLS connections
/// instead of paying a fresh DNS + TCP + TLS handshake on every utterance.
fn shared_http_client() -> &'static reqwest::Client {
    static CLIENT: OnceLock<reqwest::Client> = OnceLock::new();
    CLIENT.get_or_init(|| {
        reqwest::Client::builder()
            .pool_idle_timeout(Duration::from_secs(90))
            .tcp_keepalive(Duration::from_secs(30))
            .build()
            .expect("failed to build shared reqwest client")
    })
}

/// Build the `POST /v1beta/interactions` JSON payload for `gemini-transcribe-1`.
pub fn build_unary_request_body(
    model: &str,
    wav_bytes: &[u8],
    custom_vocabulary: &[String],
    output_style: OutputStyle,
) -> Value {
    let mut transcription_config = json!({
        "mode": "smart"
    });
    if output_style == OutputStyle::CleanBangla {
        transcription_config["language_codes"] = json!(["bn-BD"]);
    }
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

/// Build the optional `POST /v1beta/interactions` payload for fast `gemini-helium`
/// post-formatting when Output Style (`clean bangla` / `romanized`) or Cursor Mode
/// tone adaptation is active. Returns `None` when no formatting pass is needed.
pub fn build_format_request_body(
    raw_text: &str,
    output_style: OutputStyle,
    cursor_category: CursorAppCategory,
) -> Option<Value> {
    let trimmed = raw_text.trim();
    if trimmed.is_empty() {
        return None;
    }
    let instruction = build_style_instruction(output_style, cursor_category)?;
    Some(json!({
        "model": DEFAULT_FORMAT_MODEL,
        "system_instruction": instruction,
        "input": trimmed,
        "generation_config": {
            "thinking_level": "low"
        },
        "store": false
    }))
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
    output_style: OutputStyle,
) -> Result<String, String> {
    let client = shared_http_client();

    let payload = build_unary_request_body(
        DEFAULT_UNARY_MODEL,
        wav_bytes,
        custom_vocabulary,
        output_style,
    );

    let response = client
        .post(INTERACTIONS_URL)
        .timeout(Duration::from_secs(UNARY_TIMEOUT_SECS))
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

/// Apply fast, bounded-timeout (6s) `gemini-helium` (`thinking_level: low`) Output Style /
/// Cursor Mode formatting on a cloud transcript, falling back cleanly to `raw_text` on any error.
pub async fn format_transcript_with_gemini(
    api_key: &str,
    raw_text: &str,
    output_style: OutputStyle,
    cursor_category: CursorAppCategory,
) -> String {
    let Some(payload) = build_format_request_body(raw_text, output_style, cursor_category) else {
        return raw_text.to_string();
    };

    let client = shared_http_client();

    let response = match client
        .post(INTERACTIONS_URL)
        .timeout(Duration::from_secs(FORMAT_TIMEOUT_SECS))
        .header("x-goog-api-key", api_key)
        .json(&payload)
        .send()
        .await
    {
        Ok(resp) if resp.status().is_success() => resp,
        Ok(resp) => {
            eprintln!(
                "[Kotha Format] gemini-helium returned HTTP {}; keeping raw transcript.",
                resp.status()
            );
            return raw_text.to_string();
        }
        Err(err) => {
            eprintln!("[Kotha Format] gemini-helium request failed ({err}); keeping raw transcript.");
            return raw_text.to_string();
        }
    };

    let Ok(body_text) = response.text().await else {
        return raw_text.to_string();
    };
    let Ok(json_body) = serde_json::from_str::<Value>(&body_text) else {
        return raw_text.to_string();
    };

    let formatted = extract_interaction_text(&json_body);
    let cleaned = formatted.trim().trim_matches('"').trim();
    if cleaned.is_empty() {
        raw_text.to_string()
    } else {
        cleaned.to_string()
    }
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
            OutputStyle::MixedScript,
        );
        assert_eq!(body["model"], "gemini-transcribe-1");
        assert_eq!(body["store"], false);
        assert_eq!(body["input"][0]["mime_type"], "audio/wav");
        assert_eq!(body["generation_config"]["transcription_config"]["mode"], "smart");
        assert_eq!(
            body["generation_config"]["transcription_config"]["custom_vocabulary"],
            json!(["কথা"])
        );
        assert!(body["generation_config"]["transcription_config"]
            .get("language_codes")
            .is_none());
    }

    #[test]
    fn unary_payload_sets_bn_bd_language_code_only_for_clean_bangla() {
        let clean_bn = build_unary_request_body(
            DEFAULT_UNARY_MODEL,
            b"RIFF",
            &[],
            OutputStyle::CleanBangla,
        );
        assert_eq!(
            clean_bn["generation_config"]["transcription_config"]["language_codes"],
            json!(["bn-BD"])
        );

        let romanized = build_unary_request_body(
            DEFAULT_UNARY_MODEL,
            b"RIFF",
            &[],
            OutputStyle::Romanized,
        );
        assert!(romanized["generation_config"]["transcription_config"]
            .get("language_codes")
            .is_none());
    }

    #[test]
    fn builds_format_request_body_only_when_style_or_cursor_mode_requires_it() {
        assert!(build_format_request_body(
            "আজকের deploy ভালো ছিল।",
            OutputStyle::MixedScript,
            CursorAppCategory::General
        )
        .is_none());

        assert!(build_format_request_body(
            "   ",
            OutputStyle::Romanized,
            CursorAppCategory::Chat
        )
        .is_none());

        let req = build_format_request_body(
            "আমি আজকে deploy করেছি।",
            OutputStyle::Romanized,
            CursorAppCategory::Chat,
        )
        .expect("romanized + chat should build format payload");
        assert_eq!(req["model"], "gemini-helium");
        assert_eq!(req["store"], false);
        assert_eq!(req["input"], "আমি আজকে deploy করেছি।");
        let sys = req["system_instruction"].as_str().unwrap();
        assert!(sys.contains("romanized"));
        assert!(sys.contains("chat"));
        assert_eq!(req["generation_config"]["thinking_level"], "low");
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
