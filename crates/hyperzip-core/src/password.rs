//! Strong password generator (CSPRNG via `OsRng`) and real-time password strength / weak-password evaluator.

use rand::rngs::OsRng;
use rand::RngCore;
use serde::{Deserialize, Serialize};
use zeroize::Zeroizing;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum PasswordStrength {
    VeryWeak,
    Weak,
    Fair,
    Strong,
    VeryStrong,
}

impl PasswordStrength {
    pub fn label_zh(&self) -> &'static str {
        match self {
            Self::VeryWeak => "极弱",
            Self::Weak => "较弱",
            Self::Fair => "一般",
            Self::Strong => "强",
            Self::VeryStrong => "极强",
        }
    }

    pub fn label_en(&self) -> &'static str {
        match self {
            Self::VeryWeak => "Very Weak",
            Self::Weak => "Weak",
            Self::Fair => "Fair",
            Self::Strong => "Strong",
            Self::VeryStrong => "Very Strong",
        }
    }

    /// Localized label matching the UI language.
    pub fn label(&self, lang: crate::config::Language) -> &'static str {
        match lang {
            crate::config::Language::ZhCn => self.label_zh(),
            crate::config::Language::EnUs => self.label_en(),
            crate::config::Language::JaJp => match self {
                Self::VeryWeak => "非常に弱い",
                Self::Weak => "弱い",
                Self::Fair => "普通",
                Self::Strong => "強い",
                Self::VeryStrong => "非常に強い",
            },
        }
    }
}

/// Real-time assessment of an archive password.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PasswordStrengthReport {
    /// 0..=100 normalized score.
    pub score: u8,
    /// Estimated entropy in bits.
    pub entropy_bits: f64,
    pub level: PasswordStrength,
    pub is_common_weak: bool,
    pub warnings: Vec<String>,
    pub suggestions: Vec<String>,
}

/// Built-in offline blacklist of the most commonly breached / trivial passwords.
const COMMON_WEAK_PASSWORDS: &[&str] = &[
    "password",
    "123456",
    "12345678",
    "123456789",
    "1234567890",
    "qwerty",
    "abc123",
    "111111",
    "000000",
    "123123",
    "admin",
    "letmein",
    "welcome",
    "monkey",
    "dragon",
    "master",
    "iloveyou",
    "sunshine",
    "princess",
    "football",
    "shadow",
    "superman",
    "qazwsx",
    "1qaz2wsx",
    "666666",
    "888888",
    "5201314",
    "1234567",
    "12345",
    "1234",
    "password1",
    "password123",
    "p@ssword",
    "p@ssw0rd",
    "passw0rd",
    "root",
    "test",
    "guest",
    "default",
    "changeme",
    "qwerty123",
    "asdfgh",
    "zxcvbn",
    "112233",
    "654321",
    "hyperzip",
    "archive",
    "secret",
    "zip",
    "7zip",
    "winrar",
];

fn has_repeated_run(s: &str, min_run: usize) -> bool {
    let mut chars = s.chars();
    let Some(mut prev) = chars.next() else {
        return false;
    };
    let mut run = 1usize;
    for ch in chars {
        if ch == prev {
            run += 1;
            if run >= min_run {
                return true;
            }
        } else {
            prev = ch;
            run = 1;
        }
    }
    false
}

fn has_sequential_run(s: &str, min_run: usize) -> bool {
    let bytes: Vec<u8> = s.to_ascii_lowercase().bytes().collect();
    if bytes.len() < min_run {
        return false;
    }
    let mut asc = 1usize;
    let mut desc = 1usize;
    for w in bytes.windows(2) {
        if w[1] == w[0].wrapping_add(1)
            && w[0].is_ascii_alphanumeric()
            && w[1].is_ascii_alphanumeric()
        {
            asc += 1;
            desc = 1;
        } else if w[0] == w[1].wrapping_add(1)
            && w[0].is_ascii_alphanumeric()
            && w[1].is_ascii_alphanumeric()
        {
            desc += 1;
            asc = 1;
        } else {
            asc = 1;
            desc = 1;
        }
        if asc >= min_run || desc >= min_run {
            return true;
        }
    }
    false
}

