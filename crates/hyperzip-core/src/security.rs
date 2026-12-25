//! Security Shield: Zip Slip protection, Zip Bomb circuit breaker, and Symlink Escape defense.

use crate::error::{HyperError, HyperResult};
use serde::{Deserialize, Serialize};
use std::path::{Component, Path, PathBuf};
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};

/// Configurable security limits enforced during extraction and testing.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SecurityPolicy {
    /// Skip Windows Defender (`MpCmdRun.exe`) custom scan even when
    /// `defender_scan_before_extract` is enabled. Defender's custom scan is
    /// known to occasionally false-positive on legitimate archives (e.g. packed
    /// installers, self-extracting executables). Defaults to `false` so the
    /// user's explicit Defender opt-in is honored.
    #[serde(default)]
    pub skip_defender_protection: bool,
    /// Maximum allowed uncompressed-to-compressed ratio per entry before triggering Zip Bomb alert.
    pub max_compression_ratio: f64,
    /// Minimum uncompressed size (bytes) before compression ratio check activates (avoids false positives on tiny zero-filled files).
    pub ratio_check_min_bytes: u64,
    /// Maximum cumulative extracted bytes allowed in a single operation (default: 50 GiB).
    pub max_total_extracted_bytes: u64,
    /// Maximum single file size allowed (default: 20 GiB).
    pub max_single_file_bytes: u64,
    /// Maximum number of entries allowed (default: 2,000,000).
    pub max_entry_count: usize,
    /// Maximum directory nesting depth (default: 64).
    pub max_nesting_depth: usize,
    /// Reject symlinks / hardlinks resolving outside destination root.
    pub block_symlink_escape: bool,
    /// Reject NTFS Alternate Data Streams (`file.txt:hidden`).
    pub block_ntfs_ads: bool,
    /// Propagate Windows Mark of the Web (`:Zone.Identifier`) ADS from source archive to extracted files.
    #[serde(default = "default_true")]
    pub propagate_motw: bool,
    /// Warn and highlight dangerous extensions (executables, scripts, shortcuts, double extensions).
    /// Disabling keeps only non-extension spoofing detection (RTLO / bidi override).
    #[serde(default = "default_true")]
    pub warn_dangerous_extensions: bool,
    /// Only surface critical-risk findings; hide warning-level entries (executables/scripts).
    #[serde(default)]
    pub only_show_critical_risks: bool,
    /// Block extraction of filenames containing Unicode bidi override (RTLO) characters.
    ///
    /// Defaults to `true`: RTLO / bidi override control characters have virtually no
    /// legitimate use inside archive entry filenames — their only practical purpose
    /// is visual spoofing (e.g. `发票\u{202E}gpj.exe` rendered as `发票exe.jpg`).
    /// End users are unlikely to discover this toggle, so strong blocking is on by
    /// default. Set to `false` to disable the hard block (the safe-display-name
    /// escaping and red highlighting in the list still apply).
    #[serde(default = "default_true")]
    pub block_rtlo_names: bool,
    /// Scan streaming in-memory extracted/previewed buffers using Windows AMSI.
    #[serde(default)]
    pub amsi_scan_enabled: bool,
    /// Run Windows Defender (`MpCmdRun.exe`) custom scan on archive before extraction.
    #[serde(default)]
    pub defender_scan_before_extract: bool,
    /// Archives the user has explicitly trusted (stored as normalized absolute paths);
    /// risky-entry confirmation dialog is bypassed for these archives for the session.
    #[serde(default)]
    pub trusted_archives: Vec<String>,
    /// Temporarily skip the strong-risk confirmation dialog for the current archive
    /// (per-session only; not persisted).
    #[serde(skip)]
    pub silent_risk_confirm: bool,
}

fn default_true() -> bool {
    true
}

