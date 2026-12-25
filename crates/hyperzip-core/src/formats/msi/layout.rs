use super::tables::read_msi_table_rows;
use crate::error::{HyperError, HyperResult};
use crate::formats::installer::decode_msi_stream_name;
use std::collections::{BTreeSet, HashMap, HashSet};
use std::fs::File;
use std::io::{Read, Seek};
use std::path::{Component as PathComponent, Path, PathBuf};

pub(super) const MSI_METHOD: &str = "MSI-Directory-Reconstructed";

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub(super) enum CabLocator {
    Embedded(String),
    External(PathBuf),
}

pub(super) struct CabSource {
    pub(super) locator: CabLocator,
    pub(super) disk_name: String,
}

struct CabMeta {
    names: HashMap<String, (String, u64)>,
}

pub(super) enum MsiContent {
    Cabinet { source: usize, entry_name: String },
    Disk(PathBuf),
}

pub(super) struct MsiFile {
    pub(super) path: String,
    pub(super) size: u64,
    pub(super) content: Option<MsiContent>,
}

pub(super) struct MsiLayout {
    pub(super) files: Vec<MsiFile>,
    pub(super) dirs: Vec<String>,
    pub(super) sources: Vec<CabSource>,
}

pub(super) struct PreparedTarget {
    pub(super) label: String,
    pub(super) out_path: PathBuf,
    pub(super) cab_entry_name: String,
    pub(super) size: u64,
}

pub(super) fn msi_long_name(raw: &str) -> String {
    if let Some((short, long)) = raw.split_once('|') {
        if long.is_empty() {
            short.to_string()
        } else {
            long.to_string()
        }
    } else {
        raw.to_string()
    }
}

fn msi_short_name(raw: &str) -> String {
    raw.split_once('|')
        .map(|(short, _)| short)
        .unwrap_or(raw)
        .to_string()
}

pub(super) fn msi_dir_segment(raw: &str) -> Option<String> {
    if raw.trim().is_empty() {
        return None;
    }
    let long = msi_long_name(raw);
    let name = long.replace('\\', "/");
    let name = name.trim_matches('/');
    if name.is_empty() || name == "." {
        None
    } else {
        Some(name.to_string())
    }
}

fn safe_name_part(raw: &str) -> String {
    raw.replace('\\', "/")
        .rsplit('/')
        .find(|part| !part.is_empty() && *part != ".")
        .unwrap_or("file")
        .to_string()
}

fn safe_relative_path(path: &str) -> bool {
    !path.is_empty()
        && !path.starts_with('/')
        && !path.contains(':')
        && !path
            .split('/')
            .any(|part| part == ".." || part.chars().any(|c| (c as u32) < 0x20))
}

pub(super) fn resolve_dir_segments(
    id: &str,
    raw_dirs: &HashMap<String, (String, String)>,
    memo: &mut HashMap<String, Vec<String>>,
    visiting: &mut HashSet<String>,
) -> Vec<String> {
    if let Some(cached) = memo.get(id) {
        return cached.clone();
    }
    if !visiting.insert(id.to_string()) {
        return Vec::new();
    }
    let mut out = Vec::new();
    if let Some((parent, default_dir)) = raw_dirs.get(id) {
        if !parent.is_empty() {
            out.extend(resolve_dir_segments(parent, raw_dirs, memo, visiting));
        }
        if id != "TARGETDIR" {
            if let Some(seg) = msi_dir_segment(default_dir) {
                out.extend(
                    seg.split('/')
                        .filter(|s| !s.is_empty() && *s != ".")
                        .map(str::to_string),
                );
            }
        }
    }
    visiting.remove(id);
    memo.insert(id.to_string(), out.clone());
    out
}

pub(super) fn deduplicate_target_path(candidate: &str, used: &mut HashSet<String>) -> String {
    let mut out = candidate.to_string();
    let mut n = 2usize;
    while !used.insert(out.to_ascii_lowercase()) {
        let (dir, name) = match out.rsplit_once('/') {
            Some((d, f)) => (format!("{d}/"), f.to_string()),
            None => (String::new(), out.clone()),
        };
        let renamed = match name.rsplit_once('.') {
            Some((stem, ext)) if !stem.is_empty() => format!("{stem} ({n}).{ext}"),
            _ => format!("{name} ({n})"),
        };
        out = format!("{dir}{renamed}");
        n += 1;
    }
    out
}

fn safe_external_cab_path(msi_dir: &Path, cabinet: &str) -> Option<PathBuf> {
    let rel = Path::new(cabinet);
    if cabinet.is_empty()
        || rel.is_absolute()
        || rel.components().any(|c| {
            matches!(
                c,
                PathComponent::ParentDir | PathComponent::RootDir | PathComponent::Prefix(_)
            )
        })
        || cabinet.contains(':')
    {
        return None;
    }
    Some(msi_dir.join(rel))
}

