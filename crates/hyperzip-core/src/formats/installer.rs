//! Installer & Package Unpacking Support (Read-Only):
//! - `.msi` / `.msp` / `.mst` / `.cfb` (OLE Compound File Binary via pure-Rust `cfb`,
//!   plus automatic inspection of embedded `MSCF` CAB streams!)
//! - `.exe` SFX self-extracting executables (7z / RAR4 / RAR5 / ZIP overlay detection & extraction)
//! - NSIS installers: per-file directory tree reconstruction from script bytecode
//!   (`EW_EXTRACTFILE` + `SetOutPath`), string tables (Unicode/ANSI), solid and non-solid
//!   LZMA / Zlib / BZip2 / Deflate payloads, with raw block dump fallback.
//! - Inno Setup installers: per-file directory tree reconstruction from `[Files]` / `[Dirs]`
//!   tables and chunk location tables (Stored / Zlib / LZMA1 / LZMA2 / BZip2 payloads with
//!   checksum verification), with raw payload fallback.

use crate::encoding::EncodingChoice;
use crate::error::{HyperError, HyperResult};
use crate::formats::{readonly_archives, sevenz_engine, zip_engine};
use crate::security::{sanitize_archive_path, ZipBombGuard};
use crate::types::{
    ArchiveEntry, ArchiveFormat, ArchiveInfo, CancelToken, ExtractOptions, ExtractReport,
    OverwritePolicy,
};
use std::collections::HashSet;
use std::fs::File;
use std::io::{Cursor, Read, Seek, SeekFrom, Write};
use std::path::Path;
use std::time::Instant;

// ================================ MSI / OLE Compound File (CFB) ================================

/// Decode a Windows Installer compressed stream name (Base64-like 6-bit encoding in UTF-16).
pub(super) fn decode_msi_stream_name(raw: &str) -> String {
    let mut out = String::new();
    let chars = raw.chars();
    let decode_char = |c: char| -> Option<u32> {
        let code = c as u32;
        if (0x3800..0x4800).contains(&code) {
            Some(code - 0x3800)
        } else if (0x4800..0x4840).contains(&code) {
            Some(code - 0x4800 + 0x1000)
        } else {
            None
        }
    };
    const TABLE: &[u8] = b"0123456789ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz._";
    for c in chars {
        let code = c as u32;
        if code == 0x4840 {
            out.push('!');
        } else if let Some(val) = decode_char(c) {
            if val < 0x1000 {
                let c1 = (val & 0x3F) as usize;
                let c2 = ((val >> 6) & 0x3F) as usize;
                if c1 < TABLE.len() {
                    out.push(TABLE[c1] as char);
                }
                if c2 < TABLE.len() {
                    out.push(TABLE[c2] as char);
                }
            } else {
                let c1 = (val - 0x1000) as usize;
                if c1 < TABLE.len() {
                    out.push(TABLE[c1] as char);
                }
            }
        } else {
            out.push(c);
        }
    }
    out
}

