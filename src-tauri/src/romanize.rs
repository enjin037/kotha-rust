//! Deterministic, sub-millisecond Bangladeshi Bengali (`বাংলা`) to natural
//! Latin-script romanized Bengali ("Banglish") transliterator.
//!
//! Runs 100% offline across all transcription tiers (Cloud Live, Cloud Unary,
//! Local Whisper, and Local Gemma 4) so `OutputStyle::Romanized` never leaks
//! native `বাংলা` script and incurs zero network latency.

use unicode_normalization::UnicodeNormalization;

const HASANTA: char = '\u{09CD}';
const CHANDRABINDU: char = '\u{0981}';
const ANUSVARA: char = '\u{0982}';
const VISARGA: char = '\u{0983}';
const NUKTA: char = '\u{09BC}';
const DARI: char = '\u{0964}';
const DOUBLE_DARI: char = '\u{0965}';

const RRA: char = '\u{09DC}'; // ড়
const RHA: char = '\u{09DD}'; // ঢ়
const YYA: char = '\u{09DF}'; // য়

fn is_bangla_letter(c: char) -> bool {
    matches!(c, '\u{0980}'..='\u{09FF}')
}

fn is_bangla_consonant(c: char) -> bool {
    matches!(c, 'ক'..='হ' | RRA | RHA | YYA | 'ৎ')
}

fn is_bangla_kar(c: char) -> bool {
    matches!(
        c,
        'া' | 'ি' | 'ী' | 'ু' | 'ূ' | 'ৃ' | 'ে' | 'ৈ' | 'ো' | 'ৌ' | '\u{09D7}'
    )
}

fn independent_vowel(c: char) -> Option<&'static str> {
    match c {
        'অ' => Some("o"),
        'আ' => Some("a"),
        'ই' | 'ঈ' => Some("i"),
        'উ' | 'ঊ' => Some("u"),
        'ঋ' => Some("ri"),
        'এ' => Some("e"),
        'ঐ' => Some("oi"),
        'ও' => Some("o"),
        'ঔ' => Some("ou"),
        _ => None,
    }
}

fn kar_vowel(c: char) -> Option<&'static str> {
    match c {
        'া' => Some("a"),
        'ি' | 'ী' => Some("i"),
        'ু' | 'ূ' => Some("u"),
        'ৃ' => Some("ri"),
        'ে' => Some("e"),
        'ৈ' => Some("oi"),
        'ো' => Some("o"),
        'ৌ' => Some("ou"),
        _ => None,
    }
}

fn consonant_latin(c: char) -> Option<&'static str> {
    match c {
        'ক' => Some("k"),
        'খ' => Some("kh"),
        'গ' => Some("g"),
        'ঘ' => Some("gh"),
        'ঙ' => Some("ng"),
        'চ' => Some("ch"),
        'ছ' => Some("chh"),
        'জ' => Some("j"),
        'ঝ' => Some("jh"),
        'ঞ' => Some("n"),
        'ট' => Some("t"),
        'ঠ' => Some("th"),
        'ড' => Some("d"),
        'ঢ' => Some("dh"),
        'ণ' => Some("n"),
        'ত' => Some("t"),
        'থ' => Some("th"),
        'দ' => Some("d"),
        'ধ' => Some("dh"),
        'ন' => Some("n"),
        'প' => Some("p"),
        'ফ' => Some("f"),
        'ব' => Some("b"),
        'ভ' => Some("bh"),
        'ম' => Some("m"),
        'য' => Some("j"),
        'র' => Some("r"),
        'ল' => Some("l"),
        'শ' | 'ষ' => Some("sh"),
        'স' => Some("s"),
        'হ' => Some("h"),
        RRA => Some("r"),
        RHA => Some("rh"),
        YYA => Some("y"),
        'ৎ' => Some("t"),
        _ => None,
    }
}