impl Default for SecurityPolicy {
    fn default() -> Self {
        Self {
            skip_defender_protection: false,
            max_compression_ratio: 100.0,
            ratio_check_min_bytes: 10 * 1024 * 1024, // 10 MiB
            max_total_extracted_bytes: 50 * 1024 * 1024 * 1024, // 50 GiB
            max_single_file_bytes: 20 * 1024 * 1024 * 1024, // 20 GiB
            max_entry_count: 2_000_000,
            max_nesting_depth: 64,
            block_symlink_escape: true,
            block_ntfs_ads: true,
            propagate_motw: true,
            warn_dangerous_extensions: true,
            only_show_critical_risks: false,
            block_rtlo_names: true,
            amsi_scan_enabled: false,
            defender_scan_before_extract: false,
            trusted_archives: Vec::new(),
            silent_risk_confirm: false,
        }
    }
}

// ---------------------------------------------------------------------------
// Inbound Threat & Spoofing Inspection (RTLO, Double Extension, Executables)
// ---------------------------------------------------------------------------

/// Risk severity assigned to an archive entry filename.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum RiskLevel {
    Safe,
    Warning,
    Critical,
}

/// Specific spoofing or dangerous file category detected.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum FileRiskKind {
    /// Contains Unicode bidirectional override character (e.g. `U+202E` RTLO).
    RtloSpoofing,
    /// Decoy document/media extension followed by executable extension (e.g. `.pdf.exe`).
    DoubleExtension,
    /// Directly executable binary or installer (`.exe`, `.scr`, `.msi`, etc.).
    Executable,
    /// Script file (`.ps1`, `.vbs`, `.js`, `.bat`, `.cmd`, `.hta`, etc.).
    Script,
    /// Windows shortcut / shell link (`.lnk`, `.url`, `.pif`, `.scf`).
    Shortcut,
}

/// Full inspection result for a single archive entry path.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FileRiskReport {
    pub level: RiskLevel,
    pub reasons: Vec<FileRiskKind>,
    /// Safe display string with invisible bidi control characters visibly escaped.
    pub safe_display_name: String,
    /// Human-readable short summary (Chinese).
    pub summary_zh: String,
    /// Human-readable short summary (English).
    pub summary_en: String,
}

impl FileRiskReport {
    pub fn is_risky(&self) -> bool {
        self.level != RiskLevel::Safe
    }
}

/// Unicode bidirectional control characters used in filename spoofing attacks.
pub fn is_bidi_control_char(c: char) -> bool {
    matches!(
        c,
        '\u{202A}' // LRE
            | '\u{202B}' // RLE
            | '\u{202C}' // PDF
            | '\u{202D}' // LRO
            | '\u{202E}' // RLO (RTLO)
            | '\u{2066}' // LRI
            | '\u{2067}' // RLI
            | '\u{2068}' // FSI
            | '\u{2069}' // PDI
            | '\u{200E}' // LRM
            | '\u{200F}' // RLM
            | '\u{061C}' // ALM
    )
}

/// Returns true if the filename contains any Unicode bidi override / RTLO character.
pub fn contains_bidi_override(name: &str) -> bool {
    name.chars().any(is_bidi_control_char)
}

/// Escape invisible Unicode bidi control characters so users can never be visually deceived.
pub fn format_safe_display_name(name: &str) -> String {
    if !contains_bidi_override(name) {
        return name.to_string();
    }
    let mut out = String::with_capacity(name.len() + 16);
    for c in name.chars() {
        if is_bidi_control_char(c) {
            out.push_str(&format!("[U+{:04X}]", c as u32));
        } else {
            out.push(c);
        }
    }
    out
}

const DECOY_EXTENSIONS: &[&str] = &[
    "pdf", "doc", "docx", "xls", "xlsx", "ppt", "pptx", "txt", "rtf", "csv", "jpg", "jpeg", "png",
    "gif", "bmp", "webp", "svg", "mp4", "mp3", "wav", "avi", "mkv", "zip", "rar", "7z", "tar",
];

const EXECUTABLE_EXTENSIONS: &[&str] = &[
    "exe", "scr", "com", "msi", "msp", "cpl", "dll", "ocx", "sys", "drv", "jar", "msc", "appx",
    "msix",
];