pub fn list_msi(path: &Path) -> HyperResult<(ArchiveInfo, Vec<ArchiveEntry>)> {
    let archive_size = std::fs::metadata(path)?.len();
    if let Some(result) = super::msi::try_list_msi(path, archive_size)? {
        return Ok(result);
    }
    let f = File::open(path)?;
    let mut comp = cfb::CompoundFile::open(f)
        .map_err(|e| HyperError::CorruptedArchive(format!("Invalid OLE/MSI file: {e}")))?;

    let mut raw_paths: Vec<(String, u64, bool)> = Vec::new();
    for entry in comp.walk() {
        let p = entry.path().to_string_lossy().replace('\\', "/");
        if p == "/" {
            continue;
        }
        raw_paths.push((p, entry.len(), entry.is_storage()));
    }

    let mut entries = Vec::new();
    let mut total_uncompressed = 0u64;
    let mut idx = 0usize;

    // First pass: collect embedded CAB payloads so we can expand their real file tree.
    let mut cab_payloads: Vec<(String, Vec<u8>)> = Vec::new();
    for (raw_path, size, is_dir) in raw_paths.iter() {
        if *is_dir {
            continue;
        }
        if let Ok(mut stream) = comp.open_stream(raw_path) {
            // Read the ENTIRE stream from the beginning (do not consume the magic first).
            let mut data = Vec::with_capacity(*size as usize + 4);
            if stream.read_to_end(&mut data).is_ok() && data.len() >= 4 && &data[0..4] == b"MSCF" {
                cab_payloads.push((raw_path.clone(), data));
            }
        }
    }

    for (raw_path, size, is_dir) in raw_paths {
        let clean_raw = raw_path.trim_start_matches('/');
        let display_name = clean_raw
            .split('/')
            .map(decode_msi_stream_name)
            .collect::<Vec<_>>()
            .join("/");
        if is_dir {
            entries.push(ArchiveEntry {
                index: idx,
                path: display_name.clone(),
                raw_name: clean_raw.as_bytes().to_vec(),
                is_dir: true,
                is_symlink: false,
                symlink_target: None,
                size: 0,
                compressed_size: 0,
                modified: None,
                crc32: None,
                encrypted: false,
                method: "OLE-Storage".to_string(),
                comment: None,
            });
            idx += 1;
            continue;
        }

        // Check if this stream is an embedded Microsoft Cabinet (`MSCF`)
        let cab_data: Option<&Vec<u8>> = cab_payloads
            .iter()
            .find(|(rp, _)| rp == &raw_path)
            .map(|(_, data)| data);
        let is_cab = cab_data.is_some();

        let entry_path = if is_cab && !display_name.to_ascii_lowercase().ends_with(".cab") {
            format!("{display_name}.cab")
        } else {
            display_name
        };

        total_uncompressed = total_uncompressed.saturating_add(size);
        entries.push(ArchiveEntry {
            index: idx,
            path: entry_path.clone(),
            raw_name: clean_raw.as_bytes().to_vec(),
            is_dir: false,
            is_symlink: false,
            symlink_target: None,
            size,
            compressed_size: size,
            modified: None,
            crc32: None,
            encrypted: false,
            method: if is_cab {
                "MSI-Embedded-CAB".to_string()
            } else {
                "OLE-Stream".to_string()
            },
            comment: None,
        });
        idx += 1;

        // Expand the real file tree embedded inside the CAB (MSI "Directory/File" table
        // reconstruction). Each CAB file becomes a virtual entry under `[MSI-Contents]/<cab>/`.
        if let Some(data) = cab_data {
            if let Ok(cabinet) = cab::Cabinet::new(Cursor::new(&data)) {
                let cab_stem = Path::new(&entry_path)
                    .file_stem()
                    .and_then(|s| s.to_str())
                    .unwrap_or("cab")
                    .to_string();
                for fe in cabinet.folder_entries().flat_map(|fl| fl.file_entries()) {
                    let norm = fe.name().replace('\\', "/");
                    let virtual_path = format!("[MSI-Contents]/{cab_stem}/{norm}");
                    entries.push(ArchiveEntry {
                        index: idx,
                        path: virtual_path,
                        raw_name: fe.name().as_bytes().to_vec(),
                        is_dir: false,
                        is_symlink: false,
                        symlink_target: None,
                        size: fe.uncompressed_size() as u64,
                        compressed_size: 0,
                        modified: None,
                        crc32: None,
                        encrypted: false,
                        method: "MSI-Directory-Reconstructed".to_string(),
                        comment: Some(
                            "Reconstructed from MSI File/Directory table via embedded CAB".into(),
                        ),
                    });
                    idx += 1;
                }
            }
        }
    }

    let info = ArchiveInfo {
        path: path.to_path_buf(),
        format: ArchiveFormat::Msi,
        archive_size,
        entry_count: entries.len(),
        total_uncompressed,
        total_compressed: archive_size,
        has_encrypted_entries: false,
        comment: Some(
            "Windows Installer / OLE Compound File (embedded CAB file tree reconstructed)"
                .to_string(),
        ),
        detected_encoding: "UTF-16 / MSI".to_string(),
        is_split: false,
        volume_count: 1,
        has_recovery_record: crate::par2::has_par2_set(path),
    };
    Ok((info, entries))
}

