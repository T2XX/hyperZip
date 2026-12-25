//! Pure-Rust UDF (ECMA-167 / OSTA UDF 1.02–2.60) Read-Only Filesystem Parser.
//!
//! Enables HyperZip to browse and extract modern >4GB `.iso` images such as
//! Windows 10/11 official installation ISOs, Blu-ray discs, and large game images
//! instead of falling back to the ISO 9660 `README.TXT` stub.

use crate::error::{HyperError, HyperResult};
use crate::security::{sanitize_archive_path, ZipBombGuard};
use crate::types::{CancelToken, ExtractOptions, ExtractReport, OverwritePolicy};
use std::collections::{HashMap, HashSet};
use std::fs::File;
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::Path;
use std::time::Instant;

const DEFAULT_SECTOR_SIZE: u64 = 2048;

// ECMA-167 Descriptor Tag IDs
const TAG_PVD: u16 = 1;
const TAG_AVDP: u16 = 2;
const TAG_PD: u16 = 5;
const TAG_LVD: u16 = 6;
const TAG_FSD: u16 = 256;
const TAG_FID: u16 = 257;
const TAG_FE: u16 = 261;
const TAG_EFE: u16 = 266;

#[derive(Debug, Clone)]
pub enum UdfExtent {
    Disk { offset: u64, length: u64 },
    Inline { data: Vec<u8> },
}

#[derive(Debug, Clone)]
pub struct UdfRecord {
    pub path: String,
    pub is_dir: bool,
    pub size: u64,
    pub extents: Vec<UdfExtent>,
}

#[derive(Debug, Clone, Copy)]
struct LbAddr {
    lbn: u32,
    part_ref: u16,
}

#[derive(Debug, Clone, Copy)]
struct LongAd {
    _len: u32,
    loc: LbAddr,
}

impl LongAd {
    fn from_bytes(b: &[u8]) -> Option<Self> {
        if b.len() < 16 {
            return None;
        }
        let raw_len = u32::from_le_bytes([b[0], b[1], b[2], b[3]]);
        let len = raw_len & 0x3FFF_FFFF; // lower 30 bits
        let lbn = u32::from_le_bytes([b[4], b[5], b[6], b[7]]);
        let part_ref = u16::from_le_bytes([b[8], b[9]]);
        Some(Self {
            _len: len,
            loc: LbAddr { lbn, part_ref },
        })
    }
}

#[derive(Debug, Clone)]
struct UdfVolume {
    block_size: u64,
    /// Physical partition start sector (in `block_size` units) keyed by partition number.
    partitions: HashMap<u16, u64>,
    /// Logical partition reference -> physical partition number.
    part_map: Vec<PartMapEntry>,
    /// Optional UDF 2.50+ metadata partition extents (in disk byte offsets).
    meta_extents: Vec<(u64, u64)>, // (disk_byte_offset, length)
    fsd_loc: LongAd,
    volume_id: Option<String>,
}

#[derive(Debug, Clone)]
enum PartMapEntry {
    Physical { part_num: u16 },
    Metadata { part_num: u16, meta_file_loc: u32 },
}

fn read_u16_le(b: &[u8], off: usize) -> u16 {
    u16::from_le_bytes([b[off], b[off + 1]])
}

fn read_u32_le(b: &[u8], off: usize) -> u32 {
    u32::from_le_bytes([b[off], b[off + 1], b[off + 2], b[off + 3]])
}

fn read_u64_le(b: &[u8], off: usize) -> u64 {
    u64::from_le_bytes([
        b[off],
        b[off + 1],
        b[off + 2],
        b[off + 3],
        b[off + 4],
        b[off + 5],
        b[off + 6],
        b[off + 7],
    ])
}

/// Decode OSTA Compressed Unicode (CS0 `dstring` or FID filename bytes).
fn decode_osta_unicode(raw: &[u8]) -> String {
    if raw.is_empty() {
        return String::new();
    }
    match raw[0] {
        8 => raw[1..].iter().map(|&c| c as char).collect(),
        16 => {
            let mut u16s = Vec::with_capacity((raw.len() - 1) / 2);
            for chunk in raw[1..].as_chunks::<2>().0 {
                u16s.push(u16::from_be_bytes([chunk[0], chunk[1]]));
            }
            String::from_utf16_lossy(&u16s)
        }
        _ => String::from_utf8_lossy(raw).to_string(),
    }
}

