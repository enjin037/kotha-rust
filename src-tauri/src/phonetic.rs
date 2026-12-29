//! Pure-Rust Avro / Ridmik phonetic engine and deterministic word-boundary key-event state machine.

use std::borrow::Cow;

const HASANTA: char = '\u{09CD}';

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BoundaryKey {
    Space,
    Enter,
    Punctuation(char),
}

impl BoundaryKey {
    fn raw_char(self) -> char {
        match self {
            BoundaryKey::Space => ' ',
            BoundaryKey::Enter => '\n',
            BoundaryKey::Punctuation(ch) => ch,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum KeyEvent {
    Char(char),
    Backspace,
    RevertLast,
    Boundary(BoundaryKey),
    Reset,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum KeyAction {
    SendBackspaces(usize),
    SendUnicode(String),
    SendEnter,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PhoneticOptions {
    pub bangla_digits: bool,
}

impl Default for PhoneticOptions {
    fn default() -> Self {
        Self {
            bangla_digits: true,
        }
    }
}

const MAX_WORD_BUFFER_LEN: usize = 64;

#[derive(Debug, Clone, PartialEq, Eq)]
struct LastCommit {
    raw_latin: String,
    emitted_text: String,
    boundary: BoundaryKey,
}

#[derive(Debug, Default)]
pub struct PhoneticSession {
    buffer: String,
    last_commit: Option<LastCommit>,
    /// Tracks an immediately preceding `<word>.` commit so typing `foo.com ` retroactively
    /// restores the full ASCII domain (`foo.com`) without delaying normal sentence `।` conversion.
    pending_dot_prefix: Option<LastCommit>,
    options: PhoneticOptions,
}

impl PhoneticSession {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn set_options(&mut self, options: PhoneticOptions) {
        self.options = options;
    }

    pub fn on_key(&mut self, event: KeyEvent) -> Vec<KeyAction> {
        match event {
            KeyEvent::Char(ch) => {
                self.last_commit = None;
                if self.buffer.len() >= MAX_WORD_BUFFER_LEN {
                    self.buffer.clear();
                    self.pending_dot_prefix = None;
                }
                self.buffer.push(ch);
                Vec::new()
            }
            KeyEvent::Backspace => {
                self.last_commit = None;
                if self.buffer.pop().is_none() {
                    self.pending_dot_prefix = None;
                }
                Vec::new()
            }
            KeyEvent::Reset => {
                self.buffer.clear();
                self.last_commit = None;
                self.pending_dot_prefix = None;
                Vec::new()
            }
            KeyEvent::RevertLast => {
                self.pending_dot_prefix = None;
                if !self.buffer.is_empty() {
                    self.buffer.pop();
                    return Vec::new();
                }
                let Some(commit) = self.last_commit.take() else {
                    return Vec::new();
                };
                // Delete emitted Bangla + the 1-char boundary (space / punctuation / dari / newline)
                // and re-emit exact raw Latin + original raw boundary key.
                let total_delete = commit.emitted_text.chars().count() + 1;
                if commit.boundary == BoundaryKey::Enter {
                    let mut actions = vec![KeyAction::SendBackspaces(total_delete)];
                    if !commit.raw_latin.is_empty() {
                        actions.push(KeyAction::SendUnicode(commit.raw_latin));
                    }
                    actions.push(KeyAction::SendEnter);
                    actions
                } else {
                    let mut restored = commit.raw_latin;
                    restored.push(commit.boundary.raw_char());
                    vec![
                        KeyAction::SendBackspaces(total_delete),
                        KeyAction::SendUnicode(restored),
                    ]
                }
            }
            KeyEvent::Boundary(boundary) => {
                // Keep ASCII `.` inside the buffer for decimals (`3.14`) and URL/email/domain prefixes
                // (`www.`, `https://...`, `user@host.`) so hardware `.` passes through untouched.
                if boundary == BoundaryKey::Punctuation('.')
                    && should_keep_ascii_dot_in_buffer(&self.buffer)
                {
                    self.last_commit = None;
                    if self.buffer.len() < MAX_WORD_BUFFER_LEN {
                        self.buffer.push('.');
                    }
                    return Vec::new();
                }

                // Keep `-` inside the buffer while typing a URL/domain (`https://github.com/enjin037/kotha-rust`).
                if boundary == BoundaryKey::Punctuation('-')
                    && should_keep_ascii_hyphen_in_buffer(&self.buffer)
                {
                    self.last_commit = None;
                    if self.buffer.len() < MAX_WORD_BUFFER_LEN {
                        self.buffer.push('-');
                    }
                    return Vec::new();
                }

                let word = std::mem::take(&mut self.buffer);
                let prev_dot = self.pending_dot_prefix.take();

                // Retroactively restore `foo.com` / `alice.smith@example.com` when `<prefix>.`
                // was immediately followed by a TLD or email suffix without an intervening space.
                if let Some(prefix_commit) = prev_dot {
                    if !word.is_empty() {
                        let combined = format!("{}.{}", prefix_commit.raw_latin, word);
                        if should_passthrough_token(&combined) {
                            let emitted_prefix_len = if prefix_commit.emitted_text.is_empty() {
                                prefix_commit.raw_latin.chars().count()
                            } else {
                                prefix_commit.emitted_text.chars().count()
                            };
                            // Delete: converted prefix + `।` (1 char) + current typed ASCII suffix
                            let backspaces = emitted_prefix_len + 1 + word.chars().count();
                            self.last_commit = None;
                            return vec![
                                KeyAction::SendBackspaces(backspaces),
                                KeyAction::SendUnicode(combined),
                            ];
                        }
                    }
                }

                let mut actions = Vec::new();
                let mut converted_word: Option<String> = None;

                if !word.is_empty() {
                    let converted = convert_word_with_options(&word, self.options);
                    if converted != word {
                        actions.push(KeyAction::SendBackspaces(word.chars().count()));
                        actions.push(KeyAction::SendUnicode(converted.clone()));
                        converted_word = Some(converted);
                    }
                }

                let emit_dari = boundary == BoundaryKey::Punctuation('.');
                if emit_dari {
                    actions.push(KeyAction::SendUnicode("।".to_string()));
                    if !word.is_empty()
                        && word
                            .bytes()
                            .all(|b| b.is_ascii_alphanumeric() || b == b'-')
                    {
                        self.pending_dot_prefix = Some(LastCommit {
                            raw_latin: word.clone(),
                            emitted_text: converted_word.clone().unwrap_or_default(),
                            boundary,
                        });
                    }
                }

                if let Some(emitted_text) = converted_word {
                    self.last_commit = Some(LastCommit {
                        raw_latin: word,
                        emitted_text,
                        boundary,
                    });
                } else if emit_dari {
                    self.last_commit = Some(LastCommit {
                        raw_latin: String::new(),
                        emitted_text: String::new(),
                        boundary,
                    });
                } else {
                    self.last_commit = None;
                }

                actions
            }
        }
    }
}

fn should_keep_ascii_hyphen_in_buffer(buffer: &str) -> bool {
    let lower = buffer.to_ascii_lowercase();
    lower.contains("://")
        || lower.starts_with("www.")
        || buffer.contains('@')
        || buffer.contains('.')
        || (buffer.starts_with('`') && !buffer.starts_with("``"))
}

fn should_keep_ascii_dot_in_buffer(buffer: &str) -> bool {
    if buffer.is_empty() {
        return false;
    }
    // Pure digits or already-numeric decimal (`3` -> `3.`, `192.168` -> `192.168.`)
    if buffer.bytes().all(|b| b.is_ascii_digit() || b == b'.')
        && buffer.bytes().any(|b| b.is_ascii_digit())
    {
        return true;
    }
    let lower = buffer.to_ascii_lowercase();
    if lower == "www"
        || lower.starts_with("http://")
        || lower.starts_with("https://")
        || lower.starts_with("www.")
        || buffer.contains('@')
        || buffer.contains("://")
        || buffer.contains('.')
        || buffer.starts_with('`') && !buffer.starts_with("``")
    {
        return true;
    }
    false
}

/// Returns `true` when `word` is a URL, domain, email, decimal number, `snake_case`,
/// or `camelCase` code identifier that must pass through untouched in Latin script.
pub fn should_passthrough_token(word: &str) -> bool {
    if word.is_empty() {
        return false;
    }

    let lower = word.to_ascii_lowercase();

    // URLs
    if lower.starts_with("http://")
        || lower.starts_with("https://")
        || lower.starts_with("www.")
        || word.contains("://")
    {
        return true;
    }

    // Emails: non-empty local@domain.tld
    if let Some((local, domain)) = word.split_once('@') {
        if !local.is_empty() && domain.contains('.') && !domain.starts_with('.') && !domain.ends_with('.') {
            return true;
        }
    }

    // Decimal / version numbers: e.g. `3.14`, `0.6.0`, `192.168.1.1`
    if word.contains('.')
        && word.bytes().all(|b| b.is_ascii_digit() || b == b'.')
        && word.bytes().any(|b| b.is_ascii_digit())
    {
        return true;
    }

    // Domain names: e.g. `foo.com`, `github.io`, `docs.rs`, `kotha.dev`
    if let Some((left, right)) = word.rsplit_once('.') {
        let valid_left = !left.is_empty()
            && left
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'.'));
        let valid_tld = (2..=12).contains(&right.len())
            && right.bytes().all(|b| b.is_ascii_alphabetic());
        if valid_left && valid_tld && is_common_domain_tld(&right.to_ascii_lowercase()) {
            return true;
        }
    }

    // snake_case identifiers: ASCII word with interior `_`
    if word.contains('_') {
        let parts: Vec<&str> = word.split('_').collect();
        if parts.len() >= 2
            && parts
                .iter()
                .filter(|p| !p.is_empty())
                .count()
                >= 2
            && word
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'_')
        {
            return true;
        }
    }

    // camelCase identifiers: starts with lowercase ASCII, has an interior uppercase
    // letter followed by lowercase letter(s) without conflicting with Avro's single-char
    // case-sensitive prefixes (`kShoma`, `bZsto`, `sUrrZo`, `kI`, `kU`, `kO`, `prrithibI`).
    if is_camel_case_identifier(word) {
        return true;
    }

    false
}

fn is_common_domain_tld(tld: &str) -> bool {
    matches!(
        tld,
        "com"
            | "org"
            | "net"
            | "io"
            | "dev"
            | "app"
            | "ai"
            | "co"
            | "edu"
            | "gov"
            | "bd"
            | "me"
            | "gg"
            | "rs"
            | "js"
            | "ts"
            | "py"
            | "md"
            | "json"
            | "xyz"
            | "info"
            | "tech"
            | "cloud"
            | "site"
    )
}

fn is_camel_case_identifier(word: &str) -> bool {
    let bytes = word.as_bytes();
    if bytes.len() < 4 || !bytes.iter().all(|b| b.is_ascii_alphanumeric()) {
        return false;
    }
    if !bytes[0].is_ascii_lowercase() {
        return false;
    }
    let Some(first_upper) = bytes.iter().position(|b| b.is_ascii_uppercase()) else {
        return false;
    };
    // Require a multi-char all-lowercase prefix (`>= 2`) before the first uppercase char,
    // followed by at least one lowercase letter (`useState`, `myVar`, `camelCase`, `getElementById`).
    // This preserves Avro forms like `sUrrZo`, `bZsto`, `kShoma`, and `prrithibI`.
    first_upper >= 2
        && first_upper + 1 < bytes.len()
        && bytes[first_upper + 1].is_ascii_lowercase()
}

/// Process stem check for IDE / terminal auto-pause (default ON).
pub fn is_code_or_terminal_process(process_name: &str) -> bool {
    let trimmed = process_name.trim().to_ascii_lowercase();
    let stem = trimmed.strip_suffix(".exe").unwrap_or(&trimmed);
    matches!(
        stem,
        "code"
            | "cursor"
            | "windowsterminal"
            | "powershell"
            | "pwsh"
            | "cmd"
            | "wezterm-gui"
            | "alacritty"
            | "idea64"
            | "devenv"
            | "mintty"
    )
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

/// Curated 200+ word Bangladeshi colloquial exception dictionary checked before general Avro rules.
fn lookup_colloquial_override(word: &str) -> Option<&'static str> {
    let lookup_key: Cow<'_, str> = if word.bytes().all(|b| !b.is_ascii_uppercase()) {
        Cow::Borrowed(word)
    } else if matches!(
        word,
        "Dhaka"
            | "Bangla"
            | "Bangladesh"
            | "Chattogram"
            | "Chittagong"
            | "Sylhet"
            | "Rajshahi"
            | "Khulna"
            | "Barishal"
            | "Rangpur"
            | "Mymensingh"
            | "Comilla"
            | "Cumilla"
            | "Gulshan"
            | "Banani"
            | "Dhanmondi"
            | "Uttara"
            | "Mirpur"
            | "Mohammadpur"
    ) {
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
        // Core pronouns & people
        "ami" => Some("আমি"),
        "tumi" => Some("তুমি"),
        "apni" => Some("আপনি"),
        "tui" => Some("তুই"),
        "se" | "she" => Some("সে"),
        "tara" => Some("তারা"),
        "amra" => Some("আমরা"),
        "tomra" => Some("তোমরা"),
        "apnara" => Some("আপনারা"),
        "amar" => Some("আমার"),
        "tomar" => Some("তোমার"),
        "apnar" => Some("আপনার"),
        "amader" => Some("আমাদের"),
        "tomader" => Some("তোমাদের"),
        "apnader" => Some("আপনাদের"),
        "tader" => Some("তাদের"),
        "amake" | "amke" => Some("আমাকে"),
        "tomake" => Some("তোমাকে"),
        "apnake" => Some("আপনাকে"),
        "take" => Some("তাকে"),
        "nijer" => Some("নিজের"),
        "nije" => Some("নিজে"),
        "keu" | "kew" => Some("কেউ"),
        "shobai" | "sobai" => Some("সবাই"),
        "bhai" | "vai" => Some("ভাই"),
        "bhaiya" | "vaiya" => Some("ভাইয়া"),
        "apu" => Some("আপু"),
        "mama" => Some("মামা"),
        "baba" => Some("বাবা"),
        "ammu" => Some("আম্মু"),
        "abbu" => Some("আব্বু"),
        "chacha" => Some("চাচা"),
        "khalu" => Some("খালু"),
        "dost" => Some("দোস্ত"),
        "bondhu" => Some("বন্ধু"),
        "manush" => Some("মানুষ"),
        "chele" => Some("ছেলে"),
        "meye" => Some("মেয়ে"),
        "lok" => Some("লোক"),

        // Questions, connectors, discourse markers
        "ki" => Some("কি"),
        "keno" => Some("কেন"),
        "kemon" => Some("কেমন"),
        "kothay" | "kothai" => Some("কোথায়"),
        "kokhon" => Some("কখন"),
        "koto" => Some("কত"),
        "kon" => Some("কোন"),
        "kono" => Some("কোনো"),
        "kivabe" | "kibhabe" => Some("কিভাবে"),
        "kintu" => Some("কিন্তু"),
        "tobe" => Some("তবে"),
        "tai" => Some("তাই"),
        "tahole" => Some("তাহলে"),
        "karon" => Some("কারণ"),
        "jodi" => Some("যদি"),
        "jodio" => Some("যদিও"),
        "abar" => Some("আবার"),
        "ar" | "aar" => Some("আর"),
        "ebong" => Some("এবং"),
        "othoba" => Some("অথবা"),
        "ba" => Some("বা"),
        "mane" => Some("মানে"),
        "asole" | "ashole" => Some("আসলে"),
        "hoyto" => Some("হয়তো"),
        "oboshshoi" | "obosshoi" => Some("অবশ্যই"),
        "ekdom" => Some("একদম"),
        "ekhon" => Some("এখন"),
        "ekhono" => Some("এখনো"),
        "tokhon" => Some("তখন"),
        "age" | "aage" => Some("আগে"),
        "pore" => Some("পরে"),
        "shob" => Some("সব"),
        "shobcheye" => Some("সবচেয়ে"),
        "ektu" => Some("একটু"),
        "onek" => Some("অনেক"),
        "khub" => Some("খুব"),
        "beshi" | "besi" => Some("বেশি"),
        "kom" => Some("কম"),
        "ekta" => Some("একটা"),
        "duita" => Some("দুইটা"),
        "tinta" => Some("তিনটা"),
        "kichu" | "kichhu" => Some("কিছু"),
        "kichui" => Some("কিছুই"),
        "na" => Some("না"),
        "nai" => Some("নাই"),
        "nei" => Some("নেই"),
        "hoye" => Some("হয়ে"),
        "hoy" => Some("হয়"),
        "hobe" => Some("হবে"),
        "hocche" | "hochhe" => Some("হচ্ছে"),
        "hoyeche" | "hoise" => Some("হয়েছে"),
        "chilo" | "chhilo" => Some("ছিলো"),
        "achho" | "acho" => Some("আছো"),
        "ache" | "achhe" => Some("আছে"),
        "achen" | "achhen" => Some("আছেন"),
        "achi" | "achhi" => Some("আছি"),
        "thake" => Some("থাকে"),
        "thakbo" => Some("থাকবো"),
        "thakbe" => Some("থাকবে"),
        "thakle" => Some("থাকলে"),

        // Everyday verbs
        "bol" => Some("বল"),
        "bolo" => Some("বলো"),
        "bolen" => Some("বলেন"),
        "bolchi" | "bolsi" => Some("বলছি"),
        "bolbo" => Some("বলবো"),
        "bollam" => Some("বললাম"),
        "bollo" => Some("বললো"),
        "bolte" => Some("বলতে"),
        "korbo" => Some("করবো"),
        "korchi" | "korsi" => Some("করছি"),
        "korche" | "korse" => Some("করছে"),
        "koro" => Some("করো"),
        "koren" => Some("করেন"),
        "korlam" => Some("করলাম"),
        "korle" => Some("করলে"),
        "korte" => Some("করতে"),
        "kore" => Some("করে"),
        "korechi" => Some("করেছি"),
        "jabo" => Some("যাবো"),
        "jabe" => Some("যাবে"),
        "jacchi" | "jassi" => Some("যাচ্ছি"),
        "jawa" => Some("যাওয়া"),
        "jete" => Some("যেতে"),
        "gechi" | "gesi" => Some("গেছি"),
        "gelo" => Some("গেলো"),
        "ashbo" | "asbo" => Some("আসবো"),
        "ashbe" | "asbe" => Some("আসবে"),
        "ashchi" | "aschi" => Some("আসছি"),
        "ashte" => Some("আসতে"),
        "esheche" => Some("এসেছে"),
        "parbo" => Some("পারবো"),
        "parbe" => Some("পারবে"),
        "parina" => Some("পারিনা"),
        "pari" => Some("পারি"),
        "parle" => Some("পারলে"),
        "jani" => Some("জানি"),
        "janina" => Some("জানিনা"),
        "jano" => Some("জানো"),
        "janen" => Some("জানেন"),
        "jante" => Some("জানতে"),
        "bujhi" => Some("বুঝি"),
        "bujhchi" | "bujhsi" => Some("বুঝছি"),
        "bujhte" => Some("বুঝতে"),
        "bujhlam" => Some("বুঝলাম"),
        "bujhina" => Some("বুঝিনা"),
        "dekho" => Some("দেখো"),
        "dekhi" => Some("দেখি"),
        "dekhe" => Some("দেখে"),
        "dekhchi" | "dekhsi" => Some("দেখছি"),
        "dekhbo" => Some("দেখবো"),
        "dekhte" => Some("দেখতে"),
        "dekha" => Some("দেখা"),
        "dibo" => Some("দিবো"),
        "dibe" => Some("দিবে"),
        "dao" => Some("দাও"),
        "den" => Some("দেন"),
        "diye" => Some("দিয়ে"),
        "diyechi" | "disi" => Some("দিয়েছি"),
        "nibo" => Some("নিবো"),
        "nibe" => Some("নিবে"),
        "nao" => Some("নাও"),
        "nen" => Some("নেন"),
        "niye" => Some("নিয়ে"),
        "cholo" => Some("চলো"),
        "chole" => Some("চলে"),
        "chai" => Some("চাই"),
        "chao" => Some("চাও"),
        "lagbe" => Some("লাগবে"),
        "lage" => Some("লাগে"),
        "lagche" | "lagse" => Some("লাগছে"),
        "bhabchi" | "vabchi" => Some("ভাবছি"),
        "shunlam" => Some("শুনলাম"),
        "shuno" => Some("শুনো"),
        "likhchi" => Some("লিখছি"),
        "likhe" => Some("লিখে"),
        "porchi" => Some("পড়ছি"),
        "porte" => Some("পড়তে"),
        "khacchi" | "khassi" => Some("খাচ্ছি"),
        "khabo" => Some("খাবো"),
        "khete" => Some("খেতে"),
        "kheye" => Some("খেয়ে"),
        "ghum" => Some("ঘুম"),
        "ghumab" | "ghumabo" => Some("ঘুমাবো"),
        "pathao" => Some("পাঠাও"),
        "pathacchi" => Some("পাঠাচ্ছি"),
        "pathiyechi" => Some("পাঠিয়েছি"),
        "shesh" => Some("শেষ"),
        "shuru" => Some("শুরু"),

        // Time, place, everyday nouns & Bangladeshi colloquialisms
        "kotha" => Some("কথা"),
        "bangla" => Some("বাংলা"),
        "bangladesh" => Some("বাংলাদেশ"),
        "dhaka" => Some("ঢাকা"),
        "chattogram" | "chittagong" => Some("চট্টগ্রাম"),
        "sylhet" => Some("সিলেট"),
        "rajshahi" => Some("রাজশাহী"),
        "khulna" => Some("খুলনা"),
        "barishal" => Some("বরিশাল"),
        "rangpur" => Some("রংপুর"),
        "mymensingh" => Some("ময়মনসিংহ"),
        "comilla" | "cumilla" => Some("কুমিল্লা"),
        "gulshan" => Some("গুলশান"),
        "banani" => Some("বনানী"),
        "dhanmondi" => Some("ধানমন্ডি"),
        "uttara" => Some("উত্তরা"),
        "mirpur" => Some("মিরপুর"),
        "mohammadpur" => Some("মোহাম্মদপুর"),
        "bhalo" | "valo" => Some("ভালো"),
        "kharap" => Some("খারাপ"),
        "thik" => Some("ঠিক"),
        "thikache" => Some("ঠিকআছে"),
        "dorkar" => Some("দরকার"),
        "somoy" | "shomoy" => Some("সময়"),
        "kaaj" | "kaj" => Some("কাজ"),
        "kaje" => Some("কাজে"),
        "ajke" => Some("আজকে"),
        "aaj" => Some("আজ"),
        "kalke" => Some("কালকে"),
        "gotokal" => Some("গতকাল"),
        "shokal" | "sokal" => Some("সকাল"),
        "dupur" => Some("দুপুর"),
        "bikal" | "bikel" => Some("বিকেল"),
        "shondha" => Some("সন্ধ্যা"),
        "raat" => Some("রাত"),
        "din" => Some("দিন"),
        "bochor" | "bochhor" => Some("বছর"),
        "mash" => Some("মাস"),
        "shoptahe" => Some("সপ্তাহে"),
        "barite" => Some("বাড়িতে"),
        "basay" | "bashay" => Some("বাসায়"),
        "basa" | "basha" => Some("বাসা"),
        "ghore" => Some("ঘরে"),
        "baire" => Some("বাইরে"),
        "ekhane" => Some("এখানে"),
        "okhane" => Some("ওখানে"),
        "oikhane" => Some("ওইখানে"),
        "pechalo" => Some("প্যাঁচালো"),
        "para" => Some("প্যারা"),
        "joss" => Some("জোস"),
        "osthir" => Some("অস্থির"),
        "darun" => Some("দারুণ"),
        "shundor" => Some("সুন্দর"),
        "boka" => Some("বোকা"),
        "pagol" => Some("পাগল"),
        "moja" => Some("মজা"),
        "adda" => Some("আড্ডা"),
        "cha" => Some("চা"),
        "pani" => Some("পানি"),
        "bhat" | "vat" => Some("ভাত"),
        "kacchi" => Some("কাচ্চি"),
        "biriyani" => Some("বিরিয়ানি"),
        "khichuri" => Some("খিচুড়ি"),
        "fuchka" => Some("ফুচকা"),
        "jhalmuri" => Some("ঝালমুড়ি"),
        "taka" => Some("টাকা"),
        "poisha" => Some("পয়সা"),
        "bkash" => Some("বিকাশ"),
        "nagad" => Some("নগদ"),
        "nouka" => Some("নৌকা"),
        "mouchak" => Some("মৌচাক"),
        "boudi" => Some("বৌদি"),
        "dhonnobad" => Some("ধন্যবাদ"),
        "shuvo" => Some("শুভ"),
        "shagotom" => Some("স্বাগতম"),
        "shomossha" | "somossa" => Some("সমস্যা"),
        "shomadhan" => Some("সমাধান"),
        "bepar" | "byapar" => Some("ব্যাপার"),
        "jinish" => Some("জিনিস"),
        "jaiga" | "jayga" => Some("জায়গা"),
        "rasta" => Some("রাস্তা"),
        "gari" => Some("গাড়ি"),
        "rickshaw" => Some("রিকশা"),
        "chobi" => Some("ছবি"),
        "gaan" => Some("গান"),
        "khela" => Some("খেলা"),
        "porikkha" => Some("পরীক্ষা"),
        "bhalobasha" | "valobasha" => Some("ভালোবাসা"),
        "bhalobashi" | "valobashi" => Some("ভালোবাসি"),
        "kosto" => Some("কষ্ট"),
        "anondo" => Some("আনন্দ"),
        "bhoy" | "voy" => Some("ভয়"),
        "asha" => Some("আশা"),
        "shopno" => Some("স্বপ্ন"),
        "jibon" => Some("জীবন"),
        "prithibi" => Some("পৃথিবী"),
        "desh" => Some("দেশ"),
        "bhasha" | "vasha" => Some("ভাষা"),
        "shikkha" => Some("শিক্ষা"),
        "shastho" => Some("স্বাস্থ্য"),
        "poribar" => Some("পরিবার"),
        "shokalbelay" => Some("সকালবেলায়"),
        "oita" => Some("ওইটা"),
        "eta" => Some("এটা"),
        "sheta" | "seta" => Some("সেটা"),
        "egulo" => Some("এগুলো"),
        "ogulo" => Some("ওগুলো"),
        "shegulo" => Some("সেগুলো"),
        "ebhabe" | "evabe" => Some("এভাবে"),
        "obhabe" | "ovabe" => Some("ওভাবে"),
        "shebhabe" => Some("সেভাবে"),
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

/// Convert a single Latin phonetic word into Unicode `বাংলা` using default options (Bangla digits ON).
#[cfg(test)]
pub fn convert_word(word: &str) -> String {
    convert_word_with_options(word, PhoneticOptions::default())
}

/// Convert a single Latin phonetic word into Unicode `বাংলা` respecting `PhoneticOptions`,
/// inline backtick English escape, and smart code-switching pass-through.
pub fn convert_word_with_options(word: &str, options: PhoneticOptions) -> String {
    if word.is_empty() {
        return String::new();
    }

    // Inline English escape: leading single backtick (`React -> React), never matching ` `` ` hasanta.
    if let Some(escaped) = word.strip_prefix('`') {
        if !escaped.is_empty() && !escaped.starts_with('`') {
            return escaped.to_string();
        }
    }

    // Smart code-switching pass-through: URLs, domains, emails, decimals, snake_case, camelCase.
    if should_passthrough_token(word) {
        return word.to_string();
    }

    if let Some(override_bn) = lookup_colloquial_override(word) {
        return override_bn.to_string();
    }

    let mut out = String::with_capacity(word.len() * 3);
    let mut prev = PrevKind::Start;
    let mut i = 0;

    while i < word.len() {
        let rest = &word[i..];

        // Avro khanda-ta (`t`` ` -> `ৎ`) checked before `t` and before `` `` `` hasanta.
        if rest.starts_with("t``") {
            out.push('ৎ');
            prev = PrevKind::NonJoiningConsonant;
            i += 3;
            continue;
        }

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

        // Natural word-initial `oi` -> `ওই` and `ou` -> `ওউ` sequences (preserving `boi` -> `বই` after consonants).
        if prev == PrevKind::Start && rest.starts_with("oi") {
            out.push_str("ওই");
            prev = PrevKind::Vowel;
            i += 2;
            continue;
        }
        if prev == PrevKind::Start && rest.starts_with("ou") {
            out.push_str("ওউ");
            prev = PrevKind::Vowel;
            i += 2;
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

        // Fallback single character: Bengali digits (when enabled), dari `.` -> `।`, or pass-through.
        let ch = rest.chars().next().expect("non-empty slice");
        if options.bangla_digits {
            if let Some(bn_digit) = bengali_digit(ch) {
                out.push(bn_digit);
            } else if ch == '.' {
                out.push('।');
            } else {
                out.push(ch);
            }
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
        assert_eq!(convert_word("Chattogram"), "চট্টগ্রাম");
        assert_eq!(convert_word("Sylhet"), "সিলেট");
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
        assert_eq!(convert_word("osthir"), "অস্থির");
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
        assert_eq!(convert_word("oi"), "ওই");
        assert_eq!(convert_word("ou"), "ওউ");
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
        assert_eq!(convert_word("t``"), "ৎ");
        assert_eq!(convert_word("hoThat``"), "হঠাৎ");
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
    }

    #[test]
    fn converts_juktakkhor_clusters_reph_phala_and_explicit_hasanta() {
        assert_eq!(convert_word("bandhu"), "বান্ধু");
        assert_eq!(convert_word("bondhu"), "বন্ধু");
        assert_eq!(convert_word("prrithibI"), "পৃথিবী");
        assert_eq!(convert_word("kintu"), "কিন্তু");
        assert_eq!(convert_word("bangla"), "বাংলা");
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
    fn converts_numerals_respecting_bangla_digits_toggle_and_preserves_decimals() {
        assert_eq!(convert_word("1971"), "১৯৭১");
        assert_eq!(convert_word("0123456789"), "০১২৩৪৫৬৭৮৯");
        assert_eq!(
            convert_word_with_options("2026", PhoneticOptions { bangla_digits: false }),
            "2026"
        );
        assert_eq!(convert_word("3.14"), "3.14");
        assert_eq!(convert_word("."), "।");
        assert_eq!(convert_word("x"), "এক্স");
        assert_eq!(convert_word("box"), "বক্স");
        assert_eq!(convert_word(""), "");
        assert_eq!(convert_word("---"), "---");
    }

    #[test]
    fn passes_through_urls_emails_domains_identifiers_and_backtick_escaped_english() {
        for token in [
            "https://github.com/enjin037/kotha-rust",
            "http://localhost:3000",
            "www.google.com",
            "foo.com",
            "alice@example.com",
            "snake_case",
            "use_state_hook",
            "camelCase",
            "useState",
            "getElementById",
            "3.14",
        ] {
            assert_eq!(
                convert_word(token),
                token,
                "expected '{token}' to pass through untouched"
            );
        }

        // Backtick inline English escape strips the leading backtick
        assert_eq!(convert_word("`React"), "React");
        assert_eq!(convert_word("`deploy"), "deploy");
    }

    #[test]
    fn session_preserves_decimals_urls_and_supports_shift_backspace_revert() {
        let mut session = PhoneticSession::new();

        // Typing `3.14 ` keeps ASCII `.` and leaves `3.14` untouched!
        assert!(session.on_key(KeyEvent::Char('3')).is_empty());
        assert!(session.on_key(KeyEvent::Boundary(BoundaryKey::Punctuation('.'))).is_empty());
        assert!(session.on_key(KeyEvent::Char('1')).is_empty());
        assert!(session.on_key(KeyEvent::Char('4')).is_empty());
        assert!(session.on_key(KeyEvent::Boundary(BoundaryKey::Space)).is_empty());

        // Typing `www.google.com ` keeps ASCII dots and leaves domain untouched!
        for ch in "www".chars() {
            assert!(session.on_key(KeyEvent::Char(ch)).is_empty());
        }
        assert!(session.on_key(KeyEvent::Boundary(BoundaryKey::Punctuation('.'))).is_empty());
        for ch in "google".chars() {
            assert!(session.on_key(KeyEvent::Char(ch)).is_empty());
        }
        assert!(session.on_key(KeyEvent::Boundary(BoundaryKey::Punctuation('.'))).is_empty());
        for ch in "com".chars() {
            assert!(session.on_key(KeyEvent::Char(ch)).is_empty());
        }
        assert!(session.on_key(KeyEvent::Boundary(BoundaryKey::Space)).is_empty());

        // Typing `pechalo ` -> `প্যাঁচালো `, then Shift+Backspace reverts cleanly to `pechalo `!
        for ch in "pechalo".chars() {
            session.on_key(KeyEvent::Char(ch));
        }
        let converted = session.on_key(KeyEvent::Boundary(BoundaryKey::Space));
        assert_eq!(
            converted,
            vec![
                KeyAction::SendBackspaces(7),
                KeyAction::SendUnicode("প্যাঁচালো".to_string()),
            ]
        );
        let reverted = session.on_key(KeyEvent::RevertLast);
        assert_eq!(
            reverted,
            vec![
                KeyAction::SendBackspaces("প্যাঁচালো".chars().count() + 1),
                KeyAction::SendUnicode("pechalo ".to_string()),
            ]
        );
        // Second revert is a safe no-op
        assert!(session.on_key(KeyEvent::RevertLast).is_empty());

        // Reverting an Enter-committed word restores raw Latin + Enter boundary
        for ch in "ami".chars() {
            session.on_key(KeyEvent::Char(ch));
        }
        let enter_commit = session.on_key(KeyEvent::Boundary(BoundaryKey::Enter));
        assert_eq!(
            enter_commit,
            vec![
                KeyAction::SendBackspaces(3),
                KeyAction::SendUnicode("আমি".to_string()),
            ]
        );
        assert_eq!(
            session.on_key(KeyEvent::RevertLast),
            vec![
                KeyAction::SendBackspaces("আমি".chars().count() + 1),
                KeyAction::SendUnicode("ami".to_string()),
                KeyAction::SendEnter,
            ]
        );

        // Live keystroke-by-keystroke `foo.com ` retroactively restores ASCII `foo.com`
        for ch in "foo".chars() {
            session.on_key(KeyEvent::Char(ch));
        }
        let dot_actions = session.on_key(KeyEvent::Boundary(BoundaryKey::Punctuation('.')));
        assert!(!dot_actions.is_empty());
        for ch in "com".chars() {
            session.on_key(KeyEvent::Char(ch));
        }
        let domain_restore = session.on_key(KeyEvent::Boundary(BoundaryKey::Space));
        assert_eq!(
            domain_restore.last(),
            Some(&KeyAction::SendUnicode("foo.com".to_string()))
        );

        // Live keystroke-by-keystroke hyphenated URL `https://github.com/enjin037/kotha-rust ` passes through untouched!
        for ch in "https://github".chars() {
            assert!(session.on_key(KeyEvent::Char(ch)).is_empty());
        }
        assert!(session.on_key(KeyEvent::Boundary(BoundaryKey::Punctuation('.'))).is_empty());
        for ch in "com/enjin037/kotha".chars() {
            assert!(session.on_key(KeyEvent::Char(ch)).is_empty());
        }
        assert!(session.on_key(KeyEvent::Boundary(BoundaryKey::Punctuation('-'))).is_empty());
        for ch in "rust".chars() {
            assert!(session.on_key(KeyEvent::Char(ch)).is_empty());
        }
        assert!(session.on_key(KeyEvent::Boundary(BoundaryKey::Space)).is_empty());
    }

    #[test]
    fn detects_ide_and_terminal_processes_for_auto_pause() {
        for proc_name in [
            "Code.exe",
            "cursor.exe",
            "WindowsTerminal.exe",
            "powershell.exe",
            "pwsh.exe",
            "cmd.exe",
            "wezterm-gui.exe",
            "alacritty.exe",
            "idea64.exe",
            "devenv.exe",
            "mintty.exe",
        ] {
            assert!(
                is_code_or_terminal_process(proc_name),
                "expected {proc_name} to pause phonetic keyboard"
            );
        }
        assert!(!is_code_or_terminal_process("chrome.exe"));
        assert!(!is_code_or_terminal_process("notepad.exe"));
        assert!(!is_code_or_terminal_process("WhatsApp.exe"));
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
