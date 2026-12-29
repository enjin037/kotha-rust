use crate::dictation_policy::{build_style_instruction, CursorAppCategory};
use crate::meeting_moments::{
    build_moments_request_body, extract_moments_heuristic, parse_moments_json, MeetingMomentsResult,
};
use crate::meetings::split_markdown_chunks;
use crate::settings::OutputStyle;
use base64::engine::general_purpose::STANDARD as BASE64;
use base64::Engine;
use serde_json::{json, Value};
use std::future::Future;
use std::pin::Pin;
use std::sync::{Arc, OnceLock};
use std::time::{Duration, Instant};

pub const DEFAULT_UNARY_MODEL: &str = "gemini-transcribe-1";
pub const DEFAULT_FORMAT_MODEL: &str = "gemini-helium";
pub const INTERACTIONS_URL: &str = "https://generativelanguage.googleapis.com/v1beta/interactions";
pub const FILES_UPLOAD_URL: &str =
    "https://generativelanguage.googleapis.com/upload/v1beta/files?uploadType=media";
pub const FILES_BASE_URL: &str = "https://generativelanguage.googleapis.com/v1beta";

const UNARY_TIMEOUT: Duration = Duration::from_secs(20);
const FORMAT_TIMEOUT: Duration = Duration::from_secs(6);
const MOMENTS_TIMEOUT: Duration = Duration::from_secs(30);
const POLISH_TIMEOUT: Duration = Duration::from_secs(60);
const MEETING_HTTP_TIMEOUT: Duration = Duration::from_secs(300);
const DELETE_FILE_TIMEOUT: Duration = Duration::from_secs(30);
const MAX_CONSECUTIVE_POLL_ERRORS: u32 = 5;

const POLISH_PROMPT: &str = "\
You are cleaning up an automated Bengali + English meeting transcript. \
Fix Bengali and mixed-script speech recognition errors into natural Mixed-Script Output \
(Bengali words in বাংলা script, English/technical terms in English). \
STRICT RULES: Keep every timestamp (e.g. **[00:12:34] SPEAKER_00:**) and speaker label verbatim. \
Do NOT summarize, omit, or merge speaker turns. Return ONLY the cleaned Markdown lines.";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HttpMethod {
    Get,
    Post,
    Delete,
}

#[derive(Debug, Clone)]
pub enum HttpBody {
    Empty,
    Json(Value),
    Bytes { content_type: String, data: Vec<u8> },
}

#[derive(Debug, Clone)]
pub struct HttpRequest {
    pub method: HttpMethod,
    pub url: String,
    pub headers: Vec<(String, String)>,
    pub body: HttpBody,
    pub timeout: Duration,
}

#[derive(Debug, Clone)]
pub struct HttpResponse {
    pub status: u16,
    pub body: String,
}

impl HttpResponse {
    pub fn is_success(&self) -> bool {
        (200..300).contains(&self.status)
    }

    pub fn is_server_error(&self) -> bool {
        (500..600).contains(&self.status)
    }
}

pub type TransportFuture<'a> =
    Pin<Box<dyn Future<Output = Result<HttpResponse, String>> + Send + 'a>>;

pub trait GeminiHttpTransport: Send + Sync {
    fn send<'a>(&'a self, request: HttpRequest) -> TransportFuture<'a>;
}

/// Production HTTP/2 pooled `reqwest::Client` transport shared across all Gemini calls
/// so repeated dictations and meeting requests reuse warm TLS connections.
pub struct ReqwestTransport {
    client: reqwest::Client,
}

impl ReqwestTransport {
    pub fn new() -> Self {
        let client = reqwest::Client::builder()
            .pool_idle_timeout(Duration::from_secs(90))
            .tcp_keepalive(Duration::from_secs(30))
            .build()
            .expect("failed to build shared Gemini reqwest client");
        Self { client }
    }
}

impl Default for ReqwestTransport {
    fn default() -> Self {
        Self::new()
    }
}

