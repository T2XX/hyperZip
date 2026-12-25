//! Pure-Rust Windows Imaging Format (`.wim` / `.esd` / `.swm`) reader & extractor.
//!
//! Capabilities:
//! - Parses `WIMHeader_v1_0` (`MSWIM\0\0\0`), compression flags (None / XPRESS / LZX / LZMS),
//!   and SWM split-part headers (`part_number` / `total_parts`).
//! - Automatically discovers sibling split-WIM parts (`<stem>2.swm`, `<stem>3.swm`, ...).
//! - Parses the Lookup Table (50-byte `file_entry_disk` records indexed by 20-byte SHA-1 hash).
//! - Decompresses WIM chunked resources using:
//!   - Raw (uncompressed)
//!   - **XPRESS** (plain LZ77 per Microsoft `[MS-XCA]` §2.4.3 / WIM chunk format)
//!   - **LZX** (via `lzxd` with 32 KiB window per chunk)
//!   - **LZMS** (via Windows native `cabinet.dll` Compression API `COMPRESS_ALGORITHM_LZMS | COMPRESS_RAW`, zero LGPL dependency)
//! - Parses each image's `FLAG_METADATA` resource (`SECURITYDATA` + `WIM_DIRENTRY` tree)
//!   to reconstruct real directory trees, UTF-16LE filenames, and FILETIME timestamps.
//! - Decodes `[WIM]/manifest.xml` from UTF-16LE to UTF-8 for clean preview.
//! - Gracefully falls back to raw resource entries if metadata cannot be decoded.

use crate::error::{HyperError, HyperResult};
use crate::security::{sanitize_archive_path, ZipBombGuard};
use crate::types::{
    ArchiveEntry, ArchiveFormat, ArchiveInfo, CancelToken, ExtractOptions, ExtractReport,
    OverwritePolicy,
};
use chrono::{DateTime, Duration, TimeZone, Utc};
use std::collections::{HashMap, HashSet};
use std::fs::File;
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::time::Instant;

// WIM header flags
const FLAG_HEADER_COMPRESSION: u32 = 0x0000_0002;
const FLAG_HEADER_COMPRESS_XPRESS: u32 = 0x0002_0000;
const FLAG_HEADER_COMPRESS_LZX: u32 = 0x0004_0000;
const FLAG_HEADER_COMPRESS_LZMS: u32 = 0x0008_0000;

// WIM resource header flags
const RES_FLAG_METADATA: u8 = 0x02;
const RES_FLAG_COMPRESSED: u8 = 0x04;
const RES_FLAG_SOLID: u8 = 0x10;

// Windows file attributes
const FILE_ATTRIBUTE_DIRECTORY: u32 = 0x10;

const DEFAULT_CHUNK_SIZE: usize = 32 * 1024;
const MAX_DIR_DEPTH: usize = 64;
const MAX_DECOMPRESS_RESOURCE_BYTES: u64 = 1024 * 1024 * 1024; // 1 GiB safety cap per metadata/resource read

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WimCompression {
    None,
    Xpress,
    Lzx,
    Lzms,
}

impl WimCompression {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::None => "WIM-Raw",
            Self::Xpress => "WIM-XPRESS",
            Self::Lzx => "WIM-LZX",
            Self::Lzms => "WIM-LZMS",
        }
    }
}

#[derive(Debug, Clone)]
struct WimHeader {
    compression: WimCompression,
    chunk_size: usize,
    _part_number: u16,
    total_parts: u16,
    image_count: u32,
    lut_offset: u64,
    lut_size: u64,
    lut_orig_size: u64,
    lut_flags: u8,
    xml_offset: u64,
    xml_size: u64,
    xml_orig_size: u64,
    xml_flags: u8,
}

#[derive(Debug, Clone)]
struct WimResource {
    part_idx: usize,
    offset: u64,
    size: u64,
    original_size: u64,
    flags: u8,
    sha1: [u8; 20],
}

#[derive(Debug, Clone)]
struct WimTreeEntry {
    path: String,
    is_dir: bool,
    size: u64,
    compressed_size: u64,
    modified: Option<String>,
    method: String,
    /// `None` for directories or `[WIM]/manifest.xml` synthetic entries.
    resource: Option<WimResource>,
    is_manifest_xml: bool,
}

