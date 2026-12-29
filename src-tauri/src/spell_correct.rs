//! Deterministic Latin-only English Spell Corrector for code-switched local Whisper dictation.
//!
//! Adapted from `kayesFerdous/kotha` (`spike/src/correct.rs` + `spike/dict.tsv`),
//! MIT License — Copyright (c) kayesFerdous.
//!
//! Enforces `is_latin(token)` so any token containing a `বাংলা` Unicode codepoint
//! (`U+0980..=U+09FF`) is strictly unmodifiable by construction.

use std::sync::OnceLock;

/// Baked 50k English word frequency dictionary (`word\tzipf`), sorted lexicographically.
const DICT: &str = include_str!("../data/english_dict.tsv");

/// Below this zipf frequency a Latin token may be corrected; at or above it, never.
const KNOWN_FLOOR: f32 = 2.5;

/// Minimum zipf frequency advantage required before accepting a candidate replacement.
const MARGIN: f32 = 1.0;

static GLOBAL_CORRECTOR: OnceLock<Corrector> = OnceLock::new();

/// Edit distance budget scaled by token character length.
fn ed_budget(n: usize) -> usize {
    match n {
        0..=3 => 0,
        4..=5 => 1,
        _ => 2,
    }
}

/// Returns `true` iff `token` contains at least one ASCII letter and ZERO `বাংলা`
/// Unicode codepoints (`U+0980..=U+09FF`). Mixed-script tokens (e.g. `student-এর`)
/// return `false` and are never modified.
pub fn is_latin(token: &str) -> bool {
    let mut has_latin = false;
    for c in token.chars() {
        if ('\u{0980}'..='\u{09FF}').contains(&c) {
            return false;
        }
        has_latin |= c.is_ascii_alphabetic();
    }
    has_latin
}

struct Entry {
    word: &'static str,
    zipf: f32,
    len: usize,
}

pub struct Corrector {
    words: Vec<Entry>,
    floor: f32,
    margin: f32,
}

impl Default for Corrector {
    fn default() -> Self {
        Self::new()
    }
}

impl Corrector {
    pub fn new() -> Self {
        let words: Vec<Entry> = DICT
            .lines()
            .filter_map(|line| {
                let (word, zipf) = line.split_once('\t')?;
                Some(Entry {
                    word,
                    zipf: zipf.parse().ok()?,
                    len: word.chars().count(),
                })
            })
            .collect();

        debug_assert!(
            words.windows(2).all(|w| w[0].word < w[1].word),
            "english_dict.tsv must be sorted for binary search"
        );

        Self {
            words,
            floor: KNOWN_FLOOR,
            margin: MARGIN,
        }
    }

    fn zipf(&self, token: &str) -> f32 {
        match self.words.binary_search_by(|e| e.word.cmp(token)) {
            Ok(i) => self.words[i].zipf,
            Err(_) => 0.0,
        }
    }

    /// Return `token` unchanged, or a strictly better-supported English dictionary word.
    pub fn correct_token<'a>(&self, token: &'a str) -> &'a str {
        if !is_latin(token) {
            return token;
        }
        let here = self.zipf(token);
        if here >= self.floor {
            return token;
        }

        let n = token.chars().count();
        let budget = ed_budget(n);
        if budget == 0 {
            return token;
        }

        let mut best: Option<(&Entry, usize)> = None;
        for e in &self.words {
            if e.len.abs_diff(n) > budget || e.word == token {
                continue;
            }
            let Some(d) = levenshtein_within(token, e.word, budget) else {
                continue;
            };
            let better = match best {
                None => true,
                Some((b, bd)) => d < bd || (d == bd && e.zipf > b.zipf),
            };
            if better {
                best = Some((e, d));
            }
        }

        match best {
            Some((e, _)) if e.zipf - here >= self.margin => e.word,
            _ => token,
        }
    }

    /// Correct misspelled Latin-only English words in code-switched dictation while
    /// preserving all `বাংলা` text, punctuation, and casing.
    pub fn correct_text(&self, text: &str) -> String {
        let mut out = String::with_capacity(text.len());
        for (i, tok) in text.split_whitespace().enumerate() {
            if i > 0 {
                out.push(' ');
            }
            let head = tok.len() - tok.trim_start_matches(|c: char| !c.is_alphanumeric()).len();
            let tail = tok.len() - tok.trim_end_matches(|c: char| !c.is_alphanumeric()).len();
            if head + tail >= tok.len() {
                out.push_str(tok);
                continue;
            }
            let core = &tok[head..tok.len() - tail];

            if core.is_empty() || !is_latin(core) {
                out.push_str(tok);
                continue;
            }
            let lower = core.to_lowercase();
            let fixed = self.correct_token(&lower);

            out.push_str(&tok[..head]);
            if fixed == lower {
                out.push_str(core);
            } else {
                out.push_str(&recase(core, fixed));
            }
            out.push_str(&tok[tok.len() - tail..]);
        }
        out
    }
}