/// Decode a fixed-length OSTA `dstring` field (last byte holds actual byte length).
fn decode_dstring(field: &[u8]) -> String {
    if field.is_empty() {
        return String::new();
    }
    let len = (field[field.len() - 1] as usize).min(field.len() - 1);
    decode_osta_unicode(&field[..len])
}

/// Quick check whether an ISO image contains a UDF Volume Recognition Sequence (`NSR02`/`NSR03`).
pub fn has_udf_signature<R: Read + Seek>(reader: &mut R, file_len: u64) -> bool {
    let mut buf = [0u8; 6];
    for sector in 16u64..48u64 {
        let off = sector * DEFAULT_SECTOR_SIZE;
        if off + 6 > file_len {
            break;
        }
        if reader.seek(SeekFrom::Start(off)).is_err() {
            break;
        }
        if reader.read_exact(&mut buf).is_err() {
            break;
        }
        let id = &buf[1..6];
        if id == b"NSR02" || id == b"NSR03" {
            return true;
        }
        if id == b"TEA01" {
            break;
        }
    }
    false
}

fn read_bytes_at<R: Read + Seek>(reader: &mut R, offset: u64, len: usize) -> HyperResult<Vec<u8>> {
    reader.seek(SeekFrom::Start(offset))?;
    let mut buf = vec![0u8; len];
    reader.read_exact(&mut buf)?;
    Ok(buf)
}

fn find_avdp<R: Read + Seek>(reader: &mut R, file_len: u64) -> HyperResult<(u32, u32)> {
    let last_sector = file_len / DEFAULT_SECTOR_SIZE;
    let candidates = [
        256u64,
        last_sector.saturating_sub(1),
        last_sector.saturating_sub(257),
        512u64,
    ];
    for sec in candidates {
        let off = sec * DEFAULT_SECTOR_SIZE;
        if off + 32 > file_len {
            continue;
        }
        if let Ok(buf) = read_bytes_at(reader, off, 32) {
            if read_u16_le(&buf, 0) == TAG_AVDP {
                let vds_len = read_u32_le(&buf, 16);
                let vds_loc = read_u32_le(&buf, 20);
                if vds_len >= DEFAULT_SECTOR_SIZE as u32 {
                    return Ok((vds_loc, vds_len));
                }
            }
        }
    }
    Err(HyperError::CorruptedArchive(
        "UDF Anchor Volume Descriptor Pointer (AVDP) not found".into(),
    ))
}

