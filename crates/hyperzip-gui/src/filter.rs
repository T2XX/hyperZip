//! Everything-style fast archive entry filter.
//!
//! Supports intuitive, non-regex syntax familiar to Windows Everything users:
//! - Space-separated AND terms: `src main` (matches entries containing both)
//! - `|` OR branches: `*.png | *.jpg`
//! - `!` or `-` prefix to exclude: `*.rs !test` or `src -target`
//! - Wildcards `*` and `?`: `file_00*.rs`, `a?b.txt`
//! - Quoted phrases with spaces: `"my file.txt"`
//! - `ext:` extension filter: `ext:rs;toml;md`
//! - `file:` / `folder:` entry type prefixes
//! - `size:` / `pisize:` size filter: `size:>1mb`, `size:1kb..10mb`
//! - `dm:` / `dc:` / `da:` date filter: `dm:today`, `dm:lastweek`, `dm:2026-01-01..2026-12-31`
//! - `path:` force full-path matching for a term: `path:src/hyperzip`
//! - Optional case-sensitive, full-path matching, and regex mode for power users

use hyperzip_core::types::ArchiveEntry;
use regex::Regex;
use serde::{Deserialize, Serialize};

/// Entry kind filter chip displayed beside the search box.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum EntryTypeFilter {
    #[default]
    All,
    FilesOnly,
    FoldersOnly,
}

/// User-facing filter options.
#[derive(Debug, Clone, Copy, Serialize, Deserialize)]
pub struct FilterOptions {
    pub entry_type: EntryTypeFilter,
    pub case_sensitive: bool,
    pub match_full_path: bool,
    pub use_regex: bool,
}

/// Size range parsed from `size:` / `pisize:` queries.
#[derive(Debug, Clone, Copy)]
struct SizeRange {
    min: Option<u64>,
    max: Option<u64>,
    /// Match packed (compressed) size instead of uncompressed size.
    packed: bool,
}

impl SizeRange {
    fn matches(&self, entry: &ArchiveEntry) -> bool {
        let v = if self.packed {
            entry.compressed_size
        } else {
            entry.size
        };
        if let Some(lo) = self.min {
            if v < lo {
                return false;
            }
        }
        if let Some(hi) = self.max {
            if v > hi {
                return false;
            }
        }
        true
    }
}

/// Date range parsed from `dm:` / `dc:` / `da:` queries. Values are unix-seconds;
/// `None` on either side means unbounded.
#[derive(Debug, Clone, Copy)]
struct DateRange {
    min: Option<i64>,
    max: Option<i64>,
}