fn locator_disk_name(locator: &CabLocator, fallback: &str, idx: usize) -> String {
    let raw = match locator {
        CabLocator::Embedded(p) => p.rsplit('/').next().unwrap_or(fallback),
        CabLocator::External(p) => p.file_name().and_then(|s| s.to_str()).unwrap_or(fallback),
    };
    let clean = raw.replace('\\', "/");
    let leaf = clean.rsplit('/').next().unwrap_or("").trim();
    if leaf.is_empty() || leaf == "." || leaf == ".." {
        format!("msi_data_{idx}.cab")
    } else {
        leaf.to_string()
    }
}

fn build_cab_meta<R: Read + Seek>(cab: &cab::Cabinet<R>) -> CabMeta {
    let mut names = HashMap::new();
    for fe in cab.folder_entries().flat_map(|fl| fl.file_entries()) {
        let size = fe.uncompressed_size() as u64;
        names
            .entry(fe.name().to_ascii_lowercase())
            .or_insert_with(|| (fe.name().to_string(), size));
    }
    CabMeta { names }
}

fn load_source_cab_meta(path: &Path, source: &CabSource) -> HyperResult<CabMeta> {
    match &source.locator {
        CabLocator::Embedded(stream_path) => {
            let f = File::open(path)?;
            let mut comp = cfb::CompoundFile::open(f)
                .map_err(|e| HyperError::CorruptedArchive(format!("Invalid OLE/MSI file: {e}")))?;
            let stream = comp
                .open_stream(stream_path)
                .map_err(|e| HyperError::CorruptedArchive(format!("MSI CAB stream error: {e}")))?;
            let cab = cab::Cabinet::new(stream)
                .map_err(|e| HyperError::CorruptedArchive(format!("Invalid MSI CAB: {e}")))?;
            Ok(build_cab_meta(&cab))
        }
        CabLocator::External(cab_path) => {
            let f = File::open(cab_path)?;
            let cab = cab::Cabinet::new(f).map_err(|e| {
                HyperError::CorruptedArchive(format!("Invalid external MSI CAB: {e}"))
            })?;
            Ok(build_cab_meta(&cab))
        }
    }
}