fn bangla_digit(c: char) -> Option<char> {
    match c {
        '০' => Some('0'),
        '১' => Some('1'),
        '২' => Some('2'),
        '৩' => Some('3'),
        '৪' => Some('4'),
        '৫' => Some('5'),
        '৬' => Some('6'),
        '৭' => Some('7'),
        '৮' => Some('8'),
        '৯' => Some('9'),
        _ => None,
    }
}

#[derive(Debug, Clone)]
enum SyllableUnit {
    Vowel(String),
    Consonant {
        latin: String,
        kar: Option<String>,
        from_conjunct: bool,
        is_khanda_ta: bool,
    },
    Modifier(String),
    Literal(char),
}

impl SyllableUnit {
    fn is_bare_consonant(&self) -> bool {
        matches!(
            self,
            Self::Consonant {
                kar: None,
                is_khanda_ta: false,
                ..
            }
        )
    }

    fn has_explicit_vowel(&self) -> bool {
        matches!(
            self,
            Self::Vowel(_) | Self::Consonant { kar: Some(_), .. }
        )
    }
}

/// Collapse `ড/ঢ/য + NUKTA` into single codepoints (`\u{09DC}`, `\u{09DD}`, `\u{09DF}`)
/// because Unicode NFC keeps Bengali nukta consonants decomposed.
fn normalize_bangla_chars(word: &str) -> Vec<char> {
    let raw: Vec<char> = word.nfc().collect();
    let mut out = Vec::with_capacity(raw.len());
    let mut idx = 0;
    while idx < raw.len() {
        if idx + 1 < raw.len() && raw[idx + 1] == NUKTA {
            match raw[idx] {
                'ড' => {
                    out.push(RRA);
                    idx += 2;
                    continue;
                }
                'ঢ' => {
                    out.push(RHA);
                    idx += 2;
                    continue;
                }
                'য' => {
                    out.push(YYA);
                    idx += 2;
                    continue;
                }
                _ => {}
            }
        }
        out.push(raw[idx]);
        idx += 1;
    }
    out
}

