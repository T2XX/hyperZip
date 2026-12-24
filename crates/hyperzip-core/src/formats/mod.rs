//! Archive format backends and Smart Extract root analysis.

pub mod installer;
pub mod readonly_archives;
pub mod readonly_images;
pub mod sevenz_engine;
pub mod tar_stream;
pub mod udf;
pub mod zip_engine;

use crate::types::ArchiveEntry;
use std::collections::HashSet;
use std::path::{Path, PathBuf};

/// Summary of an archive's root layout, used to warn users before extracting loose files.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ArchiveRootSummary {
    pub top_level_count: usize,
    pub total_files: usize,
    pub total_dirs: usize,
}

/// Summarize how many top-level items, files, and directories an archive contains.
pub fn summarize_archive_root(entries: &[ArchiveEntry]) -> ArchiveRootSummary {
    let mut top_levels: HashSet<String> = HashSet::new();
    let mut total_files = 0usize;
    let mut total_dirs = 0usize;

    for entry in entries {
        if entry.is_dir {
            total_dirs += 1;
        } else {
            total_files += 1;
        }
        let trimmed = entry.path.replace('\\', "/");
        let trimmed = trimmed.trim_start_matches("./").trim_matches('/');
        if trimmed.is_empty() {
            continue;
        }
        let first = trimmed.split('/').next().unwrap_or("");
        if !first.is_empty() {
            top_levels.insert(first.to_string());
        }
    }

    ArchiveRootSummary {
        top_level_count: top_levels.len(),
        total_files,
        total_dirs,
    }
}

/// Smart Extract target directory resolver (PRD Section 4.4.1):
/// - If all entries share a single top-level directory (or there is only 1 single file),
///   extract directly into `base_dir` (no redundant nested folder).
/// - If there are multiple loose files/folders at the archive root, automatically create
///   `base_dir/<archive_stem>/` so files never spill across the Desktop or folder.
pub fn resolve_smart_extract_dir(
    archive_path: &Path,
    base_dir: &Path,
    entries: &[ArchiveEntry],
) -> (PathBuf, bool) {
    let summary = summarize_archive_root(entries);
    if summary.top_level_count <= 1 {
        (base_dir.to_path_buf(), false)
    } else {
        let stem = smart_archive_stem(archive_path);
        (base_dir.join(stem), true)
    }
}

/// Derive a clean folder stem even for compound names like `project.tar.zst` or `data.zip.001`.
pub fn smart_archive_stem(archive_path: &Path) -> String {
    let name = archive_path
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or("extracted");

    let mut clean = name.to_string();
    // Strip `.001` split volume suffix
    if let Some(dot) = clean.rfind('.') {
        if clean[dot + 1..].len() == 3 && clean[dot + 1..].chars().all(|c| c.is_ascii_digit()) {
            clean.truncate(dot);
        }
    }
    for compound in [".tar.gz", ".tar.zst", ".tar.xz", ".tar.bz2", ".tar.zstd"] {
        if clean.to_ascii_lowercase().ends_with(compound) {
            let new_len = clean.len() - compound.len();
            clean.truncate(new_len);
            return clean;
        }
    }
    Path::new(&clean)
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("extracted")
        .to_string()
}