impl DateRange {
    fn matches(&self, entry: &ArchiveEntry) -> bool {
        let Some(ref s) = entry.modified else {
            return false;
        };
        let Some(ts) = parse_date_ts(s) else {
            return false;
        };
        if let Some(lo) = self.min {
            if ts < lo {
                return false;
            }
        }
        if let Some(hi) = self.max {
            if ts > hi {
                return false;
            }
        }
        true
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum PathScope {
    /// Match against filename only (default).
    Name,
    /// Match against the full archive path (`path:` prefix).
    FullPath,
}

enum TermKind {
    Substring(String),
    Wildcard(String),
    Extensions(Vec<String>),
    FilesOnly,
    FoldersOnly,
    Size(SizeRange),
    Date(DateRange),
}

pub struct CompiledTerm {
    negated: bool,
    kind: TermKind,
    scope: PathScope,
}

/// Pre-compiled Everything-style or regex filter ready for tight inner loops over 1M+ entries.
pub enum CompiledFilter {
    MatchAll {
        entry_type: EntryTypeFilter,
    },
    Regex {
        regex: Regex,
        entry_type: EntryTypeFilter,
        match_full_path: bool,
    },
    Everything {
        /// Outer vec is OR branches; inner vec is AND terms within a branch.
        branches: Vec<Vec<CompiledTerm>>,
        entry_type: EntryTypeFilter,
        case_sensitive: bool,
        match_full_path: bool,
    },
}

impl CompiledFilter {
    pub fn compile(query: &str, opts: FilterOptions) -> Self {
        let trimmed = query.trim();
        if trimmed.is_empty() {
            return Self::MatchAll {
                entry_type: opts.entry_type,
            };
        }

        if opts.use_regex {
            let pattern = if opts.case_sensitive {
                trimmed.to_string()
            } else {
                format!("(?i){trimmed}")
            };
            if let Ok(regex) = Regex::new(&pattern) {
                return Self::Regex {
                    regex,
                    entry_type: opts.entry_type,
                    match_full_path: opts.match_full_path,
                };
            }
            // Invalid regex matches nothing until user finishes typing
            return Self::Everything {
                branches: Vec::new(),
                entry_type: opts.entry_type,
                case_sensitive: opts.case_sensitive,
                match_full_path: opts.match_full_path,
            };
        }

        let mut branches = Vec::new();
        for branch_str in split_or_branches(trimmed) {
            let tokens = tokenize_terms(branch_str);
            let mut terms = Vec::with_capacity(tokens.len());
            for tok in tokens {
                if let Some(term) = parse_term(&tok, opts.case_sensitive) {
                    terms.push(term);
                }
            }
            if !terms.is_empty() {
                branches.push(terms);
            }
        }

        if branches.is_empty() {
            return Self::MatchAll {
                entry_type: opts.entry_type,
            };
        }

        Self::Everything {
            branches,
            entry_type: opts.entry_type,
            case_sensitive: opts.case_sensitive,
            match_full_path: opts.match_full_path,
        }
    }

    /// A cheap heuristic used by the UI to decide whether to pay for parallelism.
    /// Returns `true` when at least one term carries a costlier check (size/date/wildcard).
    pub fn is_complex(&self) -> bool {
        match self {
            Self::MatchAll { .. } => false,
            Self::Regex { .. } => true,
            Self::Everything { branches, .. } => branches.iter().flatten().any(|t| {
                matches!(
                    t.kind,
                    TermKind::Size(_) | TermKind::Date(_) | TermKind::Wildcard(_)
                )
            }),
        }
    }

    #[inline]
    pub fn matches(&self, entry: &ArchiveEntry) -> bool {
        match self {
            Self::MatchAll { entry_type } => matches_type(*entry_type, entry.is_dir),
            Self::Regex {
                regex,
                entry_type,
                match_full_path,
            } => {
                if !matches_type(*entry_type, entry.is_dir) {
                    return false;
                }
                let target = if *match_full_path {
                    entry.path.as_str()
                } else {
                    entry_name(&entry.path)
                };
                regex.is_match(target)
            }
            Self::Everything {
                branches,
                entry_type,
                case_sensitive,
                match_full_path,
            } => {
                if !matches_type(*entry_type, entry.is_dir) {
                    return false;
                }
                if branches.is_empty() {
                    return false;
                }
                let raw_target = if *match_full_path {
                    entry.path.as_str()
                } else {
                    entry_name(&entry.path)
                };

                // Fast path: avoid allocating a lowercased String when case_sensitive is true
                let lowered;
                let target = if *case_sensitive {
                    raw_target
                } else {
                    lowered = raw_target.to_lowercase();
                    lowered.as_str()
                };

                // Lazy lowercased full path — only materialized when a `path:` term needs it.
                let mut full_lowered: Option<String> = None;
                let full_hay = |case_sensitive: bool, raw_full: &str| -> String {
                    if case_sensitive {
                        raw_full.to_string()
                    } else {
                        raw_full.to_lowercase()
                    }
                };
                let raw_full = entry.path.as_str();

                branches.iter().any(|terms| {
                    terms.iter().all(|term| {
                        let hit = match &term.kind {
                            TermKind::Substring(needle) => {
                                let hay = match term.scope {
                                    PathScope::Name => target,
                                    PathScope::FullPath => {
                                        // Materialize on first use within this entry.
                                        full_lowered.get_or_insert_with(|| {
                                            full_hay(*case_sensitive, raw_full)
                                        });
                                        full_lowered.as_deref().unwrap()
                                    }
                                };
                                hay.contains(needle.as_str())
                            }
                            TermKind::Wildcard(pattern) => {
                                let hay = match term.scope {
                                    PathScope::Name => target,
                                    PathScope::FullPath => {
                                        full_lowered.get_or_insert_with(|| {
                                            full_hay(*case_sensitive, raw_full)
                                        });
                                        full_lowered.as_deref().unwrap()
                                    }
                                };
                                wildcard_match(pattern, hay)
                            }
                            TermKind::Extensions(exts) => {
                                if entry.is_dir {
                                    false
                                } else {
                                    let ext = entry_ext(raw_target);
                                    let ext_norm = ext.to_ascii_lowercase();
                                    exts.iter().any(|e| e == &ext_norm)
                                }
                            }
                            TermKind::FilesOnly => !entry.is_dir,
                            TermKind::FoldersOnly => entry.is_dir,
                            TermKind::Size(range) => range.matches(entry),
                            TermKind::Date(range) => range.matches(entry),
                        };
                        if term.negated {
                            !hit
                        } else {
                            hit
                        }
                    })
                })
            }
        }
    }
}

#[inline]
fn matches_type(filter: EntryTypeFilter, is_dir: bool) -> bool {
    match filter {
        EntryTypeFilter::All => true,
        EntryTypeFilter::FilesOnly => !is_dir,
        EntryTypeFilter::FoldersOnly => is_dir,
    }
}

#[inline]
fn entry_name(path: &str) -> &str {
    let trimmed = path.trim_end_matches(['/', '\\']);
    trimmed.rsplit(['/', '\\']).next().unwrap_or(trimmed)
}

#[inline]
fn entry_ext(path: &str) -> &str {
    let name = entry_name(path);
    match name.rsplit_once('.') {
        Some((_, ext)) => ext,
        None => "",
    }
}

/// Split query by `|` outside double quotes.
fn split_or_branches(input: &str) -> Vec<&str> {
    let mut parts = Vec::new();
    let mut in_quotes = false;
    let mut start = 0usize;

    for (i, ch) in input.char_indices() {
        match ch {
            '"' => in_quotes = !in_quotes,
            '|' if !in_quotes => {
                parts.push(input[start..i].trim());
                start = i + 1;
            }
            _ => {}
        }
    }
    parts.push(input[start..].trim());
    parts
}

/// Split a single OR branch into whitespace-delimited tokens, respecting double quotes.
fn tokenize_terms(input: &str) -> Vec<String> {
    let mut tokens = Vec::new();
    let mut current = String::new();
    let mut in_quotes = false;

    for ch in input.chars() {
        match ch {
            '"' => in_quotes = !in_quotes,
            c if c.is_whitespace() && !in_quotes => {
                if !current.is_empty() {
                    tokens.push(std::mem::take(&mut current));
                }
            }
            c => current.push(c),
        }
    }
    if !current.is_empty() {
        tokens.push(current);
    }
    tokens
}

fn parse_term(raw: &str, case_sensitive: bool) -> Option<CompiledTerm> {
    let (negated, body) = if let Some(rest) = raw.strip_prefix('!') {
        (true, rest)
    } else if raw.len() > 1 && raw.starts_with('-') {
        (true, &raw[1..])
    } else {
        (false, raw)
    };

    if body.is_empty() {
        return None;
    }

    let lower_body = body.to_lowercase();

    // Direct modifiers that do not carry a search body.
    if lower_body == "file:" {
        return Some(CompiledTerm {
            negated,
            kind: TermKind::FilesOnly,
            scope: PathScope::Name,
        });
    }
    if lower_body == "folder:" || lower_body == "dir:" {
        return Some(CompiledTerm {
            negated,
            kind: TermKind::FoldersOnly,
            scope: PathScope::Name,
        });
    }

    // ext:rs;toml;md
    if let Some(ext_list) = lower_body.strip_prefix("ext:") {
        let exts: Vec<String> = ext_list
            .split([';', ','])
            .map(|s| s.trim().trim_start_matches('.').to_ascii_lowercase())
            .filter(|s| !s.is_empty())
            .collect();
        if !exts.is_empty() {
            return Some(CompiledTerm {
                negated,
                kind: TermKind::Extensions(exts),
                scope: PathScope::Name,
            });
        }
        return None;
    }

    // size:>1mb / size:1kb..10mb / pisize:>512k
    if let Some(spec) =
        strip_modifier(&lower_body, "size:").or_else(|| strip_modifier(&lower_body, "pisize:"))
    {
        let packed = lower_body.starts_with("pisize:");
        if let Some(range) = parse_size_range(spec) {
            return Some(CompiledTerm {
                negated,
                kind: TermKind::Size(SizeRange {
                    min: range.0,
                    max: range.1,
                    packed,
                }),
                scope: PathScope::Name,
            });
        }
        return None;
    }

    // dm:today / dm:lastweek / dm:2026-01-01..2026-12-31 / dc:/da:
    if let Some(spec) = strip_modifier(&lower_body, "dm:")
        .or_else(|| strip_modifier(&lower_body, "dc:"))
        .or_else(|| strip_modifier(&lower_body, "da:"))
    {
        if let Some(range) = parse_date_range(spec) {
            return Some(CompiledTerm {
                negated,
                kind: TermKind::Date(range),
                scope: PathScope::Name,
            });
        }
        return None;
    }

    // path:foo/bar — force full-path matching for this term
    if let Some(rest) = strip_modifier(&lower_body, "path:") {
        let prepared = if case_sensitive {
            body.strip_prefix("path:").unwrap_or(body).to_string()
        } else {
            rest.to_string()
        };
        let kind = if prepared.contains('*') || prepared.contains('?') {
            TermKind::Wildcard(prepared)
        } else {
            TermKind::Substring(prepared)
        };
        return Some(CompiledTerm {
            negated,
            kind,
            scope: PathScope::FullPath,
        });
    }

    let prepared = if case_sensitive {
        body.to_string()
    } else {
        lower_body
    };

    let kind = if prepared.contains('*') || prepared.contains('?') {
        TermKind::Wildcard(prepared)
    } else {
        TermKind::Substring(prepared)
    };

    Some(CompiledTerm {
        negated,
        kind,
        scope: PathScope::Name,
    })
}

#[inline]
fn strip_modifier<'a>(body: &'a str, prefix: &str) -> Option<&'a str> {
    body.strip_prefix(prefix).filter(|s| !s.is_empty())
}