fn read_reshdr(buf: &[u8]) -> (u64, u8, u64, u64) {
    let size = u64::from_le_bytes([buf[0], buf[1], buf[2], buf[3], buf[4], buf[5], buf[6], 0]);
    let flags = buf[7];
    let offset = u64::from_le_bytes([
        buf[8], buf[9], buf[10], buf[11], buf[12], buf[13], buf[14], buf[15],
    ]);
    let orig = u64::from_le_bytes([
        buf[16], buf[17], buf[18], buf[19], buf[20], buf[21], buf[22], buf[23],
    ]);
    (size, flags, offset, orig)
}

fn parse_wim_header(path: &Path) -> HyperResult<WimHeader> {
    let mut f = File::open(path)?;
    let file_len = f.metadata()?.len();
    if file_len < 208 {
        return Err(HyperError::CorruptedArchive(
            "File too small to be a valid WIM image".into(),
        ));
    }
    let mut hdr = [0u8; 208];
    f.read_exact(&mut hdr)?;
    if &hdr[0..8] != b"MSWIM\0\0\0" {
        return Err(HyperError::CorruptedArchive(
            "Invalid WIM signature (expected MSWIM)".into(),
        ));
    }
    let flags = u32::from_le_bytes([hdr[16], hdr[17], hdr[18], hdr[19]]);
    let comp_size = u32::from_le_bytes([hdr[20], hdr[21], hdr[22], hdr[23]]) as usize;
    let part_number = u16::from_le_bytes([hdr[40], hdr[41]]);
    let total_parts = u16::from_le_bytes([hdr[42], hdr[43]]);
    let image_count = u32::from_le_bytes([hdr[44], hdr[45], hdr[46], hdr[47]]);

    let compression = if (flags & FLAG_HEADER_COMPRESSION) == 0 {
        WimCompression::None
    } else if (flags & FLAG_HEADER_COMPRESS_XPRESS) != 0 {
        WimCompression::Xpress
    } else if (flags & FLAG_HEADER_COMPRESS_LZX) != 0 {
        WimCompression::Lzx
    } else if (flags & FLAG_HEADER_COMPRESS_LZMS) != 0 {
        WimCompression::Lzms
    } else {
        WimCompression::None
    };

    let (lut_size, lut_flags, lut_offset, lut_orig_size) = read_reshdr(&hdr[48..72]);
    let (xml_size, xml_flags, xml_offset, xml_orig_size) = read_reshdr(&hdr[72..96]);

    Ok(WimHeader {
        compression,
        chunk_size: if comp_size == 0 {
            DEFAULT_CHUNK_SIZE
        } else {
            comp_size.clamp(4096, 1024 * 1024)
        },
        _part_number: part_number.max(1),
        total_parts: total_parts.max(1),
        image_count,
        lut_offset,
        lut_size,
        lut_orig_size,
        lut_flags,
        xml_offset,
        xml_size,
        xml_orig_size,
        xml_flags,
    })
}

/// Discover all SWM split parts belonging to `path`.
/// For single-part `.wim`/`.esd`, returns `vec![path.to_path_buf()]`.
fn discover_wim_parts(path: &Path, hdr: &WimHeader) -> Vec<PathBuf> {
    if hdr.total_parts <= 1 {
        return vec![path.to_path_buf()];
    }
    let parent = path.parent().unwrap_or_else(|| Path::new("."));
    let stem = path
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("install");
    let ext = path.extension().and_then(|s| s.to_str()).unwrap_or("swm");

    // Strip trailing part digits from stem if the user opened e.g. `install2.swm`
    let base_stem = stem.trim_end_matches(|c: char| c.is_ascii_digit());
    let base_stem = if base_stem.is_empty() {
        stem
    } else {
        base_stem
    };

    let mut parts = Vec::new();
    let p1 = parent.join(format!("{base_stem}.{ext}"));
    if p1.exists() {
        parts.push(p1);
    } else {
        parts.push(path.to_path_buf());
    }
    for n in 2..=hdr.total_parts {
        let pn = parent.join(format!("{base_stem}{n}.{ext}"));
        if pn.exists() {
            parts.push(pn);
        } else {
            break;
        }
    }
    parts
}

