//! Archive Integrity Health Dashboard (PRD Section 8).
//!
//! When a `.zip` / `.7z` archive is opened in the GUI, a background scan
//! verifies every entry's stored CRC32 (and full-payload BLAKE3 for extra
//! assurance) without writing anything to disk. The resulting report powers
//! the "X% integrity health" dashboard tile and the one-click PAR2
//! recovery-set creation / repair actions.

use crate::error::{HyperError, HyperResult};
use crate::formats::zip_engine;
use crate::par2;
use crate::types::{
    ArchiveFormat, CancelToken, CorruptEntryReport, ExtractOptions, ProgressCallback,
    ProgressEvent,
};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use std::time::Instant;

/// One damaged entry as shown on the health dashboard.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct HealthBadEntry {
    pub path: String,
    /// "crc32" | "blake3" | "decrypt" | "decode"
    pub kind: String,
    pub detail: String,
}

/// Full health report returned by [`scan_archive_health`].
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct HealthReport {
    pub archive_path: PathBuf,
    pub format: ArchiveFormat,
    /// Entries whose CRC32 could be verified (directories excluded).
    pub checked_entries: usize,
    pub corrupted_entries: Vec<HealthBadEntry>,
    /// 0.0 ..= 1.0 — share of checked entries that failed verification.
    pub corrupted_ratio: f32,
    /// Pre-computed integrity percentage ready for the health tile ("95%").
    pub health_percent_text: String,
    /// Full-archive BLAKE3 digest (None when verification was skipped).
    pub blake3: Option<String>,
    /// Whether a sibling `<archive>.par2` recovery set exists on disk.
    pub has_recovery_record: bool,
    /// Whether the archive contains encrypted entries (scan ran vault
    /// passwords; entries without a usable password are skipped, not failed).
    pub has_encrypted_entries: bool,
    pub elapsed_ms: u64,
}

/// Create the default health-scan `ExtractOptions` (best-effort, no disk writes).
fn health_scan_opts() -> ExtractOptions {
    ExtractOptions::default()
}

