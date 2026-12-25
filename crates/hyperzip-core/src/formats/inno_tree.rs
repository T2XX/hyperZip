//! Inno Setup per-file directory tree reconstruction.
//!
//! Uses the pure-Rust `inno` parser for version-aware header and location tables,
//! streaming extraction for Stored / Zlib / LZMA1 / LZMA2 payloads, and a native
//! BZip2 chunk reader for legacy `Compression=bzip2` installers (including the
//! CALL/JMP instruction and nested-zlib post-filters and checksum verification).

use crate::error::{HyperError, HyperResult};
use crate::security::{sanitize_archive_path, ZipBombGuard};
use crate::types::{
    ArchiveEntry, ArchiveFormat, ArchiveInfo, CancelToken, CorruptEntryReport, ExtractOptions,
    ExtractReport, OverwritePolicy,
};
use bzip2::read::BzDecoder;
use inno::entry::file::FileFlags;
use inno::Inno;
use std::collections::{BTreeSet, HashMap, HashSet};
use std::fs::File;
use std::io::{self, Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::time::Instant;

/// Cap for one decompressed legacy BZip2 chunk prefix while seeking to a file offset.
const INNO_MAX_BZIP2_CHUNK_PREFIX: u64 = 1024 * 1024 * 1024;

struct InnoRecord {
    index: usize,
    path: String,
    size: u64,
    method: String,
    comment: String,
    encrypted: bool,
    is_bzip2: bool,
}

struct InnoLayout {
    dirs: Vec<String>,
    files: Vec<InnoRecord>,
    version: String,
    app_name: String,
    has_encrypted: bool,
}

/// Map an Inno `DestName` / directory target to a safe relative extraction path:
/// `{app}` becomes the extraction root, and other constants such as `{tmp}` or `{sys}`
/// become `_tmp/...`, `_sys/...` so distinct destinations never silently merge.
fn inno_rel_path(destination: &str, used: Option<&mut HashSet<String>>) -> Option<String> {
    let normalized = destination.trim().replace('\\', "/");
    if normalized.is_empty() {
        return None;
    }
    let rel = if let Some(rest) = strip_const_prefix(&normalized, "app") {
        rest
    } else if normalized.starts_with('{') {
        if let Some(close) = normalized.find('}') {
            let const_name = normalized[1..close].trim().to_ascii_lowercase();
            let tail = normalized[close + 1..].trim_start_matches('/');
            if tail.is_empty() {
                return None;
            }
            let dir = if const_name.is_empty() {
                "_other".to_string()
            } else {
                format!("_{const_name}")
            };
            format!("{dir}/{tail}")
        } else {
            normalized.trim_start_matches('/').to_string()
        }
    } else {
        normalized.trim_start_matches('/').to_string()
    };

    let mut cleaned = Vec::new();
    for seg in rel.split('/') {
        if seg.is_empty() || seg == "." {
            continue;
        }
        let seg = if seg == ".." {
            "_".to_string()
        } else {
            seg.replace(':', "_")
        };
        if seg.bytes().any(|b| b < 0x20) {
            return None;
        }
        cleaned.push(seg);
    }
    let rel = cleaned.join("/");
    let clean = sanitize_archive_path(&rel, Path::new(""), &Default::default())
        .ok()?
        .to_string_lossy()
        .replace('\\', "/");
    if clean.is_empty() {
        return None;
    }
    match used {
        Some(used) => Some(dedup_inno_path(&clean, used)),
        None => Some(clean),
    }
}

fn strip_const_prefix(normalized: &str, name: &str) -> Option<String> {
    if normalized.len() < name.len() + 2 || !normalized.starts_with('{') {
        return None;
    }
    let close = normalized.find('}')?;
    if !normalized[1..close].eq_ignore_ascii_case(name) {
        return None;
    }
    Some(normalized[close + 1..].trim_start_matches('/').to_string())
}

fn dedup_inno_path(candidate: &str, used: &mut HashSet<String>) -> String {
    if used.insert(candidate.to_ascii_lowercase()) {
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

fn add_ancestors(dir: &str, dirs: &mut BTreeSet<String>) {
    let parts: Vec<&str> = dir.split('/').filter(|s| !s.is_empty()).collect();
    for i in 1..=parts.len() {
        dirs.insert(parts[..i].join("/"));
    }
}

fn build_inno_layout(inno: &Inno<io::BufReader<File>>) -> InnoLayout {
    let mut used_files = HashSet::new();
    let mut dir_set = BTreeSet::new();
    let mut files = Vec::new();
    let mut has_encrypted = false;

    for dir in inno.directories() {
        if let Some(name) = dir.name() {
            if let Some(rel) = inno_rel_path(name, None) {
                dir_set.insert(rel);
            }
        }
    }

    for (index, file) in inno.file_entries().iter().enumerate() {
        if file.flags().contains(FileFlags::DONT_COPY) {
            continue;
        }
        let Some(location) = inno.file_locations().get(file.location() as usize) else {
            continue;
        };
        let Some(dest) = file.destination() else {
            continue;
        };
        let Some(path) = inno_rel_path(dest, Some(&mut used_files)) else {
            continue;
        };
        if let Some(parent) = Path::new(&path)
            .parent()
            .map(|p| p.to_string_lossy().replace('\\', "/"))
        {
            if !parent.is_empty() {
                add_ancestors(&parent, &mut dir_set);
            }
        }

        let chunk = location.chunk();
        let encrypted = chunk.is_encrypted();
        has_encrypted |= encrypted;
        let is_bzip2 = chunk.compression().as_str() == "BZip2";
        let source_name = file
            .source()
            .and_then(|s| s.rsplit(['\\', '/']).next())
            .unwrap_or("");
        let method = format!("Inno-{}", chunk.compression().as_str());
        files.push(InnoRecord {
            index,
            path: path.clone(),
            size: location.file().size(),
            method,
            comment: format!(
                "Inno [Files] entry (source: {source_name}, location #{})",
                file.location()
            ),
            encrypted,
            is_bzip2,
        });
    }

    let dirs = dir_set
        .into_iter()
        .filter(|d| !used_files.contains(&d.to_ascii_lowercase()))
        .collect();
    InnoLayout {
        dirs,
        files,
        version: format!("{:?}", inno.version()),
        app_name: inno.header().app_name().unwrap_or("Inno Setup").to_string(),
        has_encrypted,
    }
}

fn selected_path(path: &str, selected: &HashSet<String>) -> bool {
    if selected.is_empty() || selected.contains(path) {
        return true;
    }
    path.match_indices('/')
        .any(|(i, _)| selected.contains(&path[..i]))
}

fn dir_entry(index: usize, path: &str) -> ArchiveEntry {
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
        method: "Inno-Directory-Reconstructed".to_string(),
        comment: None,
    }
}

pub fn try_list_inno(
    path: &Path,
    archive_size: u64,
) -> HyperResult<Option<(ArchiveInfo, Vec<ArchiveEntry>)>> {
    let Ok(inno) = Inno::open(path) else {
        return Ok(None);
    };
    let layout = build_inno_layout(&inno);
    if layout.files.is_empty() {
        return Ok(None);
    }

    let mut entries = Vec::with_capacity(layout.dirs.len() + layout.files.len());
    for d in &layout.dirs {
        entries.push(dir_entry(entries.len(), d));
    }
    let mut total_uncompressed = 0u64;
    for f in &layout.files {
        total_uncompressed = total_uncompressed.saturating_add(f.size);
        entries.push(ArchiveEntry {
            index: entries.len(),
            path: f.path.clone(),
            raw_name: f.path.as_bytes().to_vec(),
            is_dir: false,
            is_symlink: false,
            symlink_target: None,
            size: f.size,
            compressed_size: 0,
            modified: None,
            crc32: None,
            encrypted: f.encrypted,
            method: f.method.clone(),
            comment: Some(f.comment.clone()),
        });
    }

    let info = ArchiveInfo {
        path: path.to_path_buf(),
        format: ArchiveFormat::Inno,
        archive_size,
        entry_count: entries.len(),
        total_uncompressed,
        total_compressed: archive_size,
        has_encrypted_entries: layout.has_encrypted,
        comment: Some(format!(
            "Inno Setup Installer ({}, App: {}) — {} files reconstructed",
            layout.version,
            layout.app_name,
            layout.files.len()
        )),
        detected_encoding: if inno.version().is_unicode() {
            "UTF-16LE".to_string()
        } else {
            "ANSI".to_string()
        },
        is_split: false,
        volume_count: 1,
        has_recovery_record: crate::par2::has_par2_set(path),
    };
    Ok(Some((info, entries)))
}

/// Decode one file out of a legacy BZip2 data chunk.
///
/// Inno BZip2 chunks use the same `zlb\x1a` chunk magic followed by a BZip2 stream.
/// The CALL/JMP instruction filter (and optional nested-zlib filter) applies to the
/// file's window inside the decompressed chunk, starting at `file.offset()`.
fn read_inno_bzip2_file(
    installer_path: &Path,
    data_offset: i64,
    inno: &Inno<io::BufReader<File>>,
    rec_index: usize,
    max_out: u64,
) -> HyperResult<Vec<u8>> {
    let file = &inno.file_entries()[rec_index];
    let location = inno
        .file_locations()
        .get(file.location() as usize)
        .ok_or_else(|| HyperError::CorruptedArchive("Inno location index out of range".into()))?;
    let chunk = location.chunk();
    if chunk.is_encrypted() {
        return Err(HyperError::CorruptedArchive(
            "Inno chunk is encrypted (password-protected setup not supported by backend)".into(),
        ));
    }

    let mut src = open_inno_chunk_source(
        installer_path,
        inno,
        data_offset,
        chunk.first_slice(),
        chunk.start_offset(),
    )?;
    let mut magic = [0u8; 4];
    src.read_exact(&mut magic)?;
    if &magic != b"zlb\x1a" {
        return Err(HyperError::CorruptedArchive(format!(
            "Inno BZip2 chunk has unexpected magic {:02x?}",
            &magic[..]
        )));
    }

    let compressed_limit = chunk.original_size().min(512 * 1024 * 1024);
    let mut decoder = BzDecoder::new(src.take(compressed_limit));
    let file_offset = location.file().offset();
    let file_size = location.file().size().min(max_out);
    let skip_take = file_offset.min(INNO_MAX_BZIP2_CHUNK_PREFIX);
    let mut skipped = 0u64;
    let mut sink = [0u8; 8192];
    while skipped < skip_take {
        let want = (skip_take - skipped).min(sink.len() as u64) as usize;
        let n = decoder.read(&mut sink[..want])?;
        if n == 0 {
            return Err(HyperError::CorruptedArchive(
                "Inno BZip2 chunk ended before file offset".into(),
            ));
        }
        skipped += n as u64;
    }

    let cap = file_size.min(INNO_MAX_BZIP2_CHUNK_PREFIX);
    let mut raw = Vec::with_capacity(cap.min(16 * 1024 * 1024) as usize);
    decoder.take(cap).read_to_end(&mut raw)?;
    if raw.len() as u64 != cap {
        return Err(HyperError::CorruptedArchive(
            "Inno BZip2 chunk ended before end of file data".into(),
        ));
    }

    let mut window = raw;
    let decoded_cow = location
        .file()
        .compression_filter()
        .decode(&mut window)
        .map_err(|e| HyperError::CorruptedArchive(format!("Inno BZip2 filter decode: {e}")))?;
    let decoded = decoded_cow.into_owned();
    if let Err(err) = location.file().validate_checksum(&decoded) {
        return Err(HyperError::CorruptedArchive(format!(
            "Inno BZip2 checksum mismatch: {err}"
        )));
    }
    Ok(decoded)
}

fn open_inno_chunk_source(
    installer_path: &Path,
    inno: &Inno<io::BufReader<File>>,
    data_offset: i64,
    first_slice: u32,
    start_offset: u64,
) -> HyperResult<File> {
    if data_offset > 0 {
        if first_slice != 0 {
            return Err(HyperError::UnsupportedFormat(format!(
                "Inno embedded data references external slice #{first_slice}"
            )));
        }
        let mut f = File::open(installer_path)?;
        f.seek(SeekFrom::Start(data_offset as u64 + start_offset))?;
        return Ok(f);
    }

    // External .bin slices: Inno writes `<base>-1.bin` (and letters for multi-slice disks).
    let dir = installer_path.parent().unwrap_or_else(|| Path::new("."));
    let stem = installer_path
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("setup");
    let base_header = inno.header().base_filename().map(|s| s.to_string());
    let mut candidates = vec![dir.join(format!("{stem}-{}.bin", first_slice + 1))];
    if let Some(base) = base_header {
        let clean_base: String = base
            .chars()
            .map(|c| if c == '/' || c == '\\' { '_' } else { c })
            .collect();
        candidates.push(dir.join(format!("{clean_base}-{}.bin", first_slice + 1)));
    }
    for cand in &candidates {
        if cand.is_file() {
            let mut f = File::open(cand)?;
            f.seek(SeekFrom::Start(start_offset))?;
            return Ok(f);
        }
    }
    Err(HyperError::CorruptedArchive(format!(
        "Inno external data slice not found beside '{}'",
        installer_path.display()
    )))
}

pub fn try_read_inno_entry_bytes(
    path: &Path,
    entry_path: &str,
    max_bytes: usize,
) -> HyperResult<Option<Vec<u8>>> {
    let Ok(mut inno) = Inno::open(path) else {
        return Ok(None);
    };
    let layout = build_inno_layout(&inno);
    let target = entry_path.replace('\\', "/").trim_matches('/').to_string();
    let Some(rec) = layout.files.iter().find(|f| f.path == target) else {
        return Ok(None);
    };
    let index = rec.index;
    if rec.is_bzip2 {
        let data_offset = inno.setup_loader().data_offset();
        let mut data = read_inno_bzip2_file(path, data_offset, &inno, index, max_bytes as u64)?;
        data.truncate(max_bytes);
        return Ok(Some(data));
    }

    let mut stream = inno.streaming_files(|e| e.index() == index);
    let Some(item) = stream.next() else {
        return Err(HyperError::CorruptedArchive(format!(
            "Inno file entry #{index} not found in payload stream"
        )));
    };
    let (_, mut reader) =
        item.map_err(|e| HyperError::CorruptedArchive(format!("Inno read error: {e}")))?;
    let mut out = Vec::new();
    reader
        .by_ref()
        .take(max_bytes as u64)
        .read_to_end(&mut out)?;
    Ok(Some(out))
}

pub fn try_extract_inno(
    path: &Path,
    dest_root: &Path,
    opts: &ExtractOptions,
    cancel: &CancelToken,
) -> HyperResult<Option<ExtractReport>> {
    let Ok(mut inno) = Inno::open(path) else {
        return Ok(None);
    };
    let layout = build_inno_layout(&inno);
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

    for d in &layout.dirs {
        cancel.check()?;
        if !selected_path(d, &selected) {
            continue;
        }
        let out_dir = sanitize_archive_path(d, dest_root, &opts.security)?;
        std::fs::create_dir_all(out_dir)?;
        report.extracted_dirs += 1;
    }

    let mut normal_targets: HashMap<usize, (&InnoRecord, PathBuf)> = HashMap::new();
    let mut bzip2_targets: Vec<(&InnoRecord, PathBuf)> = Vec::new();
    for rec in &layout.files {
        if !selected_path(&rec.path, &selected) {
            continue;
        }
        cancel.check()?;
        guard.check_entry_header(&rec.path, 0, rec.size)?;
        let desired = sanitize_archive_path(&rec.path, dest_root, &opts.security)?;
        let Some(out_path) = policy.resolve(&desired) else {
            report.skipped_existing += 1;
            continue;
        };
        if rec.is_bzip2 {
            bzip2_targets.push((rec, out_path));
        } else {
            normal_targets.insert(rec.index, (rec, out_path));
        }
    }

    if !normal_targets.is_empty() {
        let mut stream = inno.streaming_files(|e| normal_targets.contains_key(&e.index()));
        while let Some(item) = stream.next() {
            cancel.check()?;
            match item {
                Ok((entry, mut reader)) => {
                    let Some((rec, out_path)) = normal_targets.remove(&entry.index()) else {
                        continue;
                    };
                    let res =
                        write_inno_stream(rec, &mut reader, &out_path, &guard, &opts.security);
                    match res {
                        Ok(written) => {
                            report.extracted_files += 1;
                            report.total_bytes += written;
                        }
                        Err(e) => {
                            let _ = std::fs::remove_file(&out_path);
                            report
                                .warnings
                                .push(format!("Inno entry '{}' skipped: {e}", rec.path));
                            report.skipped_corrupt.push(CorruptEntryReport {
                                entry_path: rec.path.clone(),
                                reason: e.to_string(),
                                offset: None,
                            });
                        }
                    }
                }
                Err(e) => {
                    report
                        .warnings
                        .push(format!("Inno Setup payload stream error: {e}"));
                    report.skipped_corrupt.push(CorruptEntryReport {
                        entry_path: "<inno-stream>".to_string(),
                        reason: e.to_string(),
                        offset: None,
                    });
                }
            }
        }
    }

    let data_offset = inno.setup_loader().data_offset();
    for (rec, out_path) in bzip2_targets {
        cancel.check()?;
        let res = (|| -> HyperResult<u64> {
            let data = read_inno_bzip2_file(path, data_offset, &inno, rec.index, rec.size)?;
            if let Some(parent) = out_path.parent() {
                std::fs::create_dir_all(parent)?;
            }
            let mut out =
                hyperzip_win::fs_io::create_preallocated_file(&out_path, data.len() as u64)?;
            out.write_all(&data)?;
            out.flush()?;
            guard.record_written_bytes(
                &rec.path,
                data.len() as u64,
                data.len() as u64,
                data.len() as u64,
            )?;
            Ok(data.len() as u64)
        })();
        match res {
            Ok(written) => {
                report.extracted_files += 1;
                report.total_bytes += written;
            }
            Err(e) => {
                let _ = std::fs::remove_file(&out_path);
                report
                    .warnings
                    .push(format!("Inno entry '{}' skipped: {e}", rec.path));
                report.skipped_corrupt.push(CorruptEntryReport {
                    entry_path: rec.path.clone(),
                    reason: e.to_string(),
                    offset: None,
                });
            }
        }
    }

    report.elapsed_ms = start.elapsed().as_millis() as u64;
    Ok(Some(report))
}

fn write_inno_stream<R: Read>(
    rec: &InnoRecord,
    reader: &mut R,
    out_path: &Path,
    guard: &ZipBombGuard,
    security: &crate::security::SecurityPolicy,
) -> HyperResult<u64> {
    if let Some(parent) = out_path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let mut out = hyperzip_win::fs_io::create_preallocated_file(out_path, rec.size)?;
    let written = io::copy(reader, &mut out)?;
    out.flush()?;
    if written > security.max_single_file_bytes {
        return Err(HyperError::ZipBombBlocked(format!(
            "Entry '{}' exceeds maximum single file size",
            rec.path
        )));
    }
    guard.record_written_bytes(&rec.path, written, written, 0)?;
    Ok(written)
}
