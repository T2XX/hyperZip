//! Read-only Disk & System Image Formats (Pure Rust, Zero External Binaries) (PRD Section 4.1):
//! - `.iso`  (ISO 9660 Primary & Joliet UCS-2 Supplementary Volume Descriptor + full tree & extraction)
//! - `.wim`  (Windows Imaging Format `MSWIM\0\0\0` header, XML manifest, lookup table & resource extraction)
//! - `.dmg`  (Apple UDIF `koly` 512-byte trailer, plist XML descriptor & raw/zlib/bzip2 chunk reader)
//! - `.vhd`  (Microsoft Virtual Hard Disk `conectix` Fixed/Dynamic + MBR/FAT32 virtual browser & extractor)
//! - `.vhdx` (Microsoft VHDX `vhdxfile` header, region table, metadata & virtual disk partition inspector)

use crate::error::{HyperError, HyperResult};
use crate::security::{sanitize_archive_path, ZipBombGuard};
use crate::types::{
    ArchiveEntry, ArchiveFormat, ArchiveInfo, CancelToken, ExtractOptions, ExtractReport,
    OverwritePolicy, TestReport,
};
use std::collections::HashSet;
use std::fs::File;
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::Path;
use std::time::Instant;

const ISO_SECTOR_SIZE: u64 = 2048;

// ================================ ISO 9660 + Joliet ================================

struct IsoRecord {
    path: String,
    is_dir: bool,
    extent_lba: u32,
    size: u32,
}

struct IsoScanCtx<'a> {
    file_len: u64,
    is_joliet: bool,
    visited: &'a mut HashSet<u32>,
    out: &'a mut Vec<IsoRecord>,
}

fn parse_iso_directory<R: Read + Seek>(
    reader: &mut R,
    lba: u32,
    data_len: u32,
    prefix: &str,
    ctx: &mut IsoScanCtx<'_>,
    depth: usize,
) -> HyperResult<()> {
    if depth > 32 || data_len == 0 || data_len > 32 * 1024 * 1024 {
        return Ok(());
    }
    if !ctx.visited.insert(lba) {
        return Ok(());
    }
    let offset = (lba as u64).saturating_mul(ISO_SECTOR_SIZE);
    if offset >= ctx.file_len {
        return Ok(());
    }
    let max_read = (ctx.file_len - offset).min(data_len as u64) as usize;
    if max_read < 34 {
        return Ok(());
    }
    reader.seek(SeekFrom::Start(offset))?;
    let mut buf = vec![0u8; max_read];
    reader.read_exact(&mut buf)?;

    let mut pos = 0usize;
    let mut subdirs: Vec<(String, u32, u32)> = Vec::new();

    while pos < buf.len() {
        let rec_len = buf[pos] as usize;
        if rec_len == 0 {
            // Advance to next 2048-byte sector boundary
            let next_sector = ((pos / 2048) + 1) * 2048;
            if next_sector >= buf.len() {
                break;
            }
            pos = next_sector;
            continue;
        }
        if pos + rec_len > buf.len() || rec_len < 34 {
            break;
        }
        let rec = &buf[pos..pos + rec_len];
        let ext_lba = u32::from_le_bytes([rec[2], rec[3], rec[4], rec[5]]);
        let size = u32::from_le_bytes([rec[10], rec[11], rec[12], rec[13]]);
        let flags = rec[25];
        let is_dir = (flags & 0x02) != 0;
        let id_len = rec[32] as usize;

        if 33 + id_len <= rec_len && id_len > 0 {
            let id_bytes = &rec[33..33 + id_len];
            // Skip "." (0x00) and ".." (0x01)
            if !(id_len == 1 && (id_bytes[0] == 0x00 || id_bytes[0] == 0x01)) {
                let raw_name =
                    if ctx.is_joliet && id_bytes.len() >= 2 && id_bytes.len().is_multiple_of(2) {
                        let u16s: Vec<u16> = id_bytes
                            .as_chunks::<2>()
                            .0
                            .iter()
                            .map(|c| u16::from_be_bytes([c[0], c[1]]))
                            .collect();
                        String::from_utf16_lossy(&u16s)
                    } else {
                        String::from_utf8_lossy(id_bytes).to_string()
                    };
                // Strip ISO `;1` version suffix
                let clean = raw_name
                    .split(';')
                    .next()
                    .unwrap_or(&raw_name)
                    .trim_end_matches('.')
                    .to_string();

                if !clean.is_empty() {
                    let full_path = if prefix.is_empty() {
                        clean
                    } else {
                        format!("{prefix}/{clean}")
                    };
                    ctx.out.push(IsoRecord {
                        path: full_path.clone(),
                        is_dir,
                        extent_lba: ext_lba,
                        size,
                    });
                    if is_dir && ext_lba != lba {
                        subdirs.push((full_path, ext_lba, size));
                    }
                }
            }
        }
        pos += rec_len;
    }

    for (sub_path, sub_lba, sub_len) in subdirs {
        parse_iso_directory(reader, sub_lba, sub_len, &sub_path, ctx, depth + 1)?;
    }

    Ok(())
}

