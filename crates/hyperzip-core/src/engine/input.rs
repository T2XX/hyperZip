//! Input discovery, exclusion matching, path validation, and password candidates.

use crate::error::{HyperError, HyperResult};
use crate::smart::InputFile;
use crate::vault::PasswordVault;
use std::path::{Path, PathBuf};

/// Simple case-insensitive glob matching supporting `*` and `?` wildcards.
fn simple_glob_match(pattern: &str, text: &str) -> bool {
    let p = pattern.as_bytes();
    let t = text.as_bytes();
    let (mut pi, mut ti) = (0usize, 0usize);
    let (mut star_idx, mut match_idx) = (None::<usize>, 0usize);
    while ti < t.len() {
        if pi < p.len() && (p[pi] == b'?' || p[pi].eq_ignore_ascii_case(&t[ti])) {
            pi += 1;
            ti += 1;
        } else if pi < p.len() && p[pi] == b'*' {
            star_idx = Some(pi);
            match_idx = ti;
            pi += 1;
        } else if let Some(s) = star_idx {
            pi = s + 1;
            match_idx += 1;
            ti = match_idx;
        } else {
            return false;
        }
    }
    while pi < p.len() && p[pi] == b'*' {
        pi += 1;
    }
    pi == p.len()
}

/// Check whether an archive-relative path matches any user-specified exclude pattern.
///
/// Supported forms (case-insensitive on Windows):
/// - Directory / segment name: `target`, `target/`, `node_modules/`, `.git`
/// - Extension / wildcard glob: `*.tmp`, `*.log`, `build-*`
/// - Relative path glob: `src/*/cache`
pub fn should_exclude_path(archive_path: &str, is_dir: bool, patterns: &[String]) -> bool {
    if patterns.is_empty() {
        return false;
    }
    let norm = archive_path.replace('\\', "/");
    let norm_trimmed = norm.trim_matches('/');
    if norm_trimmed.is_empty() {
        return false;
    }
    let file_name = norm_trimmed.rsplit('/').next().unwrap_or(norm_trimmed);

    for raw in patterns {
        let trimmed = raw.trim();
        if trimmed.is_empty() {
            continue;
        }
        let pat_norm = trimmed.replace('\\', "/");
        let dir_only = pat_norm.ends_with('/');
        let pat = pat_norm.trim_matches('/');
        if pat.is_empty() {
            continue;
        }
        if dir_only && !is_dir && !norm_trimmed.contains('/') {
            continue;
        }

        if pat.contains('/') {
            // Path-level pattern: match full relative path or prefix.
            if simple_glob_match(pat, norm_trimmed)
                || norm_trimmed
                    .to_ascii_lowercase()
                    .starts_with(&format!("{}/", pat.to_ascii_lowercase()))
            {
                return true;
            }
        } else if pat.contains('*') || pat.contains('?') {
            if simple_glob_match(pat, file_name) {
                return true;
            }
            if !dir_only
                && norm_trimmed
                    .split('/')
                    .any(|seg| simple_glob_match(pat, seg))
            {
                return true;
            }
        } else {
            // Segment name match (matches `target` or `target/` anywhere in the tree).
            if dir_only {
                let segments: Vec<&str> = norm_trimmed.split('/').collect();
                let check_slice = if is_dir {
                    &segments[..]
                } else {
                    &segments[..segments.len().saturating_sub(1)]
                };
                if check_slice.iter().any(|seg| seg.eq_ignore_ascii_case(pat)) {
                    return true;
                }
            } else if norm_trimmed
                .split('/')
                .any(|seg| seg.eq_ignore_ascii_case(pat))
            {
                return true;
            }
        }
    }
    false
}

/// Load `.gitignore`-style exclude patterns from a directory's `.gitignore` file.
/// Ignores blank lines and `#` comments.
pub fn load_gitignore_patterns(dir: &Path) -> Vec<String> {
    let gi = dir.join(".gitignore");
    let Ok(text) = std::fs::read_to_string(gi) else {
        return Vec::new();
    };
    text.lines()
        .map(str::trim)
        .filter(|l| !l.is_empty() && !l.starts_with('#') && !l.starts_with('!'))
        .map(str::to_string)
        .collect()
}

/// Validate and normalize an archive-relative entry path (no absolute prefix or `..`).
pub(crate) fn normalize_entry_rel_path(raw: &str) -> HyperResult<String> {
    let norm = raw.replace('\\', "/").trim_matches('/').to_string();
    if norm.is_empty()
        || norm.contains(':')
        || norm.split('/').any(|seg| seg.is_empty() || seg == "..")
    {
        return Err(HyperError::ZipSlipBlocked(format!(
            "Invalid archive entry path: {raw}"
        )));
    }
    Ok(norm)
}