/// Decompress a single WIM XPRESS (plain LZ77, non-Huffman) chunk.
/// Spec: Microsoft `[MS-XCA]` §2.4.3 "Plain LZ77 Decompression".
fn decompress_xpress_chunk(input: &[u8], expected_len: usize) -> HyperResult<Vec<u8>> {
    let mut out = Vec::with_capacity(expected_len);
    let mut in_pos = 0usize;
    let mut flags: u32 = 0;
    let mut flag_bits: u32 = 0;
    let mut nibble_index: Option<usize> = None;

    while out.len() < expected_len {
        if flag_bits == 0 {
            if in_pos + 4 > input.len() {
                break;
            }
            flags = u32::from_le_bytes([
                input[in_pos],
                input[in_pos + 1],
                input[in_pos + 2],
                input[in_pos + 3],
            ]);
            in_pos += 4;
            flag_bits = 32;
        }

        let is_match = (flags & 0x8000_0000) != 0;
        flags <<= 1;
        flag_bits -= 1;

        if !is_match {
            if in_pos >= input.len() {
                break;
            }
            out.push(input[in_pos]);
            in_pos += 1;
        } else {
            if in_pos + 2 > input.len() {
                return Err(HyperError::CorruptedArchive(
                    "Truncated XPRESS match token".into(),
                ));
            }
            let word = u16::from_le_bytes([input[in_pos], input[in_pos + 1]]);
            in_pos += 2;
            let mut length = (word & 0x07) as usize;
            let offset = ((word >> 3) as usize) + 1;

            if length == 7 {
                let nib = if let Some(idx) = nibble_index.take() {
                    (input[idx] >> 4) as usize
                } else {
                    if in_pos >= input.len() {
                        return Err(HyperError::CorruptedArchive(
                            "Truncated XPRESS length nibble".into(),
                        ));
                    }
                    nibble_index = Some(in_pos);
                    let v = (input[in_pos] & 0x0F) as usize;
                    in_pos += 1;
                    v
                };
                if nib < 15 {
                    length = nib + 7;
                } else {
                    if in_pos >= input.len() {
                        return Err(HyperError::CorruptedArchive(
                            "Truncated XPRESS extended length".into(),
                        ));
                    }
                    let b = input[in_pos] as usize;
                    in_pos += 1;
                    if b < 255 {
                        length = b + 15 + 7;
                    } else {
                        if in_pos + 2 > input.len() {
                            return Err(HyperError::CorruptedArchive(
                                "Truncated XPRESS 16-bit length".into(),
                            ));
                        }
                        length = u16::from_le_bytes([input[in_pos], input[in_pos + 1]]) as usize;
                        in_pos += 2;
                    }
                }
            }
            length += 3;

            if offset > out.len() {
                return Err(HyperError::CorruptedArchive(format!(
                    "Invalid XPRESS back-reference offset {offset} > {}",
                    out.len()
                )));
            }
            for _ in 0..length {
                if out.len() >= expected_len {
                    break;
                }
                let b = out[out.len() - offset];
                out.push(b);
            }
        }
    }

    Ok(out)
}

/// Decompress a single WIM LZX chunk using `lzxd`.
fn decompress_lzx_chunk(input: &[u8], expected_len: usize) -> HyperResult<Vec<u8>> {
    let mut decoder = lzxd::Lzxd::new(lzxd::WindowSize::KB32);
    let data = decoder
        .decompress_next(input, expected_len)
        .map_err(|e| HyperError::Codec(format!("WIM LZX chunk decode failed: {e:?}")))?;
    Ok(data.to_vec())
}

/// Decompress a single WIM/ESD LZMS chunk using Windows' native Compression API (`cabinet.dll`).
fn decompress_lzms_chunk(input: &[u8], expected_len: usize) -> HyperResult<Vec<u8>> {
    hyperzip_win::lzms::decompress_lzms_raw(input, expected_len, None)
        .map_err(|e| HyperError::Codec(format!("WIM LZMS chunk decode failed: {e}")))
}

