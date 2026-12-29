use base64::engine::general_purpose::STANDARD as BASE64;
use base64::Engine;
use futures_util::{SinkExt, StreamExt};
use serde_json::{json, Value};
use std::time::{Duration, Instant};
use tokio::sync::mpsc::UnboundedReceiver;
use tokio_tungstenite::tungstenite::client::IntoClientRequest;
use tokio_tungstenite::tungstenite::http::HeaderValue;
use tokio_tungstenite::tungstenite::Message;

pub const DEFAULT_LIVE_MODEL: &str = "gemini-transcribe-live-1";
const BIDI_WS_URL: &str =
    "wss://generativelanguage.googleapis.com/ws/google.ai.generativelanguage.v1beta.GenerativeService.BidiGenerateContent";
const WS_CONNECT_TIMEOUT: Duration = Duration::from_millis(2_500);
const WS_SETUP_TIMEOUT: Duration = Duration::from_millis(2_500);
/// Maximum total time to wait after `audioStreamEnd: true` before returning the best transcript.
const POST_STOP_MAX_WAIT: Duration = Duration::from_millis(2_400);
/// Quiet settle window once finalized `inputTranscription` arrives after `audioStreamEnd: true`
/// (prevents burning the full timeout if `turnComplete` is not emitted immediately).
const POST_FINAL_SETTLE_WAIT: Duration = Duration::from_millis(180);

/// Build the initial BidiGenerateContentSetup JSON message for `gemini-transcribe-live-1`.
pub fn build_setup_message(model: &str, custom_vocabulary: &[String]) -> Value {
    let model_resource = if model.starts_with("models/") {
        model.to_string()
    } else {
        format!("models/{model}")
    };

    let mut transcription = json!({
        "mode": "SMART"
    });
    if !custom_vocabulary.is_empty() {
        let capped: Vec<&String> = custom_vocabulary.iter().take(1000).collect();
        transcription["customVocabulary"] = json!(capped);
    }

    json!({
        "setup": {
            "model": model_resource,
            "generationConfig": {
                "responseModalities": ["TEXT"]
            },
            "inputAudioTranscription": transcription
        }
    })
}

/// Build a `realtimeInput` audio chunk message for 16 kHz PCM16LE bytes.
pub fn build_audio_chunk_message(pcm16_bytes: &[u8], sample_rate: u32) -> Value {
    json!({
        "realtimeInput": {
            "audio": {
                "mimeType": format!("audio/pcm;rate={sample_rate}"),
                "data": BASE64.encode(pcm16_bytes)
            }
        }
    })
}

/// Build the `realtimeInput.audioStreamEnd` flush message.
pub fn build_audio_stream_end_message() -> Value {
    json!({
        "realtimeInput": {
            "audioStreamEnd": true
        }
    })
}

#[derive(Debug, Default, PartialEq, Eq)]
pub struct ParsedServerMessage {
    pub setup_complete: bool,
    pub go_away: bool,
    pub interim_text: Option<String>,
    pub final_text: Option<String>,
    pub turn_done: bool,
}

/// Parse a server JSON message from `BidiGenerateContent`.
pub fn parse_server_message(raw: &str) -> Result<ParsedServerMessage, String> {
    let val: Value = serde_json::from_str(raw)
        .map_err(|err| format!("Failed to parse Live WS message JSON: {err}"))?;

    let mut parsed = ParsedServerMessage::default();

    if val.get("setupComplete").is_some() {
        parsed.setup_complete = true;
    }
    if val.get("goAway").is_some() {
        parsed.go_away = true;
    }

    if let Some(sc) = val.get("serverContent") {
        if let Some(text) = sc
            .get("interimInputTranscription")
            .and_then(|v| v.get("text"))
            .and_then(|v| v.as_str())
        {
            if !text.trim().is_empty() {
                parsed.interim_text = Some(text.to_string());
            }
        }
        if let Some(text) = sc
            .get("inputTranscription")
            .and_then(|v| v.get("text"))
            .and_then(|v| v.as_str())
        {
            if !text.trim().is_empty() {
                parsed.final_text = Some(text.to_string());
            }
        }
        let gen_done = sc
            .get("generationComplete")
            .and_then(|v| v.as_bool())
            .unwrap_or(false);
        let turn_complete = sc
            .get("turnComplete")
            .and_then(|v| v.as_bool())
            .unwrap_or(false);
        parsed.turn_done = gen_done || turn_complete;
    }

    Ok(parsed)
}