/// Collect input files & directories recursively into normalized `InputFile` entries.
pub fn collect_input_files(inputs: &[PathBuf]) -> HyperResult<Vec<InputFile>> {
    collect_input_files_with_excludes(inputs, &[])
}

/// Collect input files & directories recursively while pruning excluded directories
/// during `WalkDir` traversal so huge build caches (e.g. `target/`, `node_modules/`)
/// are never even scanned.
pub fn collect_input_files_with_excludes(
    inputs: &[PathBuf],
    exclude_patterns: &[String],
) -> HyperResult<Vec<InputFile>> {
    let mut files = Vec::new();
    for input in inputs {
        if !input.exists() {
            return Err(HyperError::Io(std::io::Error::new(
                std::io::ErrorKind::NotFound,
                format!("Input path not found: {}", input.display()),
            )));
        }
        let base_parent = input.parent().unwrap_or_else(|| Path::new(""));
        if input.is_file() {
            let name = input
                .file_name()
                .and_then(|n| n.to_str())
                .unwrap_or("file")
                .to_string();
            if should_exclude_path(&name, false, exclude_patterns) {
                continue;
            }
            let size = input.metadata()?.len();
            files.push(InputFile {
                disk_path: input.clone(),
                archive_path: name,
                size,
                is_dir: false,
            });
        } else if input.is_dir() {
            let walker = walkdir::WalkDir::new(input).into_iter().filter_entry(|e| {
                if exclude_patterns.is_empty() {
                    return true;
                }
                let rel = e
                    .path()
                    .strip_prefix(base_parent)
                    .unwrap_or(e.path())
                    .to_string_lossy()
                    .replace('\\', "/");
                if rel.is_empty() {
                    return true;
                }
                !should_exclude_path(&rel, e.file_type().is_dir(), exclude_patterns)
            });
            for entry in walker {
                let entry =
                    entry.map_err(|e| HyperError::Io(std::io::Error::other(e.to_string())))?;
                let rel = entry
                    .path()
                    .strip_prefix(base_parent)
                    .unwrap_or(entry.path())
                    .to_string_lossy()
                    .replace('\\', "/");
                if rel.is_empty() {
                    continue;
                }
                let meta = entry
                    .metadata()
                    .map_err(|e| HyperError::Io(std::io::Error::other(e.to_string())))?;
                files.push(InputFile {
                    disk_path: entry.path().to_path_buf(),
                    archive_path: rel,
                    size: if meta.is_file() { meta.len() } else { 0 },
                    is_dir: meta.is_dir(),
                });
            }
        }
    }
    Ok(files)
}

/// Build the ordered list of candidate passwords (explicit password first, then DPAPI vault).
pub fn gather_candidate_passwords(explicit: Option<&str>, use_vault: bool) -> Vec<String> {
    let mut list = Vec::new();
    if let Some(p) = explicit {
        if !p.is_empty() {
            list.push(p.to_string());
        }
    }
    if use_vault {
        if let Ok(vault) = PasswordVault::open_default() {
            for secret in vault.candidate_passwords() {
                let s = secret.to_string();
                if !list.contains(&s) {
                    list.push(s);
                }
            }
        }
    }
    list
}

#[cfg(test)]
mod tests {
    use super::should_exclude_path;

    #[test]
    fn exclude_patterns_match_dirs_globs_and_case() {
        let patterns = vec![
            "target/".to_string(),
            "node_modules".to_string(),
            ".git/".to_string(),
            "*.tmp".to_string(),
            "*.LOG".to_string(),
        ];

        assert!(should_exclude_path("project/target", true, &patterns));
        assert!(should_exclude_path(
            "project/target/debug/app.exe",
            false,
            &patterns
        ));
        assert!(should_exclude_path("project/TARGET", true, &patterns));
        assert!(should_exclude_path("web/node_modules", true, &patterns));
        assert!(should_exclude_path(
            "web/node_modules/pkg/index.js",
            false,
            &patterns
        ));
        assert!(should_exclude_path("repo/.git", true, &patterns));
        assert!(should_exclude_path("repo/cache.tmp", false, &patterns));
        assert!(should_exclude_path("repo/debug.log", false, &patterns));

        assert!(!should_exclude_path(
            "project/src/main.rs",
            false,
            &patterns
        ));
        assert!(!should_exclude_path("project/target.txt", false, &patterns));
        assert!(!should_exclude_path(
            "project/my_target/file.rs",
            false,
            &patterns
        ));
    }
}