/// Evaluate password strength, entropy, and common-leak/pattern risks offline.
pub fn evaluate_password_strength(password: &str) -> PasswordStrengthReport {
    if password.is_empty() {
        return PasswordStrengthReport {
            score: 0,
            entropy_bits: 0.0,
            level: PasswordStrength::VeryWeak,
            is_common_weak: false,
            warnings: vec!["密码为空".to_string()],
            suggestions: vec!["建议使用至少 12 位包含大小写、数字与符号的随机密码".to_string()],
        };
    }

    let char_count = password.chars().count();
    let lower = password.to_ascii_lowercase();
    let is_common_weak = COMMON_WEAK_PASSWORDS.contains(&lower.as_str());

    let has_lower = password.chars().any(|c| c.is_ascii_lowercase());
    let has_upper = password.chars().any(|c| c.is_ascii_uppercase());
    let has_digit = password.chars().any(|c| c.is_ascii_digit());
    let has_symbol = password
        .chars()
        .any(|c| !c.is_ascii_alphanumeric() && c.is_ascii());
    let has_unicode = !password.is_ascii();

    let mut charset_size = 0.0f64;
    if has_lower {
        charset_size += 26.0;
    }
    if has_upper {
        charset_size += 26.0;
    }
    if has_digit {
        charset_size += 10.0;
    }
    if has_symbol {
        charset_size += 32.0;
    }
    if has_unicode {
        charset_size += 100.0;
    }
    if charset_size == 0.0 {
        charset_size = 1.0;
    }

    let mut entropy = (char_count as f64) * charset_size.log2();
    let mut warnings = Vec::new();
    let mut suggestions = Vec::new();

    if is_common_weak {
        entropy = entropy.min(12.0);
        warnings.push("命中常见弱口令/泄露字典，极易被秒破".to_string());
        suggestions.push("请立即更换为高熵随机密码".to_string());
    }

    if char_count < 8 {
        warnings.push("长度不足 8 位".to_string());
        suggestions.push("建议长度至少 12-16 位".to_string());
    } else if char_count < 12 {
        suggestions.push("增加到 12 位以上可显著提升抗暴力破解能力".to_string());
    }

    let variety = [has_lower, has_upper, has_digit, has_symbol || has_unicode]
        .iter()
        .filter(|&&b| b)
        .count();
    if variety <= 1 {
        warnings.push("字符类型过于单一".to_string());
        suggestions.push("混合大小写字母、数字和特殊符号".to_string());
    } else if variety == 2 {
        suggestions.push("加入更多字符类型（如符号或大写字母）".to_string());
    }

    if has_repeated_run(password, 3) {
        entropy *= 0.8;
        warnings.push("包含连续重复字符（如 aaa / 111）".to_string());
    }
    if has_sequential_run(password, 4) {
        entropy *= 0.8;
        warnings.push("包含连续顺序字符（如 abcd / 1234）".to_string());
    }

    // Map entropy bits (0..=100+) into score 0..=100
    let score = if is_common_weak {
        (entropy.round() as i32).clamp(0, 15) as u8
    } else {
        ((entropy / 96.0) * 100.0).round().clamp(0.0, 100.0) as u8
    };

    let level = match score {
        0..=19 => PasswordStrength::VeryWeak,
        20..=39 => PasswordStrength::Weak,
        40..=59 => PasswordStrength::Fair,
        60..=79 => PasswordStrength::Strong,
        _ => PasswordStrength::VeryStrong,
    };

    PasswordStrengthReport {
        score,
        entropy_bits: (entropy * 10.0).round() / 10.0,
        level,
        is_common_weak,
        warnings,
        suggestions,
    }
}

/// Options for high-entropy CSPRNG password generation.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PasswordGenOptions {
    pub length: usize,
    pub uppercase: bool,
    pub lowercase: bool,
    pub digits: bool,
    pub symbols: bool,
    pub avoid_ambiguous: bool,
}

impl Default for PasswordGenOptions {
    fn default() -> Self {
        Self {
            length: 20,
            uppercase: true,
            lowercase: true,
            digits: true,
            symbols: true,
            avoid_ambiguous: true,
        }
    }
}

/// Generate a cryptographically strong random password wrapped in `Zeroizing<String>`.
pub fn generate_strong_password(opts: &PasswordGenOptions) -> Zeroizing<String> {
    let mut upper: Vec<char> = "ABCDEFGHIJKLMNOPQRSTUVWXYZ".chars().collect();
    let mut lower: Vec<char> = "abcdefghijklmnopqrstuvwxyz".chars().collect();
    let mut digits: Vec<char> = "0123456789".chars().collect();
    let symbols: Vec<char> = "!@#$%^&*()-_=+[]{}:;,.?/~".chars().collect();

    if opts.avoid_ambiguous {
        let amb = ['O', '0', 'I', 'l', '1'];
        upper.retain(|c| !amb.contains(c));
        lower.retain(|c| !amb.contains(c));
        digits.retain(|c| !amb.contains(c));
    }

    let mut groups: Vec<Vec<char>> = Vec::new();
    if opts.uppercase {
        groups.push(upper);
    }
    if opts.lowercase {
        groups.push(lower);
    }
    if opts.digits {
        groups.push(digits);
    }
    if opts.symbols {
        groups.push(symbols);
    }
    if groups.is_empty() {
        groups.push(
            "abcdefghijklmnopqrstuvwxyzABCDEFGHIJKLMNOPQRSTUVWXYZ0123456789"
                .chars()
                .collect(),
        );
    }

    let mut pool: Vec<char> = Vec::new();
    for g in &groups {
        pool.extend_from_slice(g);
    }

    let len = opts.length.max(groups.len()).clamp(8, 256);
    let mut out = Vec::with_capacity(len);
    let mut rng = OsRng;

    // Guarantee at least one character from each selected group
    for g in &groups {
        let idx = random_index(&mut rng, g.len());
        out.push(g[idx]);
    }
    while out.len() < len {
        let idx = random_index(&mut rng, pool.len());
        out.push(pool[idx]);
    }

    // Fisher-Yates shuffle with OsRng
    for i in (1..out.len()).rev() {
        let j = random_index(&mut rng, i + 1);
        out.swap(i, j);
    }

    Zeroizing::new(out.into_iter().collect())
}