/// Romanize a single contiguous Bangla word using natural Bangladeshi colloquial
/// Banglish spelling and Bengali schwa-deletion rules.
fn romanize_bangla_word(word: &str) -> String {
    let chars = normalize_bangla_chars(word);
    let len = chars.len();
    let mut units: Vec<SyllableUnit> = Vec::with_capacity(len);
    let mut i = 0;

    while i < len {
        let ch = chars[i];

        if let Some(d) = bangla_digit(ch) {
            units.push(SyllableUnit::Literal(d));
            i += 1;
            continue;
        }

        if ch == CHANDRABINDU || ch == NUKTA {
            i += 1;
            continue;
        }
        if ch == ANUSVARA {
            units.push(SyllableUnit::Modifier("ng".to_string()));
            i += 1;
            continue;
        }
        if ch == VISARGA {
            units.push(SyllableUnit::Modifier("h".to_string()));
            i += 1;
            continue;
        }

        // Special word-initial "অ্যা" -> "a" (e.g., অ্যাসাইনমেন্ট -> asainment)
        if ch == 'অ'
            && i + 3 < len
            && chars[i + 1] == HASANTA
            && chars[i + 2] == 'য'
            && chars[i + 3] == 'া'
        {
            units.push(SyllableUnit::Vowel("a".to_string()));
            i += 4;
            continue;
        }

        if let Some(v) = independent_vowel(ch) {
            units.push(SyllableUnit::Vowel(v.to_string()));
            i += 1;
            continue;
        }

        if is_bangla_consonant(ch) {
            let at_word_start = units.is_empty();
            let mut cluster = String::new();
            let mut from_conjunct = false;
            let is_khanda_ta = ch == 'ৎ';

            // Collect a consonant or hasanta-joined consonant cluster
            let mut cluster_chars = vec![ch];
            i += 1;
            while i + 1 < len && chars[i] == HASANTA && is_bangla_consonant(chars[i + 1]) {
                from_conjunct = true;
                cluster_chars.push(chars[i + 1]);
                i += 2;
            }
            // Consume any trailing lone hasanta (explicit halant kills inherent vowel)
            let trailing_hasanta = i < len && chars[i] == HASANTA;
            if trailing_hasanta {
                i += 1;
            }

            // Consume optional vowel sign (kar)
            let mut kar: Option<String> = None;
            if i < len && is_bangla_kar(chars[i]) {
                if let Some(kv) = kar_vowel(chars[i]) {
                    kar = Some(kv.to_string());
                }
                i += 1;
            }
            // Ignore chandrabindu immediately following the kar
            if i < len && chars[i] == CHANDRABINDU {
                i += 1;
            }

            // Translate the consonant cluster with Bangladeshi colloquial rules
            match cluster_chars.as_slice() {
                ['ক', 'ষ'] => {
                    cluster.push_str(if at_word_start { "kh" } else { "kkh" });
                }
                ['জ', 'ঞ'] => {
                    cluster.push_str(if at_word_start { "g" } else { "gg" });
                }
                [c1, 'য'] => {
                    // J-phala: at word start with 'া' -> C + "ya" (হ্যাঁ -> hya, ক্যাম্পাস -> kyampas)
                    // Mid-word without 'া' -> geminate C (সত্য -> shotto, অন্য -> onno)
                    let base = consonant_latin(*c1).unwrap_or("");
                    if kar.as_deref() == Some("a") || at_word_start {
                        cluster.push_str(base);
                        cluster.push('y');
                    } else {
                        cluster.push_str(base);
                        cluster.push_str(base);
                    }
                }
                [c1, 'ব'] if *c1 != 'ম' && *c1 != 'গ' && *c1 != 'দ' => {
                    // B-phala: silent at word start (স্বাধীন -> shadhin, দ্ব -> d),
                    // geminates mid-word (বিশ্ব -> bishsho).
                    let base = consonant_latin(*c1).unwrap_or("");
                    cluster.push_str(base);
                    if !at_word_start {
                        cluster.push_str(base);
                    }
                }
                _ => {
                    for &cc in &cluster_chars {
                        if let Some(lat) = consonant_latin(cc) {
                            cluster.push_str(lat);
                        }
                    }
                }
            }

            units.push(SyllableUnit::Consonant {
                latin: cluster,
                kar: if trailing_hasanta {
                    Some(String::new())
                } else {
                    kar
                },
                from_conjunct,
                is_khanda_ta,
            });
            continue;
        }

        // Stray kar or unknown Bangla mark
        if let Some(kv) = kar_vowel(ch) {
            units.push(SyllableUnit::Vowel(kv.to_string()));
        } else {
            units.push(SyllableUnit::Literal(ch));
        }
        i += 1;
    }

    let mut out = String::with_capacity(word.len());
    let ulen = units.len();

    for idx in 0..ulen {
        match &units[idx] {
            SyllableUnit::Vowel(v) | SyllableUnit::Modifier(v) => out.push_str(v),
            SyllableUnit::Literal(c) => out.push(*c),
            SyllableUnit::Consonant {
                latin,
                kar,
                from_conjunct,
                is_khanda_ta,
            } => {
                out.push_str(latin);
                if let Some(k) = kar {
                    out.push_str(k);
                } else if !is_khanda_ta {
                    // Bengali inherent vowel ("o") & schwa-deletion heuristic:
                    let is_last = idx + 1 == ulen;
                    let is_first = idx == 0;
                    let next_is_final_bare =
                        idx + 2 == ulen && units[idx + 1].is_bare_consonant();
                    let next_has_vowel =
                        idx + 1 < ulen && units[idx + 1].has_explicit_vowel();
                    let prev_had_sound = idx > 0
                        && matches!(
                            units[idx - 1],
                            SyllableUnit::Vowel(_) | SyllableUnit::Consonant { .. }
                        );

                    let emit_o = if is_last {
                        // Word-final bare consonant drops 'o' unless it's a single-unit word
                        // or ends a conjunct (কষ্ট -> koshto, শব্দ -> shobdo).
                        ulen == 1 || *from_conjunct
                    } else if is_first || *from_conjunct || next_is_final_bare {
                        true
                    } else if prev_had_sound && next_has_vowel {
                        // Classic Bengali medial schwa deletion:
                        // আজকে -> ajke, করছি -> korchi, আপনি -> apni, বলতে -> bolte
                        false
                    } else {
                        true
                    };

                    if emit_o {
                        out.push('o');
                    }
                }
            }
        }
    }

    out
}