/// Parse a size spec such as `>1mb`, `<500k`, `1kb..10mb`, `=2048`.
fn parse_size_range(spec: &str) -> Option<(Option<u64>, Option<u64>)> {
    let spec = spec.trim();
    if spec.is_empty() {
        return None;
    }

    // Range form: A..B (A or B may be omitted with an optional comparator)
    if let Some((lo, hi)) = spec.split_once("..") {
        let lo = parse_size_bound(lo)?;
        let hi = parse_size_bound(hi)?;
        return Some((lo, hi));
    }
    // Hyphen range form used by the Standard filter menu: `100kb-1mb`.
    if let Some((lo, hi)) = spec.split_once('-') {
        let lo = lo.trim();
        let hi = hi.trim();
        if !lo.is_empty() && !hi.is_empty() && !lo.contains(['>', '<', '=']) {
            if let (Some(lo), Some(hi)) = (parse_size_bound(lo), parse_size_bound(hi)) {
                return Some((lo, hi));
            }
        }
    }

    // Single comparator form: >N / >=N / <N / <=N / =N / bare N (equals N)
    let (op, rest) = if let Some(r) = spec.strip_prefix(">=") {
        (">=", r)
    } else if let Some(r) = spec.strip_prefix("<=") {
        ("<=", r)
    } else if let Some(r) = spec.strip_prefix('>') {
        (">", r)
    } else if let Some(r) = spec.strip_prefix('<') {
        ("<", r)
    } else if let Some(r) = spec.strip_prefix('=') {
        ("=", r)
    } else {
        ("=", spec)
    };

    let value = parse_size_bytes(rest)?;
    Some(match op {
        ">" => (Some(value + 1), None),
        ">=" => (Some(value), None),
        "<" => (None, Some(value.saturating_sub(1))),
        "<=" => (None, Some(value)),
        // "=" is implemented as ±0 window via min==max
        _ => (Some(value), Some(value)),
    })
}