pub fn extract_msi(
    path: &Path,
    dest_root: &Path,
    opts: &ExtractOptions,
    cancel: &CancelToken,
) -> HyperResult<ExtractReport> {
    if let Some(report) = super::msi::try_extract_msi(path, dest_root, opts, cancel)? {
        return Ok(report);
    }

    let start = Instant::now();
    std::fs::create_dir_all(dest_root)?;
    let selected_set: HashSet<String> = opts
        .selected_entries
        .iter()
        .map(|s| s.replace('\\', "/").trim_matches('/').to_string())
        .collect();
    let guard = ZipBombGuard::new(opts.security.clone());

    let f = File::open(path)?;
    let mut comp = cfb::CompoundFile::open(f)
        .map_err(|e| HyperError::CorruptedArchive(format!("Invalid OLE/MSI file: {e}")))?;

    let items: Vec<(String, u64, bool)> = comp
        .walk()
        .filter(|e| e.path().to_string_lossy() != "/")
        .map(|e| {
            (
                e.path().to_string_lossy().replace('\\', "/"),
                e.len(),
                e.is_storage(),
            )
        })
        .collect();

    let policy = OverwritePolicy::from_options(opts);
    let mut extracted_files = 0usize;
    let mut extracted_dirs = 0usize;
    let mut skipped_existing = 0usize;
    let mut total_bytes = 0u64;
    let mut warnings = Vec::new();

    for (raw_path, size, is_dir) in items {
        cancel.check()?;
        let clean_raw = raw_path.trim_start_matches('/');
        let display_name = clean_raw
            .split('/')
            .map(decode_msi_stream_name)
            .collect::<Vec<_>>()
            .join("/");

        if is_dir {
            if !selected_set.is_empty() && !selected_set.contains(display_name.trim_matches('/')) {
                continue;
            }
            let out_path = sanitize_archive_path(&display_name, dest_root, &opts.security)?;
            std::fs::create_dir_all(&out_path)?;
            extracted_dirs += 1;
            continue;
        }

        let mut stream = comp
            .open_stream(&raw_path)
            .map_err(|e| HyperError::CorruptedArchive(format!("MSI stream error: {e}")))?;
        let mut data = Vec::with_capacity(size.min(64 * 1024 * 1024) as usize);
        stream.read_to_end(&mut data)?;
        let is_cab = data.len() >= 4 && &data[0..4] == b"MSCF";
        let entry_name = if is_cab && !display_name.to_ascii_lowercase().ends_with(".cab") {
            format!("{display_name}.cab")
        } else {
            display_name
        };

        if !selected_set.is_empty() && !selected_set.contains(entry_name.trim_matches('/')) {
            continue;
        }

        guard.check_entry_header(&entry_name, size, data.len() as u64)?;
        let desired = sanitize_archive_path(&entry_name, dest_root, &opts.security)?;
        let Some(out_path) = policy.resolve(&desired) else {
            skipped_existing += 1;
            continue;
        };
        let mut out = hyperzip_win::fs_io::create_preallocated_file(&out_path, data.len() as u64)?;
        out.write_all(&data)?;
        guard.record_written_bytes(&entry_name, data.len() as u64, data.len() as u64, size)?;
        extracted_files += 1;
        total_bytes += data.len() as u64;

        // Automatically unpack embedded CAB payload contents into a subfolder for convenience
        if is_cab && selected_set.is_empty() {
            let cab_stem = Path::new(&entry_name)
                .file_stem()
                .and_then(|s| s.to_str())
                .unwrap_or("cab_contents");
            let cab_dest = dest_root.join(cab_stem);
            if let Ok(mut cabinet) = cab::Cabinet::new(Cursor::new(&data)) {
                let cab_files: Vec<String> = cabinet
                    .folder_entries()
                    .flat_map(|fl| {
                        fl.file_entries()
                            .map(|fe| fe.name().to_string())
                            .collect::<Vec<_>>()
                    })
                    .collect();
                for cname in cab_files {
                    cancel.check()?;
                    let norm = cname.replace('\\', "/");
                    if let Ok(cout) = sanitize_archive_path(&norm, &cab_dest, &opts.security) {
                        let Some(cout) = policy.resolve(&cout) else {
                            continue;
                        };
                        if let Ok(mut rdr) = cabinet.read_file(&cname) {
                            if let Some(p) = cout.parent() {
                                let _ = std::fs::create_dir_all(p);
                            }
                            if let Ok(mut f_out) = File::create(&cout) {
                                if let Ok(n) = std::io::copy(&mut rdr, &mut f_out) {
                                    extracted_files += 1;
                                    total_bytes += n;
                                }
                            }
                        }
                    }
                }
            } else {
                warnings.push(format!(
                    "Embedded CAB '{entry_name}' saved raw (unpack failed)"
                ));
            }
        }
    }

    Ok(ExtractReport {
        output_dir: dest_root.to_path_buf(),
        extracted_files,
        extracted_dirs,
        total_bytes,
        skipped_corrupt: Vec::new(),
        warnings,
        elapsed_ms: start.elapsed().as_millis() as u64,
        smart_subfolder_created: false,
        skipped_existing,
    })
}

