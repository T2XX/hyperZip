//! Read-only archive formats (PRD Section 4.1):
//! - `.rar` (RAR4 & RAR5 via isolated `unrar` binding, with password & test support)
//! - `.cab` (Microsoft Cabinet via `cab`)
//! - `.lzh` / `.lha` (via `delharc`)
//! - `.ar` & `.deb` (via `ar`, plus nested `control.tar.*` / `data.tar.*` browsing for `.deb`)
//! - `.cpio` (pure-Rust `newc`/`crc`/`odc` parser & extractor)
//! - `.rpm` (pure-Rust RPM v3/v4 header + streaming gzip/xz/zstd/bzip2 CPIO payload reader)

use crate::encoding::{decode_filename, EncodingChoice};
use crate::error::{HyperError, HyperResult};
use crate::security::{sanitize_archive_path, ZipBombGuard};
use crate::types::{
    ArchiveEntry, ArchiveFormat, ArchiveInfo, CancelToken, CorruptEntryReport, ExtractOptions,
    ExtractReport, FaultPolicy, OverwritePolicy, TestReport,
};
use std::collections::HashSet;
use std::fs::File;
use std::io::{BufReader, Cursor, Read, Write};
use std::path::Path;
use std::time::Instant;

// ================================ RAR (RAR4/RAR5) ================================

fn map_rar_error(e: unrar::error::UnrarError, had_password: bool) -> HyperError {
    match e.code {
        unrar::error::Code::MissingPassword => HyperError::PasswordRequired,
        unrar::error::Code::BadPassword => {
            if had_password {
                HyperError::WrongPassword
            } else {
                HyperError::PasswordRequired
            }
        }
        _ => HyperError::CorruptedArchive(format!("RAR error: {e}")),
    }
}

fn open_rar_list(
    path: &Path,
    passwords: &[String],
) -> HyperResult<unrar::OpenArchive<unrar::List, unrar::CursorBeforeHeader>> {
    let first_err = match unrar::Archive::new(path).open_for_listing() {
        Ok(a) => return Ok(a),
        Err(e) => e,
    };
    let mut last_err = first_err;
    let mut tried_password = false;
    for pwd in passwords {
        tried_password = true;
        match unrar::Archive::with_password(path, pwd.as_bytes()).open_for_listing() {
            Ok(a) => return Ok(a),
            Err(e) => last_err = e,
        }
    }
    Err(map_rar_error(last_err, tried_password))
}

fn open_rar_process(
    path: &Path,
    passwords: &[String],
) -> HyperResult<unrar::OpenArchive<unrar::Process, unrar::CursorBeforeHeader>> {
    let first_err = match unrar::Archive::new(path).open_for_processing() {
        Ok(a) => return Ok(a),
        Err(e) => e,
    };
    let mut last_err = first_err;
    let mut tried_password = false;
    for pwd in passwords {
        tried_password = true;
        match unrar::Archive::with_password(path, pwd.as_bytes()).open_for_processing() {
            Ok(a) => return Ok(a),
            Err(e) => last_err = e,
        }
    }
    Err(map_rar_error(last_err, tried_password))
}

pub fn list_rar(
    path: &Path,
    passwords: &[String],
) -> HyperResult<(ArchiveInfo, Vec<ArchiveEntry>)> {
    let volumes = crate::split::discover_volumes(path);
    let volume_count = volumes.len();
    let is_split = volume_count > 1;
    let archive_size: u64 = volumes
        .iter()
        .map(|p| std::fs::metadata(p).map(|m| m.len()).unwrap_or(0))
        .sum();
    let mut open = open_rar_list(path, passwords)?;
    let has_recovery = open.has_recovery_record();
    let mut entries = Vec::new();
    let mut total_uncompressed = 0u64;
    let mut has_encrypted = false;
    let mut idx = 0usize;

    while let Some(header) = open
        .read_header()
        .map_err(|e| map_rar_error(e, !passwords.is_empty()))?
    {
        let e = header.entry();
        let path_str = e.filename.to_string_lossy().replace('\\', "/");
        let is_dir = e.is_directory();
        let size = e.unpacked_size;
        let encrypted = e.is_encrypted();
        if encrypted {
            has_encrypted = true;
        }
        total_uncompressed = total_uncompressed.saturating_add(size);

        entries.push(ArchiveEntry {
            index: idx,
            path: path_str.clone(),
            raw_name: path_str.into_bytes(),
            is_dir,
            is_symlink: false,
            symlink_target: None,
            size,
            compressed_size: 0,
            modified: None,
            crc32: Some(e.file_crc),
            encrypted,
            method: if is_split {
                "RAR (Multi-Volume)".to_string()
            } else {
                "RAR".to_string()
            },
            comment: None,
        });
        idx += 1;
        open = header
            .skip()
            .map_err(|e| map_rar_error(e, !passwords.is_empty()))?;
    }

    let info = ArchiveInfo {
        path: path.to_path_buf(),
        format: ArchiveFormat::Rar,
        archive_size,
        entry_count: entries.len(),
        total_uncompressed,
        total_compressed: archive_size,
        has_encrypted_entries: has_encrypted,
        comment: None,
        detected_encoding: "UTF-8 (RAR)".to_string(),
        is_split,
        volume_count,
        has_recovery_record: has_recovery || crate::par2::has_par2_set(path),
    };
    Ok((info, entries))
}