impl GeminiHttpTransport for ReqwestTransport {
    fn send<'a>(&'a self, request: HttpRequest) -> TransportFuture<'a> {
        Box::pin(async move {
            let mut builder = match request.method {
                HttpMethod::Get => self.client.get(&request.url),
                HttpMethod::Post => self.client.post(&request.url),
                HttpMethod::Delete => self.client.delete(&request.url),
            }
            .timeout(request.timeout);

            for (name, value) in &request.headers {
                builder = builder.header(name, value);
            }

            builder = match request.body {
                HttpBody::Empty => builder,
                HttpBody::Json(val) => builder.json(&val),
                HttpBody::Bytes { content_type, data } => {
                    builder.header("Content-Type", content_type).body(data)
                }
            };

            let response = builder
                .send()
                .await
                .map_err(|err| format!("Gemini HTTP request failed: {err}"))?;
            let status = response.status().as_u16();
            let body = response
                .text()
                .await
                .map_err(|err| format!("Failed to read Gemini HTTP response body: {err}"))?;
            Ok(HttpResponse { status, body })
        })
    }
}

/// Strip an outer fenced Markdown/JSON code block (e.g. ```` ```json ... ``` ````) if present.
pub fn strip_code_fence(raw: &str) -> &str {
    let trimmed = raw.trim();
    if let Some(rest) = trimmed.strip_prefix("```") {
        if let Some(newline_idx) = rest.find('\n') {
            let body = &rest[newline_idx + 1..];
            if let Some(stripped) = body.strip_suffix("```") {
                return stripped.trim();
            }
        }
    }
    trimmed
}

/// Extract the transcribed or generated text from a `v1beta` Interactions response.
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

#[derive(Clone)]
pub struct GeminiGateway {
    transport: Arc<dyn GeminiHttpTransport>,
    poll_interval: Duration,
    poll_retry_delay: Duration,
    max_poll_wait: Duration,
}