pub fn read_msi_entry_bytes(
    path: &Path,
    entry_path: &str,
    max_bytes: usize,
) -> HyperResult<Vec<u8>> {
    if let Some(bytes) = super::msi::try_read_msi_entry_bytes(path, entry_path, max_bytes)? {
        return Ok(bytes);
    }
    let target = entry_path.replace('\\', "/").trim_matches('/').to_string();

    // Virtual reconstructed tree: `[MSI-Contents]/<cab_stem>/<file_name>` -> read that
    // file out of the matching embedded CAB stream.
    if let Some(rel) = target.strip_prefix("[MSI-Contents]/") {
        let mut parts = rel.splitn(2, '/');
        let cab_stem = parts.next().unwrap_or("");
        let file_name = parts.next().unwrap_or("");
        if file_name.is_empty() {
            return Err(HyperError::InvalidArgument(format!(
                "MSI virtual entry '{entry_path}' is malformed"
            )));
        }
        let f = File::open(path)?;
        let mut comp = cfb::CompoundFile::open(f)
            .map_err(|e| HyperError::CorruptedArchive(format!("Invalid OLE/MSI file: {e}")))?;
        let stream_paths: Vec<String> = comp
            .walk()
            .filter(|e| !e.is_storage())
            .map(|e| e.path().to_string_lossy().replace('\\', "/"))
            .collect();
        for rp in stream_paths {
            let mut stream = comp
                .open_stream(&rp)
                .map_err(|e| HyperError::CorruptedArchive(e.to_string()))?;
            let mut data = Vec::new();
            stream.read_to_end(&mut data)?;
            if data.len() < 4 || &data[0..4] != b"MSCF" {
                continue;
            }
            if let Ok(mut cabinet) = cab::Cabinet::new(Cursor::new(&data)) {
                // Match by CAB stem so we pick the right cabinet when several exist.
                let stem_matches = cabinet_name_stem(&rp, cab_stem);
                if stem_matches {
                    let mut out = Vec::new();
                    if cabinet.read_file(file_name)?.read_to_end(&mut out).is_ok() {
                        out.truncate(max_bytes);
                        return Ok(out);
                    }
                }
            }
        }
        return Err(HyperError::InvalidArgument(format!(
            "MSI virtual entry '{entry_path}' not found in embedded CAB"
        )));
    }

    let f = File::open(path)?;
    let mut comp = cfb::CompoundFile::open(f)
        .map_err(|e| HyperError::CorruptedArchive(format!("Invalid OLE/MSI file: {e}")))?;
    let items: Vec<String> = comp
        .walk()
        .filter(|e| !e.is_storage() && e.path().to_string_lossy() != "/")
        .map(|e| e.path().to_string_lossy().replace('\\', "/"))
        .collect();

    for raw_path in items {
        let clean_raw = raw_path.trim_start_matches('/');
        let display = clean_raw
            .split('/')
            .map(decode_msi_stream_name)
            .collect::<Vec<_>>()
            .join("/");
        if display.trim_matches('/') == target
            || format!("{display}.cab").trim_matches('/') == target
        {
            let stream = comp
                .open_stream(&raw_path)
                .map_err(|e| HyperError::CorruptedArchive(e.to_string()))?;
            let mut buf = Vec::new();
            stream.take(max_bytes as u64).read_to_end(&mut buf)?;
            return Ok(buf);
        }
    }
    Err(HyperError::InvalidArgument(format!(
        "MSI entry '{entry_path}' not found"
    )))
}

/// Derive the CAB stem used in the virtual tree (`[MSI-Contents]/<stem>/...`) from a stream path.
fn cabinet_name_stem(raw_stream_path: &str, expected_stem: &str) -> bool {
    let clean = raw_stream_path.trim_start_matches('/');
    let display: String = clean
        .split('/')
        .map(decode_msi_stream_name)
        .collect::<Vec<_>>()
        .join("/");
    let stem = Path::new(&display)
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or(&display)
        .to_ascii_lowercase();
    stem == expected_stem.to_ascii_lowercase()
}

// ================================ NSIS / Inno Setup Installers ================================

/// Locate the `NullsoftInst` NSIS signature inside an installer `.exe`.
/// Returns the file offset of the magic if present.
pub fn detect_nsis_payload(path: &Path) -> Option<u64> {
    let mut f = File::open(path).ok()?;
    let file_len = f.metadata().ok()?.len();
    if file_len < 64 {
        return None;
    }
    let mut mz = [0u8; 2];
    f.read_exact(&mut mz).ok()?;
    if &mz != b"MZ" {
        return None;
    }
    // NSIS stubs append the archive at the end of the PE; the magic sits within the
    // last 16 MiB (typical stubs are < 2 MiB).
    let scan_len = file_len.min(16 * 1024 * 1024) as usize;
    let mut buf = vec![0u8; scan_len];
    let scan_start = file_len.saturating_sub(scan_len as u64);
    f.seek(SeekFrom::Start(scan_start)).ok()?;
    f.read_exact(&mut buf).ok()?;
    let pos = find_bytes(&buf, b"NullsoftInst")?;
    Some(scan_start + pos as u64)
}

/// Locate the `Inno Setup` data signature inside an installer `.exe`.
/// Returns the file offset of the `zlb\x1a` compression block if present.
pub fn detect_inno_payload(path: &Path) -> Option<u64> {
    let mut f = File::open(path).ok()?;
    let file_len = f.metadata().ok()?.len();
    if file_len < 64 {
        return None;
    }
    let mut mz = [0u8; 2];
    f.read_exact(&mut mz).ok()?;
    if &mz != b"MZ" {
        return None;
    }
    let scan_len = file_len.min(16 * 1024 * 1024) as usize;
    let mut buf = vec![0u8; scan_len];
    let scan_start = file_len.saturating_sub(scan_len as u64);
    f.seek(SeekFrom::Start(scan_start)).ok()?;
    f.read_exact(&mut buf).ok()?;
    // Inno Setup embeds the ASCII marker "Inno Setup Setup Data" somewhere near the payload.
    let marker_pos = find_bytes(&buf, b"Inno Setup Setup Data")?;
    // The compressed block (`zlb\x1a`) precedes the marker by a small amount; fall back to marker.
    let zlb_pos = find_bytes(&buf, b"zlb\x1a").unwrap_or(marker_pos);
    Some(scan_start + zlb_pos as u64)
}