fn parse_volume<R: Read + Seek>(reader: &mut R, file_len: u64) -> HyperResult<UdfVolume> {
    let (vds_loc, vds_len) = find_avdp(reader, file_len)?;
    let num_sectors = (vds_len as u64 / DEFAULT_SECTOR_SIZE).min(64);

    let mut partitions: HashMap<u16, u64> = HashMap::new();
    let mut block_size: u64 = DEFAULT_SECTOR_SIZE;
    let mut part_map: Vec<PartMapEntry> = Vec::new();
    let mut fsd_loc: Option<LongAd> = None;
    let mut volume_id: Option<String> = None;

    for i in 0..num_sectors {
        let off = (vds_loc as u64 + i) * DEFAULT_SECTOR_SIZE;
        if off + 512 > file_len {
            break;
        }
        let buf = read_bytes_at(reader, off, DEFAULT_SECTOR_SIZE as usize)?;
        let tag_id = read_u16_le(&buf, 0);
        match tag_id {
            TAG_PVD => {
                let id = decode_dstring(&buf[24..56]);
                if !id.is_empty() {
                    volume_id = Some(id);
                }
            }
            TAG_PD => {
                let part_num = read_u16_le(&buf, 22);
                let start_loc = read_u32_le(&buf, 188) as u64;
                partitions.insert(part_num, start_loc);
            }
            TAG_LVD => {
                let bs = read_u32_le(&buf, 212) as u64;
                if bs >= 512 && bs.is_power_of_two() {
                    block_size = bs;
                }
                if volume_id.is_none() {
                    let id = decode_dstring(&buf[84..212]);
                    if !id.is_empty() {
                        volume_id = Some(id);
                    }
                }
                // LogicalVolumeContentsUse starts at offset 248 (16 bytes: LongAd to FSD)
                fsd_loc = LongAd::from_bytes(&buf[248..264]);
                let map_table_len = read_u32_le(&buf, 264) as usize;
                let mut mpos = 440usize;
                let mend = (440 + map_table_len).min(buf.len());
                part_map.clear();
                while mpos + 2 <= mend {
                    let map_type = buf[mpos];
                    let map_len = buf[mpos + 1] as usize;
                    if map_len < 2 || mpos + map_len > mend {
                        break;
                    }
                    if map_type == 1 && map_len >= 6 {
                        let part_num = read_u16_le(&buf, mpos + 4);
                        part_map.push(PartMapEntry::Physical { part_num });
                    } else if map_type == 2 && map_len >= 64 {
                        // UDF 2.50+ Metadata Partition Map (Type 2)
                        let part_num = read_u16_le(&buf, mpos + 38);
                        let meta_file_loc = read_u32_le(&buf, mpos + 40);
                        part_map.push(PartMapEntry::Metadata {
                            part_num,
                            meta_file_loc,
                        });
                    }
                    mpos += map_len;
                }
            }
            8 => break, // Terminating Descriptor
            _ => {}
        }
    }

    let fsd_loc = fsd_loc.ok_or_else(|| {
        HyperError::CorruptedArchive("UDF Logical Volume Descriptor missing FSD pointer".into())
    })?;

    let mut vol = UdfVolume {
        block_size,
        partitions,
        part_map,
        meta_extents: Vec::new(),
        fsd_loc,
        volume_id,
    };

    // If a Type 2 Metadata Partition exists (UDF 2.50+), load its extent map first
    for entry in vol.part_map.clone() {
        if let PartMapEntry::Metadata {
            part_num,
            meta_file_loc,
        } = entry
        {
            if let Some(&part_start) = vol.partitions.get(&part_num) {
                let fe_off = (part_start + meta_file_loc as u64) * vol.block_size;
                if fe_off + vol.block_size <= file_len {
                    if let Ok(fe_buf) = read_bytes_at(reader, fe_off, vol.block_size as usize) {
                        if let Ok((_is_dir, _size, exts)) =
                            parse_fe_or_efe_extents(&vol, part_num, &fe_buf)
                        {
                            for ext in exts {
                                if let UdfExtent::Disk { offset, length } = ext {
                                    vol.meta_extents.push((offset, length));
                                }
                            }
                        }
                    }
                }
            }
        }
    }

    Ok(vol)
}

impl UdfVolume {
    /// Resolve `(part_ref, logical_block_number)` to an absolute byte offset in the ISO file.
    fn resolve_block(&self, loc: LbAddr) -> Option<u64> {
        let entry = self.part_map.get(loc.part_ref as usize);
        match entry {
            Some(PartMapEntry::Physical { part_num }) => {
                let start = *self.partitions.get(part_num)?;
                Some((start + loc.lbn as u64) * self.block_size)
            }
            Some(PartMapEntry::Metadata { part_num, .. }) => {
                // Map virtual offset inside Metadata File to disk byte offset
                let mut virt = loc.lbn as u64 * self.block_size;
                for &(disk_off, len) in &self.meta_extents {
                    if virt < len {
                        return Some(disk_off + virt);
                    }
                    virt -= len;
                }
                // Fallback to physical partition start if metadata extents weren't present
                let start = *self.partitions.get(part_num)?;
                Some((start + loc.lbn as u64) * self.block_size)
            }
            None => {
                // Simple single-partition fallback
                let start = *self
                    .partitions
                    .get(&loc.part_ref)
                    .or_else(|| self.partitions.values().next())?;
                Some((start + loc.lbn as u64) * self.block_size)
            }
        }
    }

    fn resolve_phys_block(&self, part_num: u16, lbn: u32) -> Option<u64> {
        let start = *self.partitions.get(&part_num)?;
        Some((start + lbn as u64) * self.block_size)
    }

