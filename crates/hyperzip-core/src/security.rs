//! Security Shield: Zip Slip protection, Zip Bomb circuit breaker, and Symlink Escape defense.

use crate::error::{HyperError, HyperResult};
use serde::{Deserialize, Serialize};
use std::path::{Component, Path, PathBuf};
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};

/// Configurable security limits enforced during extraction and testing.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SecurityPolicy {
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
}

impl Default for SecurityPolicy {
    fn default() -> Self {
        Self {
            max_compression_ratio: 100.0,
            ratio_check_min_bytes: 10 * 1024 * 1024, // 10 MiB
            max_total_extracted_bytes: 50 * 1024 * 1024 * 1024, // 50 GiB
            max_single_file_bytes: 20 * 1024 * 1024 * 1024, // 20 GiB
            max_entry_count: 2_000_000,
            max_nesting_depth: 64,
            block_symlink_escape: true,
            block_ntfs_ads: true,
        }
    }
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