fn random_index(rng: &mut OsRng, bound: usize) -> usize {
    if bound <= 1 {
        return 0;
    }
    // Rejection sampling to avoid modulo bias
    let limit = u64::MAX - (u64::MAX % bound as u64);
    loop {
        let val = rng.next_u64();
        if val < limit {
            return (val % bound as u64) as usize;
        }
    }
}

/// Options for generating a memorable high-entropy structured passphrase.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PassphraseOptions {
    /// Kept for compatibility; structured mode always emits an `adj-noun-verb-num-adj-noun` phrase
    /// (when `words >= 6`), or a shorter `noun-verb-num-adj-noun` phrase (when `words <= 5`).
    pub words: usize,
    /// Separator inserted between words (default `"-"`).
    pub separator: String,
    /// Include a random 3-digit number (100..=999) for extra entropy & policy compatibility.
    pub include_number: bool,
    /// Capitalize the first letter of each word.
    pub capitalize: bool,
}

impl Default for PassphraseOptions {
    fn default() -> Self {
        Self {
            words: 5,
            separator: "-".to_string(),
            include_number: true,
            capitalize: false,
        }
    }
}

const ADJECTIVES: &[&str] = &[
    "amber", "ancient", "arctic", "azure", "bold", "brave", "bright", "brisk", "calm", "cedar",
    "clear", "clever", "cobalt", "cool", "copper", "coral", "cozy", "crisp", "crystal", "curious",
    "daring", "deep", "deft", "distant", "eager", "early", "easy", "emerald", "fair", "fast",
    "fierce", "fine", "firm", "fleet", "fresh", "frosty", "gentle", "gilded", "glad", "glossy",
    "golden", "grand", "green", "happy", "hardy", "hazy", "honest", "icy", "indigo", "ivory",
    "jade", "jolly", "keen", "kind", "lively", "lone", "loud", "lucid", "lunar", "magic", "maple",
    "mellow", "merry", "mild", "misty", "modern", "mossy", "neat", "nimble", "noble", "north",
    "ochre", "olive", "open", "pale", "pastel", "peaceful", "pine", "plain", "placid", "proud",
    "pure", "quiet", "rapid", "rare", "red", "rich", "robust", "rosy", "royal", "rustic", "safe",
    "salty", "sandy", "serene", "sharp", "shiny", "silent", "silver", "simple", "sleek", "slim",
    "smart", "smooth", "snowy", "soft", "solar", "solid", "sonic", "south", "spare", "spicy",
    "spry", "stark", "steady", "still", "stone", "stout", "sunny", "super", "sweet", "swift",
    "tall", "tame", "teal", "tender", "tidy", "tiny", "tough", "true", "umber", "urban", "vast",
    "velvet", "vivid", "warm", "west", "white", "wild", "wise", "witty", "wooden", "young",
    "zesty",
];