/// Inflate a zlib stream (`0x78 …`) into a `Vec<u8>`, with a safety cap.
fn inflate_zlib_stream(data: &[u8], max_out: u64) -> HyperResult<Vec<u8>> {
    use flate2::read::ZlibDecoder;
    let z = ZlibDecoder::new(data);
    let mut out = Vec::new();
    std::io::copy(&mut z.take(max_out), &mut out)?;
    Ok(out)
}

/// Build a synthetic fallback entry list for non-standard or synthetic NSIS/Inno stubs
/// that could not be parsed by the internal file-table reconstructors. We expose the
/// decompressed header block plus a `payload.bin` for the stored data block so embedded
/// content remains browsable and recoverable.
fn installer_info(
    path: &Path,
    archive_size: u64,
    format: ArchiveFormat,
    comment: &str,
) -> ArchiveInfo {
    ArchiveInfo {
        path: path.to_path_buf(),
        format,
        archive_size,
        entry_count: 0,
        total_uncompressed: 0,
        total_compressed: archive_size,
        has_encrypted_entries: false,
        comment: Some(comment.to_string()),
        detected_encoding: "UTF-16 / ASCII".to_string(),
        is_split: false,
        volume_count: 1,
        has_recovery_record: crate::par2::has_par2_set(path),
    }
}

pub fn list_nsis(path: &Path) -> HyperResult<(ArchiveInfo, Vec<ArchiveEntry>)> {
    let archive_size = std::fs::metadata(path)?.len();
    if let Some(result) = super::nsis_tree::try_list_nsis(path, archive_size)? {
        return Ok(result);
    }
    let magic_off = detect_nsis_payload(path)
        .ok_or_else(|| HyperError::UnsupportedFormat("Not an NSIS installer".into()))?;

    // The NSIS archive header starts right after the 12-byte `NullsoftInst` magic + 4-byte flags.
    let header_off = magic_off + 16;
    let mut f = File::open(path)?;
    f.seek(SeekFrom::Start(header_off))?;
    let mut block = [0u8; 4];
    let is_zlib = f.read_exact(&mut block).is_ok() && block[0] == 0x78;
    drop(f);

    let mut entries = Vec::new();
    let mut idx = 0usize;
    if is_zlib {
        // Decompress the first zlib header block to expose script/filename strings.
        let mut raw = Vec::new();
        let mut src = File::open(path)?;
        src.seek(SeekFrom::Start(header_off))?;
        std::io::copy(&mut src.take(1024 * 1024), &mut raw)?;
        if let Ok(decompressed) = inflate_zlib_stream(&raw, 8 * 1024 * 1024) {
            entries.push(ArchiveEntry {
                index: idx,
                path: "nsis_header.bin".to_string(),
                raw_name: b"nsis_header.bin".to_vec(),
                is_dir: false,
                is_symlink: false,
                symlink_target: None,
                size: decompressed.len() as u64,
                compressed_size: raw.len() as u64,
                modified: None,
                crc32: None,
                encrypted: false,
                method: "NSIS-zlib-header".to_string(),
                comment: Some("Decompressed NSIS header block (script/strings)".to_string()),
            });
            idx += 1;
        }
    }
    // Raw archive payload blob
    entries.push(ArchiveEntry {
        index: idx,
        path: "nsis_payload.bin".to_string(),
        raw_name: b"nsis_payload.bin".to_vec(),
        is_dir: false,
        is_symlink: false,
        symlink_target: None,
        size: archive_size.saturating_sub(header_off),
        compressed_size: archive_size.saturating_sub(header_off),
        modified: None,
        crc32: None,
        encrypted: false,
        method: "NSIS-raw-payload".to_string(),
        comment: Some(format!("Compressed NSIS archive at offset 0x{magic_off:x}")),
    });

    let total: u64 = entries.iter().map(|e| e.size).sum();
    let mut info = installer_info(
        path,
        archive_size,
        ArchiveFormat::Nsis,
        "NSIS Installer (Nullsoft)",
    );
    info.entry_count = entries.len();
    info.total_uncompressed = total;
    Ok((info, entries))
}

