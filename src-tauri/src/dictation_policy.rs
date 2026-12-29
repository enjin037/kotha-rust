use crate::settings::{AppSettings, OutputStyle, TranscriptionMode};
use serde::Serialize;
use std::collections::HashSet;

pub const MAX_VOCABULARY_TERMS: usize = 1000;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct VocabPack {
    pub id: &'static str,
    pub label: &'static str,
    pub terms: &'static [&'static str],
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct VocabPackInfo {
    pub id: String,
    pub label: String,
    pub count: usize,
    pub hint: String,
}

fn format_vocab_pack_hint(terms: &[&str]) -> String {
    let preview: Vec<String> = if terms.len() > 8 {
        terms
            .iter()
            .take(5)
            .chain(terms.iter().rev().take(3).rev())
            .map(|term| term.to_lowercase())
            .collect()
    } else {
        terms.iter().map(|term| term.to_lowercase()).collect()
    };
    preview.join(", ")
}

/// Expose canonical BD vocabulary pack metadata to the frontend so TS never duplicates it.
pub fn list_vocab_packs() -> Vec<VocabPackInfo> {
    VOCAB_PACKS
        .iter()
        .map(|pack| VocabPackInfo {
            id: pack.id.to_string(),
            label: pack.label.to_string(),
            count: pack.terms.len(),
            hint: format_vocab_pack_hint(pack.terms),
        })
        .collect()
}

pub const VOCAB_PACKS: &[VocabPack] = &[
    VocabPack {
        id: "tech_dev",
        label: "tech / dev",
        terms: &[
            "React",
            "TypeScript",
            "Next.js",
            "Tauri",
            "Rust",
            "Vulkan",
            "GitHub",
            "Docker",
            "Kubernetes",
            "API",
            "deploy",
            "PR",
            "merge",
            "commit",
            "backend",
            "frontend",
            "database",
            "কোড",
            "সার্ভার",
            "ডেপ্লয়",
        ],
    },
    VocabPack {
        id: "freelancing_upwork",
        label: "freelancing / upwork",
        terms: &[
            "Upwork",
            "Fiverr",
            "Payoneer",
            "bKash",
            "Nagad",
            "milestone",
            "deliverable",
            "revision",
            "proposal",
            "retainer",
            "invoice",
            "client",
            "deadline",
            "ক্লায়েন্ট",
            "পেমেন্ট",
            "প্রপোজাল",
        ],
    },
    VocabPack {
        id: "dhaka_uni_slang",
        label: "dhaka uni slang",
        terms: &[
            "ভাই",
            "বস",
            "মামা",
            "প্যারা",
            "জোস",
            "খাস",
            "আড্ডা",
            "চিল",
            "ক্যাম্পাস",
            "অ্যাসাইনমেন্ট",
            "প্রেজেন্টেশন",
            "টিএসসি",
            "ঢাবি",
            "বুয়েট",
            "নর্থ সাউথ",
            "ব্র্যাক",
        ],
    },
    VocabPack {
        id: "bd_proper_nouns",
        label: "bd proper nouns",
        terms: &[
            "ঢাকা",
            "চট্টগ্রাম",
            "সিলেট",
            "রাজশাহী",
            "খুলনা",
            "গুলশান",
            "বনানী",
            "ধানমন্ডি",
            "উত্তরা",
            "মিরপুর",
            "মতিঝিল",
            "বিকাশ",
            "নগদ",
            "রকেট",
            "গ্রামীণফোন",
            "রবি",
            "বাংলালিংক",
            "পাঠাও",
            "চালডাল",
            "কথা",
        ],
    },
];

pub fn is_known_vocab_pack(id: &str) -> bool {
    VOCAB_PACKS.iter().any(|pack| pack.id == id)
}