/// Run a full `gemini-transcribe-live-1` WebSocket streaming session.
///
/// Consumes 16 kHz PCM16 chunks from `pcm_rx` until `pcm_rx` is closed (which triggers
/// `audioStreamEnd: true`), forwards interim text to `on_interim`, and returns the
/// finalized `SMART` transcript.
pub async fn run_live_session<F>(
    api_key: String,
    custom_vocabulary: Vec<String>,
    mut pcm_rx: UnboundedReceiver<Vec<u8>>,
    on_interim: F,
) -> Result<String, String>
where
    F: Fn(String) + Send + Sync + 'static,
{
    let mut request = BIDI_WS_URL
        .into_client_request()
        .map_err(|err| format!("Failed to build Live WS request: {err}"))?;
    let key_header = HeaderValue::from_str(&api_key)
        .map_err(|err| format!("Invalid API key header characters: {err}"))?;
    request.headers_mut().insert("x-goog-api-key", key_header);

    let (ws_stream, _) = tokio::time::timeout(
        WS_CONNECT_TIMEOUT,
        tokio_tungstenite::connect_async(request),
    )
    .await
    .map_err(|_| "Timed out connecting to Gemini Live WebSocket.".to_string())?
    .map_err(|err| format!("Gemini Live WebSocket connection failed: {err}"))?;

    let (mut sink, mut stream) = ws_stream.split();

    // 1. Send initial setup message
    let setup_msg = build_setup_message(DEFAULT_LIVE_MODEL, &custom_vocabulary);
    sink.send(Message::Text(setup_msg.to_string().into()))
        .await
        .map_err(|err| format!("Failed to send Live WS setup: {err}"))?;

    // 2. Wait for setupComplete before sending audio
    tokio::time::timeout(WS_SETUP_TIMEOUT, async {
        while let Some(frame) = stream.next().await {
            let msg = frame.map_err(|err| format!("Live WS error during setup: {err}"))?;
            let text = match msg {
                Message::Text(t) => t.to_string(),
                Message::Binary(b) => String::from_utf8_lossy(&b).to_string(),
                Message::Close(c) => {
                    return Err(format!("Live WS closed during setup: {c:?}"));
                }
                _ => continue,
            };
            let parsed = parse_server_message(&text)?;
            if parsed.setup_complete {
                return Ok(());
            }
        }
        Err("Live WS closed before setupComplete.".to_string())
    })
    .await
    .map_err(|_| "Timed out waiting for Gemini Live setupComplete.".to_string())??;

    // 3. Concurrently stream PCM chunks and receive live transcriptions
    let mut transcript = String::new();
    let mut latest_interim = String::new();
    let mut stream_ended_at: Option<Instant> = None;
    let mut post_stop_final_received = false;

    loop {
        if let Some(ended_at) = stream_ended_at {
            let remaining_cap = POST_STOP_MAX_WAIT.saturating_sub(ended_at.elapsed());
            if remaining_cap.is_zero() {
                break;
            }
            let frame_wait = if post_stop_final_received {
                remaining_cap.min(POST_FINAL_SETTLE_WAIT)
            } else {
                remaining_cap
            };

            match tokio::time::timeout(frame_wait, stream.next()).await {
                Ok(Some(Ok(msg))) => {
                    let text = match msg {
                        Message::Text(t) => t.to_string(),
                        Message::Binary(b) => String::from_utf8_lossy(&b).to_string(),
                        Message::Close(_) => break,
                        _ => continue,
                    };
                    if let Ok(parsed) = parse_server_message(&text) {
                        if let Some(interim) = parsed.interim_text {
                            latest_interim = interim.clone();
                            on_interim(interim);
                        }
                        if let Some(final_t) = parsed.final_text {
                            transcript = final_t.clone();
                            post_stop_final_received = true;
                            on_interim(final_t);
                        }
                        if parsed.turn_done || parsed.go_away {
                            break;
                        }
                    }
                }
                Ok(Some(Err(err))) => {
                    if !transcript.trim().is_empty() || !latest_interim.trim().is_empty() {
                        break;
                    }
                    return Err(format!("Live WS receive error after stop: {err}"));
                }
                Ok(None) | Err(_) => break,
            }
        } else {
            tokio::select! {
                maybe_chunk = pcm_rx.recv() => {
                    match maybe_chunk {
                        Some(chunk) if !chunk.is_empty() => {
                            let msg = build_audio_chunk_message(&chunk, 16_000);
                            sink.send(Message::Text(msg.to_string().into()))
                                .await
                                .map_err(|err| format!("Failed sending PCM chunk: {err}"))?;
                        }
                        Some(_) => {}
                        None => {
                            let end_msg = build_audio_stream_end_message();
                            sink.send(Message::Text(end_msg.to_string().into()))
                                .await
                                .map_err(|err| format!("Failed sending audioStreamEnd: {err}"))?;
                            stream_ended_at = Some(Instant::now());
                        }
                    }
                }
                maybe_frame = stream.next() => {
                    match maybe_frame {
                        Some(Ok(msg)) => {
                            let text = match msg {
                                Message::Text(t) => t.to_string(),
                                Message::Binary(b) => String::from_utf8_lossy(&b).to_string(),
                                Message::Close(c) => {
                                    return Err(format!("Live WS closed mid-stream: {c:?}"));
                                }
                                _ => continue,
                            };
                            if let Ok(parsed) = parse_server_message(&text) {
                                if parsed.go_away {
                                    return Err("Live WS closed early (goAway).".to_string());
                                }
                                if let Some(interim) = parsed.interim_text {
                                    latest_interim = interim.clone();
                                    on_interim(interim);
                                }
                                if let Some(final_t) = parsed.final_text {
                                    // SMART mode returns the complete updated transcript; replace, do not append.
                                    transcript = final_t.clone();
                                    on_interim(final_t);
                                }
                            }
                        }
                        Some(Err(err)) => {
                            return Err(format!("Live WS error: {err}"));
                        }
                        None => {
                            return Err("Live WS closed unexpectedly while recording.".to_string());
                        }
                    }
                }
            }
        }
    }

    let _ = sink.close().await;
    let resolved = if !transcript.trim().is_empty() {
        transcript
    } else {
        latest_interim
    };
    Ok(resolved.trim().to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn builds_setup_message_with_smart_mode_and_vocabulary() {
        let msg = build_setup_message(
            "gemini-transcribe-live-1",
            &["কথা".to_string(), "Tauri".to_string()],
        );
        assert_eq!(msg["setup"]["model"], "models/gemini-transcribe-live-1");
        assert_eq!(msg["setup"]["generationConfig"]["responseModalities"][0], "TEXT");
        assert_eq!(msg["setup"]["inputAudioTranscription"]["mode"], "SMART");
        assert_eq!(
            msg["setup"]["inputAudioTranscription"]["customVocabulary"],
            json!(["কথা", "Tauri"])
        );
    }

    #[test]
    fn parses_interim_and_final_smart_transcription_messages() {
        let raw = r#"{
            "serverContent": {
                "interimInputTranscription": { "text": "আমি test" },
                "inputTranscription": { "text": "আমি test করছি।" },
                "turnComplete": true
            }
        }"#;
        let parsed = parse_server_message(raw).expect("valid json");
        assert_eq!(parsed.interim_text.as_deref(), Some("আমি test"));
        assert_eq!(parsed.final_text.as_deref(), Some("আমি test করছি।"));
        assert!(parsed.turn_done);
        assert!(!parsed.go_away);
    }
}