/// Parse one side of a range: empty means unbounded; otherwise a plain size value.
fn parse_size_bound(s: &str) -> Option<Option<u64>> {
    let s = s.trim();
    if s.is_empty() {
        return Some(None);
    }
    // Accept a leading comparator when inside a range (everything is bounded by the edge).
    let rest = s
        .strip_prefix(">=")
        .or_else(|| s.strip_prefix("<="))
        .or_else(|| s.strip_prefix('>'))
        .or_else(|| s.strip_prefix('<'))
        .or_else(|| s.strip_prefix('='))
        .unwrap_or(s);
    parse_size_bytes(rest).map(Some)
}

/// Convert `12kb`, `1.5mb`, `512b`, `1024` into bytes.
fn parse_size_bytes(spec: &str) -> Option<u64> {
    let spec = spec.trim().to_ascii_lowercase();
    if spec.is_empty() {
        return None;
    }
    // Extract trailing unit (b/kb/mb/gb/tb).
    let (num, unit) = if let Some(rest) = spec.strip_suffix("tb") {
        (rest, 1024u64 * 1024 * 1024 * 1024)
    } else if let Some(rest) = spec.strip_suffix("gb") {
        (rest, 1024u64 * 1024 * 1024)
    } else if let Some(rest) = spec.strip_suffix("mb") {
        (rest, 1024u64 * 1024)
    } else if let Some(rest) = spec.strip_suffix("kb") {
        (rest, 1024u64)
    } else if let Some(rest) = spec.strip_suffix(['k', 'm', 'g', 't']) {
        let mult = match rest.chars().last().unwrap_or('k') {
            'k' => 1024u64,
            'm' => 1024 * 1024,
            'g' => 1024 * 1024 * 1024,
            't' => 1024 * 1024 * 1024 * 1024,
            _ => 1,
        };
        (rest, mult)
    } else if let Some(rest) = spec.strip_suffix('b') {
        (rest, 1u64)
    } else {
        (spec.as_str(), 1u64)
    };

    let num = num.trim();
    let value: f64 = num.parse().ok()?;
    let scaled = value * unit as f64;
    if scaled < 0.0 {
        None
    } else {
        Some(scaled.round() as u64)
    }
}