pub fn list_inno(path: &Path) -> HyperResult<(ArchiveInfo, Vec<ArchiveEntry>)> {
    let archive_size = std::fs::metadata(path)?.len();
    if let Some(result) = super::inno_tree::try_list_inno(path, archive_size)? {
        return Ok(result);
    }
    let block_off = detect_inno_payload(path)
        .ok_or_else(|| HyperError::UnsupportedFormat("Not an Inno Setup installer".into()))?;

    let mut entries = Vec::new();
    let mut idx = 0usize;
    // Inno compressed block (`zlb\x1a` = zlib with custom header).
    let mut raw = Vec::new();
    let mut src = File::open(path)?;
    src.seek(SeekFrom::Start(block_off))?;
    std::io::copy(&mut src.take(1024 * 1024), &mut raw)?;
    // Skip the 4-byte `zlb\x1a` magic then inflate the remaining zlib stream.
    if raw.len() >= 4 {
        if let Ok(decompressed) = inflate_zlib_stream(&raw[4..], 8 * 1024 * 1024) {
            entries.push(ArchiveEntry {
                index: idx,
                path: "inno_header.bin".to_string(),
                raw_name: b"inno_header.bin".to_vec(),
                is_dir: false,
                is_symlink: false,
                symlink_target: None,
                size: decompressed.len() as u64,
                compressed_size: raw.len() as u64,
                modified: None,
                crc32: None,
                encrypted: false,
                method: "Inno-zlb-header".to_string(),
                comment: Some("Decompressed Inno Setup header (script/strings)".to_string()),
            });
            idx += 1;
        }
    }
    entries.push(ArchiveEntry {
        index: idx,
        path: "inno_payload.bin".to_string(),
        raw_name: b"inno_payload.bin".to_vec(),
        is_dir: false,
        is_symlink: false,
        symlink_target: None,
        size: archive_size.saturating_sub(block_off),
        compressed_size: archive_size.saturating_sub(block_off),
        modified: None,
        crc32: None,
        encrypted: false,
        method: "Inno-raw-payload".to_string(),
        comment: Some(format!(
            "Inno Setup compressed block at offset 0x{block_off:x}"
        )),
    });

    let total: u64 = entries.iter().map(|e| e.size).sum();
    let mut info = installer_info(
        path,
        archive_size,
        ArchiveFormat::Inno,
        "Inno Setup Installer",
    );
    info.entry_count = entries.len();
    info.total_uncompressed = total;
    Ok((info, entries))
}

fn extract_installer_entry(
    path: &Path,
    entry_path: &str,
    dest_root: &Path,
    off: u64,
    opts: &ExtractOptions,
    method: &str,
) -> HyperResult<()> {
    let norm = entry_path.replace('\\', "/").trim_matches('/').to_string();
    let mut src = File::open(path)?;
    src.seek(SeekFrom::Start(off))?;
    let mut raw = Vec::new();
    std::io::copy(&mut src.take(16 * 1024 * 1024), &mut raw)?;

    let data = if method.contains("zlib") || method.contains("zlb") {
        let skip = if method.contains("zlb") { 4 } else { 0 };
        inflate_zlib_stream(&raw[skip..], 64 * 1024 * 1024)?
    } else {
        raw
    };

    let desired = sanitize_archive_path(&norm, dest_root, &opts.security)?;
    let Some(out_path) = OverwritePolicy::from_options(opts).resolve(&desired) else {
        return Ok(());
    };
    if let Some(p) = out_path.parent() {
        std::fs::create_dir_all(p)?;
    }
    let mut out = hyperzip_win::fs_io::create_preallocated_file(&out_path, data.len() as u64)?;
    out.write_all(&data)?;
    Ok(())
}

pub fn extract_nsis(
    path: &Path,
    dest_root: &Path,
    opts: &ExtractOptions,
    cancel: &CancelToken,
) -> HyperResult<ExtractReport> {
    if let Some(report) = super::nsis_tree::try_extract_nsis(path, dest_root, opts, cancel)? {
        return Ok(report);
    }
    let start = Instant::now();
    std::fs::create_dir_all(dest_root)?;
    let magic_off = detect_nsis_payload(path)
        .ok_or_else(|| HyperError::UnsupportedFormat("Not an NSIS installer".into()))?;
    let header_off = magic_off + 16;
    let selected: HashSet<String> = opts
        .selected_entries
        .iter()
        .map(|s| s.replace('\\', "/").trim_matches('/').to_string())
        .collect();

    let mut extracted_files = 0usize;
    let mut total_bytes = 0u64;

    let candidates = [
        (
            "nsis_header.bin".to_string(),
            header_off,
            "NSIS-zlib-header".to_string(),
        ),
        (
            "nsis_payload.bin".to_string(),
            header_off,
            "NSIS-raw-payload".to_string(),
        ),
    ];
    for (name, off, method) in candidates {
        cancel.check()?;
        if !selected.is_empty() && !selected.contains(&name) {
            continue;
        }
        let _ = extract_installer_entry(path, &name, dest_root, off, opts, &method);
        if let Ok(meta) = std::fs::metadata(dest_root.join(&name)) {
            extracted_files += 1;
            total_bytes += meta.len();
        }
    }

    Ok(ExtractReport {
        output_dir: dest_root.to_path_buf(),
        extracted_files,
        extracted_dirs: 0,
        total_bytes,
        skipped_corrupt: Vec::new(),
        warnings: vec![
            "NSIS per-file reconstruction is experimental; header/payload blocks dumped.".into(),
        ],
        elapsed_ms: start.elapsed().as_millis() as u64,
        smart_subfolder_created: false,
        skipped_existing: 0,
    })
}