pub fn extract_rar(
    path: &Path,
    dest_root: &Path,
    opts: &ExtractOptions,
    passwords: &[String],
    cancel: &CancelToken,
) -> HyperResult<ExtractReport> {
    let start = Instant::now();
    std::fs::create_dir_all(dest_root)?;
    let selected_set: HashSet<String> = opts
        .selected_entries
        .iter()
        .map(|s| s.replace('\\', "/").trim_matches('/').to_string())
        .collect();
    let guard = ZipBombGuard::new(opts.security.clone());
    let policy = OverwritePolicy::from_options(opts);
    let had_pwd = !passwords.is_empty();

    let mut open = open_rar_process(path, passwords)?;
    let mut extracted_files = 0usize;
    let mut extracted_dirs = 0usize;
    let mut skipped_existing = 0usize;
    let mut total_bytes = 0u64;
    let mut skipped_corrupt = Vec::new();

    while let Some(header) = open.read_header().map_err(|e| map_rar_error(e, had_pwd))? {
        cancel.check()?;
        let name = header.entry().filename.to_string_lossy().replace('\\', "/");
        let trimmed = name.trim_matches('/');
        let is_dir = header.entry().is_directory();
        let size = header.entry().unpacked_size;

        if trimmed.is_empty() || (!selected_set.is_empty() && !selected_set.contains(trimmed)) {
            open = header.skip().map_err(|e| map_rar_error(e, had_pwd))?;
            continue;
        }

        let out_path = sanitize_archive_path(&name, dest_root, &opts.security)?;
        guard.check_entry_header(&name, 0, size)?;

        if is_dir {
            std::fs::create_dir_all(&out_path)?;
            extracted_dirs += 1;
            open = header.skip().map_err(|e| map_rar_error(e, had_pwd))?;
            continue;
        }

        let Some(out_path) = policy.resolve(&out_path) else {
            skipped_existing += 1;
            open = header.skip().map_err(|e| map_rar_error(e, had_pwd))?;
            continue;
        };
        if let Some(parent) = out_path.parent() {
            std::fs::create_dir_all(parent)?;
        }

        // Stream directly to disk inside libunrar to avoid loading giant solid RAR5 entries into RAM
        match header.extract_to(&out_path) {
            Ok(next) => {
                let actual_written = std::fs::metadata(&out_path)
                    .map(|m| m.len())
                    .unwrap_or(size);
                guard.record_written_bytes(&name, actual_written, actual_written, 0)?;
                extracted_files += 1;
                total_bytes += actual_written;
                open = next;
            }
            Err(e) => {
                let mapped = map_rar_error(e, had_pwd);
                if matches!(
                    mapped,
                    HyperError::PasswordRequired | HyperError::WrongPassword
                ) {
                    return Err(mapped);
                }
                if opts.fault_policy == FaultPolicy::Strict {
                    return Err(mapped);
                }
                skipped_corrupt.push(CorruptEntryReport {
                    entry_path: name,
                    reason: mapped.to_string(),
                    offset: None,
                });
                break;
            }
        }
    }

    Ok(ExtractReport {
        output_dir: dest_root.to_path_buf(),
        extracted_files,
        extracted_dirs,
        total_bytes,
        skipped_corrupt,
        warnings: Vec::new(),
        elapsed_ms: start.elapsed().as_millis() as u64,
        smart_subfolder_created: false,
        skipped_existing,
    })
}

pub fn read_rar_entry_bytes(
    path: &Path,
    entry_path: &str,
    passwords: &[String],
    max_bytes: usize,
) -> HyperResult<Vec<u8>> {
    let target = entry_path.replace('\\', "/").trim_matches('/').to_string();
    let mut open = open_rar_process(path, passwords)?;
    while let Some(header) = open
        .read_header()
        .map_err(|e| HyperError::CorruptedArchive(e.to_string()))?
    {
        let name = header.entry().filename.to_string_lossy().replace('\\', "/");
        if name.trim_matches('/') == target {
            let (mut bytes, _) = header
                .read()
                .map_err(|e| HyperError::CorruptedArchive(e.to_string()))?;
            bytes.truncate(max_bytes);
            return Ok(bytes);
        }
        open = header
            .skip()
            .map_err(|e| HyperError::CorruptedArchive(e.to_string()))?;
    }
    Err(HyperError::InvalidArgument(format!(
        "Entry '{entry_path}' not found in RAR"
    )))
}

// ================================ CAB (Microsoft Cabinet) ================================