/// Parse a date spec: `today`, `yesterday`, `lastweek`, `lastmonth`, `lastyear`,
/// `thisweek`, `thismonth`, `thisyear`, `yyyy-mm-dd`, `yyyy-mm-dd..yyyy-mm-dd`.
fn parse_date_range(spec: &str) -> Option<DateRange> {
    let spec = spec.trim();
    if spec.is_empty() {
        return None;
    }
    let now_human = now_y_m_d_hms(); // (year, month, day)
    let (y, m, d) = now_human;

    // Relative presets.
    if let Some((lo, hi)) = match spec {
        "today" => {
            let start = ymd_to_ts(y, m, d, 0, 0, 0);
            let end = ymd_to_ts(y, m, d, 23, 59, 59);
            Some((Some(start), Some(end)))
        }
        "yesterday" => {
            let (py, pm, pd) = days_ago(y, m, d, 1);
            let start = ymd_to_ts(py, pm, pd, 0, 0, 0);
            let end = ymd_to_ts(py, pm, pd, 23, 59, 59);
            Some((Some(start), Some(end)))
        }
        "thisweek" => {
            // Treat Monday as the start of the week.
            let weekday = weekday_index(y, m, d); // 0 = Sunday
            let days_since_monday = (weekday + 6) % 7;
            let (wy, wm, wd) = days_ago(y, m, d, days_since_monday as i32);
            let start = ymd_to_ts(wy, wm, wd, 0, 0, 0);
            let end = ymd_to_ts(y, m, d, 23, 59, 59);
            Some((Some(start), Some(end)))
        }
        "lastweek" => {
            let weekday = weekday_index(y, m, d);
            let days_since_monday = (weekday + 6) % 7;
            let (wy, wm, wd) = days_ago(y, m, d, days_since_monday as i32 + 7);
            let start = ymd_to_ts(wy, wm, wd, 0, 0, 0);
            let (ey, em, ed) = days_ago(y, m, d, days_since_monday as i32 + 1);
            let end = ymd_to_ts(ey, em, ed, 23, 59, 59);
            Some((Some(start), Some(end)))
        }
        "thismonth" => {
            let start = ymd_to_ts(y, m, 1, 0, 0, 0);
            let end = ymd_to_ts(y, m, d, 23, 59, 59);
            Some((Some(start), Some(end)))
        }
        "lastmonth" => {
            let (py, pm, pd) = days_ago(y, m, d, d as i32 + 7); // back to last month day
            let start = ymd_to_ts(py, pm, 1, 0, 0, 0);
            let end = ymd_to_ts(py, pm, days_in_month(py, pm), 23, 59, 59);
            let _ = pd;
            Some((Some(start), Some(end)))
        }
        "thisyear" => {
            let start = ymd_to_ts(y, 1, 1, 0, 0, 0);
            let end = ymd_to_ts(y, m, d, 23, 59, 59);
            Some((Some(start), Some(end)))
        }
        "lastyear" => Some((
            Some(ymd_to_ts(y - 1, 1, 1, 0, 0, 0)),
            Some(ymd_to_ts(y - 1, 12, 31, 23, 59, 59)),
        )),
        _ => None,
    } {
        return Some(DateRange { min: lo, max: hi });
    }

    // Range form: yyyy-mm-dd..yyyy-mm-dd
    if let Some((lo, hi)) = spec.split_once("..") {
        let lo = parse_date_bound(lo)?;
        let hi = parse_date_bound(hi)?;
        return Some(DateRange { min: lo, max: hi });
    }

    // Single date — match the whole day.
    let (yy, mm, dd) = parse_ymd(spec)?;
    Some(DateRange {
        min: Some(ymd_to_ts(yy, mm, dd, 0, 0, 0)),
        max: Some(ymd_to_ts(yy, mm, dd, 23, 59, 59)),
    })
}