/// Decompress a WIM/ESD solid block (`alt_chunk_table_header_disk` followed by chunked payload).
fn decompress_solid_block(
    f: &mut File,
    res_offset: u64,
    res_size: u64,
    max_bytes: usize,
) -> HyperResult<Vec<u8>> {
    // alt_chunk_table_header_disk:
    //   0..8:   uncompressed_size (u64 LE)
    //   8..12:  chunk_size (u32 LE)
    //   12..16: compression_format (u32 LE: 0=None, 1=XPRESS, 2=LZX, 3=LZMS)
    if res_size < 16 {
        return Err(HyperError::CorruptedArchive(
            "Solid WIM/ESD resource smaller than alt_chunk_table_header".into(),
        ));
    }
    f.seek(SeekFrom::Start(res_offset))?;
    let mut hdr = [0u8; 16];
    f.read_exact(&mut hdr)?;
    let uncomp_size = u64::from_le_bytes([
        hdr[0], hdr[1], hdr[2], hdr[3], hdr[4], hdr[5], hdr[6], hdr[7],
    ]);
    let chunk_size = u32::from_le_bytes([hdr[8], hdr[9], hdr[10], hdr[11]]) as usize;
    let comp_fmt = u32::from_le_bytes([hdr[12], hdr[13], hdr[14], hdr[15]]);

    if uncomp_size > MAX_DECOMPRESS_RESOURCE_BYTES {
        return Err(HyperError::ZipBombBlocked(format!(
            "Solid WIM/ESD resource size {uncomp_size} exceeds safety cap"
        )));
    }
    let chunk_size = if chunk_size == 0 {
        128 * 1024
    } else {
        chunk_size.clamp(4096, 16 * 1024 * 1024)
    };
    let target_len = (uncomp_size as usize).min(max_bytes);
    if target_len == 0 {
        return Ok(Vec::new());
    }

    let num_chunks = uncomp_size.div_ceil(chunk_size as u64) as usize;
    let entry_size = if uncomp_size <= u32::MAX as u64 {
        4usize
    } else {
        8usize
    };
    let table_bytes = num_chunks * entry_size;
    if 16u64.saturating_add(table_bytes as u64) > res_size {
        return Err(HyperError::CorruptedArchive(
            "Solid WIM/ESD chunk size table exceeds resource size".into(),
        ));
    }

    let mut table_buf = vec![0u8; table_bytes];
    f.read_exact(&mut table_buf)?;

    let mut chunk_sizes = Vec::with_capacity(num_chunks);
    for i in 0..num_chunks {
        let sz = if entry_size == 4 {
            let b = &table_buf[i * 4..i * 4 + 4];
            u32::from_le_bytes([b[0], b[1], b[2], b[3]]) as u64
        } else {
            let b = &table_buf[i * 8..i * 8 + 8];
            u64::from_le_bytes([b[0], b[1], b[2], b[3], b[4], b[5], b[6], b[7]])
        };
        chunk_sizes.push(sz);
    }

    let mut out = Vec::with_capacity(target_len);
    for (ci, c_len_u64) in chunk_sizes.into_iter().enumerate() {
        if out.len() >= target_len {
            break;
        }
        let c_len = c_len_u64 as usize;
        let expected_chunk_len =
            (uncomp_size - (ci as u64 * chunk_size as u64)).min(chunk_size as u64) as usize;
        let mut c_buf = vec![0u8; c_len];
        f.read_exact(&mut c_buf)?;

        let decoded = if c_len == expected_chunk_len || comp_fmt == 0 {
            c_buf
        } else {
            match comp_fmt {
                1 => decompress_xpress_chunk(&c_buf, expected_chunk_len)?,
                2 => decompress_lzx_chunk(&c_buf, expected_chunk_len)?,
                3 => decompress_lzms_chunk(&c_buf, expected_chunk_len)?,
                other => {
                    return Err(HyperError::Codec(format!(
                        "Unsupported solid WIM/ESD compression format ID {other}"
                    )));
                }
            }
        };

        let remaining = target_len - out.len();
        let take = decoded.len().min(remaining);
        out.extend_from_slice(&decoded[..take]);
    }
    Ok(out)
}