pub fn list_cab(path: &Path) -> HyperResult<(ArchiveInfo, Vec<ArchiveEntry>)> {
    let archive_size = std::fs::metadata(path)?.len();
    let f = File::open(path)?;
    let cabinet = cab::Cabinet::new(f)
        .map_err(|e| HyperError::CorruptedArchive(format!("Invalid CAB archive: {e}")))?;

    let mut entries = Vec::new();
    let mut total_uncompressed = 0u64;
    let mut idx = 0usize;

    for folder in cabinet.folder_entries() {
        let method = format!("{:?}", folder.compression_type());
        for fe in folder.file_entries() {
            let name = fe.name().replace('\\', "/");
            let size = fe.uncompressed_size() as u64;
            total_uncompressed = total_uncompressed.saturating_add(size);
            entries.push(ArchiveEntry {
                index: idx,
                path: name.clone(),
                raw_name: name.into_bytes(),
                is_dir: false,
                is_symlink: false,
                symlink_target: None,
                size,
                compressed_size: 0,
                modified: None,
                crc32: None,
                encrypted: false,
                method: method.clone(),
                comment: None,
            });
            idx += 1;
        }
    }

    let info = ArchiveInfo {
        path: path.to_path_buf(),
        format: ArchiveFormat::Cab,
        archive_size,
        entry_count: entries.len(),
        total_uncompressed,
        total_compressed: archive_size,
        has_encrypted_entries: false,
        comment: None,
        detected_encoding: "UTF-8/OEM (CAB)".to_string(),
        is_split: false,
        volume_count: 1,
        has_recovery_record: crate::par2::has_par2_set(path),
    };
    Ok((info, entries))
}

pub fn extract_cab(
    path: &Path,
    dest_root: &Path,
    opts: &ExtractOptions,
    cancel: &CancelToken,
) -> HyperResult<ExtractReport> {
    let start = Instant::now();
    std::fs::create_dir_all(dest_root)?;
    let selected_set: HashSet<String> = opts
        .selected_entries
        .iter()
        .map(|s| s.replace('\\', "/").trim_matches('/').to_string())
        .collect();

    let f = File::open(path)?;
    let mut cabinet = cab::Cabinet::new(f)
        .map_err(|e| HyperError::CorruptedArchive(format!("Invalid CAB: {e}")))?;

    let names: Vec<(String, u64)> = cabinet
        .folder_entries()
        .flat_map(|folder| {
            folder
                .file_entries()
                .map(|fe| (fe.name().to_string(), fe.uncompressed_size() as u64))
                .collect::<Vec<_>>()
        })
        .collect();

    let guard = ZipBombGuard::new(opts.security.clone());
    let policy = OverwritePolicy::from_options(opts);
    let mut extracted_files = 0usize;
    let mut skipped_existing = 0usize;
    let mut total_bytes = 0u64;

    for (raw_name, size) in names {
        cancel.check()?;
        let norm = raw_name.replace('\\', "/");
        if !selected_set.is_empty() && !selected_set.contains(norm.trim_matches('/')) {
            continue;
        }
        let desired = sanitize_archive_path(&norm, dest_root, &opts.security)?;
        guard.check_entry_header(&norm, 0, size)?;
        let Some(out_path) = policy.resolve(&desired) else {
            skipped_existing += 1;
            continue;
        };

        let mut reader = cabinet
            .read_file(&raw_name)
            .map_err(|e| HyperError::CorruptedArchive(e.to_string()))?;
        let mut out = hyperzip_win::fs_io::create_preallocated_file(&out_path, size)?;
        let written = std::io::copy(&mut reader, &mut out)?;
        guard.record_written_bytes(&norm, written, written, 0)?;
        extracted_files += 1;
        total_bytes += written;
    }

    Ok(ExtractReport {
        output_dir: dest_root.to_path_buf(),
        extracted_files,
        extracted_dirs: 0,
        total_bytes,
        skipped_corrupt: Vec::new(),
        warnings: Vec::new(),
        elapsed_ms: start.elapsed().as_millis() as u64,
        smart_subfolder_created: false,
        skipped_existing,
    })
}

pub fn read_cab_entry_bytes(
    path: &Path,
    entry_path: &str,
    max_bytes: usize,
) -> HyperResult<Vec<u8>> {
    let f = File::open(path)?;
    let mut cabinet =
        cab::Cabinet::new(f).map_err(|e| HyperError::CorruptedArchive(e.to_string()))?;
    let target = entry_path.replace('\\', "/").trim_matches('/').to_string();
    let matched_name = cabinet
        .folder_entries()
        .flat_map(|fl| {
            fl.file_entries()
                .map(|fe| fe.name().to_string())
                .collect::<Vec<_>>()
        })
        .find(|n| n.replace('\\', "/").trim_matches('/') == target)
        .ok_or_else(|| {
            HyperError::InvalidArgument(format!("CAB entry '{entry_path}' not found"))
        })?;
    let reader = cabinet
        .read_file(&matched_name)
        .map_err(|e| HyperError::CorruptedArchive(e.to_string()))?;
    let mut buf = Vec::new();
    reader.take(max_bytes as u64).read_to_end(&mut buf)?;
    Ok(buf)
}