fn parse_date_bound(s: &str) -> Option<Option<i64>> {
    let s = s.trim();
    if s.is_empty() {
        return Some(None);
    }
    let (y, m, d) = parse_ymd(s)?;
    // Treat a bare date in a range as inclusive from/to end-of-day.
    Some(Some(ymd_to_ts(y, m, d, 23, 59, 59)))
}

fn parse_ymd(s: &str) -> Option<(i32, u32, u32)> {
    let s = s.trim();
    let mut parts = s.split('-');
    let y: i32 = parts.next()?.parse().ok()?;
    let m: u32 = parts.next().unwrap_or("1").parse().ok()?;
    let d: u32 = parts.next().unwrap_or("1").parse().ok()?;
    if !(1..=12).contains(&m) || !(1..=31).contains(&d) {
        return None;
    }
    Some((y, m, d))
}

/// Parse the stored `modified` string (`YYYY-MM-DD HH:MM:SS`) into a unix-seconds value.
fn parse_date_ts(s: &str) -> Option<i64> {
    let s = s.trim();
    let mut head = s.split_whitespace();
    let date_part = head.next()?;
    let time_part = head.next().unwrap_or("00:00:00");
    let (y, m, d) = parse_ymd(date_part)?;
    let mut t = time_part.split(':');
    let hh: u32 = t.next().unwrap_or("0").parse().ok()?;
    let mm: u32 = t.next().unwrap_or("0").parse().ok()?;
    let ss: u32 = t.next().unwrap_or("0").parse().ok()?;
    Some(ymd_to_ts(y, m, d, hh, mm, ss))
}