const NOUNS: &[&str] = &[
    "acorn", "anchor", "apple", "arch", "arrow", "aspen", "atlas", "badge", "baker", "bamboo",
    "banjo", "basin", "beach", "beacon", "bear", "berry", "bison", "blade", "bloom", "boat",
    "breeze", "brick", "bridge", "brook", "cabin", "cactus", "camel", "canal", "canoe", "canyon",
    "carpet", "castle", "cedar", "chalk", "cherry", "chess", "chime", "cliff", "clock", "cloud",
    "clover", "coast", "coffee", "comet", "compass", "crane", "creek", "crest", "crown", "daisy",
    "deer", "delta", "desert", "diary", "dolphin", "dragon", "drum", "dune", "eagle", "echo",
    "ember", "falcon", "feather", "fern", "field", "finch", "flame", "flint", "flute", "forest",
    "forge", "fox", "frost", "galaxy", "garden", "garnet", "gate", "gazelle", "geyser", "glacier",
    "globe", "grain", "granite", "grape", "grove", "guitar", "harbor", "hare", "haven", "hawk",
    "hazel", "hearth", "helix", "heron", "hill", "honey", "island", "jacket", "jaguar", "jewel",
    "jungle", "kestrel", "kettle", "kite", "koala", "lagoon", "lantern", "larch", "laurel",
    "lemon", "lilac", "linden", "lion", "lotus", "lynx", "magnet", "mango", "marble", "marsh",
    "meadow", "melon", "mesa", "meteor", "mint", "mirror", "mist", "mosaic", "moose", "needle",
    "nimbus", "nutmeg", "oasis", "ocean", "onyx", "opal", "orange", "orbit", "orchid", "osprey",
    "otter", "owl", "paddle", "palm", "panda", "paper", "path", "peach", "pearl", "pebble",
    "pelican", "pepper", "petal", "pine", "planet", "plaza", "plume", "pocket", "pond", "poplar",
    "porch", "prism", "puma", "quartz", "quill", "quilt", "rabbit", "radar", "rain", "raven",
    "reef", "ridge", "ripple", "river", "robin", "rocket", "rowan", "ruby", "saddle", "sail",
    "salmon", "sand", "saturn", "scarf", "scroll", "seed", "shadow", "shell", "shield", "shore",
    "slate", "slope", "smoke", "spark", "sparrow", "sphere", "spruce", "star", "stream", "summit",
    "sun", "swan", "table", "temple", "thistle", "thorn", "thrush", "tiger", "timber", "topaz",
    "tower", "trail", "tree", "tulip", "tundra", "tunnel", "turtle", "valley", "vessel", "violet",
    "vista", "walnut", "wave", "whale", "willow", "window", "wind", "winter", "wolf", "wood",
    "wren", "zenith", "zephyr",
];

const VERBS: &[&str] = &[
    "admires", "anchors", "awakens", "balances", "beholds", "blesses", "boards", "builds", "calls",
    "carries", "carves", "catches", "charts", "chases", "checks", "cheers", "chooses", "climbs",
    "closes", "collects", "colors", "crafts", "crosses", "dances", "draws", "dreams", "drifts",
    "drives", "drops", "earns", "echoes", "enters", "explores", "faces", "fetches", "finds",
    "flies", "floats", "follows", "forges", "frames", "gains", "gathers", "gazes", "glides",
    "glows", "greets", "grows", "guards", "guides", "hears", "helps", "hides", "holds", "honors",
    "hopes", "hunts", "joins", "jumps", "keeps", "knows", "lands", "laughs", "leads", "leaps",
    "learns", "leaves", "lends", "lifts", "lights", "likes", "links", "listens", "locks", "looks",
    "loves", "makes", "maps", "marks", "meets", "mends", "merges", "minds", "moves", "names",
    "notes", "opens", "orbits", "packs", "paints", "passes", "picks", "pilots", "places", "plans",
    "plants", "plays", "plucks", "points", "pulls", "pushes", "protects", "races", "raises",
    "reads", "reaches", "rests", "rides", "rings", "rises", "roams", "rolls", "rows", "runs",
    "sails", "saves", "scans", "sculpts", "seeks", "sees", "sends", "shapes", "shares", "shines",
    "shows", "sings", "skips", "smiles",
];

fn fmt_word(word: &str, capitalize: bool) -> String {
    if capitalize {
        let mut chars = word.chars();
        match chars.next() {
            Some(c) => c.to_ascii_uppercase().to_string() + chars.as_str(),
            None => String::new(),
        }
    } else {
        word.to_string()
    }
}

/// Generate a memorable structured passphrase (`adj-noun-verb-num-adj-noun` by default)
/// using OS CSPRNG (`OsRng`).
pub fn generate_strong_passphrase(opts: &PassphraseOptions) -> Zeroizing<String> {
    let mut rng = OsRng;
    let sep = if opts.separator.is_empty() {
        "-"
    } else {
        opts.separator.as_str()
    };

    let pick = |rng: &mut OsRng, list: &[&str]| -> String {
        fmt_word(list[random_index(rng, list.len())], opts.capitalize)
    };

    let mut parts: Vec<String> = Vec::with_capacity(6);
    if opts.words >= 6 {
        parts.push(pick(&mut rng, ADJECTIVES));
    }
    parts.push(pick(&mut rng, NOUNS));
    parts.push(pick(&mut rng, VERBS));
    if opts.include_number {
        let num = random_index(&mut rng, 900) + 100; // 100..=999 (~9.8 bits)
        parts.push(num.to_string());
    }
    parts.push(pick(&mut rng, ADJECTIVES));
    parts.push(pick(&mut rng, NOUNS));

    Zeroizing::new(parts.join(sep))
}