/// Convert any `বাংলা` script runs in `text` into natural Latin-script phonetic
/// Bengali while leaving English words, numbers, punctuation, and whitespace intact.
///
/// Runs in sub-millisecond time (< 0.1 ms for typical dictation utterances).
pub fn romanize_bangla_text(text: &str) -> String {
    if !text.chars().any(is_bangla_letter) && !text.contains(DARI) && !text.contains(DOUBLE_DARI) {
        return text.to_string();
    }

    let mut out = String::with_capacity(text.len());
    let mut bangla_run = String::new();

    for ch in text.chars() {
        if is_bangla_letter(ch) {
            bangla_run.push(ch);
        } else {
            if !bangla_run.is_empty() {
                out.push_str(&romanize_bangla_word(&bangla_run));
                bangla_run.clear();
            }
            match ch {
                DARI | DOUBLE_DARI => out.push('.'),
                other => out.push(other),
            }
        }
    }

    if !bangla_run.is_empty() {
        out.push_str(&romanize_bangla_word(&bangla_run));
    }

    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn preserves_pure_english_and_punctuation_unchanged() {
        let input = "Deploy the PR to production at 5:30 PM!";
        assert_eq!(romanize_bangla_text(input), input);
    }

    #[test]
    fn romanizes_common_bangladeshi_code_switched_sentences() {
        assert_eq!(
            romanize_bangla_text("আমি আজকে deploy করেছি।"),
            "ami ajke deploy korechhi."
        );
        assert_eq!(romanize_bangla_text("আমি যাবো"), "ami jabo");
        assert_eq!(romanize_bangla_text("কথা বলছি"), "kotha bolchhi");
        assert_eq!(romanize_bangla_text("ভালো কাজ"), "bhalo kaj");
        assert_eq!(romanize_bangla_text("আপনি কেমন আছেন?"), "apni kemon achhen?");
        assert_eq!(romanize_bangla_text("সময় নেই"), "somoy nei");
        assert_eq!(romanize_bangla_text("খবর কি"), "khobor ki");
        assert_eq!(romanize_bangla_text("ঢাকা বাংলা"), "dhaka bangla");
    }

    #[test]
    fn handles_conjuncts_digits_and_dari_cleanly() {
        assert_eq!(romanize_bangla_text("কষ্ট"), "koshto");
        assert_eq!(romanize_bangla_text("স্বাধীন"), "sadhin");
        assert_eq!(romanize_bangla_text("ক্ষমা"), "khoma");
        assert_eq!(romanize_bangla_text("২০২৬ সাল।"), "2026 sal.");
    }

    #[test]
    fn leaves_zero_bangla_unicode_characters_in_output() {
        let sample = "আসসালামু আলাইকুম ভাই, আজকের meeting এ React আর Rust backend নিয়ে কথা বলবো।";
        let out = romanize_bangla_text(sample);
        assert!(
            !out.chars().any(is_bangla_letter),
            "expected zero Bangla chars in romanized output, got: {out}"
        );
        assert!(out.contains("meeting"));
        assert!(out.contains("React"));
        assert!(out.contains("Rust"));
        assert!(out.contains("backend"));
    }
}