pub fn merge_vocabulary(custom_vocab: &[String], active_packs: &[String]) -> Vec<String> {
    let mut merged = Vec::new();
    let mut seen: HashSet<String> = HashSet::new();

    for raw in custom_vocab {
        let trimmed = raw.trim();
        if trimmed.is_empty() {
            continue;
        }
        let key = trimmed.to_lowercase();
        if seen.insert(key) {
            merged.push(trimmed.to_string());
            if merged.len() >= MAX_VOCABULARY_TERMS {
                return merged;
            }
        }
    }

    for pack_id in active_packs {
        let trimmed_id = pack_id.trim();
        let Some(pack) = VOCAB_PACKS.iter().find(|p| p.id == trimmed_id) else {
            continue;
        };
        for &term in pack.terms {
            let trimmed = term.trim();
            if trimmed.is_empty() {
                continue;
            }
            let key = trimmed.to_lowercase();
            if seen.insert(key) {
                merged.push(trimmed.to_string());
                if merged.len() >= MAX_VOCABULARY_TERMS {
                    return merged;
                }
            }
        }
    }

    merged
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum CursorAppCategory {
    Chat,
    Document,
    Email,
    #[default]
    General,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ActiveWindowInfo {
    pub process_name: Option<String>,
    pub window_title: Option<String>,
    pub category: CursorAppCategory,
}

fn extract_process_stem(process_name: Option<&str>) -> Option<String> {
    let trimmed = process_name?.trim();
    if trimmed.is_empty() {
        return None;
    }
    // Handle full Windows or POSIX paths cleanly.
    let base = trimmed
        .rsplit(['\\', '/'])
        .next()
        .unwrap_or(trimmed)
        .to_ascii_lowercase();
    Some(base.strip_suffix(".exe").unwrap_or(&base).to_string())
}

fn is_browser_stem(stem: &str) -> bool {
    matches!(
        stem,
        "chrome" | "msedge" | "firefox" | "brave" | "arc" | "opera" | "vivaldi"
    )
}

fn classify_browser_title(title: &str) -> CursorAppCategory {
    let lower = title.to_ascii_lowercase();
    if [
        "discord",
        "whatsapp",
        "instagram",
        "messenger",
        "telegram",
        "slack",
    ]
    .iter()
    .any(|kw| lower.contains(kw))
    {
        return CursorAppCategory::Chat;
    }
    if [
        "google docs",
        "notion",
        "overleaf",
        "confluence",
        "dropbox paper",
        "google sheets",
    ]
    .iter()
    .any(|kw| lower.contains(kw))
    {
        return CursorAppCategory::Document;
    }
    if [
        "gmail",
        "outlook",
        "proton mail",
        "yahoo mail",
        "fastmail",
        "roundcube",
        " - mail",
    ]
    .iter()
    .any(|kw| lower.contains(kw))
    {
        return CursorAppCategory::Email;
    }
    CursorAppCategory::General
}

pub fn classify_process_name(process_name: Option<&str>) -> CursorAppCategory {
    let Some(stem) = extract_process_stem(process_name) else {
        return CursorAppCategory::General;
    };

    match stem.as_str() {
        "discord" | "whatsapp" | "whatsapp.root" | "telegram" | "messenger" | "slack"
        | "teams" | "ms-teams" | "signal" | "instagram" => CursorAppCategory::Chat,
        "notion" | "winword" | "obsidian" | "code" | "cursor" | "notepad" | "notepad++"
        | "wordpad" => CursorAppCategory::Document,
        "outlook" | "olk" | "thunderbird" | "hxmail" | "mailspring" => CursorAppCategory::Email,
        _ => CursorAppCategory::General,
    }
}

pub fn classify_active_window(info: &ActiveWindowInfo) -> CursorAppCategory {
    let by_process = classify_process_name(info.process_name.as_deref());
    if by_process != CursorAppCategory::General {
        return by_process;
    }
    let Some(stem) = extract_process_stem(info.process_name.as_deref()) else {
        return CursorAppCategory::General;
    };
    if !is_browser_stem(&stem) {
        return CursorAppCategory::General;
    }
    info.window_title
        .as_deref()
        .map(classify_browser_title)
        .unwrap_or(CursorAppCategory::General)
}

fn is_leading_punct(c: char) -> bool {
    matches!(c, '"' | '\'' | '(' | '[' | '{' | '«' | ',' | ';' | ':' | '—' | '–' | '-')
}

fn is_trailing_punct(c: char) -> bool {
    matches!(
        c,
        ',' | '.' | '!' | '?' | ';' | ':' | '।' | '॥' | '"' | '\'' | ')' | ']' | '}' | '»' | '…' | '—' | '–' | '-'
    )
}

fn is_terminal_punct(c: char) -> bool {
    matches!(c, '.' | '!' | '?' | '।' | '॥')
}

fn is_soft_pause_punct(c: char) -> bool {
    matches!(c, ',' | ';' | ':')
}

fn is_filler_core(core: &str) -> bool {
    if core.is_empty() {
        return false;
    }
    if core == "মানে" {
        return true;
    }
    matches!(
        core.to_ascii_lowercase().as_str(),
        "um" | "uh" | "erm" | "basically"
    )
}

fn strip_fillers_from_line(line: &str) -> String {
    let mut kept: Vec<String> = Vec::new();
    let mut dropped_any_after_last = false;

    for token in line.split_whitespace() {
        let trimmed_lead = token.trim_start_matches(is_leading_punct);
        let core = trimmed_lead.trim_end_matches(is_trailing_punct);

        if is_filler_core(core) {
            dropped_any_after_last = true;
            let lead_len = token.len() - trimmed_lead.len();
            let trailing_start = lead_len + core.len();
            let trailing = &token[trailing_start..];
            let terminal = trailing.chars().find(|&c| is_terminal_punct(c));
            if let Some(term_ch) = terminal {
                if let Some(prev) = kept.last_mut() {
                    while prev.ends_with(is_soft_pause_punct) {
                        prev.pop();
                    }
                    if !prev.is_empty() && !prev.ends_with(is_terminal_punct) {
                        prev.push(term_ch);
                    }
                }
            }
            continue;
        }

        // Skip stray standalone pause punctuation left behind by a dropped filler.
        if core.is_empty()
            && token.chars().all(|c| is_soft_pause_punct(c) || c == '—' || c == '–' || c == '-')
            && kept
                .last()
                .is_none_or(|prev| prev.ends_with(is_soft_pause_punct) || prev.ends_with('—') || prev.ends_with('-'))
        {
            continue;
        }

        kept.push(token.to_string());
        dropped_any_after_last = false;
    }

    if dropped_any_after_last {
        if let Some(last) = kept.last_mut() {
            while last.ends_with(is_soft_pause_punct) {
                last.pop();
            }
        }
    }

    // Clean any leading stray comma/pause left at start of line
    while let Some(first) = kept.first_mut() {
        let trimmed = first.trim_start_matches(|c| is_soft_pause_punct(c) || c == ' ');
        if trimmed.len() != first.len() {
            *first = trimmed.to_string();
        }
        if first.is_empty() {
            kept.remove(0);
        } else {
            break;
        }
    }

    kept.join(" ")
}

/// Deterministically remove spoken English and Bangladeshi Bengali filler words
/// (`um`, `uh`, `erm`, `basically`, `মানে`) at whole-word boundaries without mangling
/// real words that contain those substrings.
pub fn strip_filler_words(text: &str) -> String {
    text.lines()
        .map(strip_fillers_from_line)
        .collect::<Vec<_>>()
        .join("\n")
        .trim()
        .to_string()
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct PowerStatus {
    pub on_battery: bool,
    pub battery_percent: Option<u8>,
}

/// Canonical script-style and cursor-context directives shared by Gemini post-formatting
/// and local Gemma 4 Speech-LLM prompts.
pub fn style_and_cursor_directives(
    output_style: OutputStyle,
    cursor_category: CursorAppCategory,
) -> (&'static str, Option<&'static str>) {
    let style = match output_style {
        OutputStyle::MixedScript => {
            "Preserve Bangladeshi Bengali words in native বাংলা script and English words in Latin script (Mixed-Script Output)."
        }
        OutputStyle::CleanBangla => {
            "Write the entire transcript cleanly in pure native Bangladeshi বাংলা script (transliterating loanwords naturally where appropriate)."
        }
        OutputStyle::Romanized => {
            "Write Bangladeshi Bengali words phonetically in natural Latin-script romanized Bengali while keeping English words in English."
        }
    };

    let cursor = match cursor_category {
        CursorAppCategory::Chat => {
            Some("Adapt tone for instant chat: keep phrasing casual and concise.")
        }
        CursorAppCategory::Document => {
            Some("Adapt formatting for a document or editor: use clean structured sentences and accurate punctuation.")
        }
        CursorAppCategory::Email => {
            Some("Adapt tone for email: write cleanly and remove spoken filler words (um, uh, erm, basically, মানে).")
        }
        CursorAppCategory::General => None,
    };

    (style, cursor)
}

pub fn build_style_instruction(
    output_style: OutputStyle,
    cursor_category: CursorAppCategory,
) -> Option<String> {
    if output_style == OutputStyle::MixedScript && cursor_category == CursorAppCategory::General {
        return None;
    }

    let (style_directive, cursor_directive) =
        style_and_cursor_directives(output_style, cursor_category);
    let mut parts: Vec<&'static str> = vec![style_directive];
    if let Some(directive) = cursor_directive {
        parts.push(directive);
    }
    parts.push("Preserve the speaker's exact meaning. Output ONLY the formatted text with no explanation or quotes.");
    Some(parts.join(" "))
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DictationPlan {
    pub effective_model_id: String,
    pub merged_vocabulary: Vec<String>,
    pub output_style: OutputStyle,
    pub cursor_category: CursorAppCategory,
    pub strip_fillers: bool,
    pub style_instruction: Option<String>,
    pub prefer_cloud: bool,
    pub battery_saver_active: bool,
}

impl DictationPlan {
    /// Returns true only when a cloud LLM post-formatting round-trip is actually needed.
    /// `OutputStyle::Romanized` alone is handled offline in <0.1 ms by `crate::romanize`,
    /// avoiding an unnecessary network hop.
    pub fn needs_cloud_formatting(&self) -> bool {
        self.cursor_category != CursorAppCategory::General
            || self.output_style == OutputStyle::CleanBangla
    }
}

pub fn resolve_dictation_plan(
    settings: &AppSettings,
    has_api_key: bool,
    installed_model_ids: &[String],
    window_info: &ActiveWindowInfo,
    power_status: PowerStatus,
) -> DictationPlan {
    let merged_vocabulary =
        merge_vocabulary(&settings.custom_vocabulary, &settings.active_vocab_packs);

    let cursor_category = if settings.cursor_mode_enabled {
        if window_info.category != CursorAppCategory::General {
            window_info.category
        } else {
            classify_active_window(window_info)
        }
    } else {
        CursorAppCategory::General
    };
    let strip_fillers =
        settings.cursor_mode_enabled && cursor_category == CursorAppCategory::Email;

    let battery_saver_active = settings.battery_saver && power_status.on_battery;
    let prefer_cloud = match settings.mode {
        TranscriptionMode::Cloud => has_api_key,
        TranscriptionMode::Auto => has_api_key,
        TranscriptionMode::Local => false,
    };

    let mut effective_model_id = settings.local_model_id.clone();
    if battery_saver_active {
        if let Some(lighter) =
            crate::models::lighter_battery_fallback(&effective_model_id, installed_model_ids)
        {
            effective_model_id = lighter;
        }
    }

    let style_instruction = build_style_instruction(settings.output_style, cursor_category);

    DictationPlan {
        effective_model_id,
        merged_vocabulary,
        output_style: settings.output_style,
        cursor_category,
        strip_fillers,
        style_instruction,
        prefer_cloud,
        battery_saver_active,
    }
}

#[cfg(windows)]
pub fn detect_foreground_window() -> ActiveWindowInfo {
    use windows_sys::Win32::Foundation::CloseHandle;
    use windows_sys::Win32::System::Threading::{
        OpenProcess, QueryFullProcessImageNameW, PROCESS_QUERY_LIMITED_INFORMATION,
    };
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        GetForegroundWindow, GetWindowTextW, GetWindowThreadProcessId,
    };

    unsafe {
        let hwnd = GetForegroundWindow();
        if hwnd.is_null() {
            return ActiveWindowInfo::default();
        }
        let mut pid: u32 = 0;
        GetWindowThreadProcessId(hwnd, &mut pid);
        if pid == 0 {
            return ActiveWindowInfo::default();
        }
        let handle = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
        if handle.is_null() {
            return ActiveWindowInfo::default();
        }

        let mut buf = [0u16; 512];
        let mut len = buf.len() as u32;
        let ok = QueryFullProcessImageNameW(handle, 0, buf.as_mut_ptr(), &mut len);
        CloseHandle(handle);

        if ok == 0 || len == 0 {
            return ActiveWindowInfo::default();
        }

        let full_path = String::from_utf16_lossy(&buf[..len as usize]);
        let name = full_path
            .rsplit(['\\', '/'])
            .next()
            .unwrap_or(&full_path)
            .to_string();

        let mut title_buf = [0u16; 512];
        let title_len = GetWindowTextW(hwnd, title_buf.as_mut_ptr(), title_buf.len() as i32);
        let window_title = if title_len > 0 {
            let decoded = String::from_utf16_lossy(&title_buf[..title_len as usize]);
            let trimmed = decoded.trim();
            if trimmed.is_empty() {
                None
            } else {
                Some(trimmed.to_string())
            }
        } else {
            None
        };

        let mut info = ActiveWindowInfo {
            process_name: Some(name),
            window_title,
            category: CursorAppCategory::General,
        };
        info.category = classify_active_window(&info);
        info
    }
}

#[cfg(not(windows))]
pub fn detect_foreground_window() -> ActiveWindowInfo {
    ActiveWindowInfo::default()
}

#[cfg(windows)]
pub fn detect_power_status() -> PowerStatus {
    use windows_sys::Win32::System::Power::{GetSystemPowerStatus, SYSTEM_POWER_STATUS};

    unsafe {
        let mut status: SYSTEM_POWER_STATUS = std::mem::zeroed();
        if GetSystemPowerStatus(&mut status) == 0 {
            return PowerStatus::default();
        }
        let on_battery = status.ACLineStatus == 0;
        let battery_percent = if status.BatteryLifePercent <= 100 {
            Some(status.BatteryLifePercent)
        } else {
            None
        };
        PowerStatus {
            on_battery,
            battery_percent,
        }
    }
}

#[cfg(not(windows))]
pub fn detect_power_status() -> PowerStatus {
    PowerStatus::default()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn exposes_four_lowercase_bd_vocab_packs() {
        assert_eq!(VOCAB_PACKS.len(), 4);
        let ids: Vec<&str> = VOCAB_PACKS.iter().map(|p| p.id).collect();
        assert_eq!(
            ids,
            vec![
                "tech_dev",
                "freelancing_upwork",
                "dhaka_uni_slang",
                "bd_proper_nouns"
            ]
        );
        for pack in VOCAB_PACKS {
            assert!(
                !pack.label.chars().any(|c| c.is_ascii_uppercase()),
                "pack label must be lowercase: {}",
                pack.label
            );
            assert!(!pack.terms.is_empty());
        }
    }

    #[test]
    fn merges_vocabulary_preserving_user_terms_first_deduping_case_insensitively_and_capping_at_1000() {
        let user = vec![
            "  react  ".to_string(),
            "MyCustomTerm".to_string(),
            "REACT".to_string(),
            "   ".to_string(),
        ];
        let packs = vec![
            "tech_dev".to_string(),
            "unknown_pack".to_string(),
            "bd_proper_nouns".to_string(),
        ];

        let merged = merge_vocabulary(&user, &packs);
        assert_eq!(merged[0], "react");
        assert_eq!(merged[1], "MyCustomTerm");
        // "React" from tech_dev must be deduped against user's "react"
        assert_eq!(
            merged
                .iter()
                .filter(|t| t.eq_ignore_ascii_case("react"))
                .count(),
            1
        );
        assert!(merged.contains(&"TypeScript".to_string()));
        assert!(merged.contains(&"ঢাকা".to_string()));
        // User input vector was never mutated
        assert_eq!(user.len(), 4);

        // Cap at 1000 terms
        let huge_user: Vec<String> = (0..1200).map(|i| format!("term_{i}")).collect();
        let capped = merge_vocabulary(&huge_user, &["tech_dev".to_string()]);
        assert_eq!(capped.len(), MAX_VOCABULARY_TERMS);
        assert_eq!(capped[0], "term_0");
        assert_eq!(capped[999], "term_999");
    }

    #[test]
    fn classifies_foreground_windows_processes_into_cursor_categories() {
        assert_eq!(
            classify_process_name(Some("C:\\Users\\a\\AppData\\Discord.exe")),
            CursorAppCategory::Chat
        );
        assert_eq!(
            classify_process_name(Some("WhatsApp.Root.exe")),
            CursorAppCategory::Chat
        );
        assert_eq!(
            classify_process_name(Some("Telegram.exe")),
            CursorAppCategory::Chat
        );
        assert_eq!(
            classify_process_name(Some("ms-teams.exe")),
            CursorAppCategory::Chat
        );
        assert_eq!(
            classify_process_name(Some("Instagram.exe")),
            CursorAppCategory::Chat
        );

        assert_eq!(
            classify_process_name(Some("Notion.exe")),
            CursorAppCategory::Document
        );
        assert_eq!(
            classify_process_name(Some("WINWORD.EXE")),
            CursorAppCategory::Document
        );
        assert_eq!(
            classify_process_name(Some("Obsidian.exe")),
            CursorAppCategory::Document
        );
        assert_eq!(
            classify_process_name(Some("Code.exe")),
            CursorAppCategory::Document
        );
        assert_eq!(
            classify_process_name(Some("Cursor.exe")),
            CursorAppCategory::Document
        );

        assert_eq!(
            classify_process_name(Some("OUTLOOK.EXE")),
            CursorAppCategory::Email
        );
        assert_eq!(
            classify_process_name(Some("olk.exe")),
            CursorAppCategory::Email
        );
        assert_eq!(
            classify_process_name(Some("thunderbird.exe")),
            CursorAppCategory::Email
        );
        assert_eq!(
            classify_process_name(Some("HxMail.exe")),
            CursorAppCategory::Email
        );

        assert_eq!(
            classify_process_name(Some("chrome.exe")),
            CursorAppCategory::General
        );
        assert_eq!(classify_process_name(None), CursorAppCategory::General);
    }

    #[test]
    fn strips_english_and_bangla_fillers_without_mangling_real_words() {
        assert_eq!(
            strip_filler_words("Um, I think, uh, basically we should, মানে, ship it today."),
            "I think, we should, ship it today."
        );
        assert_eq!(
            strip_filler_words("Erm, এটা মানে খুবই ভালো হয়েছে।"),
            "এটা খুবই ভালো হয়েছে।"
        );
        assert_eq!(
            strip_filler_words("Hello, um."),
            "Hello."
        );
        assert_eq!(
            strip_filler_words("We should, um"),
            "We should"
        );
        assert_eq!(
            strip_filler_words("আমি যাব, মানে।"),
            "আমি যাব।"
        );
        // Must NOT mangle substrings inside real English or Bangla words
        assert_eq!(
            strip_filler_words("umbrella summary human autumn term সম্মানে অপমানে মানেন"),
            "umbrella summary human autumn term সম্মানে অপমানে মানেন"
        );
    }

    #[test]
    fn battery_saver_routes_heavy_local_model_to_lighter_installed_whisper_without_mutating_settings() {
        let settings = AppSettings {
            mode: TranscriptionMode::Local,
            local_model_id: "gemma-4-e2b-audio".to_string(),
            battery_saver: true,
            ..AppSettings::default()
        };
        let installed = vec![
            "gemma-4-e2b-audio".to_string(),
            "bengaliai-whisper-medium".to_string(),
            "large-v3-turbo-q5_0".to_string(),
        ];

        // On AC power -> keep configured Gemma 4
        let ac_plan = resolve_dictation_plan(
            &settings,
            true,
            &installed,
            &ActiveWindowInfo::default(),
            PowerStatus {
                on_battery: false,
                battery_percent: Some(100),
            },
        );
        assert_eq!(ac_plan.effective_model_id, "gemma-4-e2b-audio");
        assert!(!ac_plan.battery_saver_active);

        // On battery -> prefer large-v3-turbo-q5_0 over bengaliai-whisper-medium
        let batt_plan = resolve_dictation_plan(
            &settings,
            true,
            &installed,
            &ActiveWindowInfo::default(),
            PowerStatus {
                on_battery: true,
                battery_percent: Some(64),
            },
        );
        assert_eq!(batt_plan.effective_model_id, "large-v3-turbo-q5_0");
        assert!(batt_plan.battery_saver_active);
        // Saved settings must remain untouched
        assert_eq!(settings.local_model_id, "gemma-4-e2b-audio");

        // When only small-en-q5_1 and bengaliai-whisper-medium are installed for a CodeSwitch model,
        // Battery Saver must pick bengaliai-whisper-medium and NEVER route Bangla/CodeSwitch to small-en-q5_1.
        let fallback_installed = vec![
            "large-v3-q5_0".to_string(),
            "small-en-q5_1".to_string(),
            "bengaliai-whisper-medium".to_string(),
        ];
        let v3_settings = AppSettings {
            mode: TranscriptionMode::Local,
            local_model_id: "large-v3-q5_0".to_string(),
            battery_saver: true,
            ..AppSettings::default()
        };
        let v3_batt = resolve_dictation_plan(
            &v3_settings,
            false,
            &fallback_installed,
            &ActiveWindowInfo::default(),
            PowerStatus {
                on_battery: true,
                battery_percent: Some(40),
            },
        );
        assert_eq!(v3_batt.effective_model_id, "bengaliai-whisper-medium");

        // If ONLY small-en-q5_1 is installed alongside a Bangla/CodeSwitch model, stay on the user's model.
        let english_only_fallback = vec![
            "large-v3-q5_0".to_string(),
            "bengaliai-whisper-medium-f16".to_string(),
            "small-en-q5_1".to_string(),
        ];
        let v3_no_en_downgrade = resolve_dictation_plan(
            &v3_settings,
            false,
            &english_only_fallback,
            &ActiveWindowInfo::default(),
            PowerStatus {
                on_battery: true,
                battery_percent: Some(35),
            },
        );
        assert_eq!(v3_no_en_downgrade.effective_model_id, "large-v3-q5_0");

        let bangla_f16_settings = AppSettings {
            mode: TranscriptionMode::Local,
            local_model_id: "bengaliai-whisper-medium-f16".to_string(),
            battery_saver: true,
            ..AppSettings::default()
        };
        let bn_no_en_downgrade = resolve_dictation_plan(
            &bangla_f16_settings,
            false,
            &english_only_fallback,
            &ActiveWindowInfo::default(),
            PowerStatus {
                on_battery: true,
                battery_percent: Some(35),
            },
        );
        assert_eq!(
            bn_no_en_downgrade.effective_model_id,
            "bengaliai-whisper-medium-f16"
        );

        // EnglishOnly heavy model (distil-large-v3.5) DOES route to small-en-q5_1 on battery.
        let distil_settings = AppSettings {
            mode: TranscriptionMode::Local,
            local_model_id: "distil-large-v3.5".to_string(),
            battery_saver: true,
            ..AppSettings::default()
        };
        let distil_batt = resolve_dictation_plan(
            &distil_settings,
            false,
            &[
                "distil-large-v3.5".to_string(),
                "small-en-q5_1".to_string(),
                "large-v3-turbo-q5_0".to_string(),
            ],
            &ActiveWindowInfo::default(),
            PowerStatus {
                on_battery: true,
                battery_percent: Some(35),
            },
        );
        assert_eq!(distil_batt.effective_model_id, "small-en-q5_1");

        // When no lighter model is installed, keep selected model cleanly
        let only_heavy = vec!["gemma-4-e2b-audio".to_string()];
        let no_lighter = resolve_dictation_plan(
            &settings,
            false,
            &only_heavy,
            &ActiveWindowInfo::default(),
            PowerStatus {
                on_battery: true,
                battery_percent: Some(30),
            },
        );
        assert_eq!(no_lighter.effective_model_id, "gemma-4-e2b-audio");
    }

    #[test]
    fn classifies_browser_hosted_web_apps_by_window_title() {
        let ig_dm = ActiveWindowInfo {
            process_name: Some("chrome.exe".to_string()),
            window_title: Some("Instagram • Chats - Google Chrome".to_string()),
            category: CursorAppCategory::General,
        };
        assert_eq!(classify_active_window(&ig_dm), CursorAppCategory::Chat);

        let gdocs = ActiveWindowInfo {
            process_name: Some("msedge.exe".to_string()),
            window_title: Some("Q3 Proposal - Google Docs - Microsoft Edge".to_string()),
            category: CursorAppCategory::General,
        };
        assert_eq!(classify_active_window(&gdocs), CursorAppCategory::Document);

        let gmail = ActiveWindowInfo {
            process_name: Some("firefox.exe".to_string()),
            window_title: Some("Inbox (4) - team@kotha.app - Gmail — Mozilla Firefox".to_string()),
            category: CursorAppCategory::General,
        };
        assert_eq!(classify_active_window(&gmail), CursorAppCategory::Email);

        let ordinary_tab = ActiveWindowInfo {
            process_name: Some("brave.exe".to_string()),
            window_title: Some("Rust std::path - Brave".to_string()),
            category: CursorAppCategory::General,
        };
        assert_eq!(
            classify_active_window(&ordinary_tab),
            CursorAppCategory::General
        );

        // Non-browser executables should not trigger browser title matching.
        let non_browser = ActiveWindowInfo {
            process_name: Some("explorer.exe".to_string()),
            window_title: Some("gmail backup".to_string()),
            category: CursorAppCategory::General,
        };
        assert_eq!(
            classify_active_window(&non_browser),
            CursorAppCategory::General
        );
    }

    #[test]
    fn resolves_cursor_mode_and_output_style_formatting_plan() {
        let mut settings = AppSettings {
            output_style: OutputStyle::MixedScript,
            cursor_mode_enabled: false,
            ..AppSettings::default()
        };
        let outlook = ActiveWindowInfo {
            process_name: Some("outlook.exe".to_string()),
            window_title: None,
            category: CursorAppCategory::Email,
        };

        // Cursor mode off + MixedScript -> no extra cloud formatting, no filler stripping
        let default_plan = resolve_dictation_plan(
            &settings,
            true,
            &[],
            &outlook,
            PowerStatus::default(),
        );
        assert_eq!(default_plan.cursor_category, CursorAppCategory::General);
        assert!(!default_plan.strip_fillers);
        assert!(!default_plan.needs_cloud_formatting());
        assert!(default_plan.prefer_cloud);

        // Cursor mode on + Outlook -> Email category + strip_fillers + formatting instruction
        settings.cursor_mode_enabled = true;
        let email_plan = resolve_dictation_plan(
            &settings,
            true,
            &[],
            &outlook,
            PowerStatus::default(),
        );
        assert_eq!(email_plan.cursor_category, CursorAppCategory::Email);
        assert!(email_plan.strip_fillers);
        assert!(email_plan.needs_cloud_formatting());
        assert!(email_plan
            .style_instruction
            .as_deref()
            .unwrap()
            .contains("email"));

        // Output style Romanized with General app -> handled offline in <0.1ms (no cloud LLM hop)
        settings.cursor_mode_enabled = false;
        settings.output_style = OutputStyle::Romanized;
        let rom_plan = resolve_dictation_plan(
            &settings,
            true,
            &[],
            &ActiveWindowInfo::default(),
            PowerStatus::default(),
        );
        assert!(!rom_plan.needs_cloud_formatting());
        assert!(!rom_plan.strip_fillers);
        assert!(rom_plan
            .style_instruction
            .as_deref()
            .unwrap()
            .contains("romanized"));

        // Output style CleanBangla with General app -> still requests cloud formatting
        settings.output_style = OutputStyle::CleanBangla;
        let clean_plan = resolve_dictation_plan(
            &settings,
            true,
            &[],
            &ActiveWindowInfo::default(),
            PowerStatus::default(),
        );
        assert!(clean_plan.needs_cloud_formatting());
    }

    #[test]
    fn lists_vocab_pack_metadata_derived_from_canonical_table() {
        let packs = list_vocab_packs();
        assert_eq!(packs.len(), VOCAB_PACKS.len());
        for (info, raw) in packs.iter().zip(VOCAB_PACKS.iter()) {
            assert_eq!(info.id, raw.id);
            assert_eq!(info.label, raw.label);
            assert_eq!(info.count, raw.terms.len());
            assert!(!info.hint.is_empty());
            assert!(!info.hint.chars().any(|c| c.is_ascii_uppercase()));
        }
        assert!(packs[0].hint.contains("react"));
        assert!(packs[0].hint.contains("কোড"));
    }
}