impl GeminiGateway {
    pub fn shared() -> &'static Self {
        static SHARED: OnceLock<GeminiGateway> = OnceLock::new();
        SHARED.get_or_init(|| {
            Self::with_transport(
                Arc::new(ReqwestTransport::new()),
                Duration::from_secs(5),
                Duration::from_secs(5),
                Duration::from_secs(3600),
            )
        })
    }

    pub fn with_transport(
        transport: Arc<dyn GeminiHttpTransport>,
        poll_interval: Duration,
        poll_retry_delay: Duration,
        max_poll_wait: Duration,
    ) -> Self {
        Self {
            transport,
            poll_interval,
            poll_retry_delay,
            max_poll_wait,
        }
    }

    async fn post_interaction(
        &self,
        api_key: &str,
        mut payload: Value,
        timeout: Duration,
        error_prefix: &str,
    ) -> Result<Value, String> {
        // Default `store: false` centrally across all Interactions calls unless a background job
        // explicitly opted into `store: true`.
        if let Some(obj) = payload.as_object_mut() {
            obj.entry("store").or_insert(Value::Bool(false));
        }

        let resp = self
            .transport
            .send(HttpRequest {
                method: HttpMethod::Post,
                url: INTERACTIONS_URL.to_string(),
                headers: vec![("x-goog-api-key".to_string(), api_key.to_string())],
                body: HttpBody::Json(payload),
                timeout,
            })
            .await
            .map_err(|err| format!("{error_prefix} request failed: {err}"))?;

        if !resp.is_success() {
            return Err(format!("{error_prefix} HTTP {}: {}", resp.status, resp.body));
        }

        serde_json::from_str::<Value>(&resp.body)
            .map_err(|err| format!("Failed to parse {error_prefix} JSON: {err}"))
    }

    /// Transcribe an in-memory WAV buffer using `gemini-transcribe-1` (`v1beta`, 20s timeout, `store: false`).
    pub async fn transcribe_wav_unary(
        &self,
        api_key: &str,
        wav_bytes: &[u8],
        custom_vocabulary: &[String],
        output_style: OutputStyle,
    ) -> Result<String, String> {
        let payload = build_unary_request_body(
            DEFAULT_UNARY_MODEL,
            wav_bytes,
            custom_vocabulary,
            output_style,
        );
        let json_body = self
            .post_interaction(api_key, payload, UNARY_TIMEOUT, "Gemini unary")
            .await?;
        Ok(extract_interaction_text(&json_body))
    }

    /// Apply fast, bounded-timeout (6s) `gemini-helium` (`thinking_level: low`) Output Style /
    /// Cursor Mode formatting on a cloud transcript, falling back cleanly to `raw_text` on any error.
    pub async fn format_transcript(
        &self,
        api_key: &str,
        raw_text: &str,
        output_style: OutputStyle,
        cursor_category: CursorAppCategory,
    ) -> String {
        let Some(payload) = build_format_request_body(raw_text, output_style, cursor_category)
        else {
            return raw_text.to_string();
        };

        let json_body = match self
            .post_interaction(api_key, payload, FORMAT_TIMEOUT, "gemini-helium format")
            .await
        {
            Ok(val) => val,
            Err(err) => {
                eprintln!("[Kotha Format] {err}; keeping raw transcript.");
                return raw_text.to_string();
            }
        };

        let formatted = extract_interaction_text(&json_body);
        let cleaned = formatted.trim().trim_matches('"').trim();
        if cleaned.is_empty() {
            raw_text.to_string()
        } else {
            cleaned.to_string()
        }
    }

    async fn delete_uploaded_file_best_effort(&self, api_key: &str, file_name: &str) {
        let url = format!("{FILES_BASE_URL}/{file_name}");
        match self
            .transport
            .send(HttpRequest {
                method: HttpMethod::Delete,
                url,
                headers: vec![("x-goog-api-key".to_string(), api_key.to_string())],
                body: HttpBody::Empty,
                timeout: DELETE_FILE_TIMEOUT,
            })
            .await
        {
            Ok(resp) if resp.is_success() => {
                eprintln!("[Kotha Cloud Meeting] Deleted uploaded file {file_name}.");
            }
            Ok(resp) => {
                eprintln!(
                    "[Kotha Cloud Meeting] Warning: delete {file_name} returned HTTP {}.",
                    resp.status
                );
            }
            Err(err) => {
                eprintln!("[Kotha Cloud Meeting] Warning: delete {file_name} failed: {err}");
            }
        }
    }

    /// Confidential Cloud Meeting Mode: upload audio to Gemini Files API, run a background
    /// `gemini-transcribe-1` interaction with bounded 5-retry polling, and UNCONDITIONALLY
    /// delete the uploaded file on both success and failure.
    pub async fn transcribe_meeting_audio<F>(
        &self,
        api_key: &str,
        audio_bytes: Vec<u8>,
        mime_type: &str,
        custom_vocabulary: &[String],
        diarize: bool,
        on_progress: F,
    ) -> Result<String, String>
    where
        F: Fn(&str, String, Option<u8>) + Send + Sync,
    {
        on_progress(
            "uploading",
            "uploading audio to gemini files api (will be auto-deleted after transcription)…"
                .to_string(),
            Some(10),
        );

        let upload_resp = self
            .transport
            .send(HttpRequest {
                method: HttpMethod::Post,
                url: FILES_UPLOAD_URL.to_string(),
                headers: vec![
                    ("x-goog-api-key".to_string(), api_key.to_string()),
                    ("X-Goog-Upload-Protocol".to_string(), "raw".to_string()),
                ],
                body: HttpBody::Bytes {
                    content_type: mime_type.to_string(),
                    data: audio_bytes,
                },
                timeout: MEETING_HTTP_TIMEOUT,
            })
            .await
            .map_err(|err| format!("Gemini Files API upload failed: {err}"))?;

        if !upload_resp.is_success() {
            return Err(format!(
                "Files API upload HTTP {}: {}",
                upload_resp.status, upload_resp.body
            ));
        }

        let upload_json: Value = serde_json::from_str(&upload_resp.body)
            .map_err(|err| format!("Invalid Files API JSON: {err}"))?;
        let file_obj = upload_json.get("file").unwrap_or(&upload_json);
        let file_name = file_obj
            .get("name")
            .and_then(|v| v.as_str())
            .map(str::to_string);

        // Run transcription and ALWAYS delete the uploaded file afterward (try/finally guarantee).
        let outcome = async {
            let file_uri = file_obj
                .get("uri")
                .and_then(|v| v.as_str())
                .ok_or_else(|| "Files API response missing file.uri.".to_string())?
                .to_string();

            on_progress(
                "transcribing",
                "starting background transcription on gemini-transcribe-1…".to_string(),
                Some(25),
            );

            let transcription_cfg = if diarize {
                // Verbatim mode is required for speaker diarization (and does not accept custom_vocabulary).
                json!({
                    "mode": {
                        "type": "verbatim",
                        "diarization_mode": "speaker"
                    }
                })
            } else {
                let mut cfg = json!({ "mode": "smart" });
                if !custom_vocabulary.is_empty() {
                    let capped: Vec<&String> = custom_vocabulary.iter().take(1000).collect();
                    cfg["custom_vocabulary"] = json!(capped);
                }
                cfg
            };

            let create_payload = json!({
                "model": DEFAULT_UNARY_MODEL,
                "input": [{
                    "type": "audio",
                    "uri": file_uri,
                    "mime_type": mime_type
                }],
                "generation_config": {
                    "transcription_config": transcription_cfg
                },
                "background": true,
                "store": true
            });

            let mut interaction = self
                .post_interaction(
                    api_key,
                    create_payload,
                    MEETING_HTTP_TIMEOUT,
                    "Cloud transcription",
                )
                .await?;

            let interaction_id = interaction
                .get("id")
                .and_then(|v| v.as_str())
                .ok_or_else(|| "Interaction response missing id.".to_string())?
                .to_string();

            let started = Instant::now();
            let mut poll_count: u32 = 0;

            loop {
                let status = interaction
                    .get("status")
                    .and_then(|v| v.as_str())
                    .unwrap_or("");
                if status == "completed" {
                    return Ok(extract_interaction_text(&interaction));
                }
                if status == "failed" || status == "cancelled" {
                    return Err(format!(
                        "Cloud transcription {status}: {}",
                        interaction
                            .get("errors")
                            .map(|v| v.to_string())
                            .unwrap_or(interaction_id)
                    ));
                }
                if started.elapsed() >= self.max_poll_wait {
                    return Err(format!(
                        "Cloud transcription timed out after {}s.",
                        self.max_poll_wait.as_secs()
                    ));
                }

                poll_count += 1;
                let pct = (30 + (poll_count * 2).min(60)) as u8;
                on_progress(
                    "transcribing",
                    format!("transcribing in gemini cloud (status: {status}, poll #{poll_count})…"),
                    Some(pct),
                );

                if !self.poll_interval.is_zero() {
                    tokio::time::sleep(self.poll_interval).await;
                }

                let poll_url = format!("{INTERACTIONS_URL}/{interaction_id}");
                let mut consecutive_poll_errors = 0u32;
                loop {
                    match self
                        .transport
                        .send(HttpRequest {
                            method: HttpMethod::Get,
                            url: poll_url.clone(),
                            headers: vec![("x-goog-api-key".to_string(), api_key.to_string())],
                            body: HttpBody::Empty,
                            timeout: MEETING_HTTP_TIMEOUT,
                        })
                        .await
                    {
                        Ok(poll_resp) if poll_resp.is_success() => {
                            interaction = serde_json::from_str(&poll_resp.body)
                                .map_err(|err| format!("Invalid poll JSON: {err}"))?;
                            break;
                        }
                        Ok(poll_resp) => {
                            consecutive_poll_errors += 1;
                            if consecutive_poll_errors >= MAX_CONSECUTIVE_POLL_ERRORS
                                || !poll_resp.is_server_error()
                            {
                                return Err(format!(
                                    "Cloud poll HTTP {}: {}",
                                    poll_resp.status, poll_resp.body
                                ));
                            }
                            if !self.poll_retry_delay.is_zero() {
                                tokio::time::sleep(self.poll_retry_delay).await;
                            }
                        }
                        Err(err) => {
                            consecutive_poll_errors += 1;
                            if consecutive_poll_errors >= MAX_CONSECUTIVE_POLL_ERRORS {
                                return Err(format!(
                                    "Polling interaction failed after retries: {err}"
                                ));
                            }
                            if !self.poll_retry_delay.is_zero() {
                                tokio::time::sleep(self.poll_retry_delay).await;
                            }
                        }
                    }
                }
            }
        }
        .await;

        if let Some(name) = file_name {
            on_progress(
                "cleanup",
                "deleting uploaded audio file from gemini files api…".to_string(),
                Some(95),
            );
            self.delete_uploaded_file_best_effort(api_key, &name).await;
        }

        outcome
    }

    /// Polish a Markdown Meeting Session transcript in 8 KB speaker-turn-safe chunks using
    /// `gemini-helium` (`store: false`), falling back per chunk and erroring if every chunk fails.
    pub async fn polish_markdown<F>(
        &self,
        api_key: &str,
        markdown_text: &str,
        on_progress: F,
    ) -> Result<String, String>
    where
        F: Fn(&str, String, Option<u8>) + Send + Sync,
    {
        let separator = "\n---\n";
        let (prefix, body) = if let Some((head, rest)) = markdown_text.split_once(separator) {
            (format!("{head}{separator}\n"), rest)
        } else {
            (String::new(), markdown_text)
        };

        let chunks = split_markdown_chunks(body, 8000);
        if chunks.is_empty() {
            return Ok(markdown_text.to_string());
        }

        let total = chunks.len();
        let mut polished = Vec::with_capacity(total);
        let mut succeeded_chunks: usize = 0;

        for (idx, chunk) in chunks.iter().enumerate() {
            let pct = (((idx + 1) * 100) / total) as u8;
            on_progress(
                "polishing",
                format!(
                    "polishing transcript chunk {}/{total} ({DEFAULT_FORMAT_MODEL})…",
                    idx + 1
                ),
                Some(pct),
            );

            let payload = json!({
                "model": DEFAULT_FORMAT_MODEL,
                "input": format!("{POLISH_PROMPT}\n\n{chunk}"),
                "store": false
            });

            let cleaned = match self
                .post_interaction(api_key, payload, POLISH_TIMEOUT, "Transcript polish")
                .await
            {
                Ok(val) => {
                    let out = strip_code_fence(&extract_interaction_text(&val)).to_string();
                    if out.is_empty() {
                        chunk.clone()
                    } else {
                        succeeded_chunks += 1;
                        out
                    }
                }
                Err(_) => chunk.clone(),
            };

            polished.push(cleaned);
        }

        if succeeded_chunks == 0 {
            return Err("Transcript polish failed on every chunk (gemini-helium unreachable or returned an error). Raw .md transcript was still saved.".to_string());
        }

        Ok(format!("{prefix}{}\n", polished.join("\n\n")))
    }

    /// Extract structured Meeting Moments using `gemini-helium` over `v1beta/interactions`
    /// with a strict 30-second timeout and `store: false`.
    pub async fn extract_moments_via_gemini(
        &self,
        api_key: &str,
        markdown: &str,
    ) -> Result<MeetingMomentsResult, String> {
        let payload = build_moments_request_body(markdown);
        let json_body = self
            .post_interaction(api_key, payload, MOMENTS_TIMEOUT, "gemini meeting moments")
            .await?;

        let raw_text = extract_interaction_text(&json_body);
        if raw_text.is_empty() {
            return Err("gemini returned an empty meeting moments response.".to_string());
        }

        let parsed = parse_moments_json(&raw_text)?;
        if parsed.action_items.is_empty() && parsed.decisions.is_empty() && parsed.jumps.is_empty()
        {
            return Err("gemini returned zero meeting moments.".to_string());
        }

        Ok(parsed)
    }

    /// Extract Meeting Moments via Gemini when an API key is available, falling back cleanly
    /// to deterministic local heuristics when no key is configured or Gemini fails.
    pub async fn extract_meeting_moments(
        &self,
        api_key: Option<&str>,
        markdown: &str,
    ) -> Result<MeetingMomentsResult, String> {
        if markdown.trim().is_empty() {
            return Err("transcript is empty.".to_string());
        }

        if let Some(key) = api_key.map(str::trim).filter(|k| !k.is_empty()) {
            match self.extract_moments_via_gemini(key, markdown).await {
                Ok(result) => return Ok(result),
                Err(err) => {
                    eprintln!(
                        "[Kotha Moments] Gemini extraction failed ({err}); falling back to local heuristic."
                    );
                }
            }
        }

        Ok(extract_moments_heuristic(markdown))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::VecDeque;
    use std::sync::Mutex;

    struct MockTransport {
        responses: Mutex<VecDeque<Result<HttpResponse, String>>>,
        recorded: Mutex<Vec<HttpRequest>>,
    }

    impl MockTransport {
        fn new(responses: Vec<Result<HttpResponse, String>>) -> Arc<Self> {
            Arc::new(Self {
                responses: Mutex::new(responses.into()),
                recorded: Mutex::new(Vec::new()),
            })
        }

        fn requests(&self) -> Vec<HttpRequest> {
            self.recorded.lock().unwrap().clone()
        }
    }

    impl GeminiHttpTransport for MockTransport {
        fn send<'a>(&'a self, request: HttpRequest) -> TransportFuture<'a> {
            self.recorded.lock().unwrap().push(request);
            let next = self
                .responses
                .lock()
                .unwrap()
                .pop_front()
                .unwrap_or_else(|| Err("unexpected extra mock request".to_string()));
            Box::pin(async move { next })
        }
    }

    fn ok_json(val: Value) -> Result<HttpResponse, String> {
        Ok(HttpResponse {
            status: 200,
            body: val.to_string(),
        })
    }

    fn test_gateway(transport: Arc<MockTransport>) -> GeminiGateway {
        GeminiGateway::with_transport(
            transport,
            Duration::ZERO,
            Duration::ZERO,
            Duration::from_secs(60),
        )
    }

    #[test]
    fn strips_markdown_and_json_code_fences() {
        assert_eq!(
            strip_code_fence("```json\n{\"ok\": true}\n```"),
            "{\"ok\": true}"
        );
        assert_eq!(
            strip_code_fence("  ```markdown\n**[00:00:00] SPEAKER_00:** হ্যালো\n```  "),
            "**[00:00:00] SPEAKER_00:** হ্যালো"
        );
        assert_eq!(strip_code_fence("plain text"), "plain text");
    }

    #[tokio::test]
    async fn cloud_meeting_unconditionally_deletes_uploaded_file_on_success() {
        let transport = MockTransport::new(vec![
            // 1. Files API upload
            ok_json(json!({
                "file": {
                    "name": "files/confidential-123",
                    "uri": "https://generativelanguage.googleapis.com/v1beta/files/confidential-123"
                }
            })),
            // 2. Create background interaction -> in_progress
            ok_json(json!({
                "id": "int-abc",
                "status": "in_progress"
            })),
            // 3. Poll -> completed
            ok_json(json!({
                "id": "int-abc",
                "status": "completed",
                "steps": [{
                    "type": "model_output",
                    "content": [{ "type": "text", "text": "**[00:00:00] SPEAKER_00:** হ্যালো সবাই।" }]
                }]
            })),
            // 4. Unconditional DELETE files/confidential-123
            ok_json(json!({})),
        ]);

        let gw = test_gateway(transport.clone());
        let transcript = gw
            .transcribe_meeting_audio("test-key", b"wav-bytes".to_vec(), "audio/wav", &[], true, |_, _, _| {})
            .await
            .expect("cloud meeting should succeed");

        assert_eq!(transcript, "**[00:00:00] SPEAKER_00:** হ্যালো সবাই।");

        let reqs = transport.requests();
        assert_eq!(reqs.len(), 4);
        assert_eq!(reqs[0].method, HttpMethod::Post);
        assert_eq!(reqs[0].url, FILES_UPLOAD_URL);
        assert_eq!(reqs[1].method, HttpMethod::Post);
        assert_eq!(reqs[1].url, INTERACTIONS_URL);
        assert_eq!(reqs[2].method, HttpMethod::Get);
        assert_eq!(reqs[2].url, format!("{INTERACTIONS_URL}/int-abc"));
        assert_eq!(reqs[3].method, HttpMethod::Delete);
        assert_eq!(reqs[3].url, format!("{FILES_BASE_URL}/files/confidential-123"));
    }

    #[tokio::test]
    async fn cloud_meeting_unconditionally_deletes_uploaded_file_on_mid_poll_error() {
        let transport = MockTransport::new(vec![
            // 1. Files API upload succeeds
            ok_json(json!({
                "file": {
                    "name": "files/confidential-fail",
                    "uri": "https://generativelanguage.googleapis.com/v1beta/files/confidential-fail"
                }
            })),
            // 2. Create background interaction -> in_progress
            ok_json(json!({
                "id": "int-fail",
                "status": "in_progress"
            })),
            // 3. Poll returns 404 (non-5xx fails immediately)
            Ok(HttpResponse {
                status: 404,
                body: "interaction expired".to_string(),
            }),
            // 4. Unconditional DELETE still runs!
            ok_json(json!({})),
        ]);

        let gw = test_gateway(transport.clone());
        let err = gw
            .transcribe_meeting_audio("test-key", b"wav-bytes".to_vec(), "audio/wav", &[], false, |_, _, _| {})
            .await
            .expect_err("404 poll should return error");

        assert!(err.contains("404"), "unexpected error: {err}");

        let reqs = transport.requests();
        assert_eq!(reqs.len(), 4);
        assert_eq!(reqs[3].method, HttpMethod::Delete);
        assert_eq!(
            reqs[3].url,
            format!("{FILES_BASE_URL}/files/confidential-fail")
        );
    }

    #[tokio::test]
    async fn cloud_meeting_caps_consecutive_poll_retries_at_five_and_deletes_file() {
        let transport = MockTransport::new(vec![
            ok_json(json!({
                "file": {
                    "name": "files/retry-cap",
                    "uri": "https://generativelanguage.googleapis.com/v1beta/files/retry-cap"
                }
            })),
            ok_json(json!({
                "id": "int-retry",
                "status": "in_progress"
            })),
            // Five consecutive transient 503 errors -> must abort on 5th
            Ok(HttpResponse { status: 503, body: "unavailable 1".to_string() }),
            Ok(HttpResponse { status: 503, body: "unavailable 2".to_string() }),
            Ok(HttpResponse { status: 503, body: "unavailable 3".to_string() }),
            Ok(HttpResponse { status: 503, body: "unavailable 4".to_string() }),
            Ok(HttpResponse { status: 503, body: "unavailable 5".to_string() }),
            // Unconditional DELETE after retry exhaustion
            ok_json(json!({})),
        ]);

        let gw = test_gateway(transport.clone());
        let err = gw
            .transcribe_meeting_audio("test-key", b"wav".to_vec(), "audio/wav", &[], false, |_, _, _| {})
            .await
            .expect_err("5 consecutive 503s must abort polling");

        assert!(err.contains("503"), "unexpected err: {err}");

        let reqs = transport.requests();
        let poll_reqs: Vec<_> = reqs
            .iter()
            .filter(|r| r.method == HttpMethod::Get)
            .collect();
        assert_eq!(poll_reqs.len(), 5, "poll retries must be capped at 5");
        assert_eq!(reqs.last().unwrap().method, HttpMethod::Delete);
        assert_eq!(
            reqs.last().unwrap().url,
            format!("{FILES_BASE_URL}/files/retry-cap")
        );
    }

    #[tokio::test]
    async fn cloud_meeting_recovers_after_four_transient_poll_errors() {
        let transport = MockTransport::new(vec![
            ok_json(json!({
                "file": {
                    "name": "files/retry-ok",
                    "uri": "https://generativelanguage.googleapis.com/v1beta/files/retry-ok"
                }
            })),
            ok_json(json!({
                "id": "int-recover",
                "status": "in_progress"
            })),
            Err("connection reset 1".to_string()),
            Ok(HttpResponse { status: 502, body: "bad gateway 2".to_string() }),
            Err("connection reset 3".to_string()),
            Ok(HttpResponse { status: 503, body: "unavailable 4".to_string() }),
            // 5th attempt succeeds!
            ok_json(json!({
                "id": "int-recover",
                "status": "completed",
                "outputs": [{ "text": "recovered transcript" }]
            })),
            ok_json(json!({})),
        ]);

        let gw = test_gateway(transport.clone());
        let text = gw
            .transcribe_meeting_audio("test-key", b"wav".to_vec(), "audio/wav", &[], false, |_, _, _| {})
            .await
            .expect("should recover on 5th attempt after 4 transient errors");

        assert_eq!(text, "recovered transcript");
        assert_eq!(transport.requests().last().unwrap().method, HttpMethod::Delete);
    }

    #[tokio::test]
    async fn meeting_moments_falls_back_to_local_heuristics_on_gemini_error_or_missing_key() {
        let sample_md = "\
# Meeting Transcript: standup

**[00:00:10] SPEAKER_00:** আমি আজকে deploy করবো।

**[00:01:00] SPEAKER_01:** We decided to ship on Friday.
";
        // Case 1: Gemini returns 500 -> falls back to deterministic local heuristic.
        let transport = MockTransport::new(vec![Ok(HttpResponse {
            status: 500,
            body: "internal error".to_string(),
        })]);
        let gw = test_gateway(transport.clone());
        let fallback = gw
            .extract_meeting_moments(Some("test-key"), sample_md)
            .await
            .expect("heuristic fallback should succeed");

        assert_eq!(fallback.source, "local heuristic");
        assert!(!fallback.action_items.is_empty());
        assert!(!fallback.decisions.is_empty());
        assert!(!fallback.jumps.is_empty());
        assert_eq!(transport.requests().len(), 1);

        // Case 2: No API key -> zero HTTP calls, directly uses local heuristic.
        let empty_transport = MockTransport::new(vec![]);
        let gw_no_key = test_gateway(empty_transport.clone());
        let offline = gw_no_key
            .extract_meeting_moments(None, sample_md)
            .await
            .expect("offline heuristic should succeed");
        assert_eq!(offline.source, "local heuristic");
        assert!(empty_transport.requests().is_empty());
    }

    #[tokio::test]
    async fn polish_markdown_strips_fences_and_errors_if_all_chunks_fail() {
        let md = "# Title\n\n---\n\n**[00:00:00] SPEAKER_00:** raw text";

        // Success with fenced output
        let transport_ok = MockTransport::new(vec![ok_json(json!({
            "steps": [{
                "type": "model_output",
                "content": [{ "type": "text", "text": "```markdown\n**[00:00:00] SPEAKER_00:** পরিষ্কার টেক্সট\n```" }]
            }]
        }))]);
        let gw_ok = test_gateway(transport_ok);
        let polished = gw_ok
            .polish_markdown("key", md, |_, _, _| {})
            .await
            .expect("polish should succeed");
        assert!(polished.contains("**[00:00:00] SPEAKER_00:** পরিষ্কার টেক্সট"));
        assert!(!polished.contains("```"));

        // Failure on every chunk returns error
        let transport_err = MockTransport::new(vec![Ok(HttpResponse {
            status: 503,
            body: "overloaded".to_string(),
        })]);
        let gw_err = test_gateway(transport_err);
        let err = gw_err
            .polish_markdown("key", md, |_, _, _| {})
            .await
            .expect_err("all-chunk failure must return error");
        assert!(err.contains("failed on every chunk"));
    }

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
        assert_eq!(
            body["generation_config"]["transcription_config"]["mode"],
            "smart"
        );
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