    fn part_num_for_ref(&self, part_ref: u16) -> u16 {
        match self.part_map.get(part_ref as usize) {
            Some(PartMapEntry::Physical { part_num })
            | Some(PartMapEntry::Metadata { part_num, .. }) => *part_num,
            None => part_ref,
        }
    }
}

fn parse_fe_or_efe_extents(
    vol: &UdfVolume,
    part_ref_or_num: u16,
    buf: &[u8],
) -> HyperResult<(bool, u64, Vec<UdfExtent>)> {
    if buf.len() < 176 {
        return Err(HyperError::CorruptedArchive(
            "Truncated UDF File Entry".into(),
        ));
    }
    let tag_id = read_u16_le(buf, 0);
    let file_type = buf[27]; // icbtag.fileType: 4 = directory, 5 = regular file
    let icb_flags = read_u16_le(buf, 34);
    let ad_type = icb_flags & 0x07;
    let is_dir = file_type == 4;

    let (info_len, ad_offset, ad_len, ea_len) = match tag_id {
        TAG_FE => {
            let info_len = read_u64_le(buf, 56);
            let ea_len = read_u32_le(buf, 168) as usize;
            let ad_len = read_u32_le(buf, 172) as usize;
            (info_len, 176usize, ad_len, ea_len)
        }
        TAG_EFE => {
            if buf.len() < 216 {
                return Err(HyperError::CorruptedArchive(
                    "Truncated UDF Extended File Entry".into(),
                ));
            }
            let info_len = read_u64_le(buf, 56);
            let ea_len = read_u32_le(buf, 208) as usize;
            let ad_len = read_u32_le(buf, 212) as usize;
            (info_len, 216usize, ad_len, ea_len)
        }
        _ => {
            return Err(HyperError::CorruptedArchive(format!(
                "Unexpected UDF FE/EFE tag ID: {tag_id}"
            )));
        }
    };

    let start = ad_offset + ea_len;
    let end = (start + ad_len).min(buf.len());
    if start > buf.len() {
        return Ok((is_dir, info_len, Vec::new()));
    }
    let ad_bytes = &buf[start..end];
    let mut extents = Vec::new();

    match ad_type {
        0 => {
            // Short Allocation Descriptors (8 bytes each)
            let mut pos = 0;
            while pos + 8 <= ad_bytes.len() {
                let raw_len = read_u32_le(ad_bytes, pos);
                let len_type = raw_len >> 30;
                let len = (raw_len & 0x3FFF_FFFF) as u64;
                let lbn = read_u32_le(ad_bytes, pos + 4);
                pos += 8;
                if len == 0 {
                    continue;
                }
                if len_type == 3 {
                    break; // Next extent pointer (rare)
                }
                if let Some(disk_off) = vol
                    .resolve_block(LbAddr {
                        lbn,
                        part_ref: part_ref_or_num,
                    })
                    .or_else(|| vol.resolve_phys_block(part_ref_or_num, lbn))
                {
                    extents.push(UdfExtent::Disk {
                        offset: disk_off,
                        length: len,
                    });
                }
            }
        }
        1 => {
            // Long Allocation Descriptors (16 bytes each)
            let mut pos = 0;
            while pos + 16 <= ad_bytes.len() {
                let raw_len = read_u32_le(ad_bytes, pos);
                let len_type = raw_len >> 30;
                let len = (raw_len & 0x3FFF_FFFF) as u64;
                let lbn = read_u32_le(ad_bytes, pos + 4);
                let pref = read_u16_le(ad_bytes, pos + 8);
                pos += 16;
                if len == 0 {
                    continue;
                }
                if len_type == 3 {
                    break;
                }
                if let Some(disk_off) = vol
                    .resolve_block(LbAddr {
                        lbn,
                        part_ref: pref,
                    })
                    .or_else(|| vol.resolve_phys_block(vol.part_num_for_ref(pref), lbn))
                {
                    extents.push(UdfExtent::Disk {
                        offset: disk_off,
                        length: len,
                    });
                }
            }
        }
        3 => {
            // Inline / embedded data directly inside FE/EFE
            let take = (info_len as usize).min(ad_bytes.len());
            extents.push(UdfExtent::Inline {
                data: ad_bytes[..take].to_vec(),
            });
        }
        _ => {}
    }

    Ok((is_dir, info_len, extents))
}

