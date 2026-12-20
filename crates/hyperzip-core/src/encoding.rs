//! Cross-platform filename encoding detection & anti-garbled decoder (`chardetng` + `encoding_rs`).

use crate::types::ArchiveEntry;
use chardetng::EncodingDetector;
use encoding_rs::{Encoding, BIG5, EUC_KR, GB18030, GBK, SHIFT_JIS, UTF_8, WINDOWS_1252};
use serde::{Deserialize, Serialize};

/// Filename character encoding selection (PRD Section 4.2.4).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "kebab-case")]
pub enum EncodingChoice {
    #[default]
    Auto,
    Utf8,
    Gbk,
    Gb18030,
    ShiftJis,
    Big5,
    EucKr,
    Windows1252,
}

impl EncodingChoice {
    pub fn all() -> &'static [EncodingChoice] {
        &[
            Self::Auto,
            Self::Utf8,
            Self::Gbk,
            Self::Gb18030,
            Self::ShiftJis,
            Self::Big5,
            Self::EucKr,
            Self::Windows1252,
        ]
    }

    pub fn display_name(&self) -> &'static str {
        match self {
            Self::Auto => "自动检测 (Auto)",
            Self::Utf8 => "UTF-8",
            Self::Gbk => "GBK (简体中文)",
            Self::Gb18030 => "GB18030 (中文扩展)",
            Self::ShiftJis => "Shift-JIS (日本語)",
            Self::Big5 => "Big5 (繁體中文)",
            Self::EucKr => "EUC-KR (한국어)",
            Self::Windows1252 => "Windows-1252 (Latin)",
        }
    }

    pub fn from_cli_str(s: &str) -> Option<Self> {
        match s.to_ascii_lowercase().as_str() {
            "auto" => Some(Self::Auto),
            "utf8" | "utf-8" => Some(Self::Utf8),
            "gbk" | "cp936" => Some(Self::Gbk),
            "gb18030" => Some(Self::Gb18030),
            "shift-jis" | "shift_jis" | "sjis" | "cp932" => Some(Self::ShiftJis),
            "big5" | "cp950" => Some(Self::Big5),
            "euc-kr" | "euc_kr" | "cp949" => Some(Self::EucKr),
            "windows-1252" | "latin1" | "cp1252" => Some(Self::Windows1252),
            _ => None,
        }
    }

    pub fn to_encoding_rs(&self) -> Option<&'static Encoding> {
        match self {
            Self::Auto => None,
            Self::Utf8 => Some(UTF_8),
            Self::Gbk => Some(GBK),
            Self::Gb18030 => Some(GB18030),
            Self::ShiftJis => Some(SHIFT_JIS),
            Self::Big5 => Some(BIG5),
            Self::EucKr => Some(EUC_KR),
            Self::Windows1252 => Some(WINDOWS_1252),
        }
    }
}

/// Detect the most likely character encoding from a collection of raw filename byte slices.
pub fn detect_filenames_encoding(raw_names: &[&[u8]]) -> &'static Encoding {
    // Fast-path: if all non-ASCII names are valid UTF-8, return UTF-8 immediately.
    let mut has_non_ascii = false;
    let mut all_valid_utf8 = true;

    for raw in raw_names {
        if raw.iter().any(|&b| b >= 0x80) {
            has_non_ascii = true;
            if std::str::from_utf8(raw).is_err() {
                all_valid_utf8 = false;
                break;
            }
        }
    }

    if !has_non_ascii || all_valid_utf8 {
        return UTF_8;
    }

    // Feed all non-UTF8 samples into chardetng
    let mut detector = EncodingDetector::new();
    for raw in raw_names {
        if raw.iter().any(|&b| b >= 0x80) {
            detector.feed(raw, false);
            detector.feed(b"\n", false);
        }
    }
    detector.feed(b"", true);

    // Prefer CJK-aware guess (common for legacy Windows/macOS archives in Asia)
    let guessed = detector.guess(None, true);

    // If chardetng returns windows-1252 on short CJK filenames, verify if GBK decodes cleanly without errors
    if guessed == WINDOWS_1252 {
        let mut gbk_clean = true;
        for raw in raw_names {
            if raw.iter().any(|&b| b >= 0x80) {
                let (_, _, had_errors) = GBK.decode(raw);
                if had_errors {
                    gbk_clean = false;
                    break;
                }
            }
        }
        if gbk_clean {
            return GBK;
        }
    }

    guessed
}

/// Decode a single raw filename using the specified encoding choice or auto-detected encoding.
pub fn decode_filename(
    raw: &[u8],
    choice: EncodingChoice,
    detected: Option<&'static Encoding>,
) -> String {
    if raw.is_ascii() {
        return String::from_utf8_lossy(raw).replace('\\', "/");
    }

    let enc = match choice {
        EncodingChoice::Auto => {
            if let Ok(s) = std::str::from_utf8(raw) {
                return s.replace('\\', "/");
            }
            detected.unwrap_or_else(|| detect_filenames_encoding(&[raw]))
        }
        other => other.to_encoding_rs().unwrap_or(UTF_8),
    };

    let (cow, _, _) = enc.decode(raw);
    cow.replace('\\', "/")
}

/// Re-decode all entry paths in-place when the user switches encoding in GUI or CLI.
pub fn redecode_entries(entries: &mut [ArchiveEntry], choice: EncodingChoice) -> String {
    let raw_slices: Vec<&[u8]> = entries
        .iter()
        .filter(|e| !e.raw_name.is_empty())
        .map(|e| e.raw_name.as_slice())
        .collect();

    let detected = if choice == EncodingChoice::Auto {
        detect_filenames_encoding(&raw_slices)
    } else {
        choice.to_encoding_rs().unwrap_or(UTF_8)
    };

    for entry in entries.iter_mut() {
        if !entry.raw_name.is_empty() {
            entry.path = decode_filename(&entry.raw_name, choice, Some(detected));
        }
    }

    detected.name().to_string()
}
