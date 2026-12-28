//! Pure-Rust Avro / Ridmik phonetic engine and deterministic word-boundary key-event state machine.

use std::borrow::Cow;

const HASANTA: char = '\u{09CD}';

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BoundaryKey {
    Space,
    Enter,
    Punctuation(char),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum KeyEvent {
    Char(char),
    Backspace,
    Boundary(BoundaryKey),
    Reset,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum KeyAction {
    SendBackspaces(usize),
    SendUnicode(String),
}

const MAX_WORD_BUFFER_LEN: usize = 64;

#[derive(Debug, Default)]
pub struct PhoneticSession {
    buffer: String,
}

impl PhoneticSession {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn on_key(&mut self, event: KeyEvent) -> Vec<KeyAction> {
        match event {
            KeyEvent::Char(ch) => {
                if self.buffer.len() >= MAX_WORD_BUFFER_LEN {
                    self.buffer.clear();
                }
                self.buffer.push(ch);
                Vec::new()
            }
            KeyEvent::Backspace => {
                self.buffer.pop();
                Vec::new()
            }
            KeyEvent::Reset => {
                self.buffer.clear();
                Vec::new()
            }
            KeyEvent::Boundary(boundary) => {
                let word = std::mem::take(&mut self.buffer);
                let mut actions = Vec::new();
                if !word.is_empty() {
                    let converted = convert_word(&word);
                    if converted != word {
                        actions.push(KeyAction::SendBackspaces(word.chars().count()));
                        actions.push(KeyAction::SendUnicode(converted));
                    }
                }
                if boundary == BoundaryKey::Punctuation('.') {
                    actions.push(KeyAction::SendUnicode("।".to_string()));
                }
                actions
            }
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum PrevKind {
    Start,
    JoinableConsonant,
    NonJoiningConsonant,
    Hasanta,
    Vowel,
    Other,
}

impl PrevKind {
    fn accepts_kar(self) -> bool {
        matches!(self, Self::JoinableConsonant | Self::NonJoiningConsonant)
    }
}

/// Curated Bangladeshi colloquial exception dictionary checked before general Avro rules.
fn lookup_colloquial_override(word: &str) -> Option<&'static str> {
    let lookup_key: Cow<'_, str> = if word.bytes().all(|b| !b.is_ascii_uppercase()) {
        Cow::Borrowed(word)
    } else if matches!(word, "Dhaka" | "Bangla" | "Bangladesh") {
        Cow::Owned(word.to_ascii_lowercase())
    } else {
        // Allow sentence-initial capitalization when the first letter is not Avro case-sensitive
        // (Avro-sensitive starters: C, D, I, N, O, R, S, T, U, Z).
        let mut chars = word.chars();
        let first = chars.next()?;
        let rest_lower = chars.all(|c| !c.is_ascii_uppercase());
        if rest_lower
            && matches!(
                first,
                'A' | 'B' | 'E' | 'F' | 'G' | 'H' | 'J' | 'K' | 'L' | 'M' | 'P' | 'Q' | 'V' | 'W'
                    | 'X'
            )
        {
            Cow::Owned(word.to_ascii_lowercase())
        } else {
            return None;
        }
    };

    match lookup_key.as_ref() {
        "pechalo" => Some("প্যাঁচালো"),
        "ami" => Some("আমি"),
        "tumi" => Some("তুমি"),
        "apni" => Some("আপনি"),
        "bhalo" | "valo" => Some("ভালো"),
        "kemon" => Some("কেমন"),
        "kotha" => Some("কথা"),
        "bangla" => Some("বাংলা"),
        "bangladesh" => Some("বাংলাদেশ"),
        "dhaka" => Some("ঢাকা"),
        "hoye" => Some("হয়ে"),
        "jabe" => Some("যাবে"),
        "korbo" => Some("করবো"),
        "korchi" => Some("করছি"),
        "achho" | "acho" => Some("আছো"),
        "ache" | "achhe" => Some("আছে"),
        "nai" => Some("নাই"),
        "kintu" => Some("কিন্তু"),
        "ektu" => Some("একটু"),
        "shob" => Some("সব"),
        "bol" => Some("বল"),
        "na" => Some("না"),
        "ki" => Some("কি"),
        "keno" => Some("কেন"),
        "ekhon" => Some("এখন"),
        "kono" => Some("কোনো"),
        "amar" => Some("আমার"),
        "tomar" => Some("তোমার"),
        "amader" => Some("আমাদের"),
        "tomader" => Some("তোমাদের"),
        "bujhchi" => Some("বুঝছি"),
        "thik" => Some("ঠিক"),
        "dorkar" => Some("দরকার"),
        "somoy" | "shomoy" => Some("সময়"),
        "kaaj" | "kaj" => Some("কাজ"),
        "bhai" | "vai" => Some("ভাই"),
        "para" => Some("প্যারা"),
        "joss" => Some("জোস"),
        "chilo" | "chhilo" => Some("ছিলো"),
        "hoy" => Some("হয়"),
        "hobe" => Some("হবে"),
        "hoyto" => Some("হয়তো"),
        "onek" => Some("অনেক"),
        "khub" => Some("খুব"),
        "ekta" => Some("একটা"),
        "ekdom" => Some("একদম"),
        "asole" | "ashole" => Some("আসলে"),
        "parbo" => Some("পারবো"),
        "parina" => Some("পারিনা"),
        "jani" => Some("জানি"),
        "janina" => Some("জানিনা"),
        "cholo" => Some("চলো"),
        "ajke" => Some("আজকে"),
        "kalke" => Some("কালকে"),
        "barite" => Some("বাড়িতে"),
        "basay" => Some("বাসায়"),
        "khacchi" => Some("খাচ্ছি"),
        "kacchi" => Some("কাচ্চি"),
        "biriyani" => Some("বিরিয়ানি"),
        "dhonnobad" => Some("ধন্যবাদ"),
        "shuvo" => Some("শুভ"),
        _ => None,
    }
}

fn match_vowel(rest: &str) -> Option<(usize, &'static str, &'static str)> {
    const VOWELS: &[(&str, &str, &str)] = &[
        ("rri", "ঋ", "ৃ"),
        ("OI", "ঐ", "ৈ"),
        ("OU", "ঔ", "ৌ"),
        ("aa", "আ", "া"),
        ("Aa", "আ", "া"),
        ("a", "আ", "া"),
        ("A", "আ", "া"),
        ("i", "ই", "ি"),
        ("I", "ঈ", "ী"),
        ("u", "উ", "ু"),
        ("U", "ঊ", "ূ"),
        ("e", "এ", "ে"),
        ("E", "এ", "ে"),
        ("o", "অ", ""),
        ("O", "ও", "ো"),
    ];
    for &(pat, indep, kar) in VOWELS {
        if rest.starts_with(pat) {
            return Some((pat.len(), indep, kar));
        }
    }
    None
}

fn match_consonant(rest: &str) -> Option<(usize, &'static str, bool)> {
    // (pattern, bangla_glyph, joinable_with_following_consonant)
    const CONSONANTS: &[(&str, &str, bool)] = &[
        // 3-char matches first
        ("kSh", "ক্ষ", true),
        ("KSh", "ক্ষ", true),
        ("chh", "ছ", true),
        // 2-char matches
        ("Ng", "ঙ", true),
        ("NG", "ঞ", true),
        ("kh", "খ", true),
        ("Kh", "খ", true),
        ("gh", "ঘ", true),
        ("Gh", "ঘ", true),
        ("ch", "চ", true),
        ("Ch", "ছ", true),
        ("jh", "ঝ", true),
        ("Jh", "ঝ", true),
        ("th", "থ", true),
        ("Th", "ঠ", true),
        ("dh", "ধ", true),
        ("Dh", "ঢ", true),
        ("ph", "ফ", true),
        ("Ph", "ফ", true),
        ("bh", "ভ", true),
        ("Bh", "ভ", true),
        ("sh", "শ", true),
        ("Sh", "ষ", true),
        ("Rh", "ঢ়", false),
        // 1-char matches
        ("k", "ক", true),
        ("K", "ক", true),
        ("g", "গ", true),
        ("G", "গ", true),
        ("c", "চ", true),
        ("C", "চ", true),
        ("j", "জ", true),
        ("J", "জ", true),
        ("t", "ত", true),
        ("T", "ট", true),
        ("d", "দ", true),
        ("D", "ড", true),
        ("n", "ন", true),
        ("N", "ণ", true),
        ("p", "প", true),
        ("P", "প", true),
        ("f", "ফ", true),
        ("F", "ফ", true),
        ("b", "ব", true),
        ("B", "ব", true),
        ("v", "ভ", true),
        ("V", "ভ", true),
        ("m", "ম", true),
        ("M", "ম", true),
        ("z", "য", true),
        ("r", "র", true),
        ("l", "ল", true),
        ("L", "ল", true),
        ("s", "স", true),
        ("S", "শ", true),
        ("h", "হ", true),
        ("H", "হ", true),
        ("R", "ড়", false),
        ("w", "ব", true),
        ("W", "ব", true),
        ("q", "ক", true),
        ("Q", "ক", true),
    ];
    for &(pat, glyph, joinable) in CONSONANTS {
        if rest.starts_with(pat) {
            return Some((pat.len(), glyph, joinable));
        }
    }
    None
}

fn bengali_digit(ch: char) -> Option<char> {
    match ch {
        '0'..='9' => char::from_u32(0x09E6 + (ch as u32 - '0' as u32)),
        _ => None,
    }
}

/// Convert a single Latin phonetic word into Unicode `বাংলা`.
pub fn convert_word(word: &str) -> String {
    if word.is_empty() {
        return String::new();
    }
    if let Some(override_bn) = lookup_colloquial_override(word) {
        return override_bn.to_string();
    }

    let mut out = String::with_capacity(word.len() * 3);
    let mut prev = PrevKind::Start;
    let mut i = 0;

    while i < word.len() {
        let rest = &word[i..];

        // Explicit hasanta: `,,` or `` `` ``
        if rest.starts_with(",,") || rest.starts_with("``") {
            if prev != PrevKind::Hasanta {
                out.push(HASANTA);
            }
            prev = PrevKind::Hasanta;
            i += 2;
            continue;
        }

        // Single backtick disambiguator breaks token lookahead / consonant cluster.
        if rest.starts_with('`') {
            prev = PrevKind::Other;
            i += 1;
            continue;
        }

        // Anusvara (`ng`) is a diacritic modifier, not a cluster-forming consonant.
        if rest.starts_with("ng") {
            out.push('ং');
            prev = PrevKind::Other;
            i += 2;
            continue;
        }

        // Chandrabindu (`^`).
        if rest.starts_with('^') {
            out.push('ঁ');
            prev = PrevKind::Other;
            i += 1;
            continue;
        }

        // Bisorgo (`:`) inside a word (e.g. `du:kho` -> `দুঃখ`).
        if rest.starts_with(':') && prev != PrevKind::Start {
            out.push('ঃ');
            prev = PrevKind::Other;
            i += 1;
            continue;
        }

        // Ja-phala (`Z` or post-consonant `y`).
        if rest.starts_with('Z') {
            if prev == PrevKind::JoinableConsonant {
                out.push(HASANTA);
                out.push('য');
                prev = PrevKind::NonJoiningConsonant;
            } else {
                out.push('য');
                prev = PrevKind::JoinableConsonant;
            }
            i += 1;
            continue;
        }

        if rest.starts_with('y') || rest.starts_with('Y') {
            if prev == PrevKind::JoinableConsonant {
                out.push(HASANTA);
                out.push('য');
                prev = PrevKind::NonJoiningConsonant;
            } else {
                out.push_str("য়");
                prev = PrevKind::NonJoiningConsonant;
            }
            i += 1;
            continue;
        }

        // `x` -> `এক্স` at word start, `ক্স` inside a word (e.g. `box` -> `বক্স`).
        if rest.starts_with('x') || rest.starts_with('X') {
            if prev == PrevKind::Start {
                out.push_str("এক্স");
            } else {
                if prev == PrevKind::JoinableConsonant {
                    out.push(HASANTA);
                }
                out.push_str("ক্স");
            }
            prev = PrevKind::JoinableConsonant;
            i += 1;
            continue;
        }

        // Vowels (including `rri` before `rr` / `r`).
        if let Some((len, indep, kar)) = match_vowel(rest) {
            if prev.accepts_kar() {
                out.push_str(kar);
            } else {
                out.push_str(indep);
            }
            prev = PrevKind::Vowel;
            i += len;
            continue;
        }

        // Avro explicit reph (`rr`): before a consonant (e.g. `sorrbo` -> `সর্ব`),
        // emit reph (`র্`) rather than `র্র` so the following consonant attaches cleanly.
        if rest.starts_with("rr") {
            let after_rr = &rest[2..];
            let followed_by_consonant = !after_rr.is_empty()
                && match_vowel(after_rr).is_none()
                && (match_consonant(after_rr).is_some()
                    || after_rr.starts_with(['Z', 'x', 'X']));
            if prev == PrevKind::JoinableConsonant {
                out.push(HASANTA);
            }
            if followed_by_consonant {
                out.push('র');
                out.push(HASANTA);
                prev = PrevKind::Hasanta;
            } else {
                out.push_str("র্র");
                prev = PrevKind::JoinableConsonant;
            }
            i += 2;
            continue;
        }

        // Consonants (longest-match first, case-sensitive).
        if let Some((len, glyph, joinable)) = match_consonant(rest) {
            if prev == PrevKind::JoinableConsonant {
                out.push(HASANTA);
            }
            out.push_str(glyph);
            prev = if joinable {
                PrevKind::JoinableConsonant
            } else {
                PrevKind::NonJoiningConsonant
            };
            i += len;
            continue;
        }

        // Fallback single character: Bengali digits, dari `.` -> `।`, or pass-through.
        let ch = rest.chars().next().expect("non-empty slice");
        if let Some(bn_digit) = bengali_digit(ch) {
            out.push(bn_digit);
        } else if ch == '.' {
            out.push('।');
        } else {
            out.push(ch);
        }
        prev = PrevKind::Other;
        i += ch.len_utf8();
    }

    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn converts_colloquial_bangladeshi_overrides() {
        assert_eq!(convert_word("pechalo"), "প্যাঁচালো");
        assert_eq!(convert_word("Pechalo"), "প্যাঁচালো");
        assert_eq!(convert_word("ami"), "আমি");
        assert_eq!(convert_word("tumi"), "তুমি");
        assert_eq!(convert_word("apni"), "আপনি");
        assert_eq!(convert_word("bhalo"), "ভালো");
        assert_eq!(convert_word("valo"), "ভালো");
        assert_eq!(convert_word("kemon"), "কেমন");
        assert_eq!(convert_word("kotha"), "কথা");
        assert_eq!(convert_word("bangla"), "বাংলা");
        assert_eq!(convert_word("bangladesh"), "বাংলাদেশ");
        assert_eq!(convert_word("dhaka"), "ঢাকা");
        assert_eq!(convert_word("Dhaka"), "ঢাকা");
        assert_eq!(convert_word("hoye"), "হয়ে");
        assert_eq!(convert_word("jabe"), "যাবে");
        assert_eq!(convert_word("korbo"), "করবো");
        assert_eq!(convert_word("korchi"), "করছি");
        assert_eq!(convert_word("achho"), "আছো");
        assert_eq!(convert_word("ache"), "আছে");
        assert_eq!(convert_word("nai"), "নাই");
        assert_eq!(convert_word("kintu"), "কিন্তু");
        assert_eq!(convert_word("ektu"), "একটু");
        assert_eq!(convert_word("shob"), "সব");
        assert_eq!(convert_word("bol"), "বল");
        assert_eq!(convert_word("na"), "না");
        assert_eq!(convert_word("ki"), "কি");
        assert_eq!(convert_word("keno"), "কেন");
        assert_eq!(convert_word("ekhon"), "এখন");
        assert_eq!(convert_word("kono"), "কোনো");
        assert_eq!(convert_word("amar"), "আমার");
        assert_eq!(convert_word("tomar"), "তোমার");
        assert_eq!(convert_word("amader"), "আমাদের");
        assert_eq!(convert_word("bujhchi"), "বুঝছি");
        assert_eq!(convert_word("thik"), "ঠিক");
        assert_eq!(convert_word("dorkar"), "দরকার");
        assert_eq!(convert_word("somoy"), "সময়");
        assert_eq!(convert_word("shomoy"), "সময়");
        assert_eq!(convert_word("kaaj"), "কাজ");
        assert_eq!(convert_word("kaj"), "কাজ");
        assert_eq!(convert_word("bhai"), "ভাই");
        assert_eq!(convert_word("vai"), "ভাই");
        assert_eq!(convert_word("para"), "প্যারা");
        assert_eq!(convert_word("joss"), "জোস");
        assert_eq!(convert_word("chilo"), "ছিলো");
        assert_eq!(convert_word("hoy"), "হয়");
        assert_eq!(convert_word("hobe"), "হবে");
    }

    #[test]
    fn converts_independent_vowels_and_vowel_sequences() {
        assert_eq!(convert_word("a"), "আ");
        assert_eq!(convert_word("aa"), "আ");
        assert_eq!(convert_word("i"), "ই");
        assert_eq!(convert_word("I"), "ঈ");
        assert_eq!(convert_word("u"), "উ");
        assert_eq!(convert_word("U"), "ঊ");
        assert_eq!(convert_word("rri"), "ঋ");
        assert_eq!(convert_word("e"), "এ");
        assert_eq!(convert_word("OI"), "ঐ");
        assert_eq!(convert_word("o"), "অ");
        assert_eq!(convert_word("O"), "ও");
        assert_eq!(convert_word("OU"), "ঔ");
        assert_eq!(convert_word("ei"), "এই");
        assert_eq!(convert_word("boi"), "বই");
        assert_eq!(convert_word("aO"), "আও");
    }

    #[test]
    fn converts_dependent_kar_signs_and_modifiers() {
        assert_eq!(convert_word("ka"), "কা");
        assert_eq!(convert_word("kaa"), "কা");
        assert_eq!(convert_word("kI"), "কী");
        assert_eq!(convert_word("ku"), "কু");
        assert_eq!(convert_word("kU"), "কূ");
        assert_eq!(convert_word("krri"), "কৃ");
        assert_eq!(convert_word("ke"), "কে");
        assert_eq!(convert_word("kOI"), "কৈ");
        assert_eq!(convert_word("ko"), "ক");
        assert_eq!(convert_word("kO"), "কো");
        assert_eq!(convert_word("kOU"), "কৌ");
        assert_eq!(convert_word("kZ"), "ক্য");
        assert_eq!(convert_word("cha^d"), "চাঁদ");
        assert_eq!(convert_word("du:kho"), "দুঃখ");
    }

    #[test]
    fn converts_case_sensitive_retroflexes_and_multi_char_aspirates() {
        assert_eq!(convert_word("t"), "ত");
        assert_eq!(convert_word("T"), "ট");
        assert_eq!(convert_word("th"), "থ");
        assert_eq!(convert_word("Th"), "ঠ");
        assert_eq!(convert_word("d"), "দ");
        assert_eq!(convert_word("D"), "ড");
        assert_eq!(convert_word("dh"), "ধ");
        assert_eq!(convert_word("Dh"), "ঢ");
        assert_eq!(convert_word("n"), "ন");
        assert_eq!(convert_word("N"), "ণ");
        assert_eq!(convert_word("ng"), "ং");
        assert_eq!(convert_word("Ng"), "ঙ");
        assert_eq!(convert_word("NG"), "ঞ");
        assert_eq!(convert_word("s"), "স");
        assert_eq!(convert_word("S"), "শ");
        assert_eq!(convert_word("sh"), "শ");
        assert_eq!(convert_word("Sh"), "ষ");
        assert_eq!(convert_word("kh"), "খ");
        assert_eq!(convert_word("gh"), "ঘ");
        assert_eq!(convert_word("ch"), "চ");
        assert_eq!(convert_word("Ch"), "ছ");
        assert_eq!(convert_word("jh"), "ঝ");
        assert_eq!(convert_word("ph"), "ফ");
        assert_eq!(convert_word("bh"), "ভ");
        assert_eq!(convert_word("R"), "ড়");
        assert_eq!(convert_word("Rh"), "ঢ়");
        assert_eq!(convert_word("kSh"), "ক্ষ");
        assert_eq!(convert_word("kShoma"), "ক্ষমা");
        assert_eq!(convert_word("Taka"), "টাকা");
        assert_eq!(convert_word("taka"), "তাকা");
    }

    #[test]
    fn converts_juktakkhor_clusters_reph_phala_and_explicit_hasanta() {
        assert_eq!(convert_word("bandhu"), "বান্ধু");
        assert_eq!(convert_word("bondhu"), "বন্ধু");
        assert_eq!(convert_word("prithibi"), "প্রিথিবি");
        assert_eq!(convert_word("prrithibI"), "পৃথিবী");
        assert_eq!(convert_word("kintu"), "কিন্তু");
        assert_eq!(convert_word("bangla"), "বাংলা");
        assert_eq!(convert_word("shundor"), "শুন্দর");
        assert_eq!(convert_word("sundor"), "সুন্দর");
        assert_eq!(convert_word("kormo"), "কর্ম");
        assert_eq!(convert_word("sorrbo"), "সর্ব");
        assert_eq!(convert_word("dhorrmo"), "ধর্ম");
        assert_eq!(convert_word("sUrrZo"), "সূর্য");
        assert_eq!(convert_word("gram"), "গ্রাম");
        assert_eq!(convert_word("bZsto"), "ব্যস্ত");
        assert_eq!(convert_word("onyo"), "অন্য");
        assert_eq!(convert_word("nyay"), "ন্যায়");
        assert_eq!(convert_word("moyna"), "ময়না");
        assert_eq!(convert_word("k,,"), "ক্");
        assert_eq!(convert_word("k``"), "ক্");
        assert_eq!(convert_word("k`h"), "কহ");
    }

    #[test]
    fn converts_numerals_dari_and_preserves_unconvertible_tokens() {
        assert_eq!(convert_word("1971"), "১৯৭১");
        assert_eq!(convert_word("0123456789"), "০১২৩৪৫৬৭৮৯");
        assert_eq!(convert_word("."), "।");
        assert_eq!(convert_word("x"), "এক্স");
        assert_eq!(convert_word("box"), "বক্স");
        assert_eq!(convert_word(""), "");
        assert_eq!(convert_word("---"), "---");
    }

    #[test]
    fn session_flushes_buffered_word_on_space_with_exact_backspaces() {
        let mut session = PhoneticSession::new();
        for ch in "pechalo".chars() {
            assert!(session.on_key(KeyEvent::Char(ch)).is_empty());
        }
        assert_eq!(
            session.on_key(KeyEvent::Boundary(BoundaryKey::Space)),
            vec![
                KeyAction::SendBackspaces(7),
                KeyAction::SendUnicode("প্যাঁচালো".to_string()),
            ]
        );
        // Subsequent space with empty buffer produces no actions.
        assert!(session.on_key(KeyEvent::Boundary(BoundaryKey::Space)).is_empty());
    }

    #[test]
    fn session_handles_backspace_editing_mid_word() {
        let mut session = PhoneticSession::new();
        // Backspace on empty buffer is a safe no-op.
        assert!(session.on_key(KeyEvent::Backspace).is_empty());
        for ch in "amix".chars() {
            assert!(session.on_key(KeyEvent::Char(ch)).is_empty());
        }
        assert!(session.on_key(KeyEvent::Backspace).is_empty());
        assert_eq!(
            session.on_key(KeyEvent::Boundary(BoundaryKey::Space)),
            vec![
                KeyAction::SendBackspaces(3),
                KeyAction::SendUnicode("আমি".to_string()),
            ]
        );
    }

    #[test]
    fn session_flushes_on_enter_and_punctuation_with_dari_on_period() {
        let mut session = PhoneticSession::new();
        for ch in "ami".chars() {
            session.on_key(KeyEvent::Char(ch));
        }
        assert_eq!(
            session.on_key(KeyEvent::Boundary(BoundaryKey::Enter)),
            vec![
                KeyAction::SendBackspaces(3),
                KeyAction::SendUnicode("আমি".to_string()),
            ]
        );

        for ch in "bhalo".chars() {
            session.on_key(KeyEvent::Char(ch));
        }
        assert_eq!(
            session.on_key(KeyEvent::Boundary(BoundaryKey::Punctuation(','))),
            vec![
                KeyAction::SendBackspaces(5),
                KeyAction::SendUnicode("ভালো".to_string()),
            ]
        );

        for ch in "kotha".chars() {
            session.on_key(KeyEvent::Char(ch));
        }
        assert_eq!(
            session.on_key(KeyEvent::Boundary(BoundaryKey::Punctuation('.'))),
            vec![
                KeyAction::SendBackspaces(5),
                KeyAction::SendUnicode("কথা".to_string()),
                KeyAction::SendUnicode("।".to_string()),
            ]
        );

        // Standalone period emits dari.
        assert_eq!(
            session.on_key(KeyEvent::Boundary(BoundaryKey::Punctuation('.'))),
            vec![KeyAction::SendUnicode("।".to_string())]
        );
    }

    #[test]
    fn session_reset_clears_buffer_without_emitting_actions() {
        let mut session = PhoneticSession::new();
        for ch in "ami".chars() {
            session.on_key(KeyEvent::Char(ch));
        }
        assert!(session.on_key(KeyEvent::Reset).is_empty());
        assert!(session.on_key(KeyEvent::Boundary(BoundaryKey::Space)).is_empty());
    }
}