const SCRIPT_EXTENSIONS: &[&str] = &[
    "bat", "cmd", "ps1", "psm1", "psd1", "vbs", "vbe", "js", "jse", "wsf", "wsh", "hta", "reg",
    "inf", "pyw", "sh",
];

const SHORTCUT_EXTENSIONS: &[&str] = &["lnk", "pif", "url", "scf", "desktop"];

/// Inspect an archive entry path for RTLO spoofing, double extensions, scripts, shortcuts, and executables.
pub fn inspect_entry_risk(entry_path: &str) -> FileRiskReport {
    let base = entry_path.rsplit(['/', '\\']).next().unwrap_or(entry_path);

    let mut level = RiskLevel::Safe;
    let mut reasons = Vec::new();
    let mut zh_parts = Vec::new();
    let mut en_parts = Vec::new();

    if contains_bidi_override(entry_path) {
        level = RiskLevel::Critical;
        reasons.push(FileRiskKind::RtloSpoofing);
        zh_parts.push("RTLO 双向字符伪装");
        en_parts.push("RTLO bidi spoofing");
    }

    // Split extensions safely (strip trailing spaces/dots that Windows ignores)
    let cleaned = base.trim_end_matches([' ', '.']);
    let lower = cleaned.to_ascii_lowercase();
    let parts: Vec<&str> = lower.split('.').collect();

    if parts.len() >= 2 {
        let last_ext = parts[parts.len() - 1];
        let is_exec = EXECUTABLE_EXTENSIONS.contains(&last_ext);
        let is_script = SCRIPT_EXTENSIONS.contains(&last_ext);
        let is_shortcut = SHORTCUT_EXTENSIONS.contains(&last_ext);

        if (is_exec || is_script || is_shortcut) && parts.len() >= 3 {
            let prev_ext = parts[parts.len() - 2].trim();
            if DECOY_EXTENSIONS.contains(&prev_ext) {
                level = RiskLevel::Critical;
                reasons.push(FileRiskKind::DoubleExtension);
                zh_parts.push("双重扩展名伪装");
                en_parts.push("double extension disguise");
            }
        }

        if is_exec {
            if level < RiskLevel::Warning {
                level = RiskLevel::Warning;
            }
            reasons.push(FileRiskKind::Executable);
            zh_parts.push("可执行程序");
            en_parts.push("executable");
        } else if is_script {
            if level < RiskLevel::Warning {
                level = RiskLevel::Warning;
            }
            reasons.push(FileRiskKind::Script);
            zh_parts.push("高危脚本");
            en_parts.push("script");
        } else if is_shortcut {
            level = RiskLevel::Critical;
            reasons.push(FileRiskKind::Shortcut);
            zh_parts.push("快捷方式");
            en_parts.push("shortcut");
        }
    }

    FileRiskReport {
        level,
        reasons,
        safe_display_name: format_safe_display_name(entry_path),
        summary_zh: zh_parts.join(" · "),
        summary_en: en_parts.join(" · "),
    }
}

/// Returns true if a filename risk finding should be surfaced in the UI under `policy`.
///
/// - `warn_dangerous_extensions = false` suppresses all extension-based findings
///   (executables, scripts, shortcuts, double extensions) and keeps only RTLO spoofing.
/// - `only_show_critical_risks = true` hides warning-level findings (executables/scripts).
pub fn is_risk_visible(
    level: RiskLevel,
    reasons: &[FileRiskKind],
    policy: &SecurityPolicy,
) -> bool {
    if !policy.warn_dangerous_extensions {
        return reasons
            .iter()
            .any(|r| matches!(r, FileRiskKind::RtloSpoofing));
    }
    if policy.only_show_critical_risks {
        return level == RiskLevel::Critical;
    }
    true
}

/// Returns true for OS-generated metadata/junk files stripped in Privacy / Clean Mode.
pub fn is_os_junk_file(archive_path: &str) -> bool {
    let norm = archive_path.replace('\\', "/");
    for seg in norm.split('/') {
        if seg.eq_ignore_ascii_case("__MACOSX") {
            return true;
        }
    }
    let name = norm.rsplit('/').next().unwrap_or(&norm);
    let lower = name.to_ascii_lowercase();
    lower == ".ds_store"
        || lower == "thumbs.db"
        || lower == "desktop.ini"
        || lower == "ehthumbs.db"
        || lower == "ehthumbs_vista.db"
        || lower == "icon\r"
        || (lower.starts_with("._") && lower.len() > 2)
}

