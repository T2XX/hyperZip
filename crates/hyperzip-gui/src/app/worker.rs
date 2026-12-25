//! Background worker orchestration, archive operations, filtering/sorting, preview, and drag-out.

use super::*;
use std::collections::HashMap;

/// Normalise an archive-internal path for navigation: `/` separators, no edge slashes.
pub(crate) fn norm_entry_path(path: &str) -> String {
    path.replace('\\', "/").trim_matches('/').to_string()
}

/// Last path segment (Standard `shortName`).
pub(crate) fn short_name(path: &str) -> &str {
    let p = path.trim_end_matches(['/', '\\']);
    match p.rfind(['/', '\\']) {
        Some(i) => &p[i + 1..],
        None => p,
    }
}

/// True when the entry sits directly inside `dir` (no extra path levels).
fn entry_matches_dir(path: &str, dir: &str) -> bool {
    let p = norm_entry_path(path);
    if dir.is_empty() {
        !p.contains('/')
    } else {
        match p.strip_prefix(dir).and_then(|r| r.strip_prefix('/')) {
            Some(rest) => !rest.is_empty() && !rest.contains('/'),
            None => false,
        }
    }
}

/// True when the entry is at or below `dir`.
fn entry_under_dir(path: &str, dir: &str) -> bool {
    if dir.is_empty() {
        return true;
    }
    let p = norm_entry_path(path);
    p == dir || p.starts_with(&format!("{dir}/"))
}

/// Closest ancestor of `dir` that still exists in `entries` (empty = archive root).
/// Used so a reload after an in-archive modify re-enters the same folder, or its
/// surviving parent when the folder itself was just deleted.
fn resolve_restore_dir(dir: &str, entries: &[ArchiveEntry]) -> String {
    let mut d = norm_entry_path(dir);
    loop {
        if d.is_empty() {
            return String::new();
        }
        let prefix = format!("{d}/");
        let exists = entries.iter().any(|e| {
            let p = norm_entry_path(&e.path);
            p == d || p.starts_with(&prefix)
        });
        if exists {
            return d;
        }
        d = match d.rfind('/') {
            Some(i) => d[..i].to_string(),
            None => String::new(),
        };
    }
}

/// Compression-ratio percentage for sorting (matches Standard `entryRatioValue`).
pub(crate) fn ratio_percent(entry: &ArchiveEntry) -> Option<f32> {
    if entry.is_dir || entry.size == 0 {
        None
    } else {
        Some((1.0 - entry.compressed_size as f32 / entry.size as f32) * 100.0)
    }
}

fn ratio_value(entry: &ArchiveEntry) -> f32 {
    ratio_percent(entry).unwrap_or(f32::NEG_INFINITY)
}

fn type_sort_key(entry: &ArchiveEntry) -> String {
    if entry.is_dir {
        String::new()
    } else {
        let method = entry.method.trim();
        if !method.is_empty() {
            method.to_lowercase()
        } else {
            match entry.path.rsplit_once('.') {
                Some((_, ext)) => ext.to_lowercase(),
                None => String::new(),
            }
        }
    }
}

/// Run the pre-extract risk scan over archive entries (mirrors Standard `inspect_archive_risks`).
pub(crate) fn build_risk_report(entries: &[ArchiveEntry]) -> ArchiveRiskReport {
    let mut flagged: Vec<RiskEntry> = Vec::new();
    for e in entries {
        if e.is_dir {
            continue;
        }
        let rep = hyperzip_core::inspect_entry_risk(&e.path);
        if rep.is_risky() {
            flagged.push(RiskEntry {
                path: e.path.clone(),
                level: rep.level,
                reasons: rep.reasons.clone(),
                summary_zh: rep.summary_zh.clone(),
                summary_en: rep.summary_en.clone(),
            });
        }
    }
    flagged.sort_by(|a, b| {
        let ac = matches!(a.level, hyperzip_core::RiskLevel::Critical);
        let bc = matches!(b.level, hyperzip_core::RiskLevel::Critical);
        bc.cmp(&ac).then_with(|| a.path.cmp(&b.path))
    });
    let critical_count = flagged
        .iter()
        .filter(|r| matches!(r.level, hyperzip_core::RiskLevel::Critical))
        .count();
    let warning_count = flagged.len() - critical_count;
    ArchiveRiskReport {
        critical_count,
        warning_count,
        flagged,
    }
}

