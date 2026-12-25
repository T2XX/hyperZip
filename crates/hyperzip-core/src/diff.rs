//! Archive "Diff & Merge" feature.
//!
//! Compare two archives (`base` vs `target`) and emit a structured per-entry
//! diff: `Added` / `Removed` / `Modified` / `SizeChanged` / `Identical`.
//!
//! Additionally produce an *incremental patch archive* that contains only the
//! entries that were added or modified in `target` relative to `base`. This is
//! the building block for backup workflows ("只备份增量变化") and works with
//! every writable backend (`.zip`, `.7z`, `.tar.zst`, ...).

use crate::encoding::EncodingChoice;
use crate::engine::CompressReport;
use crate::error::{HyperError, HyperResult};
use crate::types::{
    ArchiveEntry, ArchiveFormat, CancelToken, CompressOptions, ExtractOptions, ProgressCallback,
};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

/// Classification of a single entry when comparing two archives.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum DiffKind {
    /// Present only in the *target* archive (new file).
    Added,
    /// Present only in the *base* archive (deleted file).
    Removed,
    /// Present in both, but CRC32 or content differs (real modification).
    Modified,
    /// Present in both, same CRC but `size` differs — typically metadata-only
    /// changes or a non-CRC-compatible codec whose size moved but CRC stayed.
    SizeChanged,
    /// Present in both and identical (not surfaced in the default diff report).
    Identical,
}

impl DiffKind {
    pub fn label(&self) -> &'static str {
        match self {
            DiffKind::Added => "added",
            DiffKind::Removed => "removed",
            DiffKind::Modified => "modified",
            DiffKind::SizeChanged => "size-changed",
            DiffKind::Identical => "identical",
        }
    }
}

/// One row of a two-archive diff.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DiffEntry {
    /// Archive-relative path (forward slashes).
    pub path: String,
    /// Classification relative to `base -> target`.
    pub kind: DiffKind,
    /// Size in bytes in the *base* archive (`None` when added).
    pub base_size: Option<u64>,
    /// Size in bytes in the *target* archive (`None` when removed).
    pub target_size: Option<u64>,
    /// CRC32 in the *base* archive (`None` when added or unknown).
    pub base_crc32: Option<u32>,
    /// CRC32 in the *target* archive (`None` when removed or unknown).
    pub target_crc32: Option<u32>,
}

/// Full diff report produced by [`HyperEngine::diff_archives`].
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ArchiveDiffReport {
    pub base_path: PathBuf,
    pub target_path: PathBuf,
    pub base_format: ArchiveFormat,
    pub target_format: ArchiveFormat,
    /// Every non-identical row. Sorted by path.
    pub entries: Vec<DiffEntry>,
    pub added_count: usize,
    pub removed_count: usize,
    pub modified_count: usize,
    pub size_changed_count: usize,
    pub identical_count: usize,
    /// Total bytes newly added (target-only or modified-new).
    pub added_bytes: u64,
    /// Total bytes removed (base-only).
    pub removed_bytes: u64,
    /// Total bytes re-used (identical between base & target).
    pub identical_bytes: u64,
    pub elapsed_ms: u64,
}

impl ArchiveDiffReport {
    /// Paths that should be pulled out of `target` to rebuild `base -> target`.
    pub fn patch_target_paths(&self) -> Vec<String> {
        self.entries
            .iter()
            .filter(|e| {
                matches!(
                    e.kind,
                    DiffKind::Added | DiffKind::Modified | DiffKind::SizeChanged
                )
            })
            .map(|e| e.path.clone())
            .collect()
    }
}

/// Options governing a diff run.
#[derive(Debug, Clone, Default)]
pub struct DiffOptions {
    /// Password for the base archive (explicit).
    pub base_password: Option<String>,
    /// Password for the target archive (explicit).
    pub target_password: Option<String>,
    /// Try passwords from the DPAPI vault automatically.
    pub use_vault: bool,
    /// Archive filename encoding override.
    pub encoding: EncodingChoice,
    /// Include `Identical` rows in the report (off by default).
    pub include_identical: bool,
}