const WINDOWS_RESERVED_NAMES: &[&str] = &[
    "CON", "PRN", "AUX", "NUL", "COM1", "COM2", "COM3", "COM4", "COM5", "COM6", "COM7", "COM8",
    "COM9", "LPT1", "LPT2", "LPT3", "LPT4", "LPT5", "LPT6", "LPT7", "LPT8", "LPT9",
];

/// Validate and sanitize an archive entry path against Zip Slip, absolute paths,
/// UNC prefixes, NTFS ADS, control characters, Windows device names, and excessive nesting.
///
/// Returns the safe joined output path strictly inside `dest_root`.
pub fn sanitize_archive_path(
    raw_entry_path: &str,
    dest_root: &Path,
    policy: &SecurityPolicy,
) -> HyperResult<PathBuf> {
    if raw_entry_path.is_empty() {
        return Err(HyperError::ZipSlipBlocked("<empty path>".into()));
    }

    // Reject NUL bytes or ASCII control characters
    if raw_entry_path.bytes().any(|b| b == 0 || b < 0x20) {
        return Err(HyperError::ZipSlipBlocked(raw_entry_path.to_string()));
    }

    // Optionally block Unicode bidi override / RTLO spoofing characters
    if policy.block_rtlo_names && contains_bidi_override(raw_entry_path) {
        return Err(HyperError::ThreatDetected(format!(
            "RTLO/bidi override character blocked in filename '{}'",
            format_safe_display_name(raw_entry_path)
        )));
    }

    // Normalize backslashes to forward slashes for uniform inspection
    let normalized = raw_entry_path.replace('\\', "/");

    // Reject leading slash or UNC path
    if normalized.starts_with('/') {
        return Err(HyperError::ZipSlipBlocked(raw_entry_path.to_string()));
    }

    // Reject Windows drive letter prefix like "C:/..." or "C:foo"
    let bytes = normalized.as_bytes();
    if bytes.len() >= 2 && bytes[0].is_ascii_alphabetic() && bytes[1] == b':' {
        return Err(HyperError::ZipSlipBlocked(raw_entry_path.to_string()));
    }

    let mut clean_rel = PathBuf::new();
    let mut depth = 0usize;

    for segment in normalized.split('/') {
        if segment.is_empty() || segment == "." {
            continue;
        }
        if segment == ".." {
            return Err(HyperError::ZipSlipBlocked(raw_entry_path.to_string()));
        }
        if policy.block_ntfs_ads && segment.contains(':') {
            return Err(HyperError::ZipSlipBlocked(raw_entry_path.to_string()));
        }
        // Reject trailing dots or spaces that Windows silently strips, which can
        // cause filename collisions or bypass extension checks.
        if segment.ends_with([' ', '.']) {
            return Err(HyperError::ZipSlipBlocked(format!(
                "Trailing dot or space in '{raw_entry_path}'"
            )));
        }

        // Check Windows reserved device names (with or without extension, e.g. "CON.txt")
        let stem = segment.split('.').next().unwrap_or(segment);
        let stem_upper = stem.trim_end_matches([' ', '.']).to_ascii_uppercase();
        if WINDOWS_RESERVED_NAMES.contains(&stem_upper.as_str()) {
            return Err(HyperError::ZipSlipBlocked(format!(
                "Reserved Windows device name in '{raw_entry_path}'"
            )));
        }

        depth += 1;
        if depth > policy.max_nesting_depth {
            return Err(HyperError::ZipBombBlocked(format!(
                "Nesting depth {} exceeds limit {} for '{}'",
                depth, policy.max_nesting_depth, raw_entry_path
            )));
        }

        clean_rel.push(segment);
    }

    if clean_rel.as_os_str().is_empty() {
        return Err(HyperError::ZipSlipBlocked(raw_entry_path.to_string()));
    }

    // Double-check Path components never contain Prefix, RootDir, or ParentDir
    for comp in clean_rel.components() {
        match comp {
            Component::Normal(_) => {}
            _ => return Err(HyperError::ZipSlipBlocked(raw_entry_path.to_string())),
        }
    }

    Ok(dest_root.join(clean_rel))
}