/// Cheap proleptic-Gregorian unix-seconds approximation (good enough for day-range compares).
fn ymd_to_ts(y: i32, m: u32, d: u32, hh: u32, mm: u32, ss: u32) -> i64 {
    let days = days_from_civil(y, m, d);
    days * 86400 + (hh as i64) * 3600 + (mm as i64) * 60 + (ss as i64)
}

fn days_from_civil(y: i32, m: u32, d: u32) -> i64 {
    let y = if m <= 2 { y - 1 } else { y };
    let era = if y >= 0 { y } else { y - 399 } / 400;
    let yoe = (y - era * 400) as i64;
    let doy = (153 * (if m > 2 { m - 3 } else { m + 9 }) as i64 + 2) / 5 + d as i64 - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era as i64 * 146097 - 719468 + doe
}

fn days_in_month(y: i32, m: u32) -> u32 {
    match m {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        2 if ((y % 4 == 0 && y % 100 != 0) || y % 400 == 0) => 29,
        _ => 28,
    }
}

fn days_ago(y: i32, m: u32, d: u32, shift: i32) -> (i32, u32, u32) {
    let days = days_from_civil(y, m, d) - shift as i64;
    civil_from_days(days)
}

fn civil_from_days(z: i64) -> (i32, u32, u32) {
    let z = z + 719468;
    let era = if z >= 0 { z } else { z - 146096 } / 146097;
    let doe = z - era * 146097;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = if m <= 2 { y + 1 } else { y };
    (y as i32, m as u32, d as u32)
}

/// 0 = Sunday, 6 = Saturday
fn weekday_index(y: i32, m: u32, d: u32) -> u32 {
    let days = days_from_civil(y, m, d);
    ((days + 4) % 7) as u32
}

/// Returns `(year, month, day)` for "now". Cheap approximation: uses `chrono` when available.
fn now_y_m_d_hms() -> (i32, u32, u32) {
    // The GUI already depends on `chrono` — reuse it to avoid duplicated clock logic.
    use chrono::Datelike;
    let now = chrono::Local::now();
    (now.year(), now.month(), now.day())
}