/// Read and decompress a WIM resource into memory.
fn read_wim_resource_bytes(
    parts: &[PathBuf],
    hdr: &WimHeader,
    res: &WimResource,
    max_bytes: usize,
) -> HyperResult<Vec<u8>> {
    let part_path = parts.get(res.part_idx).ok_or_else(|| {
        HyperError::CorruptedArchive(format!("Missing SWM part #{}", res.part_idx + 1))
    })?;
    let mut f = File::open(part_path)?;
    f.seek(SeekFrom::Start(res.offset))?;

    let is_compressed = (res.flags & RES_FLAG_COMPRESSED) != 0;
    let is_solid = (res.flags & RES_FLAG_SOLID) != 0;

    if is_solid {
        return decompress_solid_block(&mut f, res.offset, res.size, max_bytes);
    }

    if !is_compressed || hdr.compression == WimCompression::None {
        let to_read = (res.original_size.max(res.size) as usize).min(max_bytes);
        let mut buf = vec![0u8; to_read];
        f.read_exact(&mut buf)?;
        return Ok(buf);
    }

    let orig_size = res.original_size;
    if orig_size > MAX_DECOMPRESS_RESOURCE_BYTES {
        return Err(HyperError::ZipBombBlocked(format!(
            "WIM resource original size {orig_size} exceeds safety cap"
        )));
    }
    let target_len = (orig_size as usize).min(max_bytes);
    if target_len == 0 {
        return Ok(Vec::new());
    }

    let chunk_size = hdr.chunk_size.max(1);
    let num_chunks = orig_size.div_ceil(chunk_size as u64) as usize;
    let offset_entry_size = if orig_size <= u32::MAX as u64 {
        4usize
    } else {
        8usize
    };
    let table_bytes = num_chunks.saturating_sub(1) * offset_entry_size;

    if table_bytes as u64 > res.size {
        return Err(HyperError::CorruptedArchive(
            "WIM chunk offset table exceeds resource size".into(),
        ));
    }

    let mut table_buf = vec![0u8; table_bytes];
    if table_bytes > 0 {
        f.read_exact(&mut table_buf)?;
    }

    let mut chunk_offsets = Vec::with_capacity(num_chunks + 1);
    chunk_offsets.push(0u64);
    for i in 0..num_chunks.saturating_sub(1) {
        let off = if offset_entry_size == 4 {
            let b = &table_buf[i * 4..i * 4 + 4];
            u32::from_le_bytes([b[0], b[1], b[2], b[3]]) as u64
        } else {
            let b = &table_buf[i * 8..i * 8 + 8];
            u64::from_le_bytes([b[0], b[1], b[2], b[3], b[4], b[5], b[6], b[7]])
        };
        chunk_offsets.push(off);
    }
    let payload_len = res.size - table_bytes as u64;
    chunk_offsets.push(payload_len);

    let data_base = res.offset + table_bytes as u64;
    let mut out = Vec::with_capacity(target_len);

    for ci in 0..num_chunks {
        if out.len() >= target_len {
            break;
        }
        let start = chunk_offsets[ci];
        let end = chunk_offsets[ci + 1];
        if end < start {
            return Err(HyperError::CorruptedArchive(
                "Non-monotonic WIM chunk offsets".into(),
            ));
        }
        let c_len = (end - start) as usize;
        let expected_chunk_len =
            (orig_size - (ci as u64 * chunk_size as u64)).min(chunk_size as u64) as usize;

        f.seek(SeekFrom::Start(data_base + start))?;
        let mut c_buf = vec![0u8; c_len];
        f.read_exact(&mut c_buf)?;

        let decoded = if c_len == expected_chunk_len {
            // Uncompressed chunk stored verbatim
            c_buf
        } else {
            match hdr.compression {
                WimCompression::Xpress => decompress_xpress_chunk(&c_buf, expected_chunk_len)?,
                WimCompression::Lzx => decompress_lzx_chunk(&c_buf, expected_chunk_len)?,
                WimCompression::Lzms => decompress_lzms_chunk(&c_buf, expected_chunk_len)?,
                WimCompression::None => c_buf,
            }
        };

        let remaining = target_len - out.len();
        let take = decoded.len().min(remaining);
        out.extend_from_slice(&decoded[..take]);
    }

    Ok(out)
}

fn parse_lookup_table(parts: &[PathBuf], hdr: &WimHeader) -> HyperResult<Vec<WimResource>> {
    let mut resources = Vec::new();
    for (part_idx, part_path) in parts.iter().enumerate() {
        let part_hdr = if part_idx == 0 {
            hdr.clone()
        } else {
            match parse_wim_header(part_path) {
                Ok(h) => h,
                Err(_) => continue,
            }
        };
        if part_hdr.lut_size == 0 {
            continue;
        }
        let lut_res = WimResource {
            part_idx,
            offset: part_hdr.lut_offset,
            size: part_hdr.lut_size,
            original_size: part_hdr.lut_orig_size.max(part_hdr.lut_size),
            flags: part_hdr.lut_flags,
            sha1: [0u8; 20],
        };
        let lut_bytes = match read_wim_resource_bytes(parts, &part_hdr, &lut_res, 64 * 1024 * 1024)
        {
            Ok(b) => b,
            Err(_) => continue,
        };
        let count = (lut_bytes.len() / 50).min(200_000);
        for i in 0..count {
            let entry = &lut_bytes[i * 50..(i + 1) * 50];
            let (r_size, r_flags, r_offset, r_orig) = read_reshdr(&entry[0..24]);
            let r_part = u16::from_le_bytes([entry[24], entry[25]]) as usize;
            let resolved_part = if r_part >= 1 && r_part <= parts.len() {
                r_part - 1
            } else {
                part_idx
            };
            let mut sha1 = [0u8; 20];
            sha1.copy_from_slice(&entry[30..50]);
            resources.push(WimResource {
                part_idx: resolved_part,
                offset: r_offset,
                size: r_size,
                original_size: r_orig,
                flags: r_flags,
                sha1,
            });
        }
    }
    Ok(resources)
}