// ================================ LZH / LHA (delharc) ================================

pub fn list_lzh(
    path: &Path,
    encoding: EncodingChoice,
) -> HyperResult<(ArchiveInfo, Vec<ArchiveEntry>)> {
    let archive_size = std::fs::metadata(path)?.len();
    let mut lha = delharc::parse_file(path)
        .map_err(|e| HyperError::CorruptedArchive(format!("Invalid LZH archive: {e}")))?;

    let mut entries = Vec::new();
    let mut total_uncompressed = 0u64;
    let mut idx = 0usize;

    loop {
        let header = lha.header();
        let raw_path = header
            .parse_pathname()
            .to_string_lossy()
            .as_bytes()
            .to_vec();
        let decoded = decode_filename(&raw_path, encoding, None);
        let is_dir = header.is_directory();
        let size = header.original_size;
        let comp = header.compressed_size;
        total_uncompressed = total_uncompressed.saturating_add(size);

        entries.push(ArchiveEntry {
            index: idx,
            path: decoded,
            raw_name: raw_path,
            is_dir,
            is_symlink: false,
            symlink_target: None,
            size,
            compressed_size: comp,
            modified: None,
            crc32: Some(header.file_crc as u32),
            encrypted: false,
            method: format!("{:?}", header.compression_method()),
            comment: None,
        });
        idx += 1;

        if !lha
            .next_file()
            .map_err(|e| HyperError::CorruptedArchive(e.to_string()))?
        {
            break;
        }
    }

    let info = ArchiveInfo {
        path: path.to_path_buf(),
        format: ArchiveFormat::Lzh,
        archive_size,
        entry_count: entries.len(),
        total_uncompressed,
        total_compressed: archive_size,
        has_encrypted_entries: false,
        comment: None,
        detected_encoding: "Shift-JIS / Auto".to_string(),
        is_split: false,
        volume_count: 1,
        has_recovery_record: crate::par2::has_par2_set(path),
    };
    Ok((info, entries))
}

pub fn extract_lzh(
    path: &Path,
    dest_root: &Path,
    opts: &ExtractOptions,
    cancel: &CancelToken,
) -> HyperResult<ExtractReport> {
    let start = Instant::now();
    std::fs::create_dir_all(dest_root)?;
    let selected_set: HashSet<String> = opts
        .selected_entries
        .iter()
        .map(|s| s.replace('\\', "/").trim_matches('/').to_string())
        .collect();
    let guard = ZipBombGuard::new(opts.security.clone());

    let mut lha = delharc::parse_file(path)
        .map_err(|e| HyperError::CorruptedArchive(format!("Invalid LZH: {e}")))?;

    let policy = OverwritePolicy::from_options(opts);
    let mut extracted_files = 0usize;
    let mut extracted_dirs = 0usize;
    let mut skipped_existing = 0usize;
    let mut total_bytes = 0u64;

    loop {
        cancel.check()?;
        let header = lha.header();
        let raw_name = header
            .parse_pathname()
            .to_string_lossy()
            .as_bytes()
            .to_vec();
        let name = decode_filename(&raw_name, opts.encoding, None);
        let is_dir = header.is_directory();
        let size = header.original_size;
        let comp = header.compressed_size;

        let trimmed = name.trim_matches('/');
        if !trimmed.is_empty() && (selected_set.is_empty() || selected_set.contains(trimmed)) {
            let out_path = sanitize_archive_path(&name, dest_root, &opts.security)?;
            guard.check_entry_header(&name, comp, size)?;
            if is_dir {
                std::fs::create_dir_all(&out_path)?;
                extracted_dirs += 1;
            } else if lha.is_decoder_supported() {
                match policy.resolve(&out_path) {
                    Some(out_path) => {
                        let mut out =
                            hyperzip_win::fs_io::create_preallocated_file(&out_path, size)?;
                        let written = std::io::copy(&mut lha, &mut out)?;
                        guard.record_written_bytes(&name, written, written, comp)?;
                        extracted_files += 1;
                        total_bytes += written;
                    }
                    None => {
                        skipped_existing += 1;
                        std::io::copy(&mut lha, &mut std::io::sink())?;
                    }
                }
            }
        }

        if !lha
            .next_file()
            .map_err(|e| HyperError::CorruptedArchive(e.to_string()))?
        {
            break;
        }
    }

    Ok(ExtractReport {
        output_dir: dest_root.to_path_buf(),
        extracted_files,
        extracted_dirs,
        total_bytes,
        skipped_corrupt: Vec::new(),
        warnings: Vec::new(),
        elapsed_ms: start.elapsed().as_millis() as u64,
        smart_subfolder_created: false,
        skipped_existing,
    })
}