fn compare_entries(
    entries: &[ArchiveEntry],
    name_lower: &[String],
    method_keys: Option<&HashMap<usize, String>>,
    sort_col: SortColumn,
    sort_asc: bool,
    a: usize,
    b: usize,
) -> std::cmp::Ordering {
    let ea = &entries[a];
    let eb = &entries[b];
    // Folders always sort before files (Standard `sortEntries`).
    eb.is_dir.cmp(&ea.is_dir).then_with(|| {
        let ord = match sort_col {
            SortColumn::Name => name_lower[a].cmp(&name_lower[b]),
            SortColumn::Size => ea.size.cmp(&eb.size),
            SortColumn::Packed => ea.compressed_size.cmp(&eb.compressed_size),
            SortColumn::Ratio => ratio_value(ea)
                .partial_cmp(&ratio_value(eb))
                .unwrap_or(std::cmp::Ordering::Equal),
            SortColumn::Method => match method_keys {
                Some(keys) => match (keys.get(&a), keys.get(&b)) {
                    (Some(ka), Some(kb)) => ka.cmp(kb),
                    _ => std::cmp::Ordering::Equal,
                },
                None => std::cmp::Ordering::Equal,
            },
        };
        let ord = if sort_asc { ord } else { ord.reverse() };
        ord.then_with(|| ea.path.cmp(&eb.path))
    })
}

fn sort_indices(
    entries: &[ArchiveEntry],
    name_lower: &[String],
    indices: &mut [usize],
    sort_col: SortColumn,
    sort_asc: bool,
    force: bool,
) {
    // Skip expensive full sort when virtual list has > 250k items unless user explicitly re-sorts
    if !force && indices.len() > 250_000 {
        return;
    }
    let method_keys: Option<HashMap<usize, String>> = (sort_col == SortColumn::Method).then(|| {
        indices
            .iter()
            .map(|&i| (i, type_sort_key(&entries[i])))
            .collect()
    });
    indices.sort_unstable_by(|&a, &b| {
        compare_entries(
            entries,
            name_lower,
            method_keys.as_ref(),
            sort_col,
            sort_asc,
            a,
            b,
        )
    });
}

/// Filter + sort an archive's entries off the UI thread.
///
/// Uses precomputed lowercase names (`name_lower`) for Name sorting so no `String`
/// allocation happens inside `sort_unstable_by`. Parallelises on large archives.
#[allow(clippy::too_many_arguments)]
fn compute_filter_and_sort(
    entries: &[ArchiveEntry],
    name_lower: &[String],
    query: &str,
    opts: FilterOptions,
    scope: SearchScope,
    dir: &str,
    sort_col: SortColumn,
    sort_asc: bool,
    force_sort: bool,
) -> Vec<usize> {
    let filter = CompiledFilter::compile(query, opts);
    let scope_all = scope == SearchScope::Archive;
    let filter_all = matches!(
        filter,
        CompiledFilter::MatchAll {
            entry_type: EntryTypeFilter::All
        }
    );

    let mut indices: Vec<usize> = if scope_all && filter_all {
        (0..entries.len()).collect()
    } else {
        let in_scope = |e: &ArchiveEntry| -> bool {
            scope_all
                || if scope == SearchScope::Folder {
                    entry_matches_dir(&e.path, dir)
                } else {
                    entry_under_dir(&e.path, dir)
                }
        };
        if entries.len() >= 10_000 && filter.is_complex() {
            use rayon::prelude::*;
            (0..entries.len())
                .into_par_iter()
                .filter(|&i| {
                    let e = &entries[i];
                    in_scope(e) && (filter_all || filter.matches(e))
                })
                .collect()
        } else {
            (0..entries.len())
                .filter(|&i| {
                    let e = &entries[i];
                    in_scope(e) && (filter_all || filter.matches(e))
                })
                .collect()
        }
    };

    sort_indices(
        entries,
        name_lower,
        &mut indices,
        sort_col,
        sort_asc,
        force_sort,
    );

    indices
}

/// Precompute lowercase short names once per archive load for O(1) Name sorting.
pub(crate) fn build_name_lower(entries: &[ArchiveEntry]) -> Vec<String> {
    entries
        .iter()
        .map(|e| short_name(&e.path).to_lowercase())
        .collect()
}

mod browse;
mod clipboard;
mod compress;
mod events;
mod extract;
mod maintenance;
mod preview;
mod search;