pub(super) fn build_msi_layout(path: &Path) -> Option<MsiLayout> {
    let rows = read_msi_table_rows(path)?;

    let f = File::open(path).ok()?;
    let mut comp = cfb::CompoundFile::open(f).ok()?;

    let mut embedded_streams: Vec<(String, String, String)> = Vec::new(); // (raw_path, raw_leaf, display_leaf)
    let stream_paths: Vec<String> = comp
        .walk()
        .filter(|e| !e.is_storage() && e.path().to_string_lossy() != "/")
        .map(|e| e.path().to_string_lossy().replace('\\', "/"))
        .collect();
    for raw_path in stream_paths {
        let clean = raw_path.trim_start_matches('/').to_string();
        let raw_leaf = clean.rsplit('/').next().unwrap_or(&clean).to_string();
        let display_leaf = decode_msi_stream_name(&raw_leaf);
        let mut is_cab = false;
        if let Ok(mut s) = comp.open_stream(&raw_path) {
            let mut magic = [0u8; 4];
            is_cab = s.read_exact(&mut magic).is_ok() && &magic == b"MSCF";
        }
        if is_cab {
            embedded_streams.push((raw_path, raw_leaf, display_leaf));
        }
    }

    let msi_dir = path.parent().unwrap_or_else(|| Path::new("."));
    let mut sources: Vec<CabSource> = Vec::new();
    let mut locator_to_idx: HashMap<CabLocator, usize> = HashMap::new();
    let mut media_ranges: Vec<(u64, usize)> = Vec::new();

    let mut media = rows.media.clone();
    media.sort_by_key(|(disk, last, _)| (*last, *disk));
    for (_disk_id, last_seq, cabinet) in media {
        if cabinet.trim().is_empty() {
            continue;
        }
        let locator = if let Some(name) = cabinet.strip_prefix('#') {
            let found = embedded_streams.iter().find(|(rp, raw_leaf, disp_leaf)| {
                rp.trim_start_matches('/').eq_ignore_ascii_case(name)
                    || raw_leaf.eq_ignore_ascii_case(name)
                    || disp_leaf.eq_ignore_ascii_case(name)
            });
            let Some((rp, _, _)) = found else {
                continue;
            };
            CabLocator::Embedded(rp.clone())
        } else {
            let Some(ext_path) = safe_external_cab_path(msi_dir, &cabinet) else {
                continue;
            };
            CabLocator::External(ext_path)
        };
        let idx = if let Some(&existing) = locator_to_idx.get(&locator) {
            existing
        } else {
            let idx = sources.len();
            let disk_name = locator_disk_name(&locator, &cabinet, idx);
            locator_to_idx.insert(locator.clone(), idx);
            sources.push(CabSource { locator, disk_name });
            idx
        };
        media_ranges.push((last_seq, idx));
    }

    // Also include embedded CAB streams not listed in Media (e.g. extra attached payloads).
    for (raw_path, _, _) in &embedded_streams {
        let locator = CabLocator::Embedded(raw_path.clone());
        if !locator_to_idx.contains_key(&locator) {
            let idx = sources.len();
            locator_to_idx.insert(locator.clone(), idx);
            let disk_name = locator_disk_name(&locator, raw_path, idx);
            sources.push(CabSource { locator, disk_name });
        }
    }

    let mut raw_dirs: HashMap<String, (String, String)> = HashMap::new();
    for row in &rows.directories {
        if row.len() >= 3 {
            raw_dirs.insert(row[0].clone(), (row[1].clone(), row[2].clone()));
        }
    }
    let mut dir_memo: HashMap<String, Vec<String>> = HashMap::new();
    let dir_ids: Vec<String> = raw_dirs.keys().cloned().collect();
    for id in dir_ids {
        resolve_dir_segments(&id, &raw_dirs, &mut dir_memo, &mut HashSet::new());
    }

    let component_dirs: HashMap<String, String> = rows
        .components
        .into_iter()
        .filter(|row| row.len() >= 2)
        .map(|row| (row[0].clone(), row[1].clone()))
        .collect();

    let mut cab_metas: Vec<CabMeta> = Vec::with_capacity(sources.len());
    for source in &sources {
        cab_metas.push(load_source_cab_meta(path, source).unwrap_or(CabMeta {
            names: HashMap::new(),
        }));
    }

    let mut used_paths = HashSet::new();
    let mut dirs: BTreeSet<String> = BTreeSet::new();
    for segs in dir_memo.values() {
        if !segs.is_empty() {
            let p = segs.join("/");
            if safe_relative_path(&p) {
                dirs.insert(p);
            }
        }
    }

    let mut files = Vec::new();
    for file_row in &rows.files {
        let file_key = &file_row[0];
        let component = &file_row[1];
        let filename_field = &file_row[2];
        let declared_size = file_row[3].parse::<u64>().unwrap_or(0);
        let sequence = file_row[4].parse::<u64>().unwrap_or(0);

        let long_name = safe_name_part(&msi_long_name(filename_field));
        if long_name.is_empty() || long_name == ".." {
            continue;
        }
        let short_name = safe_name_part(&msi_short_name(filename_field));

        let dir_key = component_dirs
            .get(component)
            .map(String::as_str)
            .unwrap_or("TARGETDIR");
        let mut segs = dir_memo.get(dir_key).cloned().unwrap_or_default();
        segs.push(long_name.clone());
        let candidate = segs.join("/");
        if !safe_relative_path(&candidate) {
            continue;
        }
        let target_path = deduplicate_target_path(&candidate, &mut used_paths);
        if let Some((parent, _)) = target_path.rsplit_once('/') {
            let mut acc = String::new();
            for part in parent.split('/') {
                if !acc.is_empty() {
                    acc.push('/');
                }
                acc.push_str(part);
                dirs.insert(acc.clone());
            }
        }

        let preferred = find_media_source(sequence, &media_ranges);
        let mut matched: Option<(usize, String, u64)> = None;
        if let Some(idx) = preferred {
            if let Some((name, size)) = cab_metas[idx].names.get(&file_key.to_ascii_lowercase()) {
                matched = Some((idx, name.clone(), *size));
            }
        }
        if matched.is_none() {
            for (idx, meta) in cab_metas.iter().enumerate() {
                if let Some((name, size)) = meta.names.get(&file_key.to_ascii_lowercase()) {
                    matched = Some((idx, name.clone(), *size));
                    break;
                }
            }
        }

        let content = if let Some((idx, entry_name, size)) = matched {
            files.push(MsiFile {
                path: target_path,
                size,
                content: Some(MsiContent::Cabinet {
                    source: idx,
                    entry_name,
                }),
            });
            continue;
        } else {
            let mut disk_candidates = vec![msi_dir.join(&target_path), msi_dir.join(&long_name)];
            if short_name != long_name {
                disk_candidates.push(msi_dir.join(&short_name));
            }
            let mut found_disk = None;
            for candidate_path in disk_candidates {
                if let Ok(meta) = std::fs::metadata(&candidate_path) {
                    if meta.is_file() {
                        found_disk = Some((candidate_path, meta.len()));
                        break;
                    }
                }
            }
            found_disk.map(|(p, _)| MsiContent::Disk(p))
        };

        let size = match &content {
            Some(MsiContent::Disk(p)) => std::fs::metadata(p)
                .map(|m| m.len())
                .unwrap_or(declared_size),
            _ => declared_size,
        };
        files.push(MsiFile {
            path: target_path,
            size,
            content,
        });
    }

    Some(MsiLayout {
        files,
        dirs: dirs.into_iter().collect(),
        sources,
    })
}

pub(super) fn find_media_source(sequence: u64, ranges: &[(u64, usize)]) -> Option<usize> {
    if sequence == 0 || ranges.is_empty() {
        return None;
    }
    let mut prev = 0u64;
    for &(last, idx) in ranges {
        if sequence > prev && sequence <= last {
            return Some(idx);
        }
        prev = prev.max(last);
    }
    if ranges.len() == 1 {
        ranges.first().map(|(_, idx)| *idx)
    } else {
        None
    }
}

pub(super) fn selected_path(path: &str, selected: &HashSet<String>) -> bool {
    if selected.is_empty() || selected.contains(path) {
        return true;
    }
    path.match_indices('/')
        .any(|(i, _)| selected.contains(&path[..i]))
}
