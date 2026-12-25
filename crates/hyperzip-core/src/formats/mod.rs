//! Archive format backends and Smart Extract root analysis.

pub(crate) mod inno_tree;
pub mod installer;
pub(crate) mod msi;
pub(crate) mod nsis_tree;
pub mod readonly_archives;
pub mod readonly_images;
pub mod sevenz_engine;
pub mod tar_stream;
pub mod udf;
pub mod wim;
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
    for compound in [
        ".tar.gz",
        ".tar.zst",
        ".tar.xz",
        ".tar.bz2",
        ".tar.zstd",
        ".tar.br",
        ".tar.lz4",
    ] {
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

/// Map an archive-relative path through `(old_prefix, new_prefix)` rename/move rules
/// (longest matching prefix wins). Returns `(target_path, was_renamed)`.
pub(crate) fn map_entry_path(norm: &str, rules: &[(String, String)]) -> (String, bool) {
    let mut best: Option<&(String, String)> = None;
    for rule in rules {
        if let Some(rest) = norm.strip_prefix(rule.0.as_str()) {
            if (rest.is_empty() || rest.starts_with('/'))
                && best.map(|b| rule.0.len() > b.0.len()).unwrap_or(true)
            {
                best = Some(rule);
            }
        }
    }
    match best {
        Some((old, new)) if old != new => {
            let target = if norm == old {
                new.clone()
            } else {
                format!("{new}/{}", &norm[old.len() + 1..])
            };
            (target, true)
        }
        _ => (norm.to_string(), false),
    }
}

/// Apply a batch of archive path rename/move rules on an already-extracted temp directory.
/// Ancestor directories move first (atomic subtree move), and child rule source paths are
/// re-anchored through already-applied parent moves. Verifies all sources exist and targets
/// do not collide before starting.
pub(crate) fn apply_extracted_renames(
    tmp_root: &std::path::Path,
    rules: &[(String, String)],
) -> crate::HyperResult<()> {
    let all_rel: Vec<String> = walkdir::WalkDir::new(tmp_root)
        .into_iter()
        .flatten()
        .filter(|e| e.path() != tmp_root)
        .map(|e| {
            e.path()
                .strip_prefix(tmp_root)
                .unwrap_or(e.path())
                .to_string_lossy()
                .replace('\\', "/")
        })
        .collect();

    for (old, _) in rules {
        let prefix = format!("{old}/");
        if !all_rel
            .iter()
            .any(|rel| rel == old || rel.starts_with(&prefix))
        {
            return Err(crate::HyperError::InvalidArgument(format!(
                "Entry not found in archive: {old}"
            )));
        }
    }

    let mut order: Vec<usize> = (0..rules.len()).collect();
    order.sort_by_key(|&i| rules[i].0.matches('/').count());
    let mut applied: Vec<(String, String)> = Vec::new();

    for idx in order {
        let (orig_old, new_target) = &rules[idx];
        let (cur_old, _) = map_entry_path(orig_old, &applied);
        let src = tmp_root.join(cur_old.replace('/', std::path::MAIN_SEPARATOR_STR));
        let dst = tmp_root.join(new_target.replace('/', std::path::MAIN_SEPARATOR_STR));
        if src == dst || !src.exists() {
            applied.push((orig_old.clone(), new_target.clone()));
            continue;
        }
        if dst.exists() {
            return Err(crate::HyperError::InvalidArgument(format!(
                "Target path already exists: {new_target}"
            )));
        }
        if let Some(p) = dst.parent() {
            std::fs::create_dir_all(p)?;
        }
        std::fs::rename(&src, &dst)?;
        applied.push((orig_old.clone(), new_target.clone()));
    }
    Ok(())
}
