//! Pure utility helpers for archive path derivation, Explorer integration, and byte formatting.

use std::path::{Path, PathBuf};
pub(crate) fn compute_unique_archive_path_for_many(sources: &[PathBuf], ext: &str) -> PathBuf {
    if sources.len() <= 1 {
        if let Some(first) = sources.first() {
            return compute_unique_archive_path(first, ext);
        }
        return PathBuf::from(format!("archive.{ext}"));
    }

    // For multi-select: place the combined archive in the first item's parent directory
    // and name it after the parent folder (like WinRAR / 7-Zip / Bandizip).
    let parent = sources[0]
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));

    let base = parent
        .file_name()
        .and_then(|s| s.to_str())
        .filter(|s| !s.is_empty())
        .unwrap_or("archive");

    let collides = |candidate: &Path| sources.iter().any(|s| s == candidate) || candidate.exists();

    let first = parent.join(format!("{base}.{ext}"));
    if !collides(&first) {
        return first;
    }
    for n in 1..1000u32 {
        let candidate = parent.join(format!("{base} ({n}).{ext}"));
        if !collides(&candidate) {
            return candidate;
        }
    }
    parent.join(format!("{base}_archive.{ext}"))
}

pub(crate) fn compute_unique_archive_path(source: &Path, ext: &str) -> PathBuf {
    let parent = source
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    // Keep full folder name even if folder contains dots (e.g. `v1.2.3` -> `v1.2.3.zip`)
    let base = if source.is_dir() {
        source.file_name()
    } else {
        source.file_stem().or_else(|| source.file_name())
    }
    .and_then(|s| s.to_str())
    .filter(|s| !s.is_empty())
    .unwrap_or("archive");

    let first = parent.join(format!("{base}.{ext}"));
    if first != source && !first.exists() {
        return first;
    }
    for n in 1..1000u32 {
        let candidate = parent.join(format!("{base} ({n}).{ext}"));
        if candidate != source && !candidate.exists() {
            return candidate;
        }
    }
    parent.join(format!("{base}_archive.{ext}"))
}

pub(crate) fn open_in_explorer(path: &Path, reveal_file: bool) {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        if reveal_file && path.is_file() {
            let escaped = path.to_string_lossy().replace('"', "");
            let _ = std::process::Command::new("explorer.exe")
                .raw_arg(format!("/select,\"{escaped}\""))
                .spawn();
        } else {
            let target = if path.is_dir() {
                path
            } else {
                path.parent().unwrap_or(path)
            };
            let _ = std::process::Command::new("explorer.exe")
                .arg(target)
                .spawn();
        }
    }
    #[cfg(not(windows))]
    {
        let _ = (path, reveal_file);
    }
}

pub(crate) fn fmt_bytes(b: u64) -> String {
    const KB: f64 = 1024.0;
    const MB: f64 = KB * 1024.0;
    const GB: f64 = MB * 1024.0;
    let f = b as f64;
    if f >= GB {
        format!("{:.2} GB", f / GB)
    } else if f >= MB {
        format!("{:.2} MB", f / MB)
    } else if f >= KB {
        format!("{:.2} KB", f / KB)
    } else {
        format!("{b} B")
    }
}