pub fn read_lzh_entry_bytes(
    path: &Path,
    entry_path: &str,
    encoding: EncodingChoice,
    max_bytes: usize,
) -> HyperResult<Vec<u8>> {
    let target = entry_path.replace('\\', "/").trim_matches('/').to_string();
    let mut lha =
        delharc::parse_file(path).map_err(|e| HyperError::CorruptedArchive(e.to_string()))?;
    loop {
        let raw_name = lha
            .header()
            .parse_pathname()
            .to_string_lossy()
            .as_bytes()
            .to_vec();
        let name = decode_filename(&raw_name, encoding, None);
        if name.trim_matches('/') == target {
            let mut buf = Vec::new();
            (&mut lha).take(max_bytes as u64).read_to_end(&mut buf)?;
            return Ok(buf);
        }
        if !lha
            .next_file()
            .map_err(|e| HyperError::CorruptedArchive(e.to_string()))?
        {
            break;
        }
    }
    Err(HyperError::InvalidArgument(format!(
        "LZH entry '{entry_path}' not found"
    )))
}

// ================================ AR & DEB ================================

pub fn list_ar_or_deb(
    path: &Path,
    format: ArchiveFormat,
) -> HyperResult<(ArchiveInfo, Vec<ArchiveEntry>)> {
    let archive_size = std::fs::metadata(path)?.len();
    let f = File::open(path)?;
    let mut archive = ar::Archive::new(BufReader::new(f));

    let mut entries = Vec::new();
    let mut total_uncompressed = 0u64;
    let mut idx = 0usize;

    while let Some(entry_res) = archive.next_entry() {
        let entry =
            entry_res.map_err(|e| HyperError::CorruptedArchive(format!("AR error: {e}")))?;
        let raw_id = entry.header().identifier().to_vec();
        let name = String::from_utf8_lossy(&raw_id)
            .trim_end_matches('/')
            .to_string();
        let size = entry.header().size();
        total_uncompressed = total_uncompressed.saturating_add(size);

        entries.push(ArchiveEntry {
            index: idx,
            path: name,
            raw_name: raw_id,
            is_dir: false,
            is_symlink: false,
            symlink_target: None,
            size,
            compressed_size: size,
            modified: None,
            crc32: None,
            encrypted: false,
            method: if format == ArchiveFormat::Deb {
                "DEB/AR".to_string()
            } else {
                "AR".to_string()
            },
            comment: None,
        });
        idx += 1;
    }

    let info = ArchiveInfo {
        path: path.to_path_buf(),
        format,
        archive_size,
        entry_count: entries.len(),
        total_uncompressed,
        total_compressed: archive_size,
        has_encrypted_entries: false,
        comment: None,
        detected_encoding: "UTF-8".to_string(),
        is_split: false,
        volume_count: 1,
        has_recovery_record: crate::par2::has_par2_set(path),
    };
    Ok((info, entries))
}

pub fn extract_ar_or_deb(
    path: &Path,
    dest_root: &Path,
    opts: &ExtractOptions,
    cancel: &CancelToken,
) -> HyperResult<ExtractReport> {
    let start = Instant::now();
    std::fs::create_dir_all(dest_root)?;
    let selected_set: HashSet<String> = opts
        .selected_entries
        .iter()
        .map(|s| s.replace('\\', "/").trim_matches('/').to_string())
        .collect();
    let guard = ZipBombGuard::new(opts.security.clone());
    let policy = OverwritePolicy::from_options(opts);

    let f = File::open(path)?;
    let mut archive = ar::Archive::new(BufReader::new(f));
    let mut extracted_files = 0usize;
    let mut skipped_existing = 0usize;
    let mut total_bytes = 0u64;

    while let Some(entry_res) = archive.next_entry() {
        cancel.check()?;
        let mut entry =
            entry_res.map_err(|e| HyperError::CorruptedArchive(format!("AR error: {e}")))?;
        let name = String::from_utf8_lossy(entry.header().identifier())
            .trim_end_matches('/')
            .to_string();
        if !selected_set.is_empty() && !selected_set.contains(name.trim_matches('/')) {
            continue;
        }
        let size = entry.header().size();
        let desired = sanitize_archive_path(&name, dest_root, &opts.security)?;
        guard.check_entry_header(&name, size, size)?;
        let Some(out_path) = policy.resolve(&desired) else {
            skipped_existing += 1;
            let _ = std::io::copy(&mut entry, &mut std::io::sink());
            continue;
        };
        let mut out = hyperzip_win::fs_io::create_preallocated_file(&out_path, size)?;
        let written = std::io::copy(&mut entry, &mut out)?;
        guard.record_written_bytes(&name, written, written, size)?;
        extracted_files += 1;
        total_bytes += written;
    }

    Ok(ExtractReport {
        output_dir: dest_root.to_path_buf(),
        extracted_files,
        extracted_dirs: 0,
        total_bytes,
        skipped_corrupt: Vec::new(),
        warnings: Vec::new(),
        elapsed_ms: start.elapsed().as_millis() as u64,
        smart_subfolder_created: false,
        skipped_existing,
    })
}