/// Validate that a symlink at `link_rel_path` pointing to `target` does not escape `dest_root`.
pub fn validate_symlink_target(
    link_rel_path: &str,
    target: &str,
    policy: &SecurityPolicy,
) -> HyperResult<()> {
    if !policy.block_symlink_escape {
        return Ok(());
    }

    let norm_target = target.replace('\\', "/");
    if norm_target.starts_with('/')
        || (norm_target.len() >= 2
            && norm_target.as_bytes()[0].is_ascii_alphabetic()
            && norm_target.as_bytes()[1] == b':')
    {
        return Err(HyperError::SymlinkEscapeBlocked {
            link: link_rel_path.to_string(),
            target: target.to_string(),
        });
    }

    // Simulate resolving `target` relative to `link_rel_path`'s parent directory
    let norm_link = link_rel_path.replace('\\', "/");
    let mut stack: Vec<&str> = norm_link
        .split('/')
        .filter(|s| !s.is_empty() && *s != ".")
        .collect();
    // Pop the symlink filename itself to get its parent directory
    stack.pop();

    for seg in norm_target.split('/') {
        match seg {
            "" | "." => {}
            ".." => {
                if stack.pop().is_none() {
                    return Err(HyperError::SymlinkEscapeBlocked {
                        link: link_rel_path.to_string(),
                        target: target.to_string(),
                    });
                }
            }
            other => stack.push(other),
        }
    }

    Ok(())
}

/// Thread-safe runtime circuit breaker that halts Zip Bombs during streaming decompression.
pub struct ZipBombGuard {
    policy: SecurityPolicy,
    total_bytes: AtomicU64,
    entry_count: AtomicUsize,
}

impl ZipBombGuard {
    pub fn new(policy: SecurityPolicy) -> Self {
        Self {
            policy,
            total_bytes: AtomicU64::new(0),
            entry_count: AtomicUsize::new(0),
        }
    }

    /// Check entry header metadata before starting extraction.
    pub fn check_entry_header(
        &self,
        entry_path: &str,
        compressed_size: u64,
        declared_uncompressed: u64,
    ) -> HyperResult<()> {
        let count = self.entry_count.fetch_add(1, Ordering::Relaxed) + 1;
        if count > self.policy.max_entry_count {
            return Err(HyperError::ZipBombBlocked(format!(
                "Entry count {} exceeds limit {}",
                count, self.policy.max_entry_count
            )));
        }

        if declared_uncompressed > self.policy.max_single_file_bytes {
            return Err(HyperError::ZipBombBlocked(format!(
                "Entry '{}' uncompressed size ({} bytes) exceeds single-file limit ({} bytes)",
                entry_path, declared_uncompressed, self.policy.max_single_file_bytes
            )));
        }

        if declared_uncompressed >= self.policy.ratio_check_min_bytes && compressed_size > 0 {
            let ratio = (declared_uncompressed as f64) / (compressed_size as f64);
            if ratio > self.policy.max_compression_ratio {
                return Err(HyperError::ZipBombBlocked(format!(
                    "Entry '{}' compression ratio {:.1}x exceeds threshold {:.1}x",
                    entry_path, ratio, self.policy.max_compression_ratio
                )));
            }
        }

        Ok(())
    }

