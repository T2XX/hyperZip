//! NSIS per-file directory tree reconstruction via bytecode `EW_EXTRACTFILE`
//! instructions (`SetOutPath` tracking, string-table decoding, and solid/non-solid
//! data chunk decompression).

use crate::error::{HyperError, HyperResult};
use crate::security::{sanitize_archive_path, ZipBombGuard};
use crate::types::{
    ArchiveEntry, ArchiveFormat, ArchiveInfo, CancelToken, CorruptEntryReport, ExtractOptions,
    ExtractReport, OverwritePolicy,
};
use nsis_parser::decompress::CompressionMode;
use nsis_parser::NsisInstaller;
use std::collections::{BTreeSet, HashMap, HashSet};
use std::fs::File;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::time::Instant;

/// Budget for a single decompressed NSIS stream (solid archive or one non-solid file).
const NSIS_MAX_STREAM_BYTES: usize = 512 * 1024 * 1024;

struct NsisRecord {
    path: String,
    ordinal: usize,
    size: u64,
    stored_size: u64,
    compressed: bool,
    method: String,
    comment: String,
    modified: Option<String>,
}

struct NsisLayout {
    dirs: Vec<String>,
    files: Vec<NsisRecord>,
    compression_label: String,
    version: String,
    encoding: String,
}

fn open_nsis(path: &Path) -> HyperResult<memmap2::Mmap> {
    let file = File::open(path)?;
    let mmap = unsafe { memmap2::Mmap::map(&file)? };
    Ok(mmap)
}

fn dedup_path(candidate: &str, used: &mut HashSet<String>) -> String {
    let key = candidate.to_ascii_lowercase();
    if used.insert(key) {
        return candidate.to_string();
    }
    let p = Path::new(candidate);
    let stem = p.file_stem().and_then(|s| s.to_str()).unwrap_or("file");
    let ext = p.extension().and_then(|s| s.to_str()).unwrap_or("");
    let parent = p
        .parent()
        .map(|s| s.to_string_lossy().replace('\\', "/"))
        .unwrap_or_default();
    for n in 2..=10_000usize {
        let name = if ext.is_empty() {
            format!("{stem} ({n})")
        } else {
            format!("{stem} ({n}).{ext}")
        };
        let alt = if parent.is_empty() {
            name
        } else {
            format!("{parent}/{name}")
        };
        if used.insert(alt.to_ascii_lowercase()) {
            return alt;
        }
    }
    candidate.to_string()
}

fn clean_relative(raw: &str) -> Option<String> {
    if raw.is_empty() {
        return None;
    }
    let clean = raw.replace('\\', "/").trim_matches('/').to_string();
    sanitize_archive_path(&clean, Path::new(""), &Default::default())
        .ok()
        .map(|p| p.to_string_lossy().replace('\\', "/"))
        .filter(|s| !s.is_empty())
}

fn filetime_to_string(lo: u32, hi: u32) -> Option<String> {
    let ft = ((hi as u64) << 32) | (lo as u64);
    if ft < 116_444_736_000_000_000 {
        return None;
    }
    let secs = ((ft - 116_444_736_000_000_000) / 10_000_000) as i64;
    chrono::DateTime::from_timestamp(secs, 0).map(|dt| dt.format("%Y-%m-%d %H:%M:%S").to_string())
}

fn add_ancestors(dir: &str, dirs: &mut BTreeSet<String>) {
    let parts: Vec<&str> = dir.split('/').filter(|s| !s.is_empty()).collect();
    for i in 1..=parts.len() {
        dirs.insert(parts[..i].join("/"));
    }
}

fn build_nsis_layout(inst: &NsisInstaller<'_>) -> NsisLayout {
    let mut used = HashSet::new();
    let mut dirs = BTreeSet::new();
    let mut files = Vec::new();

    // Explicit CreateDirectory (opcode 11 with flag=0) also restores empty folders.
    for instruction in inst.instructions().flatten() {
        let nsis_parser::Instruction::Other(entry) = instruction else {
            continue;
        };
        if inst.normalize_opcode(entry.which()) == nsis_parser::opcode::EW_CREATEDIR
            && entry.offset(1) == 0
        {
            if let Ok(s) = inst.read_string(entry.offset(0)) {
                if let Some(rel) = clean_relative(&s.to_path()) {
                    dirs.insert(rel);
                }
            }
        }
    }

    let method = format!("NSIS-{}", inst.compression());
    for (ordinal, file) in inst.files().flatten().enumerate() {
        let Ok(dest) = file.dest_path() else {
            continue;
        };
        let Some(rel) = clean_relative(&dest.to_path()) else {
            continue;
        };
        let path = dedup_path(&rel, &mut used);
        if let Some(parent) = Path::new(&path)
            .parent()
            .map(|p| p.to_string_lossy().replace('\\', "/"))
        {
            if !parent.is_empty() {
                add_ancestors(&parent, &mut dirs);
            }
        }
        let stored_size = file
            .length_prefix()
            .map(|(_, s)| s as u64)
            .unwrap_or(file.data().len() as u64);
        let compressed = file.is_compressed();
        let modified = file
            .datetime()
            .and_then(|(lo, hi)| filetime_to_string(lo, hi));
        let install_path = dest.to_install_path().replace('\\', "/");
        files.push(NsisRecord {
            path: path.clone(),
            ordinal,
            size: stored_size,
            stored_size: file.data().len() as u64,
            compressed,
            method: method.clone(),
            comment: format!("NSIS File table (script destination: {install_path})"),
            modified,
        });
    }

    let dirs = dirs.into_iter().collect();
    NsisLayout {
        dirs,
        files,
        compression_label: format!("{} / {}", inst.compression(), inst.compression_mode()),
        version: format!("{:?}", inst.version()),
        encoding: inst.string_encoding().to_string(),
    }
}