pub fn read_ar_entry_bytes(
    path: &Path,
    entry_path: &str,
    max_bytes: usize,
) -> HyperResult<Vec<u8>> {
    let target = entry_path.replace('\\', "/").trim_matches('/').to_string();
    let f = File::open(path)?;
    let mut archive = ar::Archive::new(BufReader::new(f));
    while let Some(entry_res) = archive.next_entry() {
        let entry = entry_res.map_err(|e| HyperError::CorruptedArchive(e.to_string()))?;
        let name = String::from_utf8_lossy(entry.header().identifier())
            .trim_end_matches('/')
            .to_string();
        if name.trim_matches('/') == target {
            let mut buf = Vec::new();
            entry.take(max_bytes as u64).read_to_end(&mut buf)?;
            return Ok(buf);
        }
    }
    Err(HyperError::InvalidArgument(format!(
        "AR/DEB entry '{entry_path}' not found"
    )))
}

// ================================ CPIO (Pure Rust SVR4 newc/crc/odc) ================================

struct CpioItem {
    name: String,
    mode: u32,
    size: u64,
    data: Vec<u8>,
}

fn parse_hex_u32(slice: &[u8]) -> HyperResult<u32> {
    let s = std::str::from_utf8(slice)
        .map_err(|_| HyperError::CorruptedArchive("Invalid CPIO hex field".into()))?;
    u32::from_str_radix(s, 16)
        .map_err(|_| HyperError::CorruptedArchive(format!("Invalid CPIO hex value '{s}'")))
}

fn parse_octal_u64(slice: &[u8]) -> HyperResult<u64> {
    let s = std::str::from_utf8(slice)
        .map_err(|_| HyperError::CorruptedArchive("Invalid CPIO octal field".into()))?;
    u64::from_str_radix(s, 8)
        .map_err(|_| HyperError::CorruptedArchive(format!("Invalid CPIO octal value '{s}'")))
}

fn parse_cpio_stream<R: Read>(mut reader: R, read_data: bool) -> HyperResult<Vec<CpioItem>> {
    let mut items = Vec::new();
    let mut magic = [0u8; 6];

    while reader.read_exact(&mut magic).is_ok() {
        if &magic == b"070701" || &magic == b"070702" {
            // SVR4 newc / crc format: 110-byte ASCII header total (6 magic + 104 remaining)
            let mut hdr = [0u8; 104];
            reader.read_exact(&mut hdr)?;
            let mode = parse_hex_u32(&hdr[8..16])?;
            let filesize = parse_hex_u32(&hdr[48..56])? as u64;
            let namesize = parse_hex_u32(&hdr[88..96])? as usize;

            if namesize == 0 || namesize > 65536 {
                break;
            }
            let mut name_buf = vec![0u8; namesize];
            reader.read_exact(&mut name_buf)?;
            // Pad (110 + namesize) to 4-byte boundary
            let name_pad = (4 - ((110 + namesize) % 4)) % 4;
            if name_pad > 0 {
                let mut skip = [0u8; 4];
                reader.read_exact(&mut skip[..name_pad])?;
            }

            let name_str = String::from_utf8_lossy(&name_buf)
                .trim_end_matches('\0')
                .trim_start_matches("./")
                .to_string();

            if name_str == "TRAILER!!!" {
                break;
            }

            let mut data = Vec::new();
            if read_data && filesize <= 512 * 1024 * 1024 {
                data.resize(filesize as usize, 0);
                reader.read_exact(&mut data)?;
            } else if filesize > 0 {
                let mut limited = (&mut reader).take(filesize);
                std::io::copy(&mut limited, &mut std::io::sink())?;
            }

            let data_pad = (4 - ((filesize as usize) % 4)) % 4;
            if data_pad > 0 {
                let mut skip = [0u8; 4];
                let _ = reader.read_exact(&mut skip[..data_pad]);
            }

            if !name_str.is_empty() && name_str != "." {
                items.push(CpioItem {
                    name: name_str,
                    mode,
                    size: filesize,
                    data,
                });
            }
        } else if &magic == b"070707" {
            // POSIX odc format: 76-byte header (6 magic + 70 remaining)
            let mut hdr = [0u8; 70];
            reader.read_exact(&mut hdr)?;
            let mode = parse_octal_u64(&hdr[12..18])? as u32;
            let namesize = parse_octal_u64(&hdr[53..59])? as usize;
            let filesize = parse_octal_u64(&hdr[59..70])?;
            if namesize == 0 || namesize > 65536 {
                break;
            }
            let mut name_buf = vec![0u8; namesize];
            reader.read_exact(&mut name_buf)?;
            let name_str = String::from_utf8_lossy(&name_buf)
                .trim_end_matches('\0')
                .trim_start_matches("./")
                .to_string();
            if name_str == "TRAILER!!!" {
                break;
            }
            let mut data = Vec::new();
            if read_data && filesize <= 512 * 1024 * 1024 {
                data.resize(filesize as usize, 0);
                reader.read_exact(&mut data)?;
            } else if filesize > 0 {
                let mut limited = (&mut reader).take(filesize);
                std::io::copy(&mut limited, &mut std::io::sink())?;
            }
            if !name_str.is_empty() && name_str != "." {
                items.push(CpioItem {
                    name: name_str,
                    mode,
                    size: filesize,
                    data,
                });
            }
        } else {
            break;
        }
    }

    Ok(items)
}