fn read_extents_to_vec<R: Read + Seek>(
    reader: &mut R,
    extents: &[UdfExtent],
    max_bytes: usize,
) -> HyperResult<Vec<u8>> {
    let mut out = Vec::new();
    for ext in extents {
        if out.len() >= max_bytes {
            break;
        }
        let rem = max_bytes - out.len();
        match ext {
            UdfExtent::Inline { data } => {
                let take = data.len().min(rem);
                out.extend_from_slice(&data[..take]);
            }
            UdfExtent::Disk { offset, length } => {
                let take = (*length as usize).min(rem);
                reader.seek(SeekFrom::Start(*offset))?;
                let start_len = out.len();
                out.resize(start_len + take, 0);
                reader.read_exact(&mut out[start_len..start_len + take])?;
            }
        }
    }
    Ok(out)
}

#[allow(clippy::too_many_arguments)]
fn parse_directory<R: Read + Seek>(
    reader: &mut R,
    file_len: u64,
    vol: &UdfVolume,
    icb: LongAd,
    prefix: &str,
    out: &mut Vec<UdfRecord>,
    visited: &mut HashSet<(u16, u32)>,
    depth: usize,
) -> HyperResult<()> {
    if depth > 48 {
        return Ok(());
    }
    if !visited.insert((icb.loc.part_ref, icb.loc.lbn)) {
        return Ok(());
    }
    let Some(fe_off) = vol.resolve_block(icb.loc) else {
        return Ok(());
    };
    if fe_off + vol.block_size > file_len {
        return Ok(());
    }
    let fe_buf = read_bytes_at(reader, fe_off, vol.block_size as usize)?;
    let (is_dir, dir_size, dir_exts) = parse_fe_or_efe_extents(vol, icb.loc.part_ref, &fe_buf)?;
    if !is_dir {
        return Ok(());
    }

    let dir_data =
        read_extents_to_vec(reader, &dir_exts, (dir_size as usize).min(32 * 1024 * 1024))?;
    let mut pos = 0usize;
    let mut subdirs: Vec<(String, LongAd)> = Vec::new();

    while pos + 38 <= dir_data.len() {
        let tag_id = read_u16_le(&dir_data, pos);
        if tag_id != TAG_FID {
            break;
        }
        let file_chars = dir_data[pos + 18];
        let id_len = dir_data[pos + 19] as usize;
        let child_icb = match LongAd::from_bytes(&dir_data[pos + 20..pos + 36]) {
            Some(ad) => ad,
            None => break,
        };
        let impl_use_len = read_u16_le(&dir_data, pos + 36) as usize;
        let name_start = pos + 38 + impl_use_len;
        let name_end = name_start + id_len;
        if name_end > dir_data.len() {
            break;
        }
        let total_len = (38 + impl_use_len + id_len + 3) & !3; // 4-byte aligned
        pos += total_len;

        let is_parent = (file_chars & 0x08) != 0;
        let is_deleted = (file_chars & 0x04) != 0;
        let is_child_dir = (file_chars & 0x02) != 0;
        if is_parent || is_deleted || id_len == 0 {
            continue;
        }

        let name = decode_osta_unicode(&dir_data[name_start..name_end]);
        if name.is_empty() {
            continue;
        }
        let full_path = if prefix.is_empty() {
            name
        } else {
            format!("{prefix}/{name}")
        };

        if is_child_dir {
            out.push(UdfRecord {
                path: full_path.clone(),
                is_dir: true,
                size: 0,
                extents: Vec::new(),
            });
            subdirs.push((full_path, child_icb));
        } else if let Some(child_off) = vol.resolve_block(child_icb.loc) {
            if child_off + vol.block_size <= file_len {
                if let Ok(cfe_buf) = read_bytes_at(reader, child_off, vol.block_size as usize) {
                    if let Ok((_d, fsize, fexts)) =
                        parse_fe_or_efe_extents(vol, child_icb.loc.part_ref, &cfe_buf)
                    {
                        out.push(UdfRecord {
                            path: full_path,
                            is_dir: false,
                            size: fsize,
                            extents: fexts,
                        });
                    }
                }
            }
        }
    }

    for (sub_path, sub_icb) in subdirs {
        let _ = parse_directory(
            reader,
            file_len,
            vol,
            sub_icb,
            &sub_path,
            out,
            visited,
            depth + 1,
        );
    }

    Ok(())
}