/// Run a two-archive diff.
///
/// Compares two already-readable archives entry-by-entry using CRC32 + size.
/// This works across format pairs (e.g. `.zip` vs `.7z`), because we only
/// compare archive-relative paths and metadata — never bytes.
pub fn diff_archives(
    base: &Path,
    target: &Path,
    opts: &DiffOptions,
) -> HyperResult<ArchiveDiffReport> {
    let start = std::time::Instant::now();

    let (base_info, base_entries) = crate::engine::HyperEngine::list(
        base,
        opts.encoding,
        opts.base_password.as_deref(),
        opts.use_vault,
    )?;
    let (target_info, target_entries) = crate::engine::HyperEngine::list(
        target,
        opts.encoding,
        opts.target_password.as_deref(),
        opts.use_vault,
    )?;

    let base_map: BTreeMap<String, &ArchiveEntry> = base_entries
        .iter()
        .filter(|e| !e.is_dir)
        .map(|e| (e.path.clone(), e))
        .collect();
    let target_map: BTreeMap<String, &ArchiveEntry> = target_entries
        .iter()
        .filter(|e| !e.is_dir)
        .map(|e| (e.path.clone(), e))
        .collect();

    let mut entries: Vec<DiffEntry> = Vec::new();
    let mut added_count = 0usize;
    let mut removed_count = 0usize;
    let mut modified_count = 0usize;
    let mut size_changed_count = 0usize;
    let mut identical_count = 0usize;
    let mut added_bytes: u64 = 0;
    let mut removed_bytes: u64 = 0;
    let mut identical_bytes: u64 = 0;

    // Walk the union of paths in sorted order so the report is stable.
    let mut keys: Vec<&String> = base_map.keys().chain(target_map.keys()).collect();
    keys.sort();
    keys.dedup();

    for path in keys {
        let b = base_map.get(path).copied();
        let t = target_map.get(path).copied();
        match (b, t) {
            (None, Some(t)) => {
                added_count += 1;
                added_bytes += t.size;
                entries.push(DiffEntry {
                    path: path.clone(),
                    kind: DiffKind::Added,
                    base_size: None,
                    target_size: Some(t.size),
                    base_crc32: None,
                    target_crc32: t.crc32,
                });
            }
            (Some(b), None) => {
                removed_count += 1;
                removed_bytes += b.size;
                entries.push(DiffEntry {
                    path: path.clone(),
                    kind: DiffKind::Removed,
                    base_size: Some(b.size),
                    target_size: None,
                    base_crc32: b.crc32,
                    target_crc32: None,
                });
            }
            (Some(b), Some(t)) => {
                let crc_match = match (b.crc32, t.crc32) {
                    (Some(bc), Some(tc)) => bc == tc,
                    // If CRC is unknown on either side, fall back to size-only.
                    _ => b.size == t.size,
                };
                let kind = if !crc_match {
                    modified_count += 1;
                    DiffKind::Modified
                } else if b.size != t.size {
                    size_changed_count += 1;
                    DiffKind::SizeChanged
                } else {
                    identical_count += 1;
                    identical_bytes += b.size;
                    DiffKind::Identical
                };
                if kind == DiffKind::Modified || kind == DiffKind::SizeChanged {
                    added_bytes += t.size.saturating_sub(b.size);
                }
                if kind != DiffKind::Identical || opts.include_identical {
                    entries.push(DiffEntry {
                        path: path.clone(),
                        kind,
                        base_size: Some(b.size),
                        target_size: Some(t.size),
                        base_crc32: b.crc32,
                        target_crc32: t.crc32,
                    });
                }
            }
            (None, None) => unreachable!(),
        }
    }

    Ok(ArchiveDiffReport {
        base_path: base.to_path_buf(),
        target_path: target.to_path_buf(),
        base_format: base_info.format,
        target_format: target_info.format,
        entries,
        added_count,
        removed_count,
        modified_count,
        size_changed_count,
        identical_count,
        added_bytes,
        removed_bytes,
        identical_bytes,
        elapsed_ms: start.elapsed().as_millis() as u64,
    })
}