    /// Record actual bytes written during streaming decompression and trip immediately if limits are breached.
    pub fn record_written_bytes(
        &self,
        entry_path: &str,
        chunk_bytes: u64,
        entry_written_so_far: u64,
        compressed_size: u64,
    ) -> HyperResult<()> {
        if entry_written_so_far > self.policy.max_single_file_bytes {
            return Err(HyperError::ZipBombBlocked(format!(
                "Entry '{}' exceeded single-file limit during streaming ({} bytes)",
                entry_path, entry_written_so_far
            )));
        }

        if entry_written_so_far >= self.policy.ratio_check_min_bytes && compressed_size > 0 {
            let ratio = (entry_written_so_far as f64) / (compressed_size as f64);
            if ratio > self.policy.max_compression_ratio {
                return Err(HyperError::ZipBombBlocked(format!(
                    "Entry '{}' streaming ratio {:.1}x exceeded threshold {:.1}x",
                    entry_path, ratio, self.policy.max_compression_ratio
                )));
            }
        }

        let total = self.total_bytes.fetch_add(chunk_bytes, Ordering::Relaxed) + chunk_bytes;
        if total > self.policy.max_total_extracted_bytes {
            return Err(HyperError::ZipBombBlocked(format!(
                "Total extracted size ({} bytes) exceeded limit ({} bytes)",
                total, self.policy.max_total_extracted_bytes
            )));
        }

        Ok(())
    }

    pub fn policy(&self) -> &SecurityPolicy {
        &self.policy
    }
}

impl SecurityPolicy {
    /// Normalize an archive path to a canonical string for trust-list matching.
    pub fn normalize_archive_key(path: &Path) -> String {
        let canonical = std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
        canonical.to_string_lossy().to_ascii_lowercase()
    }

    /// Returns true if the given archive path is in the trusted list or the user
    /// has opted to silently bypass risk confirmations for this session.
    pub fn is_archive_trusted(&self, archive_path: &Path) -> bool {
        let key = Self::normalize_archive_key(archive_path);
        self.trusted_archives
            .iter()
            .any(|t| t.to_ascii_lowercase() == key)
    }

    /// Add an archive to the persistent trust list (deduped, normalized).
    pub fn trust_archive(&mut self, archive_path: &Path) {
        let key = Self::normalize_archive_key(archive_path);
        if !self
            .trusted_archives
            .iter()
            .any(|t| t.eq_ignore_ascii_case(&key))
        {
            self.trusted_archives.push(key);
            self.trusted_archives.truncate(200);
        }
    }

    /// Remove an archive from the trust list.
    pub fn untrust_archive(&mut self, archive_path: &Path) {
        let key = Self::normalize_archive_key(archive_path);
        self.trusted_archives
            .retain(|t| !t.eq_ignore_ascii_case(&key));
    }

    /// Remove all trusted archive entries.
    pub fn clear_trusted_archives(&mut self) {
        self.trusted_archives.clear();
    }
}

#[cfg(test)]
mod risk_visibility_tests {
    use super::*;

    #[test]
    fn risk_display_policy_filters() {
        let mut policy = SecurityPolicy::default();
        let exe = [FileRiskKind::Executable];
        let double_ext = [FileRiskKind::DoubleExtension];
        let rtlo_exe = [FileRiskKind::RtloSpoofing, FileRiskKind::Executable];

        assert!(is_risk_visible(RiskLevel::Warning, &exe, &policy));
        assert!(is_risk_visible(RiskLevel::Critical, &double_ext, &policy));

        policy.only_show_critical_risks = true;
        assert!(!is_risk_visible(RiskLevel::Warning, &exe, &policy));
        assert!(is_risk_visible(RiskLevel::Critical, &double_ext, &policy));

        policy.warn_dangerous_extensions = false;
        assert!(!is_risk_visible(RiskLevel::Critical, &double_ext, &policy));
        assert!(is_risk_visible(RiskLevel::Critical, &rtlo_exe, &policy));
    }

    #[test]
    fn trailing_dot_or_space_blocked() {
        let policy = SecurityPolicy::default();
        let root = Path::new("dest");
        assert!(sanitize_archive_path("evil.exe ", root, &policy).is_err());
        assert!(sanitize_archive_path("evil.exe.", root, &policy).is_err());
        assert!(sanitize_archive_path("dir./file.txt", root, &policy).is_err());
        assert!(sanitize_archive_path("dir /file.txt", root, &policy).is_err());
        assert!(sanitize_archive_path("normal/file.txt", root, &policy).is_ok());
    }
}
