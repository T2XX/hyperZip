//! Streaming in-archive full-text search helpers (GUI + CLI).

use crate::types::ArchiveEntry;

/// Maximum uncompressed bytes read from a single entry during content search.
/// Keeps memory bounded; matches are still detected within the first chunk of larger files.
pub const CONTENT_SEARCH_MAX_BYTES: usize = 2 * 1024 * 1024;

/// Entries larger than this are skipped by the candidate heuristic.
pub const CONTENT_SEARCH_MAX_CANDIDATE_SIZE: u64 = 256 * 1024 * 1024;

/// Extensions treated as text documents for full-text search.
pub const TEXT_EXTENSIONS: &[&str] = &[
    "txt",
    "md",
    "markdown",
    "rst",
    "log",
    "csv",
    "tsv",
    "json",
    "jsonl",
    "xml",
    "yaml",
    "yml",
    "toml",
    "ini",
    "cfg",
    "conf",
    "properties",
    "env",
    "html",
    "htm",
    "xhtml",
    "css",
    "scss",
    "less",
    "js",
    "jsx",
    "ts",
    "tsx",
    "mjs",
    "cjs",
    "vue",
    "svelte",
    "rs",
    "c",
    "h",
    "cpp",
    "cc",
    "cxx",
    "hpp",
    "hh",
    "java",
    "kt",
    "kts",
    "scala",
    "py",
    "rb",
    "go",
    "cs",
    "fs",
    "fsx",
    "vb",
    "php",
    "phtml",
    "swift",
    "m",
    "mm",
    "dart",
    "lua",
    "pl",
    "pm",
    "sh",
    "bash",
    "zsh",
    "fish",
    "ps1",
    "psm1",
    "bat",
    "cmd",
    "sql",
    "ddl",
    "r",
    "jl",
    "groovy",
    "gradle",
    "dockerfile",
    "makefile",
    "mk",
    "cmake",
    "po",
    "pot",
    "srt",
    "vtt",
    "tex",
    "bib",
    "dot",
    "gv",
    "graphql",
    "proto",
    "thrift",
    "asn",
    "asc",
    "pem",
    "key",
    "pub",
    "cert",
    "p7",
];

/// Heuristic: is this entry likely to contain searchable text?
pub fn is_text_candidate(entry: &ArchiveEntry) -> bool {
    if entry.is_dir || entry.is_symlink {
        return false;
    }
    if entry.size > CONTENT_SEARCH_MAX_CANDIDATE_SIZE {
        return false;
    }
    let name = entry.path.rsplit(['/', '\\']).next().unwrap_or("");
    let Some((_, ext)) = name.rsplit_once('.') else {
        return false;
    };
    if ext.is_empty() {
        return false;
    }
    TEXT_EXTENSIONS.contains(&ext.to_ascii_lowercase().as_str())
}

/// Search decoded text bytes for `query`. Returns `(1-based line number, snippet)` of the
/// first matching line. Decoding is lossy UTF-8 so legacy text files still match best-effort.
pub fn search_text_bytes(bytes: &[u8], query: &str, case_sensitive: bool) -> Option<(u32, String)> {
    let text = String::from_utf8_lossy(bytes);
    let needle = if case_sensitive {
        query.to_string()
    } else {
        query.to_lowercase()
    };
    if needle.is_empty() {
        return None;
    }
    let needle_chars = needle.chars().count();

    for (idx, line) in text.lines().enumerate() {
        let match_start_char = if case_sensitive {
            let Some(pos) = line.find(&needle) else {
                continue;
            };
            line[..pos].chars().count()
        } else {
            let lowered = line.to_lowercase();
            let Some(pos) = lowered.find(&needle) else {
                continue;
            };
            lowered[..pos].chars().count()
        };

        let chars: Vec<char> = line.chars().collect();
        let match_start = match_start_char.min(chars.len());
        let take = 80usize;
        let from = match_start.saturating_sub(take / 2);
        let to = (match_start + needle_chars + take / 2).min(chars.len());
        let snippet: String = chars[from..to].iter().collect();
        let snippet = snippet.trim();
        let ellipsis_left = if from > 0 { "…" } else { "" };
        let ellipsis_right = if to < chars.len() { "…" } else { "" };
        return Some((
            idx as u32 + 1,
            format!("{ellipsis_left}{snippet}{ellipsis_right}"),
        ));
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(path: &str, size: u64, is_dir: bool) -> ArchiveEntry {
        ArchiveEntry {
            index: 0,
            path: path.to_string(),
            raw_name: Vec::new(),
            is_dir,
            is_symlink: false,
            symlink_target: None,
            size,
            compressed_size: size,
            modified: None,
            crc32: None,
            encrypted: false,
            method: String::new(),
            comment: None,
        }
    }

    #[test]
    fn candidate_filter_accepts_text_and_skips_binary_or_huge() {
        assert!(is_text_candidate(&entry("docs/readme.MD", 128, false)));
        assert!(!is_text_candidate(&entry("image.png", 128, false)));
        assert!(!is_text_candidate(&entry("folder", 0, true)));
        assert!(!is_text_candidate(&entry(
            "huge.txt",
            CONTENT_SEARCH_MAX_CANDIDATE_SIZE + 1,
            false
        )));
    }

    #[test]
    fn search_finds_line_and_snippet_case_insensitively() {
        let hay = b"first line\nSecond line has Needle here\nthird line\n";
        let (line, snippet) = search_text_bytes(hay, "needle", false).expect("match");
        assert_eq!(line, 2);
        assert!(snippet.contains("Needle"));
    }

    #[test]
    fn search_respects_case_sensitivity() {
        assert!(search_text_bytes(b"Hello World", "hello", true).is_none());
        assert!(search_text_bytes(b"Hello World", "hello", false).is_some());
    }

    #[test]
    fn search_snippet_is_safe_for_multibyte_text() {
        let hay = "前缀前缀前缀目标词汇后缀后缀后缀很长很长很长很长很长很长很长很长很长很长很长很长很长很长很长很长很长很长很长很长很长很长很长很长很长很长很长很长很长很长很长很长很长很长很长\n".as_bytes();
        let (line, snippet) = search_text_bytes(hay, "目标", false).expect("match");
        assert_eq!(line, 1);
        assert!(snippet.contains("目标"));
    }
}
