use crate::gemini_unary::extract_interaction_text;
use crate::meetings::{format_timestamp, normalize_timestamp_str, parse_markdown_turns};
use crate::secrets;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::time::Duration;

const INTERACTIONS_URL: &str = "https://generativelanguage.googleapis.com/v1beta/interactions";
const MOMENTS_MODEL: &str = "gemini-helium";
const MOMENTS_TIMEOUT_SECS: u64 = 30;
const MAX_PROMPT_CHARS: usize = 60_000;

const MOMENTS_INSTRUCTIONS: &str = "\
You are analyzing a timestamped Bengali + English Meeting Session transcript. \
Extract structured Meeting Moments as strict JSON matching the schema: \
1) actionItems: concrete tasks, follow-ups, owners, or next steps (max 8); \
2) decisions: agreements, approvals, or finalized choices (max 8); \
3) jumps: 4 to 8 chronological key turning points across the meeting with concise summaries. \
Preserve natural Mixed-Script Output (Bangla words in বাংলা script, English terms in English) \
and use the exact HH:MM:SS timestamps and speaker labels from the transcript.";

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct MeetingMomentItem {
    pub text: String,
    pub timestamp: Option<String>,
    pub speaker: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct MeetingJumpItem {
    pub timestamp: String,
    pub speaker: Option<String>,
    pub summary: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct MeetingMomentsResult {
    pub action_items: Vec<MeetingMomentItem>,
    pub decisions: Vec<MeetingMomentItem>,
    pub jumps: Vec<MeetingJumpItem>,
    pub source: String,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct RawMomentItem {
    #[serde(default)]
    text: String,
    #[serde(default)]
    timestamp: Option<String>,
    #[serde(default)]
    speaker: Option<String>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct RawJumpItem {
    #[serde(default)]
    timestamp: String,
    #[serde(default)]
    speaker: Option<String>,
    #[serde(default)]
    summary: String,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct RawMomentsPayload {
    #[serde(default, alias = "action_items")]
    action_items: Vec<RawMomentItem>,
    #[serde(default)]
    decisions: Vec<RawMomentItem>,
    #[serde(default)]
    jumps: Vec<RawJumpItem>,
}

fn truncate_chars(text: &str, max_chars: usize) -> String {
    let mut chars = text.chars();
    let collected: String = chars.by_ref().take(max_chars).collect();
    if chars.next().is_some() {
        format!("{}…", collected.trim_end())
    } else {
        collected
    }
}

fn strip_json_fence(raw: &str) -> &str {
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

fn clean_opt_str(value: Option<String>) -> Option<String> {
    value
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
}

fn clean_opt_timestamp(value: Option<String>) -> Option<String> {
    let trimmed = clean_opt_str(value)?;
    normalize_timestamp_str(&trimmed).or(Some(trimmed))
}

/// Build the `POST /v1beta/interactions` structured-output JSON request payload for `gemini-helium`.
/// Uses the modern `response_format: { type: "text", mime_type: "application/json", schema: ... }`
/// shape (never legacy `response_mime_type`) with `store: false`.
pub fn build_moments_request_body(markdown: &str) -> Value {
    let bounded = truncate_chars(markdown.trim(), MAX_PROMPT_CHARS);
    json!({
        "model": MOMENTS_MODEL,
        "input": format!("{MOMENTS_INSTRUCTIONS}\n\nTranscript:\n{bounded}"),
        "store": false,
        "response_format": {
            "type": "text",
            "mime_type": "application/json",
            "schema": {
                "type": "object",
                "properties": {
                    "actionItems": {
                        "type": "array",
                        "items": {
                            "type": "object",
                            "properties": {
                                "text": { "type": "string" },
                                "timestamp": { "type": "string" },
                                "speaker": { "type": "string" }
                            },
                            "required": ["text"]
                        }
                    },
                    "decisions": {
                        "type": "array",
                        "items": {
                            "type": "object",
                            "properties": {
                                "text": { "type": "string" },
                                "timestamp": { "type": "string" },
                                "speaker": { "type": "string" }
                            },
                            "required": ["text"]
                        }
                    },
                    "jumps": {
                        "type": "array",
                        "items": {
                            "type": "object",
                            "properties": {
                                "timestamp": { "type": "string" },
                                "speaker": { "type": "string" },
                                "summary": { "type": "string" }
                            },
                            "required": ["timestamp", "summary"]
                        }
                    }
                },
                "required": ["actionItems", "decisions", "jumps"]
            }
        }
    })
}

/// Parse and normalize structured JSON returned by Gemini Meeting Moments extraction.
pub fn parse_moments_json(raw: &str) -> Result<MeetingMomentsResult, String> {
    let cleaned = strip_json_fence(raw);
    let payload: RawMomentsPayload = serde_json::from_str(cleaned)
        .map_err(|err| format!("failed parsing meeting moments json: {err}"))?;

    let action_items: Vec<MeetingMomentItem> = payload
        .action_items
        .into_iter()
        .filter_map(|item| {
            let text = item.text.trim().to_string();
            if text.is_empty() {
                return None;
            }
            Some(MeetingMomentItem {
                text,
                timestamp: clean_opt_timestamp(item.timestamp),
                speaker: clean_opt_str(item.speaker),
            })
        })
        .take(10)
        .collect();

    let decisions: Vec<MeetingMomentItem> = payload
        .decisions
        .into_iter()
        .filter_map(|item| {
            let text = item.text.trim().to_string();
            if text.is_empty() {
                return None;
            }
            Some(MeetingMomentItem {
                text,
                timestamp: clean_opt_timestamp(item.timestamp),
                speaker: clean_opt_str(item.speaker),
            })
        })
        .take(10)
        .collect();

    let jumps: Vec<MeetingJumpItem> = payload
        .jumps
        .into_iter()
        .filter_map(|item| {
            let summary = item.summary.trim().to_string();
            let ts_raw = item.timestamp.trim();
            if summary.is_empty() || ts_raw.is_empty() {
                return None;
            }
            let timestamp = normalize_timestamp_str(ts_raw).unwrap_or_else(|| ts_raw.to_string());
            Some(MeetingJumpItem {
                timestamp,
                speaker: clean_opt_str(item.speaker),
                summary,
            })
        })
        .take(10)
        .collect();

    Ok(MeetingMomentsResult {
        action_items,
        decisions,
        jumps,
        source: "gemini".to_string(),
    })
}

const ACTION_CUES_ASCII: &[&str] = &[
    " will ",
    "i'll ",
    "we'll ",
    "need to",
    "todo",
    "to-do",
    "action item",
    "action:",
    "follow up",
    "follow-up",
    "send ",
    "share ",
    "schedule ",
    "prepare ",
    "deploy ",
    "update ",
    "review ",
    "fix ",
];

const ACTION_CUES_BANGLA: &[&str] = &[
    "করবো",
    "করব",
    "করতে হবে",
    "পাঠাবো",
    "পাঠাব",
    "শেয়ার কর",
    "চেক কর",
    "আপডেট কর",
    "ঠিক কর",
];

const DECISION_CUES_ASCII: &[&str] = &[
    "decided",
    "agreed",
    "final",
    "approved",
    "confirmed",
    "settled",
    "concluded",
    "let's go with",
    "we're going with",
    "locked in",
    "ship it",
];

const DECISION_CUES_BANGLA: &[&str] = &[
    "সিদ্ধান্ত",
    "ফাইনাল",
    "চূড়ান্ত",
    "ঠিক হলো",
    "এগ্রি",
    "কনফার্ম",
];

fn matches_any_cue(text: &str, ascii_cues: &[&str], bangla_cues: &[&str]) -> bool {
    let lower = format!(" {} ", text.to_lowercase());
    ascii_cues.iter().any(|cue| lower.contains(cue))
        || bangla_cues.iter().any(|cue| text.contains(cue))
}

/// Deterministic offline heuristic fallback that extracts action items, decisions,
/// and evenly distributed timestamped jumps directly from a speaker-labeled transcript.
pub fn extract_moments_heuristic(markdown: &str) -> MeetingMomentsResult {
    let turns = parse_markdown_turns(markdown);
    let mut action_items: Vec<MeetingMomentItem> = Vec::new();
    let mut decisions: Vec<MeetingMomentItem> = Vec::new();

    for turn in &turns {
        let body = turn.texts.join(" ");
        let trimmed = body.trim();
        if trimmed.is_empty() {
            continue;
        }
        let ts = Some(format_timestamp(turn.start_sec));
        let speaker = if turn.speaker == "SPEAKER" {
            None
        } else {
            Some(turn.speaker.clone())
        };

        if action_items.len() < 8
            && matches_any_cue(trimmed, ACTION_CUES_ASCII, ACTION_CUES_BANGLA)
        {
            action_items.push(MeetingMomentItem {
                text: truncate_chars(trimmed, 160),
                timestamp: ts.clone(),
                speaker: speaker.clone(),
            });
        }

        if decisions.len() < 8
            && matches_any_cue(trimmed, DECISION_CUES_ASCII, DECISION_CUES_BANGLA)
        {
            decisions.push(MeetingMomentItem {
                text: truncate_chars(trimmed, 160),
                timestamp: ts,
                speaker,
            });
        }
    }

    let mut jumps: Vec<MeetingJumpItem> = Vec::new();
    if !turns.is_empty() {
        let target_jumps = turns.len().min(6);
        let mut chosen_indices: Vec<usize> = Vec::with_capacity(target_jumps);
        if target_jumps == 1 {
            chosen_indices.push(0);
        } else {
            let last_idx = turns.len() - 1;
            for i in 0..target_jumps {
                let idx = (i * last_idx) / (target_jumps - 1);
                if chosen_indices.last().copied() != Some(idx) {
                    chosen_indices.push(idx);
                }
            }
        }

        for idx in chosen_indices {
            let turn = &turns[idx];
            let body = turn.texts.join(" ");
            let trimmed = body.trim();
            if trimmed.is_empty() {
                continue;
            }
            jumps.push(MeetingJumpItem {
                timestamp: format_timestamp(turn.start_sec),
                speaker: if turn.speaker == "SPEAKER" {
                    None
                } else {
                    Some(turn.speaker.clone())
                },
                summary: truncate_chars(trimmed, 110),
            });
        }
    }

    MeetingMomentsResult {
        action_items,
        decisions,
        jumps,
        source: "local heuristic".to_string(),
    }
}

/// Extract structured Meeting Moments using `gemini-helium` over `v1beta/interactions`
/// with a strict 30-second timeout and `store: false`.
pub async fn extract_moments_via_gemini(
    api_key: &str,
    markdown: &str,
) -> Result<MeetingMomentsResult, String> {
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(MOMENTS_TIMEOUT_SECS))
        .build()
        .map_err(|err| format!("failed creating moments http client: {err}"))?;

    let payload = build_moments_request_body(markdown);
    let response = client
        .post(INTERACTIONS_URL)
        .header("x-goog-api-key", api_key)
        .json(&payload)
        .send()
        .await
        .map_err(|err| format!("gemini meeting moments request failed: {err}"))?;

    let status = response.status();
    let body_text = response
        .text()
        .await
        .map_err(|err| format!("failed reading gemini meeting moments response: {err}"))?;

    if !status.is_success() {
        return Err(format!("gemini meeting moments http {status}: {body_text}"));
    }

    let json_body: Value = serde_json::from_str(&body_text)
        .map_err(|err| format!("invalid gemini meeting moments json: {err}"))?;
    let raw_text = extract_interaction_text(&json_body);
    if raw_text.is_empty() {
        return Err("gemini returned an empty meeting moments response.".to_string());
    }

    let parsed = parse_moments_json(&raw_text)?;
    if parsed.action_items.is_empty() && parsed.decisions.is_empty() && parsed.jumps.is_empty() {
        return Err("gemini returned zero meeting moments.".to_string());
    }

    Ok(parsed)
}

/// Extract Meeting Moments using Gemini when an API key is configured,
/// falling back cleanly to the deterministic offline heuristic if no key exists or Gemini fails.
pub async fn extract_meeting_moments(markdown: &str) -> Result<MeetingMomentsResult, String> {
    if markdown.trim().is_empty() {
        return Err("transcript is empty.".to_string());
    }

    if let Ok(Some(api_key)) = secrets::get_gemini_api_key() {
        match extract_moments_via_gemini(&api_key, markdown).await {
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn builds_v1beta_interactions_structured_output_payload_without_legacy_mime_field() {
        let body = build_moments_request_body("**[00:00:10] SPEAKER_00:** আমরা শুক্রবার deploy করবো।");
        assert_eq!(body["model"], "gemini-helium");
        assert_eq!(body["store"], false);
        assert!(
            body.get("response_mime_type").is_none(),
            "legacy response_mime_type must never be sent on v1beta interactions"
        );
        assert_eq!(body["response_format"]["type"], "text");
        assert_eq!(body["response_format"]["mime_type"], "application/json");
        assert!(body["response_format"]["schema"]["properties"]["actionItems"].is_object());
        assert!(body["response_format"]["schema"]["properties"]["decisions"].is_object());
        assert!(body["response_format"]["schema"]["properties"]["jumps"].is_object());
    }

    #[test]
    fn parses_fenced_and_unclean_moments_json_normalizing_timestamps() {
        let raw = r#"```json
{
  "action_items": [
    { "text": "  send staging link to qa  ", "timestamp": "[01:05]", "speaker": "SPEAKER_00" },
    { "text": "   ", "timestamp": "00:02:00", "speaker": "SPEAKER_01" }
  ],
  "decisions": [
    { "text": "ship v0.5.0 on friday", "timestamp": "00:12:34", "speaker": "  " }
  ],
  "jumps": [
    { "timestamp": "2:05", "speaker": "SPEAKER_01", "summary": "database migration checklist" },
    { "timestamp": "", "speaker": null, "summary": "missing timestamp ignored" }
  ]
}
```"#;

        let parsed = parse_moments_json(raw).expect("should parse fenced moments json");
        assert_eq!(parsed.source, "gemini");
        assert_eq!(parsed.action_items.len(), 1);
        assert_eq!(parsed.action_items[0].text, "send staging link to qa");
        assert_eq!(parsed.action_items[0].timestamp.as_deref(), Some("00:01:05"));
        assert_eq!(parsed.action_items[0].speaker.as_deref(), Some("SPEAKER_00"));

        assert_eq!(parsed.decisions.len(), 1);
        assert_eq!(parsed.decisions[0].text, "ship v0.5.0 on friday");
        assert_eq!(parsed.decisions[0].timestamp.as_deref(), Some("00:12:34"));
        assert_eq!(parsed.decisions[0].speaker, None);

        assert_eq!(parsed.jumps.len(), 1);
        assert_eq!(parsed.jumps[0].timestamp, "00:02:05");
        assert_eq!(parsed.jumps[0].summary, "database migration checklist");
    }

    #[test]
    fn heuristic_fallback_extracts_bangla_english_actions_decisions_and_jumps() {
        let md = "\
# Meeting Transcript: release_sync

- **Source file:** `release_sync.m4a`
- **Audio duration:** 00:05:00

---

**[00:00:05] SPEAKER_00:** আসসালামু আলাইকুম, আজকের release checklist নিয়ে কথা বলি।

**[00:01:10] SPEAKER_01:** আমি আজকে রাতে installer টা build করে QA তে পাঠাবো।

**[00:02:30] SPEAKER_00:** We decided to freeze schema changes until Monday.

**[00:03:45] SPEAKER_01:** Also need to update the changelog and follow up with Rafiq.

**[00:04:40] SPEAKER_00:** ঠিক আছে, এটাই ফাইনাল সিদ্ধান্ত।
";
        let moments = extract_moments_heuristic(md);
        assert_eq!(moments.source, "local heuristic");
        assert!(
            moments.action_items.len() >= 2,
            "expected bangla + english action items, got {:?}",
            moments.action_items
        );
        assert!(
            moments
                .action_items
                .iter()
                .any(|item| item.timestamp.as_deref() == Some("00:01:10"))
        );
        assert!(
            moments
                .action_items
                .iter()
                .any(|item| item.timestamp.as_deref() == Some("00:03:45"))
        );
        assert!(
            moments.decisions.len() >= 2,
            "expected english + bangla decisions, got {:?}",
            moments.decisions
        );
        assert!(
            moments
                .decisions
                .iter()
                .any(|item| item.timestamp.as_deref() == Some("00:02:30"))
        );
        assert!(
            moments
                .decisions
                .iter()
                .any(|item| item.timestamp.as_deref() == Some("00:04:40"))
        );
        assert!(
            !moments.jumps.is_empty(),
            "expected evenly distributed timestamped jumps"
        );
        assert_eq!(moments.jumps[0].timestamp, "00:00:05");
    }
}