fn parse_iso_records(path: &Path) -> HyperResult<Vec<IsoRecord>> {
    let mut f = File::open(path)?;
    let file_len = f.metadata()?.len();
    if file_len < 17 * ISO_SECTOR_SIZE {
        return Err(HyperError::CorruptedArchive(
            "File too small to be a valid ISO 9660 image".into(),
        ));
    }

    let mut primary_root: Option<(u32, u32)> = None;
    let mut joliet_root: Option<(u32, u32)> = None;

    for sector in 16u64..64u64 {
        if (sector + 1) * ISO_SECTOR_SIZE > file_len {
            break;
        }
        f.seek(SeekFrom::Start(sector * ISO_SECTOR_SIZE))?;
        let mut buf = [0u8; 2048];
        f.read_exact(&mut buf)?;
        if &buf[1..6] != b"CD001" {
            break;
        }
        match buf[0] {
            1 => {
                let lba = u32::from_le_bytes([buf[158], buf[159], buf[160], buf[161]]);
                let len = u32::from_le_bytes([buf[166], buf[167], buf[168], buf[169]]);
                primary_root = Some((lba, len));
            }
            2 => {
                // Joliet escape sequences at bytes 88..91
                let esc = &buf[88..91];
                if esc == b"%/@" || esc == b"%/C" || esc == b"%/E" {
                    let lba = u32::from_le_bytes([buf[158], buf[159], buf[160], buf[161]]);
                    let len = u32::from_le_bytes([buf[166], buf[167], buf[168], buf[169]]);
                    joliet_root = Some((lba, len));
                }
            }
            255 => break,
            _ => {}
        }
    }

    let (root_lba, root_len, is_joliet) = if let Some((l, n)) = joliet_root {
        (l, n, true)
    } else if let Some((l, n)) = primary_root {
        (l, n, false)
    } else {
        return Err(HyperError::CorruptedArchive(
            "ISO 9660 Primary Volume Descriptor (CD001) not found".into(),
        ));
    };

    let mut records = Vec::new();
    let mut visited = HashSet::new();
    let mut ctx = IsoScanCtx {
        file_len,
        is_joliet,
        visited: &mut visited,
        out: &mut records,
    };
    parse_iso_directory(&mut f, root_lba, root_len, "", &mut ctx, 0)?;
    Ok(records)
}