fn dir_entry(index: usize, path: &str, method: &str) -> ArchiveEntry {
    ArchiveEntry {
        index,
        path: path.to_string(),
        raw_name: path.as_bytes().to_vec(),
        is_dir: true,
        is_symlink: false,
        symlink_target: None,
        size: 0,
        compressed_size: 0,
        modified: None,
        crc32: None,
        encrypted: false,
        method: method.to_string(),
        comment: None,
    }
}

fn selected_path(path: &str, selected: &HashSet<String>) -> bool {
    if selected.is_empty() || selected.contains(path) {
        return true;
    }
    path.match_indices('/')
        .any(|(i, _)| selected.contains(&path[..i]))
}

pub fn try_list_nsis(
    path: &Path,
    archive_size: u64,
) -> HyperResult<Option<(ArchiveInfo, Vec<ArchiveEntry>)>> {
    let mmap = open_nsis(path)?;
    let Ok(inst) = NsisInstaller::builder(&mmap)
        .max_decompressed_size(NSIS_MAX_STREAM_BYTES)
        .parse()
    else {
        return Ok(None);
    };
    let layout = build_nsis_layout(&inst);
    if layout.files.is_empty() {
        return Ok(None);
    }

    let method_dir = "NSIS-Directory-Reconstructed";
    let mut entries = Vec::with_capacity(layout.dirs.len() + layout.files.len());
    for d in &layout.dirs {
        entries.push(dir_entry(entries.len(), d, method_dir));
    }
    let mut total_uncompressed = 0u64;
    for f in &layout.files {
        // For non-solid compressed chunks the header stores compressed length;
        // leave uncompressed size as the stored length and note it in the comment.
        total_uncompressed = total_uncompressed.saturating_add(f.size);
        let comment = if f.compressed {
            format!("{} (compressed chunk; size shows stored length)", f.comment)
        } else {
            f.comment.clone()
        };
        entries.push(ArchiveEntry {
            index: entries.len(),
            path: f.path.clone(),
            raw_name: f.path.as_bytes().to_vec(),
            is_dir: false,
            is_symlink: false,
            symlink_target: None,
            size: f.size,
            compressed_size: f.stored_size,
            modified: f.modified.clone(),
            crc32: None,
            encrypted: false,
            method: f.method.clone(),
            comment: Some(comment),
        });
    }

    let info = ArchiveInfo {
        path: path.to_path_buf(),
        format: ArchiveFormat::Nsis,
        archive_size,
        entry_count: entries.len(),
        total_uncompressed,
        total_compressed: archive_size,
        has_encrypted_entries: false,
        comment: Some(format!(
            "NSIS Installer ({}, {}, string table: {}) — {} files reconstructed",
            layout.version,
            layout.compression_label,
            layout.encoding,
            layout.files.len()
        )),
        detected_encoding: format!("NSIS {}", layout.encoding),
        is_split: false,
        volume_count: 1,
        has_recovery_record: crate::par2::has_par2_set(path),
    };
    Ok(Some((info, entries)))
}

pub fn try_read_nsis_entry_bytes(
    path: &Path,
    entry_path: &str,
    max_bytes: usize,
) -> HyperResult<Option<Vec<u8>>> {
    let mmap = open_nsis(path)?;
    let Ok(inst) = NsisInstaller::builder(&mmap)
        .max_decompressed_size(NSIS_MAX_STREAM_BYTES)
        .parse()
    else {
        return Ok(None);
    };
    let target = entry_path.replace('\\', "/").trim_matches('/').to_string();
    let layout = build_nsis_layout(&inst);
    let Some(rec) = layout.files.iter().find(|f| f.path == target) else {
        return Ok(None);
    };
    let Some(file) = inst.files().flatten().nth(rec.ordinal) else {
        return Err(HyperError::CorruptedArchive(format!(
            "NSIS file #{ordinal} for '{target}' is out of range",
            ordinal = rec.ordinal
        )));
    };
    let mut data = file
        .decompress()
        .map_err(|e| HyperError::CorruptedArchive(format!("NSIS decompress '{target}': {e}")))?;
    data.truncate(max_bytes);
    Ok(Some(data))
}