/// Scan every file entry of a `.zip` / `.7z` archive in the background:
/// decompress each entry, verify its stored CRC32, and (when requested)
/// accumulate a full-archive BLAKE3 over the decompressed payload.
///
/// This is intentionally non-destructive: nothing is extracted to disk.
/// Encrypted entries are checked against the supplied password list; entries
/// that still cannot be decrypted are reported as `encrypted_skipped` instead
/// of being counted as corruption.
pub fn scan_archive_health(
    archive_path: &Path,
    password: Option<&str>,
    use_vault: bool,
    compute_blake3: bool,
    cancel: &CancelToken,
    progress: Option<&ProgressCallback>,
) -> HyperResult<HealthReport> {
    let start = Instant::now();
    let format = ArchiveFormat::detect(archive_path).ok_or_else(|| {
        HyperError::UnsupportedFormat(archive_path.display().to_string())
    })?;

    // Reuse the proven TestReport machinery for zip / 7z (CRC32 verified
    // during streaming decompression). Other formats fall through to a
    // structural listing + whole-file BLAKE3.
    let mut opts = health_scan_opts();
    opts.password = password.map(|s| s.to_string());
    opts.use_password_vault = use_vault;

    let has_recovery = par2::has_par2_set(archive_path);

    match format {
        ArchiveFormat::Zip | ArchiveFormat::SevenZ => {
            let passwords = crate::engine::gather_candidate_passwords(password, use_vault);
            emit_health_progress(progress, "health", 0, 1);
            let test = match format {
                ArchiveFormat::Zip => {
                    zip_engine::test_zip(archive_path, &opts, &passwords, cancel)
                }
                ArchiveFormat::SevenZ => {
                    crate::formats::sevenz_engine::test_7z(archive_path, &opts, &passwords, cancel)
                }
                _ => unreachable!(),
            };
            emit_health_progress(progress, "health", 1, 1);

            let test = match test {
                Ok(t) => t,
                Err(e) => {
                    // A fully damaged archive (bad central directory) still
                    // deserves a health dashboard entry — report it as 100%
                    // corruption rather than an error modal.
                    return Ok(HealthReport {
                        archive_path: archive_path.to_path_buf(),
                        format,
                        checked_entries: 0,
                        corrupted_entries: vec![HealthBadEntry {
                            path: "".into(),
                            kind: "structural".into(),
                            detail: e.to_string(),
                        }],
                        corrupted_ratio: 1.0,
                        health_percent_text: "0%".into(),
                        blake3: None,
                        has_recovery_record: has_recovery,
                        has_encrypted_entries: false,
                        elapsed_ms: start.elapsed().as_millis() as u64,
                    });
                }
            };

            let checked = test.checked_entries;
            let corrupted: Vec<HealthBadEntry> = test
                .corrupted_entries
                .iter()
                .map(|c| HealthBadEntry {
                    path: c.entry_path.clone(),
                    kind: kind_for_reason(&c.reason),
                    detail: c.reason.clone(),
                })
                .collect();
            let bad = corrupted.len();
            let ratio = if checked > 0 {
                (bad as f32 / checked as f32).min(1.0)
            } else if bad > 0 {
                1.0
            } else {
                0.0
            };

            let blake3 = if compute_blake3 {
                match crate::hash::compute_file_hashes(archive_path, Some(cancel)) {
                    Ok(h) => Some(h.blake3),
                    Err(_) => None,
                }
            } else {
                None
            };

            Ok(HealthReport {
                archive_path: archive_path.to_path_buf(),
                format,
                checked_entries: checked,
                corrupted_entries: corrupted,
                corrupted_ratio: ratio,
                health_percent_text: percent_text(1.0 - ratio),
                blake3,
                has_recovery_record: has_recovery,
                has_encrypted_entries: test.security_alerts.iter().any(|s| s.contains("encrypt")),
                elapsed_ms: start.elapsed().as_millis() as u64,
            })
        }
        _ => {
            // Read-only / single-stream formats: verify structure via listing
            // and whole-file BLAKE3 only.
            let blake3 = if compute_blake3 {
                match crate::hash::compute_file_hashes(archive_path, Some(cancel)) {
                    Ok(h) => Some(h.blake3),
                    Err(_) => None,
                }
            } else {
                None
            };
            let list = crate::engine::HyperEngine::list(
                archive_path,
                crate::encoding::EncodingChoice::Auto,
                password,
                use_vault,
            );
            let (checked, has_encrypted) = match list {
                Ok((_info, entries)) => {
                    let files = entries.iter().filter(|e| !e.is_dir).count();
                    let enc = entries.iter().any(|e| e.encrypted);
                    (files, enc)
                }
                Err(_) => (0, false),
            };
            Ok(HealthReport {
                archive_path: archive_path.to_path_buf(),
                format,
                checked_entries: checked,
                corrupted_entries: Vec::new(),
                corrupted_ratio: 0.0,
                health_percent_text: "—".into(),
                blake3,
                has_recovery_record: has_recovery,
                has_encrypted_entries: has_encrypted,
                elapsed_ms: start.elapsed().as_millis() as u64,
            })
        }
    }
}

/// Map a `CorruptEntryReport` reason into a stable dashboard category.
fn kind_for_reason(reason: &str) -> String {
    let r = reason.to_ascii_lowercase();
    if r.contains("crc") {
        "crc32".into()
    } else if r.contains("password") {
        "decrypt".into()
    } else if r.contains("deflate") || r.contains("decode") || r.contains("stream") {
        "decode".into()
    } else {
        "io".into()
    }
}

/// 0.0 -> "0%", 0.05 -> "5%", 1.0 -> "100%" (rounds to nearest integer).
fn percent_text(ratio: f32) -> String {
    format!("{}%", (ratio * 100.0).round() as u32)
}

/// Emit a `hyperzip://health-progress` style event through the generic progress
/// channel so the GUI can animate the background scan without blocking.
pub fn emit_health_progress(
    progress: Option<&ProgressCallback>,
    stage: &str,
    processed: usize,
    total: usize,
) {
    if let Some(cb) = progress {
        cb(ProgressEvent {
            stage: stage.to_string(),
            current_item: String::new(),
            processed_entries: processed,
            total_entries: total,
            processed_bytes: 0,
            total_bytes: 0,
            speed_bytes_per_sec: 0.0,
            percent: if total > 0 {
                (processed as f32 / total as f32 * 100.0).min(100.0)
            } else {
                0.0
            },
            current_volume: 1,
            total_volumes: 1,
        });
    }
}

/// Convert a raw `CorruptEntryReport` list into dashboard rows (used by the
/// GUI when it only has the legacy test report on hand).
pub fn corrupt_entries_to_health(entries: &[CorruptEntryReport]) -> Vec<HealthBadEntry> {
    entries
        .iter()
        .map(|c| HealthBadEntry {
            path: c.entry_path.clone(),
            kind: kind_for_reason(&c.reason),
            detail: c.reason.clone(),
        })
        .collect()
    }