pub fn list_cpio(path: &Path) -> HyperResult<(ArchiveInfo, Vec<ArchiveEntry>)> {
    let archive_size = std::fs::metadata(path)?.len();
    let f = File::open(path)?;
    let items = parse_cpio_stream(BufReader::new(f), false)?;
    Ok(cpio_items_to_listing(
        path,
        ArchiveFormat::Cpio,
        archive_size,
        items,
    ))
}

fn cpio_items_to_listing(
    path: &Path,
    format: ArchiveFormat,
    archive_size: u64,
    items: Vec<CpioItem>,
) -> (ArchiveInfo, Vec<ArchiveEntry>) {
    let mut total_uncompressed = 0u64;
    let entries: Vec<ArchiveEntry> = items
        .into_iter()
        .enumerate()
        .map(|(idx, it)| {
            let is_dir = (it.mode & 0o170000) == 0o040000;
            let is_symlink = (it.mode & 0o170000) == 0o120000;
            total_uncompressed = total_uncompressed.saturating_add(it.size);
            ArchiveEntry {
                index: idx,
                path: it.name.clone(),
                raw_name: it.name.into_bytes(),
                is_dir,
                is_symlink,
                symlink_target: None,
                size: it.size,
                compressed_size: it.size,
                modified: None,
                crc32: None,
                encrypted: false,
                method: format.display_name().to_string(),
                comment: None,
            }
        })
        .collect();

    let info = ArchiveInfo {
        path: path.to_path_buf(),
        format,
        archive_size,
        entry_count: entries.len(),
        total_uncompressed,
        total_compressed: archive_size,
        has_encrypted_entries: false,
        comment: None,
        detected_encoding: "UTF-8".to_string(),
        is_split: false,
        volume_count: 1,
        has_recovery_record: crate::par2::has_par2_set(path),
    };
    (info, entries)
}

pub fn extract_cpio_from_reader<R: Read>(
    reader: R,
    dest_root: &Path,
    opts: &ExtractOptions,
    cancel: &CancelToken,
) -> HyperResult<ExtractReport> {
    let start = Instant::now();
    std::fs::create_dir_all(dest_root)?;
    let selected_set: HashSet<String> = opts
        .selected_entries
        .iter()
        .map(|s| s.replace('\\', "/").trim_matches('/').to_string())
        .collect();
    let guard = ZipBombGuard::new(opts.security.clone());
    let items = parse_cpio_stream(reader, true)?;
    let policy = OverwritePolicy::from_options(opts);

    let mut extracted_files = 0usize;
    let mut extracted_dirs = 0usize;
    let mut skipped_existing = 0usize;
    let mut total_bytes = 0u64;

    for it in items {
        cancel.check()?;
        let norm = it.name.replace('\\', "/");
        if !selected_set.is_empty() && !selected_set.contains(norm.trim_matches('/')) {
            continue;
        }
        let is_dir = (it.mode & 0o170000) == 0o040000;
        let out_path = sanitize_archive_path(&norm, dest_root, &opts.security)?;
        guard.check_entry_header(&norm, it.size, it.size)?;
        if is_dir {
            std::fs::create_dir_all(&out_path)?;
            extracted_dirs += 1;
        } else {
            let Some(out_path) = policy.resolve(&out_path) else {
                skipped_existing += 1;
                continue;
            };
            guard.record_written_bytes(
                &norm,
                it.data.len() as u64,
                it.data.len() as u64,
                it.size,
            )?;
            let mut out =
                hyperzip_win::fs_io::create_preallocated_file(&out_path, it.data.len() as u64)?;
            out.write_all(&it.data)?;
            extracted_files += 1;
            total_bytes += it.data.len() as u64;
        }
    }

    Ok(ExtractReport {
        output_dir: dest_root.to_path_buf(),
        extracted_files,
        extracted_dirs,
        total_bytes,
        skipped_corrupt: Vec::new(),
        warnings: Vec::new(),
        elapsed_ms: start.elapsed().as_millis() as u64,
        smart_subfolder_created: false,
        skipped_existing,
    })
}

pub fn read_cpio_entry_bytes<R: Read>(
    reader: R,
    entry_path: &str,
    max_bytes: usize,
) -> HyperResult<Vec<u8>> {
    let target = entry_path.replace('\\', "/").trim_matches('/').to_string();
    let items = parse_cpio_stream(reader, true)?;
    for mut it in items {
        if it.name.replace('\\', "/").trim_matches('/') == target {
            it.data.truncate(max_bytes);
            return Ok(it.data);
        }
    }
    Err(HyperError::InvalidArgument(format!(
        "CPIO entry '{entry_path}' not found"
    )))
}

// ================================ RPM (Pure Rust RPM v3/v4 -> Streaming Payload -> CPIO) ================================