pub fn try_extract_nsis(
    path: &Path,
    dest_root: &Path,
    opts: &ExtractOptions,
    cancel: &CancelToken,
) -> HyperResult<Option<ExtractReport>> {
    let mmap = open_nsis(path)?;
    let Ok(inst) = NsisInstaller::builder(&mmap)
        .max_decompressed_size(NSIS_MAX_STREAM_BYTES)
        .parse()
    else {
        return Ok(None);
    };
    let layout = build_nsis_layout(&inst);
    if layout.files.is_empty() {
        return Ok(None);
    }

    let start = Instant::now();
    std::fs::create_dir_all(dest_root)?;
    let selected: HashSet<String> = opts
        .selected_entries
        .iter()
        .map(|s| s.replace('\\', "/").trim_matches('/').to_string())
        .collect();
    let policy = OverwritePolicy::from_options(opts);
    let guard = ZipBombGuard::new(opts.security.clone());
    let mut report = ExtractReport {
        output_dir: dest_root.to_path_buf(),
        extracted_files: 0,
        extracted_dirs: 0,
        total_bytes: 0,
        skipped_corrupt: Vec::new(),
        warnings: Vec::new(),
        elapsed_ms: 0,
        smart_subfolder_created: false,
        skipped_existing: 0,
    };

    if inst.compression_mode() == CompressionMode::Solid {
        use nsis_parser::SolidStatus;
        match inst.solid_status() {
            SolidStatus::Truncated { .. } => report.warnings.push(
                "NSIS solid data stream hit the decompression budget; later files may fail.".into(),
            ),
            SolidStatus::Failed(err) => report.warnings.push(format!(
                "NSIS solid data stream failed to decompress: {err}"
            )),
            _ => {}
        }
    }

    for d in &layout.dirs {
        cancel.check()?;
        if !selected_path(d, &selected) {
            continue;
        }
        let out_dir = sanitize_archive_path(d, dest_root, &opts.security)?;
        std::fs::create_dir_all(out_dir)?;
        report.extracted_dirs += 1;
    }

    let wanted: HashMap<usize, &NsisRecord> = layout
        .files
        .iter()
        .filter(|f| selected_path(&f.path, &selected))
        .map(|f| (f.ordinal, f))
        .collect();

    // Prepare output targets up front so overwrite-skipped files cost no decoding.
    let mut targets: HashMap<usize, (String, PathBuf)> = HashMap::new();
    for (ordinal, f) in &wanted {
        let desired = sanitize_archive_path(&f.path, dest_root, &opts.security)?;
        guard.check_entry_header(&f.path, f.stored_size, f.size)?;
        let Some(out_path) = policy.resolve(&desired) else {
            report.skipped_existing += 1;
            continue;
        };
        targets.insert(*ordinal, (f.path.clone(), out_path));
    }

    for (ordinal, file) in inst.files().flatten().enumerate() {
        let Some((label, out_path)) = targets.get(&ordinal) else {
            continue;
        };
        cancel.check()?;
        let Some(f) = wanted.get(&ordinal) else {
            continue;
        };
        let out_path = out_path.clone();
        let res: HyperResult<u64> = (|| {
            let data = file
                .decompress()
                .map_err(|e| HyperError::CorruptedArchive(e.to_string()))?;
            if data.len() as u64 > opts.security.max_single_file_bytes {
                return Err(HyperError::ZipBombBlocked(format!(
                    "Entry '{label}' exceeds maximum single file size"
                )));
            }
            if let Some(parent) = out_path.parent() {
                std::fs::create_dir_all(parent)?;
            }
            let mut out =
                hyperzip_win::fs_io::create_preallocated_file(&out_path, data.len() as u64)?;
            out.write_all(&data)?;
            out.flush()?;
            guard.record_written_bytes(
                label,
                data.len() as u64,
                data.len() as u64,
                f.stored_size,
            )?;
            Ok(data.len() as u64)
        })();

        match res {
            Ok(written) => {
                report.extracted_files += 1;
                report.total_bytes += written;
            }
            Err(e) => {
                report
                    .warnings
                    .push(format!("NSIS entry '{label}' skipped: {e}"));
                report.skipped_corrupt.push(CorruptEntryReport {
                    entry_path: label.to_string(),
                    reason: e.to_string(),
                    offset: None,
                });
            }
        }
    }

    report.elapsed_ms = start.elapsed().as_millis() as u64;
    Ok(Some(report))
}
