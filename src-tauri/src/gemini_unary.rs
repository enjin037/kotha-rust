use crate::dictation_policy::CursorAppCategory;
use crate::gemini_gateway::GeminiGateway;
use crate::settings::OutputStyle;

pub use crate::gemini_gateway::DEFAULT_UNARY_MODEL;

/// Transcribe an in-memory WAV buffer using `gemini-transcribe-1` (`v1beta`, 20s timeout, `store: false`).
pub async fn transcribe_wav_unary(
    api_key: &str,
    wav_bytes: &[u8],
    custom_vocabulary: &[String],
    output_style: OutputStyle,
) -> Result<String, String> {
    GeminiGateway::shared()
        .transcribe_wav_unary(api_key, wav_bytes, custom_vocabulary, output_style)
        .await
}

/// Apply fast, bounded-timeout (6s) `gemini-helium` (`thinking_level: low`) Output Style /
/// Cursor Mode formatting on a cloud transcript, falling back cleanly to `raw_text` on any error.
pub async fn format_transcript_with_gemini(
    api_key: &str,
    raw_text: &str,
    output_style: OutputStyle,
    cursor_category: CursorAppCategory,
) -> String {
    GeminiGateway::shared()
        .format_transcript(api_key, raw_text, output_style, cursor_category)
        .await
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::gemini_gateway::{
        build_format_request_body, build_unary_request_body, extract_interaction_text,
    };
    use serde_json::json;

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