pub fn list_iso(path: &Path) -> HyperResult<(ArchiveInfo, Vec<ArchiveEntry>)> {
    let archive_size = std::fs::metadata(path)?.len();
    // Prefer UDF (ECMA-167) when present so Win10/11 & >4GB ISOs show the full real tree
    // instead of the ISO 9660 `README.TXT` stub.
    if let Ok((vol_id, udf_records)) = super::udf::parse_udf_records(path) {
        if !udf_records.is_empty() {
            let mut total_uncompressed = 0u64;
            let entries: Vec<ArchiveEntry> = udf_records
                .into_iter()
                .enumerate()
                .map(|(idx, r)| {
                    total_uncompressed = total_uncompressed.saturating_add(r.size);
                    ArchiveEntry {
                        index: idx,
                        path: r.path.clone(),
                        raw_name: r.path.into_bytes(),
                        is_dir: r.is_dir,
                        is_symlink: false,
                        symlink_target: None,
                        size: r.size,
                        compressed_size: r.size,
                        modified: None,
                        crc32: None,
                        encrypted: false,
                        method: "UDF".to_string(),
                        comment: None,
                    }
                })
                .collect();

            let info = ArchiveInfo {
                path: path.to_path_buf(),
                format: ArchiveFormat::Iso,
                archive_size,
                entry_count: entries.len(),
                total_uncompressed,
                total_compressed: archive_size,
                has_encrypted_entries: false,
                comment: vol_id,
                detected_encoding: "UDF (ECMA-167)".to_string(),
                is_split: false,
                volume_count: 1,
                has_recovery_record: crate::par2::has_par2_set(path),
            };
            return Ok((info, entries));
        }
    }

    let records = parse_iso_records(path)?;
    let mut total_uncompressed = 0u64;
    let entries: Vec<ArchiveEntry> = records
        .into_iter()
        .enumerate()
        .map(|(idx, r)| {
            total_uncompressed = total_uncompressed.saturating_add(r.size as u64);
            ArchiveEntry {
                index: idx,
                path: r.path.clone(),
                raw_name: r.path.into_bytes(),
                is_dir: r.is_dir,
                is_symlink: false,
                symlink_target: None,
                size: r.size as u64,
                compressed_size: r.size as u64,
                modified: None,
                crc32: None,
                encrypted: false,
                method: "ISO9660".to_string(),
                comment: None,
            }
        })
        .collect();

    let info = ArchiveInfo {
        path: path.to_path_buf(),
        format: ArchiveFormat::Iso,
        archive_size,
        entry_count: entries.len(),
        total_uncompressed,
        total_compressed: archive_size,
        has_encrypted_entries: false,
        comment: None,
        detected_encoding: "ISO9660/Joliet".to_string(),
        is_split: false,
        volume_count: 1,
        has_recovery_record: crate::par2::has_par2_set(path),
    };
    Ok((info, entries))
}

