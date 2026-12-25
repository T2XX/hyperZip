//! Archive Integrity Health Dashboard (PRD Section 8).
//!
//! When a `.zip` / `.7z` archive is opened in the GUI, a background scan
//! verifies every entry's stored CRC32 without writing anything to disk. The
//! resulting report powers the "X% integrity health" dashboard tile and the
//! one-click PAR2 recovery-set creation / repair actions.

use crate::error::{HyperError, HyperResult};
use crate::formats::zip_engine;
use crate::par2;
use crate::types::{
    ArchiveFormat, CancelToken, CorruptEntryReport, ExtractOptions, ProgressCallback, ProgressEvent,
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

/// Default per-entry size cap for the automatic (background) health scan:
/// entries larger than this are skipped so opening a multi-GB archive stays
/// responsive. A manual re-check always verifies every entry.
pub const AUTO_SCAN_ENTRY_LIMIT_BYTES: u64 = 32 * 1024 * 1024;

/// Default total decompression budget for the automatic health scan. Without
/// it, an archive made of many medium-sized entries (each below the per-entry
/// cap) would still take seconds to minutes to verify.
pub const AUTO_SCAN_TOTAL_LIMIT_BYTES: u64 = 256 * 1024 * 1024;

/// Full health report returned by [`scan_archive_health`].
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct HealthReport {
    pub archive_path: PathBuf,
    pub format: ArchiveFormat,
    /// Entries whose CRC32 could be verified (directories excluded).
    pub checked_entries: usize,
    /// Entries not verified because they exceed the caller's size limit.
    #[serde(default)]
    pub skipped_entries: usize,
    pub corrupted_entries: Vec<HealthBadEntry>,
    /// 0.0 ..= 1.0 — share of checked entries that failed verification.
    pub corrupted_ratio: f32,
    /// Pre-computed integrity percentage ready for the health tile ("95%").
    pub health_percent_text: String,
    /// Whole-archive digest. Always `None`: the health scan verifies per-entry
    /// CRC32 only (use the Hash dialog for an archive-level BLAKE3).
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
/// decompress each entry and verify its stored CRC32.
///
/// This is intentionally non-destructive: nothing is extracted to disk.
/// Encrypted entries are checked against the supplied password list; entries
/// that still cannot be decrypted are reported as `encrypted_skipped` instead
/// of being counted as corruption.
///
/// Per-entry verification only: every scheduled entry is decompressed and its
/// stored CRC32 re-checked. No whole-archive digest pass is performed (that
/// would read the entire multi-GB file again); use the Hash dialog when an
/// archive-level BLAKE3 digest is needed.
///
/// `max_entry_bytes` / `max_total_bytes` bound the work: when `Some(limit)`,
/// entries whose uncompressed size exceeds `max_entry_bytes` — and any entry
/// past the cumulative `max_total_bytes` decompression budget — are not
/// decompressed (they are counted in [`HealthReport::skipped_entries`]).
/// Pass `None` for both for a full verification.
pub fn scan_archive_health(
    archive_path: &Path,
    password: Option<&str>,
    use_vault: bool,
    max_entry_bytes: Option<u64>,
    max_total_bytes: Option<u64>,
    cancel: &CancelToken,
    progress: Option<&ProgressCallback>,
) -> HyperResult<HealthReport> {
    let start = Instant::now();
    let format = ArchiveFormat::detect(archive_path)
        .ok_or_else(|| HyperError::UnsupportedFormat(archive_path.display().to_string()))?;

    // Reuse the proven TestReport machinery for zip / 7z (CRC32 verified
    // during streaming decompression). Other formats fall through to a
    // structural listing only.
    let mut opts = health_scan_opts();
    opts.password = password.map(|s| s.to_string());
    opts.use_password_vault = use_vault;

    let has_recovery = par2::has_par2_set(archive_path);

    match format {
        ArchiveFormat::Zip | ArchiveFormat::SevenZ => {
            let passwords = crate::engine::gather_candidate_passwords(password, use_vault);
            let test = match format {
                ArchiveFormat::Zip => zip_engine::test_zip(
                    archive_path,
                    &opts,
                    &passwords,
                    cancel,
                    max_entry_bytes,
                    max_total_bytes,
                    progress,
                ),
                ArchiveFormat::SevenZ => crate::formats::sevenz_engine::test_7z(
                    archive_path,
                    &opts,
                    &passwords,
                    cancel,
                    max_entry_bytes,
                    max_total_bytes,
                    progress,
                ),
                _ => unreachable!(),
            };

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
                        skipped_entries: 0,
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

            // Nothing was verified (all entries exceeded the size cap): report
            // "—" instead of a misleading 100%.
            let health_percent_text = if checked == 0 && test.skipped_entries > 0 {
                "—".to_string()
            } else {
                format_health_percent(checked, bad)
            };

            Ok(HealthReport {
                archive_path: archive_path.to_path_buf(),
                format,
                checked_entries: checked,
                skipped_entries: test.skipped_entries,
                corrupted_entries: corrupted,
                corrupted_ratio: ratio,
                health_percent_text,
                blake3: None,
                has_recovery_record: has_recovery,
                has_encrypted_entries: test.security_alerts.iter().any(|s| s.contains("encrypt")),
                elapsed_ms: start.elapsed().as_millis() as u64,
            })
        }
        _ => {
            // Read-only / single-stream formats: structural listing only (no
            // payload verification is possible without a codec).
            emit_health_progress(progress, "health", 0, 1);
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
            emit_health_progress(progress, "health", 1, 1);
            Ok(HealthReport {
                archive_path: archive_path.to_path_buf(),
                format,
                checked_entries: checked,
                skipped_entries: 0,
                corrupted_entries: Vec::new(),
                corrupted_ratio: 0.0,
                health_percent_text: "—".into(),
                blake3: None,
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

/// Format health percentage with one decimal place when needed, never
/// reporting "100%" when at least one entry is corrupted or "0%" when at least
/// one entry passed.
pub fn format_health_percent(checked: usize, bad: usize) -> String {
    if bad == 0 {
        return "100%".to_string();
    }
    if checked == 0 || bad >= checked {
        return "0%".to_string();
    }
    let pct = ((checked - bad) as f64 / checked as f64) * 100.0;
    let clamped = pct.clamp(0.1, 99.9);
    let rounded = (clamped * 10.0).round() / 10.0;
    if (rounded.fract()).abs() < f64::EPSILON {
        format!("{:.0}%", rounded)
    } else {
        format!("{rounded:.1}%")
    }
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