/// Apply the process-wide lazy Spell Corrector to a transcript string.
pub fn correct_text(text: &str) -> String {
    if text.trim().is_empty() {
        return text.to_string();
    }
    GLOBAL_CORRECTOR
        .get_or_init(Corrector::new)
        .correct_text(text)
}

fn recase(original: &str, fixed: &str) -> String {
    let mut chars = original.chars();
    let first_upper = chars.next().is_some_and(char::is_uppercase);
    let rest_upper = chars.clone().count() > 0 && chars.all(char::is_uppercase);

    match (first_upper, rest_upper) {
        (true, true) => fixed.to_uppercase(),
        (true, false) => {
            let mut c = fixed.chars();
            match c.next() {
                Some(f) => f.to_uppercase().collect::<String>() + c.as_str(),
                None => String::new(),
            }
        }
        _ => fixed.to_string(),
    }
}

fn levenshtein_within(a: &str, b: &str, max: usize) -> Option<usize> {
    let a: Vec<char> = a.chars().collect();
    let b: Vec<char> = b.chars().collect();
    if a.len().abs_diff(b.len()) > max {
        return None;
    }

    let mut prev: Vec<usize> = (0..=b.len()).collect();
    let mut cur = vec![0usize; b.len() + 1];

    for (i, &ca) in a.iter().enumerate() {
        cur[0] = i + 1;
        let mut row_min = cur[0];
        for (j, &cb) in b.iter().enumerate() {
            let sub = prev[j] + usize::from(ca != cb);
            cur[j + 1] = sub.min(prev[j + 1] + 1).min(cur[j] + 1);
            row_min = row_min.min(cur[j + 1]);
        }
        if row_min > max {
            return None;
        }
        std::mem::swap(&mut prev, &mut cur);
    }
    (prev[b.len()] <= max).then_some(prev[b.len()])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn enforces_latin_only_invariant_and_dictionary_guarantees() {
        let c = Corrector::new();

        assert_eq!(c.correct_token("footbal"), "football");
        assert_eq!(c.correct_token("examp"), "exam");
        assert_eq!(c.correct_token("annother"), "another");
        assert_eq!(c.correct_token("colloberation"), "collaboration");

        // Non-negotiable: Bengali and mixed-script tokens are unmodifiable by construction.
        for t in ["আমি", "ফাংশন", "গ্রামার", "এর", "student-এর"] {
            assert!(!is_latin(t));
            assert_eq!(c.correct_token(t), t);
        }

        // Known real English words & short tokens stay untouched.
        for t in ["then", "hand", "band", "form", "meal", "meeting", "mill", "hal", "gim"] {
            assert_eq!(c.correct_token(t), t);
        }

        // Beyond edit-distance ceiling abstains cleanly.
        assert_eq!(c.correct_token("ambacerer"), "ambacerer");
    }

    #[test]
    fn corrects_mixed_script_lines_preserving_bangla_punctuation_and_casing() {
        assert_eq!(
            correct_text("আমার footbal টা weak"),
            "আমার football টা weak"
        );
        assert_eq!(
            correct_text("hello footbal, আমি examp দিব।"),
            "hello football, আমি exam দিব।"
        );
        assert_eq!(
            correct_text("Footbal FOOTBAL Meeting"),
            "Football FOOTBALL Meeting"
        );
        assert_eq!(correct_text("আমি ভালো আছি।"), "আমি ভালো আছি।");
    }

    #[test]
    fn levenshtein_respects_edit_budget_cutoff() {
        assert_eq!(levenshtein_within("kitten", "sitting", 3), Some(3));
        assert_eq!(levenshtein_within("kitten", "sitting", 2), None);
        assert_eq!(levenshtein_within("abc", "abc", 0), Some(0));
    }
}