fn filetime_to_iso8601(ft: u64) -> Option<String> {
    if ft == 0 {
        return None;
    }
    // FILETIME is 100-ns intervals since 1601-01-01 UTC
    let secs = ft / 10_000_000;
    let unix_epoch_offset = 11_644_473_600u64;
    if secs < unix_epoch_offset {
        return None;
    }
    let unix_secs = (secs - unix_epoch_offset) as i64;
    let dt: DateTime<Utc> = Utc.timestamp_opt(0, 0).single()? + Duration::seconds(unix_secs);
    Some(dt.format("%Y-%m-%d %H:%M:%S").to_string())
}

fn decode_utf16le(bytes: &[u8]) -> String {
    let u16s: Vec<u16> = bytes
        .as_chunks::<2>()
        .0
        .iter()
        .map(|c| u16::from_le_bytes([c[0], c[1]]))
        .collect();
    String::from_utf16_lossy(&u16s)
}

fn parse_metadata_dir_tree(
    meta: &[u8],
    offset: usize,
    prefix: &str,
    lookup: &HashMap<[u8; 20], &WimResource>,
    method_label: &str,
    depth: usize,
    out: &mut Vec<WimTreeEntry>,
) {
    if depth > MAX_DIR_DEPTH || offset >= meta.len() {
        return;
    }
    let mut pos = offset;
    while pos + 8 <= meta.len() {
        let li_len = u64::from_le_bytes([
            meta[pos],
            meta[pos + 1],
            meta[pos + 2],
            meta[pos + 3],
            meta[pos + 4],
            meta[pos + 5],
            meta[pos + 6],
            meta[pos + 7],
        ]) as usize;
        if li_len == 0 || li_len < 102 || pos + li_len > meta.len() {
            break;
        }
        let rec = &meta[pos..pos + li_len];
        let attrs = u32::from_le_bytes([rec[8], rec[9], rec[10], rec[11]]);
        let subdir_offset = u64::from_le_bytes([
            rec[16], rec[17], rec[18], rec[19], rec[20], rec[21], rec[22], rec[23],
        ]) as usize;
        let last_write = u64::from_le_bytes([
            rec[40], rec[41], rec[42], rec[43], rec[44], rec[45], rec[46], rec[47],
        ]);
        let mut sha1 = [0u8; 20];
        sha1.copy_from_slice(&rec[48..68]);
        let short_name_len = u16::from_le_bytes([rec[98], rec[99]]) as usize;
        let file_name_len = u16::from_le_bytes([rec[100], rec[101]]) as usize;

        let name_start = 102;
        let name_end = (name_start + file_name_len).min(rec.len());
        let name = if file_name_len >= 2 && name_end >= name_start + 2 {
            decode_utf16le(&rec[name_start..name_end])
                .trim_end_matches('\0')
                .to_string()
        } else {
            String::new()
        };
        let _ = short_name_len;

        let is_dir = (attrs & FILE_ATTRIBUTE_DIRECTORY) != 0;
        let full_path = if name.is_empty() {
            prefix.to_string()
        } else if prefix.is_empty() {
            name.clone()
        } else {
            format!("{prefix}/{name}")
        };

        if !name.is_empty() {
            if is_dir {
                out.push(WimTreeEntry {
                    path: full_path.clone(),
                    is_dir: true,
                    size: 0,
                    compressed_size: 0,
                    modified: filetime_to_iso8601(last_write),
                    method: method_label.to_string(),
                    resource: None,
                    is_manifest_xml: false,
                });
            } else {
                let matched = lookup.get(&sha1).copied().cloned();
                let (size, csize, method) = match &matched {
                    Some(r) => (
                        r.original_size,
                        r.size,
                        if (r.flags & RES_FLAG_COMPRESSED) != 0 {
                            method_label.to_string()
                        } else {
                            "WIM-Raw".to_string()
                        },
                    ),
                    None => (0, 0, method_label.to_string()),
                };
                out.push(WimTreeEntry {
                    path: full_path.clone(),
                    is_dir: false,
                    size,
                    compressed_size: csize,
                    modified: filetime_to_iso8601(last_write),
                    method,
                    resource: matched,
                    is_manifest_xml: false,
                });
            }
        }

        if is_dir && subdir_offset > 0 && subdir_offset != pos && subdir_offset < meta.len() {
            parse_metadata_dir_tree(
                meta,
                subdir_offset,
                &full_path,
                lookup,
                method_label,
                depth + 1,
                out,
            );
        }

        pos += li_len;
    }
}