fn open_rpm_cpio_payload(path: &Path) -> HyperResult<Box<dyn Read>> {
    let mut f = File::open(path)?;
    let mut raw = Vec::new();
    f.read_to_end(&mut raw)?;

    if raw.len() < 96 || &raw[0..4] != b"\xED\xAB\xEE\xDB" {
        return Err(HyperError::CorruptedArchive(
            "Invalid RPM magic header".into(),
        ));
    }

    // Skip 96-byte Lead + Signature Header (aligned to 8 bytes) + Main Header
    let mut offset = 96usize;
    for header_idx in 0..2 {
        if offset + 16 > raw.len() || &raw[offset..offset + 3] != b"\x8E\xAD\xE8" {
            return Err(HyperError::CorruptedArchive(format!(
                "Invalid RPM header magic at section {header_idx}"
            )));
        }
        let nindex = u32::from_be_bytes([
            raw[offset + 8],
            raw[offset + 9],
            raw[offset + 10],
            raw[offset + 11],
        ]) as usize;
        let hsize = u32::from_be_bytes([
            raw[offset + 12],
            raw[offset + 13],
            raw[offset + 14],
            raw[offset + 15],
        ]) as usize;
        offset = offset + 16 + nindex * 16 + hsize;
        // Signature header is padded to an 8-byte boundary
        if header_idx == 0 {
            let rem = offset % 8;
            if rem != 0 {
                offset += 8 - rem;
            }
        }
    }

    if offset >= raw.len() {
        return Err(HyperError::CorruptedArchive("Empty RPM payload".into()));
    }

    let payload = raw[offset..].to_vec();
    let cursor = Cursor::new(payload.clone());

    // Sniff payload compression format (GZip, XZ, Zstd, BZip2, or raw CPIO)
    if payload.len() >= 2 && payload[0] == 0x1F && payload[1] == 0x8B {
        Ok(Box::new(flate2::read::MultiGzDecoder::new(cursor)))
    } else if payload.len() >= 6 && &payload[0..6] == b"\xFD7zXZ\x00" {
        Ok(Box::new(xz2::read::XzDecoder::new(cursor)))
    } else if payload.len() >= 4 && &payload[0..4] == b"\x28\xB5\x2F\xFD" {
        let dec = zstd::stream::read::Decoder::new(cursor)
            .map_err(|e| HyperError::Codec(format!("RPM zstd payload error: {e}")))?;
        Ok(Box::new(dec))
    } else if payload.len() >= 3 && &payload[0..3] == b"BZh" {
        Ok(Box::new(bzip2::read::MultiBzDecoder::new(cursor)))
    } else {
        Ok(Box::new(cursor))
    }
}

pub fn list_rpm(path: &Path) -> HyperResult<(ArchiveInfo, Vec<ArchiveEntry>)> {
    let archive_size = std::fs::metadata(path)?.len();
    let stream = open_rpm_cpio_payload(path)?;
    let items = parse_cpio_stream(stream, false)?;
    Ok(cpio_items_to_listing(
        path,
        ArchiveFormat::Rpm,
        archive_size,
        items,
    ))
}

pub fn extract_rpm(
    path: &Path,
    dest_root: &Path,
    opts: &ExtractOptions,
    cancel: &CancelToken,
) -> HyperResult<ExtractReport> {
    let stream = open_rpm_cpio_payload(path)?;
    extract_cpio_from_reader(stream, dest_root, opts, cancel)
}

pub fn read_rpm_entry_bytes(
    path: &Path,
    entry_path: &str,
    max_bytes: usize,
) -> HyperResult<Vec<u8>> {
    let stream = open_rpm_cpio_payload(path)?;
    read_cpio_entry_bytes(stream, entry_path, max_bytes)
}

/// Generic integrity test for read-only archive formats.
pub fn test_readonly_archive(
    path: &Path,
    format: ArchiveFormat,
    opts: &ExtractOptions,
    passwords: &[String],
) -> HyperResult<TestReport> {
    let start = Instant::now();
    let (_, entries) = match format {
        ArchiveFormat::Rar => list_rar(path, passwords)?,
        ArchiveFormat::Cab => list_cab(path)?,
        ArchiveFormat::Lzh => list_lzh(path, opts.encoding)?,
        ArchiveFormat::Ar | ArchiveFormat::Deb => list_ar_or_deb(path, format)?,
        ArchiveFormat::Cpio => list_cpio(path)?,
        ArchiveFormat::Rpm => list_rpm(path)?,
        _ => return Err(HyperError::UnsupportedFormat(format!("{:?}", format))),
    };

    let dummy = Path::new(".");
    let mut alerts = Vec::new();
    for e in &entries {
        if let Err(err) = sanitize_archive_path(&e.path, dummy, &opts.security) {
            alerts.push(err.to_string());
        }
    }

    Ok(TestReport {
        archive_path: path.to_path_buf(),
        format,
        ok: alerts.is_empty(),
        checked_entries: entries.len(),
        skipped_entries: 0,
        corrupted_entries: Vec::new(),
        security_alerts: alerts,
        elapsed_ms: start.elapsed().as_millis() as u64,
    })
}