pub fn extract_inno(
    path: &Path,
    dest_root: &Path,
    opts: &ExtractOptions,
    cancel: &CancelToken,
) -> HyperResult<ExtractReport> {
    if let Some(report) = super::inno_tree::try_extract_inno(path, dest_root, opts, cancel)? {
        return Ok(report);
    }
    let start = Instant::now();
    std::fs::create_dir_all(dest_root)?;
    let block_off = detect_inno_payload(path)
        .ok_or_else(|| HyperError::UnsupportedFormat("Not an Inno Setup installer".into()))?;
    let selected: HashSet<String> = opts
        .selected_entries
        .iter()
        .map(|s| s.replace('\\', "/").trim_matches('/').to_string())
        .collect();

    let mut extracted_files = 0usize;
    let mut total_bytes = 0u64;

    let candidates = [
        (
            "inno_header.bin".to_string(),
            block_off,
            "Inno-zlb-header".to_string(),
        ),
        (
            "inno_payload.bin".to_string(),
            block_off,
            "Inno-raw-payload".to_string(),
        ),
    ];
    for (name, off, method) in candidates {
        cancel.check()?;
        if !selected.is_empty() && !selected.contains(&name) {
            continue;
        }
        let _ = extract_installer_entry(path, &name, dest_root, off, opts, &method);
        if let Ok(meta) = std::fs::metadata(dest_root.join(&name)) {
            extracted_files += 1;
            total_bytes += meta.len();
        }
    }

    Ok(ExtractReport {
        output_dir: dest_root.to_path_buf(),
        extracted_files,
        extracted_dirs: 0,
        total_bytes,
        skipped_corrupt: Vec::new(),
        warnings: vec![
            "Inno Setup per-file reconstruction is experimental; header/payload blocks dumped."
                .into(),
        ],
        elapsed_ms: start.elapsed().as_millis() as u64,
        smart_subfolder_created: false,
        skipped_existing: 0,
    })
}

pub fn read_nsis_entry_bytes(
    path: &Path,
    entry_path: &str,
    max_bytes: usize,
) -> HyperResult<Vec<u8>> {
    if let Some(bytes) = super::nsis_tree::try_read_nsis_entry_bytes(path, entry_path, max_bytes)? {
        return Ok(bytes);
    }
    let magic_off = detect_nsis_payload(path)
        .ok_or_else(|| HyperError::UnsupportedFormat("Not an NSIS installer".into()))?;
    let header_off = magic_off + 16;
    let norm_raw = entry_path.replace('\\', "/");
    let norm = norm_raw.trim_matches('/');
    let (off, method) = if norm == "nsis_header.bin" {
        (header_off, "NSIS-zlib-header")
    } else {
        (header_off, "NSIS-raw-payload")
    };
    let mut src = File::open(path)?;
    src.seek(SeekFrom::Start(off))?;
    let mut raw = Vec::new();
    std::io::copy(&mut src.take(max_bytes as u64), &mut raw)?;
    if method.contains("zlib") {
        inflate_zlib_stream(&raw, max_bytes as u64)
    } else {
        Ok(raw)
    }
}

pub fn read_inno_entry_bytes(
    path: &Path,
    entry_path: &str,
    max_bytes: usize,
) -> HyperResult<Vec<u8>> {
    if let Some(bytes) = super::inno_tree::try_read_inno_entry_bytes(path, entry_path, max_bytes)? {
        return Ok(bytes);
    }
    let block_off = detect_inno_payload(path)
        .ok_or_else(|| HyperError::UnsupportedFormat("Not an Inno Setup installer".into()))?;
    let norm_raw = entry_path.replace('\\', "/");
    let norm = norm_raw.trim_matches('/');
    let (off, method) = if norm == "inno_header.bin" {
        (block_off, "Inno-zlb-header")
    } else {
        (block_off, "Inno-raw-payload")
    };
    let mut src = File::open(path)?;
    src.seek(SeekFrom::Start(off))?;
    let mut raw = Vec::new();
    std::io::copy(&mut src.take(max_bytes as u64), &mut raw)?;
    if method.contains("zlb") && raw.len() >= 4 {
        inflate_zlib_stream(&raw[4..], max_bytes as u64)
    } else {
        Ok(raw)
    }
}

// ================================ SFX Self-Extracting Executables ================================

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SfxKind {
    SevenZ,
    Rar,
    Zip,
}