fn build_wim_tree(path: &Path) -> HyperResult<(WimHeader, Vec<PathBuf>, Vec<WimTreeEntry>)> {
    let hdr = parse_wim_header(path)?;
    let parts = discover_wim_parts(path, &hdr);
    let resources = parse_lookup_table(&parts, &hdr)?;

    let mut entries = Vec::new();
    if hdr.xml_size > 0 {
        entries.push(WimTreeEntry {
            path: "[WIM]/manifest.xml".to_string(),
            is_dir: false,
            size: hdr.xml_orig_size.max(hdr.xml_size),
            compressed_size: hdr.xml_size,
            modified: None,
            method: if (hdr.xml_flags & RES_FLAG_COMPRESSED) != 0 {
                hdr.compression.as_str().to_string()
            } else {
                "UTF-16LE XML".to_string()
            },
            resource: Some(WimResource {
                part_idx: 0,
                offset: hdr.xml_offset,
                size: hdr.xml_size,
                original_size: hdr.xml_orig_size.max(hdr.xml_size),
                flags: hdr.xml_flags,
                sha1: [0u8; 20],
            }),
            is_manifest_xml: true,
        });
    }

    let lookup: HashMap<[u8; 20], &WimResource> = resources.iter().map(|r| (r.sha1, r)).collect();
    let method_label = hdr.compression.as_str();

    let mut meta_decoded_any = false;
    let mut img_idx = 0usize;
    for res in &resources {
        if (res.flags & RES_FLAG_METADATA) != 0 {
            img_idx += 1;
            if let Ok(meta) = read_wim_resource_bytes(&parts, &hdr, res, 128 * 1024 * 1024) {
                if meta.len() >= 8 {
                    let sec_len = u32::from_le_bytes([meta[0], meta[1], meta[2], meta[3]]) as usize;
                    // Align SECURITYDATA end up to 8-byte boundary
                    let root_offset = (sec_len + 7) & !7;
                    if root_offset < meta.len() {
                        let prefix = if hdr.image_count > 1 {
                            format!("{img_idx}")
                        } else {
                            String::new()
                        };
                        let before = entries.len();
                        parse_metadata_dir_tree(
                            &meta,
                            root_offset,
                            &prefix,
                            &lookup,
                            method_label,
                            0,
                            &mut entries,
                        );
                        if entries.len() > before {
                            meta_decoded_any = true;
                        }
                    }
                }
            }
        }
    }

    // Fallback: if no metadata resource could be decoded (e.g. solid LZMS ESD),
    // expose raw Lookup Table entries so the user can still inspect the image.
    if !meta_decoded_any {
        for (i, r) in resources.iter().enumerate() {
            let kind = if (r.flags & RES_FLAG_METADATA) != 0 {
                "metadata"
            } else {
                "resource"
            };
            let hash_hex = hex::encode(&r.sha1[..4]);
            entries.push(WimTreeEntry {
                path: format!("images/{kind}_{i:04}_{hash_hex}.bin"),
                is_dir: false,
                size: r.original_size,
                compressed_size: r.size,
                modified: None,
                method: if (r.flags & RES_FLAG_COMPRESSED) != 0 {
                    method_label.to_string()
                } else {
                    "WIM-Raw".to_string()
                },
                resource: Some(r.clone()),
                is_manifest_xml: false,
            });
        }
    }

    Ok((hdr, parts, entries))
}

fn decode_xml_to_utf8(raw: Vec<u8>) -> Vec<u8> {
    if raw.len() >= 2 && raw[0] == 0xFF && raw[1] == 0xFE {
        decode_utf16le(&raw[2..]).into_bytes()
    } else if raw.len() >= 2 && raw[1] == 0 {
        decode_utf16le(&raw).into_bytes()
    } else {
        raw
    }
}