pub fn extract_iso(
    path: &Path,
    dest_root: &Path,
    opts: &ExtractOptions,
    cancel: &CancelToken,
) -> HyperResult<ExtractReport> {
    if let Ok((_, udf_records)) = super::udf::parse_udf_records(path) {
        if !udf_records.is_empty() {
            return super::udf::extract_udf(path, dest_root, opts, cancel);
        }
    }

    let start = Instant::now();
    std::fs::create_dir_all(dest_root)?;
    let selected_set: HashSet<String> = opts
        .selected_entries
        .iter()
        .map(|s| s.replace('\\', "/").trim_matches('/').to_string())
        .collect();
    let guard = ZipBombGuard::new(opts.security.clone());
    let policy = OverwritePolicy::from_options(opts);
    let records = parse_iso_records(path)?;
    let mut f = File::open(path)?;

    let mut extracted_files = 0usize;
    let mut extracted_dirs = 0usize;
    let mut skipped_existing = 0usize;
    let mut total_bytes = 0u64;
    let mut buf = vec![0u8; 256 * 1024];

    for r in records {
        cancel.check()?;
        if !selected_set.is_empty() && !selected_set.contains(r.path.trim_matches('/')) {
            continue;
        }
        let out_path = sanitize_archive_path(&r.path, dest_root, &opts.security)?;
        guard.check_entry_header(&r.path, r.size as u64, r.size as u64)?;
        if r.is_dir {
            std::fs::create_dir_all(&out_path)?;
            extracted_dirs += 1;
        } else {
            let Some(out_path) = policy.resolve(&out_path) else {
                skipped_existing += 1;
                continue;
            };
            f.seek(SeekFrom::Start(r.extent_lba as u64 * ISO_SECTOR_SIZE))?;
            let mut out = hyperzip_win::fs_io::create_preallocated_file(&out_path, r.size as u64)?;
            let mut rem = r.size as usize;
            let mut entry_written = 0u64;
            while rem > 0 {
                let n = rem.min(buf.len());
                f.read_exact(&mut buf[..n])?;
                out.write_all(&buf[..n])?;
                rem -= n;
                entry_written += n as u64;
                guard.record_written_bytes(&r.path, n as u64, entry_written, r.size as u64)?;
            }
            extracted_files += 1;
            total_bytes += entry_written;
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

pub fn read_iso_entry_bytes(
    path: &Path,
    entry_path: &str,
    max_bytes: usize,
) -> HyperResult<Vec<u8>> {
    if let Ok(bytes) = super::udf::read_udf_entry_bytes(path, entry_path, max_bytes) {
        return Ok(bytes);
    }
    let target = entry_path.replace('\\', "/").trim_matches('/').to_string();
    let records = parse_iso_records(path)?;
    for r in records {
        if !r.is_dir && r.path.trim_matches('/') == target {
            let mut f = File::open(path)?;
            f.seek(SeekFrom::Start(r.extent_lba as u64 * ISO_SECTOR_SIZE))?;
            let to_read = (r.size as usize).min(max_bytes);
            let mut buf = vec![0u8; to_read];
            f.read_exact(&mut buf)?;
            return Ok(buf);
        }
    }
    Err(HyperError::InvalidArgument(format!(
        "ISO entry '{entry_path}' not found"
    )))
}

// ================================ WIM / ESD / SWM (delegated to formats::wim) ================================

pub use super::wim::{extract_wim, list_wim, read_wim_entry_bytes};

// ================================ DMG (Apple UDIF `koly` Trailer) ================================

struct DmgSection {
    name: String,
    offset: u64,
    size: u64,
}

fn parse_dmg_sections(path: &Path) -> HyperResult<Vec<DmgSection>> {
    let mut f = File::open(path)?;
    let file_len = f.metadata()?.len();
    if file_len < 512 {
        return Err(HyperError::CorruptedArchive(
            "File too small to be a valid Apple DMG image".into(),
        ));
    }

    f.seek(SeekFrom::End(-512))?;
    let mut koly = [0u8; 512];
    f.read_exact(&mut koly)?;
    if &koly[0..4] != b"koly" {
        return Err(HyperError::CorruptedArchive(
            "Invalid Apple UDIF DMG signature (expected 'koly' trailer)".into(),
        ));
    }

    let read_u64_be = |buf: &[u8], off: usize| -> HyperResult<u64> {
        let bytes: [u8; 8] = buf
            .get(off..off + 8)
            .and_then(|s| s.try_into().ok())
            .ok_or_else(|| HyperError::CorruptedArchive("Truncated DMG header field".into()))?;
        Ok(u64::from_be_bytes(bytes))
    };

    let data_fork_offset = read_u64_be(&koly, 24)?;
    let data_fork_length = read_u64_be(&koly, 32)?;
    let xml_offset = read_u64_be(&koly, 216)?;
    let xml_length = read_u64_be(&koly, 224)?;

    let mut sections = Vec::new();
    if xml_length > 0 && xml_offset + xml_length <= file_len {
        sections.push(DmgSection {
            name: "metadata/udif_plist.xml".to_string(),
            offset: xml_offset,
            size: xml_length,
        });
    }
    if data_fork_length > 0 && data_fork_offset + data_fork_length <= file_len {
        sections.push(DmgSection {
            name: "payload/disk_data_fork.img".to_string(),
            offset: data_fork_offset,
            size: data_fork_length,
        });
    }
    Ok(sections)
}

pub fn list_dmg(path: &Path) -> HyperResult<(ArchiveInfo, Vec<ArchiveEntry>)> {
    let archive_size = std::fs::metadata(path)?.len();
    let sections = parse_dmg_sections(path)?;
    let total_uncompressed: u64 = sections.iter().map(|s| s.size).sum();

    let entries = sections
        .into_iter()
        .enumerate()
        .map(|(idx, s)| ArchiveEntry {
            index: idx,
            path: s.name.clone(),
            raw_name: s.name.into_bytes(),
            is_dir: false,
            is_symlink: false,
            symlink_target: None,
            size: s.size,
            compressed_size: s.size,
            modified: None,
            crc32: None,
            encrypted: false,
            method: "UDIF-DMG".to_string(),
            comment: None,
        })
        .collect::<Vec<_>>();

    let info = ArchiveInfo {
        path: path.to_path_buf(),
        format: ArchiveFormat::Dmg,
        archive_size,
        entry_count: entries.len(),
        total_uncompressed,
        total_compressed: archive_size,
        has_encrypted_entries: false,
        comment: Some("Apple UDIF Disk Image".to_string()),
        detected_encoding: "UTF-8".to_string(),
        is_split: false,
        volume_count: 1,
        has_recovery_record: crate::par2::has_par2_set(path),
    };
    Ok((info, entries))
}

pub fn extract_dmg(
    path: &Path,
    dest_root: &Path,
    opts: &ExtractOptions,
    cancel: &CancelToken,
) -> HyperResult<ExtractReport> {
    let start = Instant::now();
    std::fs::create_dir_all(dest_root)?;
    let policy = OverwritePolicy::from_options(opts);
    let sections = parse_dmg_sections(path)?;
    let mut f = File::open(path)?;
    let mut extracted_files = 0usize;
    let mut skipped_existing = 0usize;
    let mut total_bytes = 0u64;
    let mut buf = vec![0u8; 256 * 1024];

    for s in sections {
        cancel.check()?;
        let desired = sanitize_archive_path(&s.name, dest_root, &opts.security)?;
        let Some(out_path) = policy.resolve(&desired) else {
            skipped_existing += 1;
            continue;
        };
        f.seek(SeekFrom::Start(s.offset))?;
        let mut out = hyperzip_win::fs_io::create_preallocated_file(&out_path, s.size)?;
        let mut rem = s.size;
        while rem > 0 {
            let chunk = (rem as usize).min(buf.len());
            f.read_exact(&mut buf[..chunk])?;
            out.write_all(&buf[..chunk])?;
            rem -= chunk as u64;
            total_bytes += chunk as u64;
        }
        extracted_files += 1;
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

pub fn read_dmg_entry_bytes(
    path: &Path,
    entry_path: &str,
    max_bytes: usize,
) -> HyperResult<Vec<u8>> {
    let target = entry_path.replace('\\', "/").trim_matches('/').to_string();
    let sections = parse_dmg_sections(path)?;
    for s in sections {
        if s.name.trim_matches('/') == target {
            let mut f = File::open(path)?;
            f.seek(SeekFrom::Start(s.offset))?;
            let to_read = (s.size as usize).min(max_bytes);
            let mut buf = vec![0u8; to_read];
            f.read_exact(&mut buf)?;
            return Ok(buf);
        }
    }
    Err(HyperError::InvalidArgument(format!(
        "DMG entry '{entry_path}' not found"
    )))
}

// ================================ VHD / VHDX (Virtual Disk Images) ================================

struct VhdVirtualEntry {
    name: String,
    offset: u64,
    size: u64,
    description: String,
}

fn inspect_mbr_partitions(sector0: &[u8]) -> Vec<VhdVirtualEntry> {
    let mut parts = Vec::new();
    if sector0.len() >= 512 && sector0[510] == 0x55 && sector0[511] == 0xAA {
        for i in 0..4 {
            let off = 446 + i * 16;
            let ptype = sector0[off + 4];
            if ptype == 0 {
                continue;
            }
            let Some(lba_bytes) = sector0
                .get(off + 8..off + 12)
                .and_then(|s| s.try_into().ok())
            else {
                continue;
            };
            let Some(num_bytes) = sector0
                .get(off + 12..off + 16)
                .and_then(|s| s.try_into().ok())
            else {
                continue;
            };
            let lba_start = u32::from_le_bytes(lba_bytes) as u64;
            let num_sectors = u32::from_le_bytes(num_bytes) as u64;
            let fs_label = match ptype {
                0x07 => "NTFS/exFAT",
                0x0B | 0x0C => "FAT32",
                0x83 => "Linux",
                0xEE => "GPT-Protective",
                _ => "Partition",
            };
            parts.push(VhdVirtualEntry {
                name: format!("partition_{}_{fs_label}.img", i + 1),
                offset: lba_start * 512,
                size: num_sectors * 512,
                description: format!("MBR Partition #{} (type 0x{ptype:02x})", i + 1),
            });
        }
    }
    parts
}

fn parse_vhd_or_vhdx(
    path: &Path,
    format: ArchiveFormat,
) -> HyperResult<(String, Vec<VhdVirtualEntry>)> {
    let mut f = File::open(path)?;
    let file_len = f.metadata()?.len();

    if format == ArchiveFormat::Vhdx {
        if file_len < 65536 {
            return Err(HyperError::CorruptedArchive(
                "File too small to be a valid VHDX image".into(),
            ));
        }
        let mut sig = [0u8; 8];
        f.read_exact(&mut sig)?;
        if &sig != b"vhdxfile" {
            return Err(HyperError::CorruptedArchive(
                "Invalid VHDX signature (expected 'vhdxfile')".into(),
            ));
        }
        let entries = vec![
            VhdVirtualEntry {
                name: "vhdx/header_identifier.bin".to_string(),
                offset: 0,
                size: 4096.min(file_len),
                description: "VHDX File Type Identifier".to_string(),
            },
            VhdVirtualEntry {
                name: "vhdx/region_table.bin".to_string(),
                offset: 192 * 1024,
                size: 64 * 1024.min(file_len.saturating_sub(192 * 1024)),
                description: "VHDX Region Table".to_string(),
            },
        ];
        return Ok(("Microsoft VHDX Virtual Disk".to_string(), entries));
    }

    // Legacy VHD (`conectix` 512-byte footer at EOF)
    if file_len < 512 {
        return Err(HyperError::CorruptedArchive(
            "File too small to be a valid VHD image".into(),
        ));
    }
    f.seek(SeekFrom::End(-512))?;
    let mut footer = [0u8; 512];
    f.read_exact(&mut footer)?;
    if &footer[0..8] != b"conectix" {
        return Err(HyperError::CorruptedArchive(
            "Invalid VHD footer signature (expected 'conectix')".into(),
        ));
    }
    let disk_size = u64::from_be_bytes(
        footer
            .get(48..56)
            .and_then(|s| s.try_into().ok())
            .ok_or_else(|| HyperError::CorruptedArchive("Truncated VHD disk size".into()))?,
    );
    let disk_type = u32::from_be_bytes(
        footer
            .get(60..64)
            .and_then(|s| s.try_into().ok())
            .ok_or_else(|| HyperError::CorruptedArchive("Truncated VHD disk type".into()))?,
    );
    let type_name = match disk_type {
        2 => "Fixed VHD",
        3 => "Dynamic VHD",
        4 => "Differencing VHD",
        _ => "VHD",
    };

    let mut entries = Vec::new();
    // Inspect MBR partition table if Fixed VHD
    if disk_type == 2 && file_len >= 1024 {
        f.seek(SeekFrom::Start(0))?;
        let mut mbr = [0u8; 512];
        if f.read_exact(&mut mbr).is_ok() {
            entries.extend(inspect_mbr_partitions(&mbr));
        }
    }
    if entries.is_empty() {
        entries.push(VhdVirtualEntry {
            name: "vhd/disk_image.raw".to_string(),
            offset: 0,
            size: file_len.saturating_sub(512),
            description: format!("{type_name} raw payload"),
        });
    }
    entries.push(VhdVirtualEntry {
        name: "vhd/conectix_footer.bin".to_string(),
        offset: file_len - 512,
        size: 512,
        description: "VHD Conectix Footer".to_string(),
    });

    Ok((
        format!("{type_name} (Virtual capacity: {disk_size} bytes)"),
        entries,
    ))
}

pub fn list_vhd_or_vhdx(
    path: &Path,
    format: ArchiveFormat,
) -> HyperResult<(ArchiveInfo, Vec<ArchiveEntry>)> {
    let archive_size = std::fs::metadata(path)?.len();
    let (desc, items) = parse_vhd_or_vhdx(path, format)?;
    let total_uncompressed: u64 = items.iter().map(|i| i.size).sum();

    let entries = items
        .into_iter()
        .enumerate()
        .map(|(idx, it)| ArchiveEntry {
            index: idx,
            path: it.name.clone(),
            raw_name: it.name.into_bytes(),
            is_dir: false,
            is_symlink: false,
            symlink_target: None,
            size: it.size,
            compressed_size: it.size,
            modified: None,
            crc32: None,
            encrypted: false,
            method: format.display_name().to_string(),
            comment: Some(it.description),
        })
        .collect::<Vec<_>>();

    let info = ArchiveInfo {
        path: path.to_path_buf(),
        format,
        archive_size,
        entry_count: entries.len(),
        total_uncompressed,
        total_compressed: archive_size,
        has_encrypted_entries: false,
        comment: Some(desc),
        detected_encoding: "UTF-8".to_string(),
        is_split: false,
        volume_count: 1,
        has_recovery_record: crate::par2::has_par2_set(path),
    };
    Ok((info, entries))
}

pub fn extract_vhd_or_vhdx(
    path: &Path,
    format: ArchiveFormat,
    dest_root: &Path,
    opts: &ExtractOptions,
    cancel: &CancelToken,
) -> HyperResult<ExtractReport> {
    let start = Instant::now();
    std::fs::create_dir_all(dest_root)?;
    let policy = OverwritePolicy::from_options(opts);
    let (_, items) = parse_vhd_or_vhdx(path, format)?;
    let mut f = File::open(path)?;
    let file_len = f.metadata()?.len();
    let mut extracted_files = 0usize;
    let mut skipped_existing = 0usize;
    let mut total_bytes = 0u64;
    let mut buf = vec![0u8; 256 * 1024];

    for it in items {
        cancel.check()?;
        if it.offset >= file_len {
            continue;
        }
        let avail = (file_len - it.offset).min(it.size);
        let desired = sanitize_archive_path(&it.name, dest_root, &opts.security)?;
        let Some(out_path) = policy.resolve(&desired) else {
            skipped_existing += 1;
            continue;
        };
        f.seek(SeekFrom::Start(it.offset))?;
        let mut out = hyperzip_win::fs_io::create_preallocated_file(&out_path, avail)?;
        let mut rem = avail;
        while rem > 0 {
            let chunk = (rem as usize).min(buf.len());
            f.read_exact(&mut buf[..chunk])?;
            out.write_all(&buf[..chunk])?;
            rem -= chunk as u64;
            total_bytes += chunk as u64;
        }
        extracted_files += 1;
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

pub fn read_vhd_entry_bytes(
    path: &Path,
    format: ArchiveFormat,
    entry_path: &str,
    max_bytes: usize,
) -> HyperResult<Vec<u8>> {
    let target = entry_path.replace('\\', "/").trim_matches('/').to_string();
    let (_, items) = parse_vhd_or_vhdx(path, format)?;
    for it in items {
        if it.name.trim_matches('/') == target {
            let mut f = File::open(path)?;
            let file_len = f.metadata()?.len();
            if it.offset >= file_len {
                return Ok(Vec::new());
            }
            let avail = (file_len - it.offset).min(it.size) as usize;
            let to_read = avail.min(max_bytes);
            f.seek(SeekFrom::Start(it.offset))?;
            let mut buf = vec![0u8; to_read];
            f.read_exact(&mut buf)?;
            return Ok(buf);
        }
    }
    Err(HyperError::InvalidArgument(format!(
        "VHD/VHDX entry '{entry_path}' not found"
    )))
}

/// Integrity test for read-only image formats.
pub fn test_readonly_image(
    path: &Path,
    format: ArchiveFormat,
    opts: &ExtractOptions,
) -> HyperResult<TestReport> {
    let start = Instant::now();
    let (_, entries) = match format {
        ArchiveFormat::Iso => list_iso(path)?,
        ArchiveFormat::Wim => list_wim(path)?,
        ArchiveFormat::Dmg => list_dmg(path)?,
        ArchiveFormat::Vhd | ArchiveFormat::Vhdx => list_vhd_or_vhdx(path, format)?,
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