/// Parse all entries of a UDF `.iso` image. Returns `(volume_id, records)`.
pub fn parse_udf_records(path: &Path) -> HyperResult<(Option<String>, Vec<UdfRecord>)> {
    let mut f = File::open(path)?;
    let file_len = f.metadata()?.len();
    if !has_udf_signature(&mut f, file_len) {
        return Err(HyperError::CorruptedArchive(
            "Image does not contain UDF NSR02/NSR03 descriptors".into(),
        ));
    }
    let vol = parse_volume(&mut f, file_len)?;
    let fsd_off = vol.resolve_block(vol.fsd_loc.loc).ok_or_else(|| {
        HyperError::CorruptedArchive("Cannot resolve UDF File Set Descriptor offset".into())
    })?;
    let fsd_buf = read_bytes_at(&mut f, fsd_off, vol.block_size as usize)?;
    if read_u16_le(&fsd_buf, 0) != TAG_FSD {
        return Err(HyperError::CorruptedArchive(
            "Invalid UDF File Set Descriptor tag".into(),
        ));
    }
    // RootDirectoryICB is at offset 400 (16 bytes)
    let root_icb = LongAd::from_bytes(&fsd_buf[400..416])
        .ok_or_else(|| HyperError::CorruptedArchive("UDF FSD missing RootDirectoryICB".into()))?;

    let mut records = Vec::new();
    let mut visited = HashSet::new();
    parse_directory(
        &mut f,
        file_len,
        &vol,
        root_icb,
        "",
        &mut records,
        &mut visited,
        0,
    )?;
    Ok((vol.volume_id, records))
}

pub fn extract_udf(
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
    let (_, records) = parse_udf_records(path)?;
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
        guard.check_entry_header(&r.path, r.size, r.size)?;
        if r.is_dir {
            std::fs::create_dir_all(&out_path)?;
            extracted_dirs += 1;
        } else {
            let Some(out_path) = policy.resolve(&out_path) else {
                skipped_existing += 1;
                continue;
            };
            let mut out = hyperzip_win::fs_io::create_preallocated_file(&out_path, r.size)?;
            let mut remaining = r.size;
            let mut entry_written = 0u64;
            for ext in &r.extents {
                if remaining == 0 {
                    break;
                }
                match ext {
                    UdfExtent::Inline { data } => {
                        let take = (data.len() as u64).min(remaining) as usize;
                        out.write_all(&data[..take])?;
                        remaining -= take as u64;
                        entry_written += take as u64;
                        guard.record_written_bytes(&r.path, take as u64, entry_written, r.size)?;
                    }
                    UdfExtent::Disk { offset, length } => {
                        let mut ext_rem = (*length).min(remaining);
                        f.seek(SeekFrom::Start(*offset))?;
                        while ext_rem > 0 {
                            let n = (ext_rem as usize).min(buf.len());
                            f.read_exact(&mut buf[..n])?;
                            out.write_all(&buf[..n])?;
                            ext_rem -= n as u64;
                            remaining -= n as u64;
                            entry_written += n as u64;
                            guard.record_written_bytes(&r.path, n as u64, entry_written, r.size)?;
                        }
                    }
                }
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

pub fn read_udf_entry_bytes(
    path: &Path,
    entry_path: &str,
    max_bytes: usize,
) -> HyperResult<Vec<u8>> {
    let target = entry_path.replace('\\', "/").trim_matches('/').to_string();
    let (_, records) = parse_udf_records(path)?;
    for r in records {
        if !r.is_dir && r.path.trim_matches('/') == target {
            let mut f = File::open(path)?;
            let to_read = (r.size as usize).min(max_bytes);
            return read_extents_to_vec(&mut f, &r.extents, to_read);
        }
    }
    Err(HyperError::InvalidArgument(format!(
        "UDF ISO entry '{entry_path}' not found"
    )))
}