pub fn list_wim(path: &Path) -> HyperResult<(ArchiveInfo, Vec<ArchiveEntry>)> {
    let archive_size = std::fs::metadata(path)?.len();
    let (hdr, parts, tree) = build_wim_tree(path)?;
    let mut total_uncompressed = 0u64;

    let entries: Vec<ArchiveEntry> = tree
        .into_iter()
        .enumerate()
        .map(|(idx, e)| {
            total_uncompressed = total_uncompressed.saturating_add(e.size);
            ArchiveEntry {
                index: idx,
                path: e.path.clone(),
                raw_name: e.path.into_bytes(),
                is_dir: e.is_dir,
                is_symlink: false,
                symlink_target: None,
                size: e.size,
                compressed_size: e.compressed_size,
                modified: e.modified,
                crc32: None,
                encrypted: false,
                method: e.method,
                comment: None,
            }
        })
        .collect();

    let info = ArchiveInfo {
        path: path.to_path_buf(),
        format: ArchiveFormat::Wim,
        archive_size,
        entry_count: entries.len(),
        total_uncompressed,
        total_compressed: archive_size,
        has_encrypted_entries: false,
        comment: Some(format!(
            "WIM ({}) · {} image(s) · {} part(s)",
            hdr.compression.as_str(),
            hdr.image_count,
            parts.len()
        )),
        detected_encoding: "UTF-16LE (WIM)".to_string(),
        is_split: parts.len() > 1,
        volume_count: parts.len(),
        has_recovery_record: crate::par2::has_par2_set(path),
    };
    Ok((info, entries))
}

pub fn extract_wim(
    path: &Path,
    dest_root: &Path,
    opts: &ExtractOptions,
    cancel: &CancelToken,
) -> HyperResult<ExtractReport> {
    let start = Instant::now();
    std::fs::create_dir_all(dest_root)?;
    let (hdr, parts, tree) = build_wim_tree(path)?;
    let selected_set: HashSet<String> = opts
        .selected_entries
        .iter()
        .map(|s| s.replace('\\', "/").trim_matches('/').to_string())
        .collect();
    let policy = OverwritePolicy::from_options(opts);
    let guard = ZipBombGuard::new(opts.security.clone());

    let mut extracted_files = 0usize;
    let mut extracted_dirs = 0usize;
    let mut skipped_existing = 0usize;
    let mut total_bytes = 0u64;
    let mut warnings = Vec::new();

    for e in tree {
        cancel.check()?;
        let norm = e.path.replace('\\', "/").trim_matches('/').to_string();
        if !selected_set.is_empty() && !selected_set.contains(&norm) {
            continue;
        }
        let desired = sanitize_archive_path(&norm, dest_root, &opts.security)?;
        if e.is_dir {
            std::fs::create_dir_all(&desired)?;
            extracted_dirs += 1;
            continue;
        }
        let Some(out_path) = policy.resolve(&desired) else {
            skipped_existing += 1;
            continue;
        };
        if let Some(parent) = out_path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        let Some(res) = e.resource else {
            // Zero-byte file or unmapped directory entry
            File::create(&out_path)?;
            extracted_files += 1;
            continue;
        };

        let raw = match read_wim_resource_bytes(&parts, &hdr, &res, 256 * 1024 * 1024) {
            Ok(b) => b,
            Err(err) => {
                warnings.push(format!("Skipped '{}': {err}", e.path));
                continue;
            }
        };
        let data = if e.is_manifest_xml {
            decode_xml_to_utf8(raw)
        } else {
            raw
        };
        guard.record_written_bytes(&e.path, data.len() as u64, data.len() as u64, res.size)?;
        let mut out = hyperzip_win::fs_io::create_preallocated_file(&out_path, data.len() as u64)?;
        out.write_all(&data)?;
        extracted_files += 1;
        total_bytes += data.len() as u64;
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

pub fn read_wim_entry_bytes(
    path: &Path,
    entry_path: &str,
    max_bytes: usize,
) -> HyperResult<Vec<u8>> {
    let target = entry_path.replace('\\', "/").trim_matches('/').to_string();
    let (hdr, parts, tree) = build_wim_tree(path)?;
    for e in tree {
        if !e.is_dir && e.path.replace('\\', "/").trim_matches('/') == target {
            let Some(res) = e.resource else {
                return Ok(Vec::new());
            };
            let raw = read_wim_resource_bytes(&parts, &hdr, &res, max_bytes)?;
            return Ok(if e.is_manifest_xml {
                decode_xml_to_utf8(raw)
            } else {
                raw
            });
        }
    }
    Err(HyperError::InvalidArgument(format!(
        "WIM entry '{entry_path}' not found"
    )))
}