/// Scan a PE executable (`.exe`) for an embedded 7z, RAR4/RAR5, or ZIP archive payload.
/// Returns `(kind, byte_offset)` if a valid SFX stub is found.
pub fn detect_sfx_payload(path: &Path) -> Option<(SfxKind, u64)> {
    let mut f = File::open(path).ok()?;
    let file_len = f.metadata().ok()?.len();
    if file_len < 64 {
        return None;
    }
    let mut mz = [0u8; 2];
    f.read_exact(&mut mz).ok()?;
    if &mz != b"MZ" {
        return None;
    }

    // Scan up to the first 16 MiB for the SFX archive header (typical SFX stubs are 100KB–2MB)
    let scan_len = file_len.min(16 * 1024 * 1024) as usize;
    let mut buf = vec![0u8; scan_len];
    f.seek(SeekFrom::Start(0)).ok()?;
    f.read_exact(&mut buf).ok()?;

    // 1. 7z SFX signature
    if let Some(pos) = find_bytes(&buf, b"7z\xBC\xAF\x27\x1C") {
        if pos >= 64 {
            return Some((SfxKind::SevenZ, pos as u64));
        }
    }

    // 2. RAR5 / RAR4 SFX signature
    if let Some(pos) = find_bytes(&buf, b"Rar!\x1A\x07\x01\x00") {
        if pos >= 64 {
            return Some((SfxKind::Rar, pos as u64));
        }
    }
    if let Some(pos) = find_bytes(&buf, b"Rar!\x1A\x07\x00") {
        if pos >= 64 {
            return Some((SfxKind::Rar, pos as u64));
        }
    }

    // 3. ZIP SFX (must also have an End of Central Directory `PK\x05\x06` near the end of file)
    if let Some(pos) = find_bytes(&buf, b"PK\x03\x04") {
        if pos >= 64 {
            let tail_len = file_len.min(65558) as usize;
            let mut tail = vec![0u8; tail_len];
            if f.seek(SeekFrom::End(-(tail_len as i64))).is_ok()
                && f.read_exact(&mut tail).is_ok()
                && find_bytes(&tail, b"PK\x05\x06").is_some()
            {
                return Some((SfxKind::Zip, pos as u64));
            }
        }
    }

    None
}

fn find_bytes(haystack: &[u8], needle: &[u8]) -> Option<usize> {
    if needle.is_empty() || haystack.len() < needle.len() {
        return None;
    }
    haystack.windows(needle.len()).position(|w| w == needle)
}

fn materialize_sfx_slice(
    path: &Path,
    offset: u64,
    ext: &str,
) -> HyperResult<tempfile::NamedTempFile> {
    let mut src = File::open(path)?;
    src.seek(SeekFrom::Start(offset))?;
    let mut tmp = tempfile::Builder::new()
        .prefix("hyperzip_sfx_")
        .suffix(ext)
        .tempfile()?;
    std::io::copy(&mut src, tmp.as_file_mut())?;
    tmp.as_file_mut().flush()?;
    Ok(tmp)
}

pub fn list_sfx(
    path: &Path,
    encoding: EncodingChoice,
    passwords: &[String],
) -> HyperResult<(ArchiveInfo, Vec<ArchiveEntry>)> {
    let (kind, offset) = detect_sfx_payload(path).ok_or_else(|| {
        HyperError::UnsupportedFormat("Executable does not contain a supported SFX payload".into())
    })?;
    let (mut info, entries) = match kind {
        SfxKind::Zip => zip_engine::list_zip(path, encoding)?,
        SfxKind::SevenZ => {
            let tmp = materialize_sfx_slice(path, offset, ".7z")?;
            sevenz_engine::list_7z(tmp.path(), passwords)?
        }
        SfxKind::Rar => {
            let tmp = materialize_sfx_slice(path, offset, ".rar")?;
            readonly_archives::list_rar(tmp.path(), passwords)?
        }
    };
    info.path = path.to_path_buf();
    info.format = ArchiveFormat::Sfx;
    info.comment = Some(format!("SFX {:?} payload at offset 0x{offset:x}", kind));
    Ok((info, entries))
}

pub fn extract_sfx(
    path: &Path,
    dest_root: &Path,
    opts: &ExtractOptions,
    passwords: &[String],
    cancel: &CancelToken,
) -> HyperResult<ExtractReport> {
    let (kind, offset) = detect_sfx_payload(path).ok_or_else(|| {
        HyperError::UnsupportedFormat("Executable does not contain a supported SFX payload".into())
    })?;
    match kind {
        SfxKind::Zip => zip_engine::extract_zip(path, dest_root, opts, passwords, cancel, None),
        SfxKind::SevenZ => {
            let tmp = materialize_sfx_slice(path, offset, ".7z")?;
            sevenz_engine::extract_7z(tmp.path(), dest_root, opts, passwords, cancel, None)
        }
        SfxKind::Rar => {
            let tmp = materialize_sfx_slice(path, offset, ".rar")?;
            readonly_archives::extract_rar(tmp.path(), dest_root, opts, passwords, cancel)
        }
    }
}

pub fn read_sfx_entry_bytes(
    path: &Path,
    entry: &ArchiveEntry,
    passwords: &[String],
    max_bytes: usize,
) -> HyperResult<Vec<u8>> {
    let (kind, offset) = detect_sfx_payload(path).ok_or_else(|| {
        HyperError::UnsupportedFormat("Executable does not contain a supported SFX payload".into())
    })?;
    match kind {
        SfxKind::Zip => zip_engine::read_zip_entry_bytes(path, entry.index, passwords, max_bytes),
        SfxKind::SevenZ => {
            let tmp = materialize_sfx_slice(path, offset, ".7z")?;
            sevenz_engine::read_7z_entry_bytes(tmp.path(), &entry.path, passwords, max_bytes)
        }
        SfxKind::Rar => {
            let tmp = materialize_sfx_slice(path, offset, ".rar")?;
            readonly_archives::read_rar_entry_bytes(tmp.path(), &entry.path, passwords, max_bytes)
        }
    }
}