/// Iterative glob matcher supporting `*` (any sequence) and `?` (any single char).
fn wildcard_match(pattern: &str, text: &str) -> bool {
    let p: Vec<char> = pattern.chars().collect();
    let t: Vec<char> = text.chars().collect();

    let (mut pi, mut ti) = (0usize, 0usize);
    let mut star_idx: Option<usize> = None;
    let mut match_idx = 0usize;

    while ti < t.len() {
        if pi < p.len() && (p[pi] == '?' || p[pi] == t[ti]) {
            pi += 1;
            ti += 1;
        } else if pi < p.len() && p[pi] == '*' {
            star_idx = Some(pi);
            match_idx = ti;
            pi += 1;
        } else if let Some(si) = star_idx {
            pi = si + 1;
            match_idx += 1;
            ti = match_idx;
        } else {
            return false;
        }
    }

    while pi < p.len() && p[pi] == '*' {
        pi += 1;
    }

    pi == p.len()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn make_entry(path: &str, is_dir: bool, size: u64, modified: Option<&str>) -> ArchiveEntry {
        ArchiveEntry {
            index: 0,
            path: path.to_string(),
            raw_name: Vec::new(),
            is_dir,
            is_symlink: false,
            symlink_target: None,
            size,
            compressed_size: size / 2,
            modified: modified.map(|s| s.to_string()),
            crc32: None,
            encrypted: false,
            method: "Zstd".to_string(),
            comment: None,
        }
    }

    fn default_opts() -> FilterOptions {
        FilterOptions {
            entry_type: EntryTypeFilter::All,
            case_sensitive: false,
            match_full_path: false,
            use_regex: false,
        }
    }

    #[test]
    fn test_everything_and_or_exclude() {
        let f = CompiledFilter::compile("*.rs !test | *.toml", default_opts());
        assert!(f.matches(&make_entry("src/main.rs", false, 100, None)));
        assert!(!f.matches(&make_entry("src/main_test.rs", false, 100, None)));
        assert!(f.matches(&make_entry("Cargo.toml", false, 100, None)));
        assert!(!f.matches(&make_entry("README.md", false, 100, None)));
    }

    #[test]
    fn test_everything_ext_and_type() {
        let f = CompiledFilter::compile("ext:rs;md file:", default_opts());
        assert!(f.matches(&make_entry("docs/readme.MD", false, 100, None)));
        assert!(f.matches(&make_entry("src/lib.rs", false, 100, None)));
        assert!(!f.matches(&make_entry("src/foo.rs/", true, 100, None)));
        assert!(!f.matches(&make_entry("assets/icon.png", false, 100, None)));
    }

    #[test]
    fn test_everything_full_path_vs_filename() {
        let e = make_entry("dir_001/notes.txt", false, 100, None);
        let name_only = CompiledFilter::compile("dir_001", default_opts());
        assert!(!name_only.matches(&e));

        let mut opts = default_opts();
        opts.match_full_path = true;
        let full_path = CompiledFilter::compile("dir_001 notes", opts);
        assert!(full_path.matches(&e));
    }

    #[test]
    fn test_everything_quoted_phrase_and_wildcard() {
        let f = CompiledFilter::compile("\"my file\" *.txt", default_opts());
        assert!(f.matches(&make_entry("docs/my file v2.txt", false, 100, None)));
        assert!(!f.matches(&make_entry("docs/my_file_v2.txt", false, 100, None)));
    }

    #[test]
    fn test_everything_size_modifier() {
        let f = CompiledFilter::compile("size:>1kb", default_opts());
        assert!(f.matches(&make_entry("big.bin", false, 4096, None)));
        assert!(!f.matches(&make_entry("small.bin", false, 256, None)));

        let f = CompiledFilter::compile("size:1kb..1mb", default_opts());
        assert!(f.matches(&make_entry("mid.bin", false, 50 * 1024, None)));
        assert!(!f.matches(&make_entry("huge.bin", false, 5 * 1024 * 1024, None)));
        assert!(!f.matches(&make_entry("tiny.bin", false, 128, None)));

        let f = CompiledFilter::compile("pisize:>=1kb", default_opts());
        // compressed_size == size/2, so size=2kb yields compressed=1kb
        assert!(f.matches(&make_entry("packed.bin", false, 2 * 1024, None)));
        assert!(!f.matches(&make_entry("loose.bin", false, 256, None)));
    }

    #[test]
    fn test_everything_date_modifier() {
        let f = CompiledFilter::compile("dm:today", default_opts());
        let now = chrono::Local::now();
        let today = format!("{} 09:30:00", now.format("%Y-%m-%d"));
        assert!(f.matches(&make_entry("now.log", false, 1, Some(&today))));
        assert!(!f.matches(&make_entry(
            "old.log",
            false,
            1,
            Some("2020-01-01 00:00:00")
        )));

        let f = CompiledFilter::compile("dm:2020-01-01..2020-12-31", default_opts());
        assert!(f.matches(&make_entry("a.log", false, 1, Some("2020-06-15 12:00:00"))));
        assert!(!f.matches(&make_entry("b.log", false, 1, Some("2021-01-01 00:00:00"))));
    }

    #[test]
    fn test_everything_path_modifier() {
        let f = CompiledFilter::compile("path:src/hyperzip main", default_opts());
        assert!(f.matches(&make_entry("src/hyperzip/main.rs", false, 1, None)));
        assert!(!f.matches(&make_entry("src/other/main.rs", false, 1, None)));
    }

    #[test]
    fn test_is_complex_heuristic() {
        let simple = CompiledFilter::compile("*.rs", default_opts());
        assert!(simple.is_complex(), "wildcard counts as complex");

        let size = CompiledFilter::compile("size:>1kb", default_opts());
        assert!(size.is_complex());

        let plain = CompiledFilter::compile("main", default_opts());
        assert!(!plain.is_complex());
    }
}