/// Build an incremental patch archive that, when layered on top of `base`,
/// reproduces `target`.
///
/// This is implemented by:
/// 1. Running [`diff_archives`] to compute the diff.
/// 2. Extracting every `Added` / `Modified` / `SizeChanged` entry from
///    `target` into a unique temp staging directory.
/// 3. Compressing that staging dir into `output_path` using the chosen
///    [`CompressOptions`].
/// 4. Embedding a small `HYPERZIP_DIFF_MANIFEST.txt` at the archive root that
///    records the source paths, kind, and counts — useful for offline audit.
///
/// Returns the same [`CompressReport`] that [`HyperEngine::compress`] would
/// return for the produced patch file.
pub fn build_incremental_patch(
    base: &Path,
    target: &Path,
    output_path: &Path,
    diff_opts: &DiffOptions,
    compress_opts: &CompressOptions,
    cancel: &CancelToken,
    progress: Option<&ProgressCallback>,
) -> HyperResult<CompressReport> {
    let report = diff_archives(base, target, diff_opts)?;
    let patch_paths = report.patch_target_paths();
    if patch_paths.is_empty() {
        return Err(HyperError::InvalidArgument(
            "两个压缩包没有可用于增量补丁的变化（已无新增/修改项）".to_string(),
        ));
    }

    // Stage dir: %TEMP%\HyperZip\diff\<pid>-<nanos>\
    let tmp_root = std::env::temp_dir().join("HyperZip").join("diff");
    std::fs::create_dir_all(&tmp_root)?;
    let unique = format!(
        "{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0)
    );
    let stage = tmp_root.join(&unique);
    std::fs::create_dir_all(&stage)?;

    // Extract only the changed entries from `target` into the staging dir.
    let extract_opts = ExtractOptions {
        smart_extract: false,
        overwrite: true,
        password: diff_opts.target_password.clone(),
        use_password_vault: diff_opts.use_vault,
        encoding: diff_opts.encoding,
        selected_entries: patch_paths.clone(),
        ..Default::default()
    };
    crate::engine::HyperEngine::extract(target, &stage, &extract_opts, cancel, None)?;

    // Write the diff manifest at the staging root so the patch file is
    // self-describing (auditable offline).
    let mut manifest = String::new();
    manifest.push_str("HyperZip Incremental Patch\n");
    manifest.push_str("=========================\n\n");
    manifest.push_str(&format!("Base archive:    {}\n", base.display()));
    manifest.push_str(&format!("Target archive:  {}\n", target.display()));
    manifest.push_str(&format!("Added:           {}\n", report.added_count));
    manifest.push_str(&format!("Removed:         {}\n", report.removed_count));
    manifest.push_str(&format!("Modified:        {}\n", report.modified_count));
    manifest.push_str(&format!("Size-changed:    {}\n", report.size_changed_count));
    manifest.push_str(&format!("Identical (skip):{}\n", report.identical_count));
    manifest.push_str("\nEntries in this patch:\n");
    for e in &report.entries {
        if matches!(
            e.kind,
            DiffKind::Added | DiffKind::Modified | DiffKind::SizeChanged
        ) {
            manifest.push_str(&format!("  [{}] {}\n", e.kind.label(), e.path));
        }
    }
    std::fs::write(
        stage.join("HYPERZIP_DIFF_MANIFEST.txt"),
        manifest.as_bytes(),
    )?;

    // Compress the staged dir into the user-requested output path.
    let inputs = vec![stage.clone()];
    let rep = crate::engine::HyperEngine::compress(
        output_path,
        &inputs,
        compress_opts,
        cancel,
        progress,
    )?;

    // Best-effort cleanup of the staging directory. The patch archive on
    // disk is already final — if cleanup fails, the OS reclaims %TEMP%
    // eventually.
    let _ = std::fs::remove_dir_all(&stage);

    Ok(rep)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn diff_kind_labels() {
        assert_eq!(DiffKind::Added.label(), "added");
        assert_eq!(DiffKind::Removed.label(), "removed");
        assert_eq!(DiffKind::Modified.label(), "modified");
        assert_eq!(DiffKind::SizeChanged.label(), "size-changed");
        assert_eq!(DiffKind::Identical.label(), "identical");
    }
}
