//! PAR2 (Parity Volume Set 2.0) creation, verification and repair.
//!
//! Implements the PAR 2.0 specification (parchive / MultiPar compatible):
//! - Main / FileDesc / IFSC / Recovery Slice / Creator packets
//! - Reed-Solomon over GF(2^16) with polynomial `0x1100B`
//! - `.par2` index file + exponential `.volXX+YY.par2` parity volumes
//! - Verification of existing data files and in-place / redirected repair
//!
//! MD5 is implemented locally so no extra dependency is required.

use crate::error::{HyperError, HyperResult};
use crate::security::{sanitize_archive_path, SecurityPolicy};
use crate::types::{CancelToken, ProgressCallback, ProgressEvent};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::fs::File;
use std::io::{BufWriter, Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::sync::OnceLock;
use std::time::Instant;

const PKT_MAGIC: &[u8; 8] = b"PAR2\0PKT";
const TYPE_MAIN: &[u8; 16] = b"PAR 2.0\0Main\0\0\0\0";
const TYPE_FILEDESC: &[u8; 16] = b"PAR 2.0\0FileDesc";
const TYPE_IFSC: &[u8; 16] = b"PAR 2.0\0IFSC\0\0\0\0";
const TYPE_RECV: &[u8; 16] = b"PAR 2.0\0RecvSlic";
const TYPE_CREATOR: &[u8; 16] = b"PAR 2.0\0Creator\0";
const CREATOR_TEXT: &str = "HyperZip";
/// Maximum number of input slices supported by the PAR2 constant sequence.
const MAX_INPUT_SLICES: usize = 32768;
const MAX_RECOVERY_SLICES: usize = 65535;
/// Upper bound of recovery data held in memory per matrix pass.
const RECOVERY_BATCH_BYTES: usize = 64 * 1024 * 1024;

// ================================ MD5 ================================

const MD5_S: [u32; 64] = [
    7, 12, 17, 22, 7, 12, 17, 22, 7, 12, 17, 22, 7, 12, 17, 22, 5, 9, 14, 20, 5, 9, 14, 20, 5, 9,
    14, 20, 5, 9, 14, 20, 4, 11, 16, 23, 4, 11, 16, 23, 4, 11, 16, 23, 4, 11, 16, 23, 6, 10, 15,
    21, 6, 10, 15, 21, 6, 10, 15, 21, 6, 10, 15, 21,
];

const MD5_K: [u32; 64] = [
    0xd76aa478, 0xe8c7b756, 0x242070db, 0xc1bdceee, 0xf57c0faf, 0x4787c62a, 0xa8304613, 0xfd469501,
    0x698098d8, 0x8b44f7af, 0xffff5bb1, 0x895cd7be, 0x6b901122, 0xfd987193, 0xa679438e, 0x49b40821,
    0xf61e2562, 0xc040b340, 0x265e5a51, 0xe9b6c7aa, 0xd62f105d, 0x02441453, 0xd8a1e681, 0xe7d3fbc8,
    0x21e1cde6, 0xc33707d6, 0xf4d50d87, 0x455a14ed, 0xa9e3e905, 0xfcefa3f8, 0x676f02d9, 0x8d2a4c8a,
    0xfffa3942, 0x8771f681, 0x6d9d6122, 0xfde5380c, 0xa4beea44, 0x4bdecfa9, 0xf6bb4b60, 0xbebfbc70,
    0x289b7ec6, 0xeaa127fa, 0xd4ef3085, 0x04881d05, 0xd9d4d039, 0xe6db99e5, 0x1fa27cf8, 0xc4ac5665,
    0xf4292244, 0x432aff97, 0xab9423a7, 0xfc93a039, 0x655b59c3, 0x8f0ccc92, 0xffeff47d, 0x85845dd1,
    0x6fa87e4f, 0xfe2ce6e0, 0xa3014314, 0x4e0811a1, 0xf7537e82, 0xbd3af235, 0x2ad7d2bb, 0xeb86d391,
];

fn md5_compress(state: &mut [u32; 4], block: &[u8; 64]) {
    let mut m = [0u32; 16];
    for (i, chunk) in block.chunks_exact(4).enumerate() {
        m[i] = u32::from_le_bytes([chunk[0], chunk[1], chunk[2], chunk[3]]);
    }
    let mut a = state[0];
    let mut b = state[1];
    let mut c = state[2];
    let mut d = state[3];
    for i in 0..64 {
        let (f, g) = if i < 16 {
            ((b & c) | (!b & d), i)
        } else if i < 32 {
            ((d & b) | (!d & c), (5 * i + 1) % 16)
        } else if i < 48 {
            (b ^ c ^ d, (3 * i + 5) % 16)
        } else {
            (c ^ (b | !d), (7 * i) % 16)
        };
        let tmp = d;
        d = c;
        c = b;
        let sum = a.wrapping_add(f).wrapping_add(MD5_K[i]).wrapping_add(m[g]);
        b = b.wrapping_add(sum.rotate_left(MD5_S[i]));
        a = tmp;
    }
    state[0] = state[0].wrapping_add(a);
    state[1] = state[1].wrapping_add(b);
    state[2] = state[2].wrapping_add(c);
    state[3] = state[3].wrapping_add(d);
}

#[derive(Clone)]
struct Md5 {
    state: [u32; 4],
    len: u64,
    buf: [u8; 64],
    buf_len: usize,
}

impl Md5 {
    fn new() -> Self {
        Self {
            state: [0x67452301, 0xefcdab89, 0x98badcfe, 0x10325476],
            len: 0,
            buf: [0u8; 64],
            buf_len: 0,
        }
    }

    fn update(&mut self, mut data: &[u8]) {
        self.len = self.len.wrapping_add(data.len() as u64);
        if self.buf_len > 0 {
            let take = (64 - self.buf_len).min(data.len());
            self.buf[self.buf_len..self.buf_len + take].copy_from_slice(&data[..take]);
            self.buf_len += take;
            data = &data[take..];
            if self.buf_len == 64 {
                let block = self.buf;
                md5_compress(&mut self.state, &block);
                self.buf_len = 0;
            }
        }
        while data.len() >= 64 {
            let mut block = [0u8; 64];
            block.copy_from_slice(&data[..64]);
            md5_compress(&mut self.state, &block);
            data = &data[64..];
        }
        if !data.is_empty() {
            self.buf[..data.len()].copy_from_slice(data);
            self.buf_len = data.len();
        }
    }

    fn finalize(mut self) -> [u8; 16] {
        let bit_len = self.len.wrapping_mul(8);
        let mut pad = [0u8; 72];
        pad[0] = 0x80;
        let pad_len = if self.buf_len < 56 {
            56 - self.buf_len
        } else {
            120 - self.buf_len
        };
        self.update(&pad[..pad_len]);
        self.update(&bit_len.to_le_bytes());
        let mut out = [0u8; 16];
        for (i, w) in self.state.iter().enumerate() {
            out[i * 4..i * 4 + 4].copy_from_slice(&w.to_le_bytes());
        }
        out
    }
}

fn md5_bytes(data: &[u8]) -> [u8; 16] {
    let mut h = Md5::new();
    h.update(data);
    h.finalize()
}

// ================================ GF(2^16) ================================

struct GfTables {
    log: Vec<u16>,
    exp: Vec<u16>,
}

fn gf_tables() -> &'static GfTables {
    static TABLES: OnceLock<GfTables> = OnceLock::new();
    TABLES.get_or_init(|| {
        let mut log = vec![0u16; 65536];
        let mut exp = vec![0u16; 2 * 65535];
        let mut x: u32 = 1;
        for i in 0..65535usize {
            exp[i] = x as u16;
            exp[i + 65535] = x as u16;
            log[x as usize] = i as u16;
            x <<= 1;
            if x & 0x10000 != 0 {
                x ^= 0x1100B;
            }
        }
        GfTables { log, exp }
    })
}

#[inline]
fn gf_mul(a: u16, b: u16, t: &GfTables) -> u16 {
    if a == 0 || b == 0 {
        0
    } else {
        t.exp[t.log[a as usize] as usize + t.log[b as usize] as usize]
    }
}

#[inline]
fn gf_inv(a: u16, t: &GfTables) -> u16 {
    if a == 0 {
        0
    } else {
        t.exp[65535 - t.log[a as usize] as usize]
    }
}

/// PAR2 generator constants: `2^n` for `n` not divisible by 3, 5, 17 or 257.
fn input_constants(count: usize) -> Vec<u16> {
    let t = gf_tables();
    let mut out = Vec::with_capacity(count);
    let mut n: u64 = 1;
    while out.len() < count {
        if n % 3 != 0 && n % 5 != 0 && n % 17 != 0 && n % 257 != 0 {
            out.push(t.exp[(n % 65535) as usize]);
        }
        n += 1;
    }
    out
}

#[inline]
fn gf_factor(constant: u16, exponent: u32, t: &GfTables) -> u16 {
    if exponent == 0 {
        return 1;
    }
    let lc = t.log[constant as usize] as u64;
    t.exp[((lc * exponent as u64) % 65535) as usize]
}

/// `dst ^= src * factor` over GF(2^16) little-endian 16-bit words.
fn xor_mul_slice(dst: &mut [u8], src: &[u8], factor: u16, t: &GfTables) {
    if factor == 0 {
        return;
    }
    if factor == 1 {
        for (d, s) in dst.iter_mut().zip(src.iter()) {
            *d ^= *s;
        }
        return;
    }
    let lf = t.log[factor as usize] as usize;
    for (d, s) in dst.chunks_exact_mut(2).zip(src.chunks_exact(2)) {
        let w = u16::from_le_bytes([s[0], s[1]]);
        if w != 0 {
            let prod = t.exp[t.log[w as usize] as usize + lf];
            let cur = u16::from_le_bytes([d[0], d[1]]) ^ prod;
            d[0] = cur as u8;
            d[1] = (cur >> 8) as u8;
        }
    }
}

fn invert_gf_matrix(a: &[Vec<u16>], t: &GfTables) -> Option<Vec<Vec<u16>>> {
    let n = a.len();
    let mut m: Vec<Vec<u16>> = a.to_vec();
    let mut inv: Vec<Vec<u16>> = (0..n)
        .map(|i| {
            let mut row = vec![0u16; n];
            row[i] = 1;
            row
        })
        .collect();
    for col in 0..n {
        let pivot = (col..n).find(|&r| m[r][col] != 0)?;
        if pivot != col {
            m.swap(col, pivot);
            inv.swap(col, pivot);
        }
        let pv_inv = gf_inv(m[col][col], t);
        for j in col..n {
            m[col][j] = gf_mul(m[col][j], pv_inv, t);
        }
        for j in 0..n {
            inv[col][j] = gf_mul(inv[col][j], pv_inv, t);
        }
        for r in 0..n {
            if r == col {
                continue;
            }
            let f = m[r][col];
            if f == 0 {
                continue;
            }
            for j in col..n {
                let v = gf_mul(f, m[col][j], t);
                m[r][j] ^= v;
            }
            for j in 0..n {
                let v = gf_mul(f, inv[col][j], t);
                inv[r][j] ^= v;
            }
        }
    }
    Some(inv)
}

// ================================ Packet helpers ================================

fn build_packet(set_id: &[u8; 16], ptype: &[u8; 16], body: &[u8]) -> Vec<u8> {
    let len = 64 + body.len();
    let mut v = Vec::with_capacity(len);
    v.extend_from_slice(PKT_MAGIC);
    v.extend_from_slice(&(len as u64).to_le_bytes());
    v.extend_from_slice(&[0u8; 16]);
    v.extend_from_slice(set_id);
    v.extend_from_slice(ptype);
    v.extend_from_slice(body);
    let digest = md5_bytes(&v[32..]);
    v[16..32].copy_from_slice(&digest);
    v
}

fn pad4(mut bytes: Vec<u8>) -> Vec<u8> {
    while bytes.len() % 4 != 0 {
        bytes.push(0);
    }
    bytes
}

fn creator_packet(set_id: &[u8; 16]) -> Vec<u8> {
    build_packet(set_id, TYPE_CREATOR, &pad4(CREATOR_TEXT.as_bytes().to_vec()))
}

// ================================ Create ================================

/// Options for [`create_par2`].
#[derive(Debug, Clone)]
pub struct Par2CreateOptions {
    /// Target redundancy percentage of input slices (1..=100, default 10).
    pub redundancy_percent: u8,
    /// Desired number of input slices (auto-sized when `None`).
    pub block_count: Option<u32>,
    /// Explicit slice size in bytes (must be a multiple of 4).
    pub block_size: Option<u64>,
    /// Explicit number of recovery slices (overrides `redundancy_percent`).
    pub recovery_block_count: Option<u32>,
}

impl Default for Par2CreateOptions {
    fn default() -> Self {
        Self {
            redundancy_percent: 10,
            block_count: None,
            block_size: None,
            recovery_block_count: None,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Par2CreatedFile {
    pub name: String,
    pub size: u64,
    pub slices: usize,
    pub file_id: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Par2CreateReport {
    pub index_path: PathBuf,
    pub volume_paths: Vec<PathBuf>,
    pub set_id: String,
    pub slice_size: u64,
    pub total_slices: usize,
    pub recovery_slices: usize,
    pub files: Vec<Par2CreatedFile>,
    pub elapsed_ms: u64,
}

struct PreparedFile {
    disk_path: PathBuf,
    name: String,
    size: u64,
    slice_count: usize,
    file_id: [u8; 16],
    filedesc_body: Vec<u8>,
    ifsc_body: Vec<u8>,
}

fn collect_files_recursive(path: &Path, out: &mut Vec<PathBuf>) -> HyperResult<()> {
    let meta = std::fs::metadata(path)?;
    if meta.is_dir() {
        let mut children: Vec<PathBuf> = std::fs::read_dir(path)?
            .filter_map(|e| e.ok().map(|e| e.path()))
            .collect();
        children.sort();
        for c in children {
            collect_files_recursive(&c, out)?;
        }
    } else if meta.is_file() {
        out.push(path.to_path_buf());
    }
    Ok(())
}

fn par2_relative_name(file: &Path, base_dir: &Path) -> String {
    let rel = match (file.canonicalize(), base_dir.canonicalize()) {
        (Ok(f), Ok(b)) => f.strip_prefix(&b).ok().map(|p| p.to_path_buf()),
        _ => None,
    };
    let chosen = match rel {
        Some(p) if !p.as_os_str().is_empty() => p,
        _ => file
            .file_name()
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from("file")),
    };
    chosen
        .to_string_lossy()
        .replace('\\', "/")
        .trim_start_matches('/')
        .to_string()
}

fn round_up_4(v: u64) -> u64 {
    v.div_ceil(4).saturating_mul(4)
}

/// Create a PAR2 recovery set (`.par2` index + `.volXX+YY.par2` parity volumes).
///
/// `par2_path` is the desired index file path (e.g. `backup.zip.par2`).
/// Volume files are written next to it.
pub fn create_par2(
    inputs: &[PathBuf],
    par2_path: &Path,
    opts: &Par2CreateOptions,
    cancel: &CancelToken,
    progress: Option<&ProgressCallback>,
) -> HyperResult<Par2CreateReport> {
    let start = Instant::now();
    let t = gf_tables();

    let mut disk_files: Vec<PathBuf> = Vec::new();
    for input in inputs {
        collect_files_recursive(input, &mut disk_files)?;
    }
    if disk_files.is_empty() {
        return Err(HyperError::InvalidArgument(
            "PAR2: no input files to protect".to_string(),
        ));
    }

    let index_path = if par2_path
        .extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| e.eq_ignore_ascii_case("par2"))
    {
        par2_path.to_path_buf()
    } else {
        PathBuf::from(format!("{}.par2", par2_path.display()))
    };
    let par2_dir = index_path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .map(|p| p.to_path_buf())
        .unwrap_or_else(|| PathBuf::from("."));
    if let Some(parent) = index_path.parent() {
        if !parent.as_os_str().is_empty() {
            std::fs::create_dir_all(parent)?;
        }
    }

    // Resolve unique PAR2 names.
    let mut entries: Vec<(PathBuf, String, u64)> = Vec::new();
    let mut seen_names: HashSet<String> = HashSet::new();
    for f in &disk_files {
        let name = par2_relative_name(f, &par2_dir);
        if name.is_empty() || !seen_names.insert(name.clone()) {
            continue;
        }
        let size = std::fs::metadata(f)?.len();
        entries.push((f.clone(), name, size));
    }
    if entries.is_empty() {
        return Err(HyperError::InvalidArgument(
            "PAR2: no usable input files".to_string(),
        ));
    }
    let total_size: u64 = entries.iter().map(|e| e.2).sum();

    // Determine slice size.
    let slice_size = if let Some(bs) = opts.block_size {
        if bs < 4 || bs % 4 != 0 {
            return Err(HyperError::InvalidArgument(
                "PAR2 slice size must be a positive multiple of 4 bytes".to_string(),
            ));
        }
        bs
    } else {
        let blocks = match opts.block_count {
            Some(n) if n > 0 => n as u64,
            _ => total_size.div_ceil(1024 * 1024).clamp(1, 2000),
        };
        let raw = total_size.div_ceil(blocks).max(4);
        round_up_4(raw)
    };
    let slice_usize = usize::try_from(slice_size)
        .map_err(|_| HyperError::InvalidArgument("PAR2 slice size too large".to_string()))?;

    // Metadata pass: file hashes, slice checksums, FileDesc / IFSC bodies.
    let expected_total_slices: u64 = entries.iter().map(|e| e.2.div_ceil(slice_size)).sum();
    if expected_total_slices > MAX_INPUT_SLICES as u64 {
        return Err(HyperError::InvalidArgument(format!(
            "PAR2: too many input slices (max {MAX_INPUT_SLICES}); increase slice size"
        )));
    }
    let mut prepared: Vec<PreparedFile> = Vec::with_capacity(entries.len());
    let mut hashed_slices: u64 = 0;
    let mut hashed_bytes: u64 = 0;
    for (disk_path, name, size) in entries {
        let name_padded = pad4(name.as_bytes().to_vec());
        let slice_count = size.div_ceil(slice_size) as usize;

        let mut f = File::open(&disk_path)?;
        let mut full = Md5::new();
        let mut head = Vec::with_capacity(size.min(16384) as usize);
        let mut buf = vec![0u8; slice_usize];
        let mut ifsc_entries = Vec::with_capacity(slice_count * 20);
        let mut remaining = size;
        while remaining > 0 {
            cancel.check()?;
            let want = remaining.min(slice_size) as usize;
            f.read_exact(&mut buf[..want])?;
            full.update(&buf[..want]);
            if head.len() < 16384 {
                let take = (16384 - head.len()).min(want);
                head.extend_from_slice(&buf[..take]);
            }
            if want < slice_usize {
                buf[want..].fill(0);
            }
            let slice_md5 = md5_bytes(&buf);
            let slice_crc = crc32fast::hash(&buf);
            ifsc_entries.extend_from_slice(&slice_md5);
            ifsc_entries.extend_from_slice(&slice_crc.to_le_bytes());
            remaining -= want as u64;
            hashed_slices += 1;
            hashed_bytes += want as u64;
            if let Some(cb) = progress {
                cb(ProgressEvent {
                    stage: "par2-create".to_string(),
                    current_item: format!("hash {}", disk_path.display()),
                    processed_entries: hashed_slices as usize,
                    total_entries: expected_total_slices as usize,
                    processed_bytes: hashed_bytes,
                    total_bytes: total_size,
                    speed_bytes_per_sec: 0.0,
                    percent: if expected_total_slices > 0 {
                        (hashed_slices as f32 / expected_total_slices as f32 * 100.0).min(100.0)
                    } else {
                        0.0
                    },
                    current_volume: 0,
                    total_volumes: 0,
                });
            }
        }
        let md5_full = full.finalize();
        let md5_16k = md5_bytes(&head);

        let mut filedesc_body = Vec::with_capacity(56 + name_padded.len());
        filedesc_body.extend_from_slice(&[0u8; 16]); // file id placeholder
        filedesc_body.extend_from_slice(&md5_full);
        filedesc_body.extend_from_slice(&md5_16k);
        filedesc_body.extend_from_slice(&size.to_le_bytes());
        filedesc_body.extend_from_slice(&name_padded);
        let file_id = md5_bytes(&filedesc_body[32..]);
        filedesc_body[0..16].copy_from_slice(&file_id);

        let mut ifsc_body = Vec::with_capacity(16 + ifsc_entries.len());
        ifsc_body.extend_from_slice(&file_id);
        ifsc_body.extend_from_slice(&ifsc_entries);

        prepared.push(PreparedFile {
            disk_path,
            name,
            size,
            slice_count,
            file_id,
            filedesc_body,
            ifsc_body,
        });
    }

    // Main packet requires file IDs in ascending order; recovery matrix columns follow it.
    prepared.sort_by(|a, b| a.file_id.cmp(&b.file_id));
    let total_slices = expected_total_slices as usize;

    let mut main_body = Vec::with_capacity(12 + prepared.len() * 16);
    main_body.extend_from_slice(&slice_size.to_le_bytes());
    main_body.extend_from_slice(&(prepared.len() as u32).to_le_bytes());
    for pf in &prepared {
        main_body.extend_from_slice(&pf.file_id);
    }
    let set_id = md5_bytes(&main_body);

    let recovery_count = if let Some(n) = opts.recovery_block_count {
        n as usize
    } else {
        let pct = opts.redundancy_percent.clamp(1, 100) as usize;
        ((total_slices * pct).div_ceil(100)).max(1)
    };
    if recovery_count > MAX_RECOVERY_SLICES {
        return Err(HyperError::InvalidArgument(format!(
            "PAR2: too many recovery slices ({recovery_count}, max {MAX_RECOVERY_SLICES})"
        )));
    }

    // Generate recovery slices in bounded-memory batches.
    let constants = input_constants(total_slices);
    let mut recovery: Vec<Vec<u8>> = Vec::with_capacity(recovery_count);
    if recovery_count > 0 {
        let batch_rows = (RECOVERY_BATCH_BYTES / slice_usize).max(1);
        let mut start_exp = 0usize;
        while start_exp < recovery_count {
            cancel.check()?;
            let rows = batch_rows.min(recovery_count - start_exp);
            let mut outs: Vec<Vec<u8>> = (0..rows).map(|_| vec![0u8; slice_usize]).collect();
            let mut global_idx = 0usize;
            let mut buf = vec![0u8; slice_usize];
            for pf in &prepared {
                if pf.slice_count == 0 {
                    continue;
                }
                let mut f = File::open(&pf.disk_path)?;
                let mut remaining = pf.size;
                for _ in 0..pf.slice_count {
                    cancel.check()?;
                    let want = remaining.min(slice_size) as usize;
                    f.read_exact(&mut buf[..want])?;
                    if want < slice_usize {
                        buf[want..].fill(0);
                    }
                    let c = constants[global_idx];
                    for (r, out) in outs.iter_mut().enumerate() {
                        let factor = gf_factor(c, (start_exp + r) as u32, t);
                        xor_mul_slice(out, &buf, factor, t);
                    }
                    remaining -= want as u64;
                    global_idx += 1;
                }
            }
            recovery.extend(outs);
            start_exp += rows;
            if let Some(cb) = progress {
                let done = start_exp.min(recovery_count);
                cb(ProgressEvent {
                    stage: "par2-create".to_string(),
                    current_item: format!("recovery blocks {done}/{recovery_count}"),
                    processed_entries: done,
                    total_entries: recovery_count,
                    processed_bytes: (done as u64).saturating_mul(slice_size),
                    total_bytes: (recovery_count as u64).saturating_mul(slice_size),
                    speed_bytes_per_sec: 0.0,
                    percent: done as f32 / recovery_count.max(1) as f32 * 100.0,
                    current_volume: 0,
                    total_volumes: 0,
                });
            }
        }
    }

    // Helper to write a complete PAR2 file (critical packets + optional recovery slices).
    let critical_packets = || -> Vec<Vec<u8>> {
        let mut pkts = Vec::new();
        pkts.push(build_packet(&set_id, TYPE_MAIN, &main_body));
        for pf in &prepared {
            pkts.push(build_packet(&set_id, TYPE_FILEDESC, &pf.filedesc_body));
        }
        for pf in &prepared {
            pkts.push(build_packet(&set_id, TYPE_IFSC, &pf.ifsc_body));
        }
        pkts.push(creator_packet(&set_id));
        pkts
    };

    // Index file (.par2): critical packets only.
    write_packets(&index_path, &critical_packets())?;

    // Volume files: exponential block allocation 1, 2, 4, 8, ...
    let base_string = index_path.to_string_lossy();
    let stem = base_string
        .strip_suffix(".par2")
        .or_else(|| base_string.strip_suffix(".PAR2"))
        .unwrap_or(base_string.as_ref())
        .to_string();
    let width = recovery_count.to_string().len().max(2);
    let mut volume_paths = Vec::new();
    let mut exp_start = 0usize;
    let mut group = 1usize;
    while exp_start < recovery_count {
        let count = group.min(recovery_count - exp_start);
        let vol_path = PathBuf::from(format!(
            "{stem}.vol{:0width$}+{:0width$}.par2",
            exp_start,
            count,
            width = width
        ));
        let mut pkts = critical_packets();
        for e in exp_start..exp_start + count {
            let mut body = Vec::with_capacity(4 + slice_usize);
            body.extend_from_slice(&(e as u32).to_le_bytes());
            body.extend_from_slice(&recovery[e]);
            pkts.push(build_packet(&set_id, TYPE_RECV, &body));
        }
        write_packets(&vol_path, &pkts)?;
        volume_paths.push(vol_path);
        exp_start += count;
        group = group.saturating_mul(2);
    }

    Ok(Par2CreateReport {
        index_path,
        volume_paths,
        set_id: hex::encode(set_id),
        slice_size,
        total_slices,
        recovery_slices: recovery_count,
        files: prepared
            .iter()
            .map(|pf| Par2CreatedFile {
                name: pf.name.clone(),
                size: pf.size,
                slices: pf.slice_count,
                file_id: hex::encode(pf.file_id),
            })
            .collect(),
        elapsed_ms: start.elapsed().as_millis() as u64,
    })
}

fn write_packets(path: &Path, packets: &[Vec<u8>]) -> HyperResult<()> {
    let file = File::create(path)?;
    let mut w = BufWriter::with_capacity(256 * 1024, file);
    for p in packets {
        w.write_all(p)?;
    }
    w.flush()?;
    Ok(())
}

// ================================ Parsing ================================

#[derive(Debug, Clone)]
struct FileDescInfo {
    md5_full: [u8; 16],
    length: u64,
    name: String,
}

#[derive(Debug, Clone, Copy)]
struct SliceChecksum {
    md5: [u8; 16],
    crc32: u32,
}

#[derive(Default)]
struct ParsedSet {
    set_id: [u8; 16],
    slice_size: u64,
    main_file_ids: Vec<[u8; 16]>,
    filedesc: HashMap<[u8; 16], FileDescInfo>,
    ifsc: HashMap<[u8; 16], Vec<SliceChecksum>>,
    recovery: BTreeMap<u32, Vec<u8>>,
    damaged_packets: usize,
    source_files: Vec<PathBuf>,
}

fn find_magic(f: &mut File, file_len: u64, mut pos: u64) -> HyperResult<Option<u64>> {
    let mut window = [0u8; 64 * 1024];
    while pos + 8 <= file_len {
        f.seek(SeekFrom::Start(pos))?;
        let n = f.read(&mut window)?;
        if n < 8 {
            return Ok(None);
        }
        if let Some(idx) = window[..n].windows(8).position(|w| w == PKT_MAGIC) {
            return Ok(Some(pos + idx as u64));
        }
        if pos + n as u64 >= file_len {
            return Ok(None);
        }
        pos += (n as u64).saturating_sub(7);
    }
    Ok(None)
}

fn parse_par2_file(path: &Path, set: &mut ParsedSet) -> HyperResult<()> {
    let mut f = File::open(path)?;
    let file_len = f.metadata()?.len();
    let mut pos = 0u64;
    while pos + 64 <= file_len {
        let mut header = [0u8; 64];
        f.seek(SeekFrom::Start(pos))?;
        if f.read_exact(&mut header).is_err() {
            break;
        }
        if &header[0..8] != PKT_MAGIC {
            if let Some(next) = find_magic(&mut f, file_len, pos + 1)? {
                set.damaged_packets += 1;
                pos = next;
                continue;
            }
            break;
        }
        let len = u64::from_le_bytes(header[8..16].try_into().unwrap());
        if len < 64 || len % 4 != 0 || pos.checked_add(len).is_none_or(|e| e > file_len) {
            set.damaged_packets += 1;
            if let Some(next) = find_magic(&mut f, file_len, pos + 1)? {
                pos = next;
                continue;
            }
            break;
        }
        let mut pkt = vec![0u8; len as usize];
        f.seek(SeekFrom::Start(pos))?;
        if f.read_exact(&mut pkt).is_err() {
            set.damaged_packets += 1;
            break;
        }
        let stored_hash = &pkt[16..32];
        let computed = md5_bytes(&pkt[32..]);
        if stored_hash != computed {
            set.damaged_packets += 1;
            if let Some(next) = find_magic(&mut f, file_len, pos + 4)? {
                pos = next;
                continue;
            }
            break;
        }
        let mut sid = [0u8; 16];
        sid.copy_from_slice(&pkt[32..48]);
        if set.set_id == [0u8; 16] {
            set.set_id = sid;
        }
        let ptype = &pkt[48..64];
        let body = &pkt[64..];
        if ptype == TYPE_MAIN {
            if body.len() >= 12 {
                let slice_size = u64::from_le_bytes(body[0..8].try_into().unwrap());
                let count = u32::from_le_bytes(body[8..12].try_into().unwrap()) as usize;
                let avail = (body.len() - 12) / 16;
                if slice_size >= 4 && slice_size % 4 == 0 && count <= avail {
                    set.slice_size = slice_size;
                    set.main_file_ids = (0..count)
                        .map(|i| {
                            let off = 12 + i * 16;
                            let mut id = [0u8; 16];
                            id.copy_from_slice(&body[off..off + 16]);
                            id
                        })
                        .collect();
                }
            }
        } else if ptype == TYPE_FILEDESC {
            if body.len() >= 56 {
                let mut file_id = [0u8; 16];
                file_id.copy_from_slice(&md5_bytes(&body[32..]));
                let mut md5_full = [0u8; 16];
                md5_full.copy_from_slice(&body[16..32]);
                let length = u64::from_le_bytes(body[48..56].try_into().unwrap());
                let name_bytes = &body[56..];
                let end = name_bytes
                    .iter()
                    .rposition(|&b| b != 0)
                    .map(|i| i + 1)
                    .unwrap_or(0);
                let name = String::from_utf8_lossy(&name_bytes[..end])
                    .replace('\\', "/")
                    .trim_start_matches('/')
                    .to_string();
                if !name.is_empty() {
                    set.filedesc.insert(
                        file_id,
                        FileDescInfo {
                            md5_full,
                            length,
                            name,
                        },
                    );
                }
            }
        } else if ptype == TYPE_IFSC {
            if body.len() >= 16 {
                let mut file_id = [0u8; 16];
                file_id.copy_from_slice(&body[0..16]);
                let mut checks = Vec::with_capacity((body.len() - 16) / 20);
                let mut off = 16;
                while off + 20 <= body.len() {
                    let mut md5 = [0u8; 16];
                    md5.copy_from_slice(&body[off..off + 16]);
                    let crc32 = u32::from_le_bytes(body[off + 16..off + 20].try_into().unwrap());
                    checks.push(SliceChecksum { md5, crc32 });
                    off += 20;
                }
                set.ifsc.entry(file_id).or_insert(checks);
            }
        } else if ptype == TYPE_RECV {
            if body.len() >= 4 {
                let exp = u32::from_le_bytes(body[0..4].try_into().unwrap());
                let data = body[4..].to_vec();
                set.recovery.entry(exp).or_insert(data);
            }
        }
        pos = pos.checked_add(len).unwrap_or(file_len);
    }
    Ok(())
}

/// Default PAR2 index path for an archive: `<archive>.par2`.
pub fn default_par2_path(archive_path: &Path) -> PathBuf {
    let mut name = archive_path.as_os_str().to_os_string();
    name.push(".par2");
    PathBuf::from(name)
}

/// Whether a sibling PAR2 recovery set (`<archive>.par2` / `<archive>.vol*.par2`) exists.
pub fn has_par2_set(archive_path: &Path) -> bool {
    discover_par2_files(archive_path)
        .map(|files| !files.is_empty())
        .unwrap_or(false)
}

/// Locate the `.par2` index/volume files associated with `par2_or_data_path`.
fn discover_par2_files(input: &Path) -> HyperResult<Vec<PathBuf>> {
    let file_name = input
        .file_name()
        .map(|n| n.to_string_lossy().to_string())
        .unwrap_or_default();
    let lower = file_name.to_ascii_lowercase();
    let dir = input
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .map(|p| p.to_path_buf())
        .unwrap_or_else(|| PathBuf::from("."));

    if lower.ends_with(".par2") {
        let stem = &file_name[..file_name.len() - 5];
        let base = match stem.to_ascii_lowercase().find(".vol") {
            Some(idx) => &stem[..idx],
            None => stem,
        };
        let base_lower = base.to_ascii_lowercase();
        let mut found: Vec<PathBuf> = Vec::new();
        let mut seen: HashSet<String> = HashSet::new();
        if let Ok(rd) = std::fs::read_dir(&dir) {
            for e in rd.flatten() {
                let name = e.file_name().to_string_lossy().to_string();
                let nl = name.to_ascii_lowercase();
                if !nl.ends_with(".par2") {
                    continue;
                }
                let matches = nl == format!("{base_lower}.par2")
                    || (nl.starts_with(&format!("{base_lower}.vol")) && nl.ends_with(".par2"));
                if matches && seen.insert(nl) {
                    found.push(e.path());
                }
            }
        }
        // Given input always first.
        if input.exists() {
            found.retain(|p| {
                !p.file_name()
                    .map(|n| n.to_string_lossy().eq_ignore_ascii_case(&file_name))
                    .unwrap_or(false)
            });
            found.insert(0, input.to_path_buf());
        }
        return Ok(found);
    }

    // Data file supplied: look for "<name>.par2" and "<name>.vol*.par2".
    let base_lower = lower.clone();
    let mut found = Vec::new();
    let mut seen = HashSet::new();
    if let Ok(rd) = std::fs::read_dir(&dir) {
        for e in rd.flatten() {
            let name = e.file_name().to_string_lossy().to_string();
            let nl = name.to_ascii_lowercase();
            if nl == format!("{base_lower}.par2")
                || (nl.starts_with(&format!("{base_lower}.vol")) && nl.ends_with(".par2"))
            {
                if seen.insert(nl) {
                    found.push(e.path());
                }
            }
        }
    }
    Ok(found)
}

fn load_par2_set(par2_path: &Path) -> HyperResult<ParsedSet> {
    let files = discover_par2_files(par2_path)?;
    let files = if files.is_empty() {
        if par2_path.exists() {
            vec![par2_path.to_path_buf()]
        } else {
            return Err(HyperError::InvalidArgument(format!(
                "PAR2 file not found: {}",
                par2_path.display()
            )));
        }
    } else {
        files
    };
    let mut set = ParsedSet::default();
    for f in &files {
        parse_par2_file(f, &mut set)?;
    }
    set.source_files = files;
    if set.slice_size == 0 || set.main_file_ids.is_empty() {
        return Err(HyperError::CorruptedArchive(
            "PAR2 set is missing a valid Main packet".to_string(),
        ));
    }
    let recv_malformed = set
        .recovery
        .values()
        .any(|d| d.len() as u64 != set.slice_size);
    if recv_malformed {
        set.recovery.retain(|_, d| d.len() as u64 == set.slice_size);
    }
    Ok(set)
}

// ================================ Verify ================================

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Par2VerifyFile {
    pub name: String,
    pub file_id: String,
    pub size: u64,
    pub expected_slices: usize,
    pub intact_slices: usize,
    pub complete: bool,
    pub exists: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Par2VerifyReport {
    pub par2_path: PathBuf,
    pub set_id: String,
    pub slice_size: u64,
    pub total_slices: usize,
    pub intact_slices: usize,
    pub missing_slices: usize,
    pub recovery_slices_available: usize,
    pub damaged_packets: usize,
    pub complete: bool,
    pub repairable: bool,
    pub files: Vec<Par2VerifyFile>,
}

/// Verify the data files belonging to a PAR2 set (does not modify anything).
///
/// `par2_path` may be the `.par2` index file, any `.vol*.par2` volume, or one
/// of the protected data files (sibling `.par2` files are discovered automatically).
pub fn verify_par2(par2_path: &Path) -> HyperResult<Par2VerifyReport> {
    let set = load_par2_set(par2_path)?;
    let base_dir = par2_path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .map(|p| p.to_path_buf())
        .unwrap_or_else(|| PathBuf::from("."));
    let state = analyze_set(&set, &base_dir)?;
    Ok(state.report(par2_path.to_path_buf(), &set))
}

struct FileAnalysis {
    info: FileDescInfo,
    file_id: [u8; 16],
    disk_path: PathBuf,
    exists: bool,
    full_ok: bool,
    intact: Vec<bool>,
}

impl FileAnalysis {
    fn complete(&self) -> bool {
        self.full_ok && self.intact.iter().all(|&b| b)
    }
    fn intact_count(&self) -> usize {
        self.intact.iter().filter(|&&b| b).count()
    }
}

struct SetAnalysis {
    files: Vec<FileAnalysis>,
    total_slices: usize,
    intact_slices: usize,
    missing: Vec<(usize, usize)>, // (file_idx, slice_idx)
    recovery_available: usize,
}

impl SetAnalysis {
    fn report(&self, par2_path: PathBuf, set: &ParsedSet) -> Par2VerifyReport {
        let files: Vec<Par2VerifyFile> = self
            .files
            .iter()
            .map(|fa| Par2VerifyFile {
                name: fa.info.name.clone(),
                file_id: hex::encode(fa.file_id),
                size: fa.info.length,
                expected_slices: fa.intact.len(),
                intact_slices: fa.intact_count(),
                complete: fa.complete(),
                exists: fa.exists,
            })
            .collect();
        let complete = files.iter().all(|f| f.complete);
        let missing_slices = self.missing.len();
        Par2VerifyReport {
            par2_path,
            set_id: hex::encode(set.set_id),
            slice_size: set.slice_size,
            total_slices: self.total_slices,
            intact_slices: self.intact_slices,
            missing_slices,
            recovery_slices_available: self.recovery_available,
            damaged_packets: set.damaged_packets,
            complete,
            repairable: complete || missing_slices <= self.recovery_available,
            files,
        }
    }
}

fn analyze_set(set: &ParsedSet, base_dir: &Path) -> HyperResult<SetAnalysis> {
    let mut files = Vec::with_capacity(set.main_file_ids.len());
    let mut total_slices = 0usize;
    let mut intact_slices = 0usize;
    let mut missing = Vec::new();
    let policy = SecurityPolicy::default();
    for file_id in &set.main_file_ids {
        let info = set.filedesc.get(file_id).ok_or_else(|| {
            HyperError::CorruptedArchive(format!(
                "PAR2 set is missing FileDesc for file {}",
                hex::encode(file_id)
            ))
        })?;
        let checks = set.ifsc.get(file_id).ok_or_else(|| {
            HyperError::CorruptedArchive(format!(
                "PAR2 set is missing IFSC for '{}'",
                info.name
            ))
        })?;
        let disk_path = sanitize_archive_path(&info.name, base_dir, &policy)?;
        let exists = disk_path.is_file();
        let expected_slices = info.length.div_ceil(set.slice_size) as usize;
        let intact = if expected_slices == 0 {
            Vec::new()
        } else if exists && checks.len() < expected_slices {
            return Err(HyperError::CorruptedArchive(format!(
                "PAR2 IFSC for '{}' has {} entries, expected {expected_slices}",
                info.name,
                checks.len()
            )));
        } else if exists {
            scan_slices(&disk_path, &info, checks, set.slice_size)?
        } else {
            vec![false; expected_slices]
        };
        let full_ok = exists
            && std::fs::metadata(&disk_path).map(|m| m.len()).unwrap_or(u64::MAX) == info.length
            && md5_file(&disk_path)? == info.md5_full;
        let file_idx = files.len();
        for (s, ok) in intact.iter().enumerate() {
            total_slices += 1;
            if *ok {
                intact_slices += 1;
            } else {
                missing.push((file_idx, s));
            }
        }
        files.push(FileAnalysis {
            info: info.clone(),
            file_id: *file_id,
            disk_path,
            exists,
            full_ok,
            intact,
        });
    }
    let recovery_available = set.recovery.len();
    Ok(SetAnalysis {
        files,
        total_slices,
        intact_slices,
        missing,
        recovery_available,
    })
}

fn md5_file(path: &Path) -> HyperResult<[u8; 16]> {
    let mut f = File::open(path)?;
    let mut h = Md5::new();
    let mut buf = vec![0u8; 1024 * 1024];
    loop {
        let n = f.read(&mut buf)?;
        if n == 0 {
            break;
        }
        h.update(&buf[..n]);
    }
    Ok(h.finalize())
}

/// Compute per-slice intact flags for an existing file of arbitrary length.
fn scan_slices(
    disk_path: &Path,
    info: &FileDescInfo,
    checks: &[SliceChecksum],
    slice_size: u64,
) -> HyperResult<Vec<bool>> {
    let expected_slices = info.length.div_ceil(slice_size) as usize;
    // Fast path: complete, unmodified file.
    if let Ok(meta) = std::fs::metadata(disk_path) {
        if meta.len() == info.length && md5_file(disk_path)? == info.md5_full {
            return Ok(vec![true; expected_slices]);
        }
    }
    let mut f = File::open(disk_path)?;
    let file_len = f.metadata()?.len();
    let slice_usize = slice_size as usize;
    let mut buf = vec![0u8; slice_usize];
    let mut out = vec![false; expected_slices];
    for i in 0..expected_slices {
        let offset = (i as u64).saturating_mul(slice_size);
        if offset >= file_len {
            break;
        }
        let want = (info.length - offset).min(slice_size) as usize;
        f.seek(SeekFrom::Start(offset))?;
        let mut got = 0usize;
        while got < want {
            let n = f.read(&mut buf[got..want])?;
            if n == 0 {
                break;
            }
            got += n;
        }
        if got == 0 {
            break;
        }
        if got < slice_usize {
            buf[got..].fill(0);
        }
        let md5 = md5_bytes(&buf);
        let crc = crc32fast::hash(&buf);
        if let Some(chk) = checks.get(i) {
            out[i] = chk.md5 == md5 && chk.crc32 == crc;
        }
    }
    Ok(out)
}

// ================================ Repair ================================

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Par2RestoredFile {
    pub name: String,
    pub path: PathBuf,
    pub slices_reconstructed: usize,
    pub bytes: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Par2RepairReport {
    pub par2_path: PathBuf,
    pub set_id: String,
    pub already_complete: bool,
    pub repaired_files: usize,
    pub reconstructed_slices: usize,
    pub verified_files: usize,
    pub total_files: usize,
    pub restored: Vec<Par2RestoredFile>,
    pub backups: Vec<PathBuf>,
    pub elapsed_ms: u64,
}

fn backup_existing(path: &Path) -> HyperResult<Option<PathBuf>> {
    if !path.exists() {
        return Ok(None);
    }
    let parent = path.parent().unwrap_or_else(|| Path::new(""));
    let name = path
        .file_name()
        .map(|n| n.to_string_lossy().to_string())
        .unwrap_or_else(|| "file".to_string());
    for i in 1u32..1_000_000 {
        let cand = parent.join(format!("{name}.{i}"));
        if !cand.exists() {
            std::fs::rename(path, &cand)?;
            return Ok(Some(cand));
        }
    }
    Err(HyperError::Io(std::io::Error::new(
        std::io::ErrorKind::AlreadyExists,
        format!("cannot find free backup name for {}", path.display()),
    )))
}

/// Repair damaged or missing files in a PAR2 set.
///
/// When `output_dir` is `None`, files are restored in place next to the `.par2`
/// file; any damaged original is preserved as `<name>.1`, `<name>.2`, ...
/// When `output_dir` is provided, restored files are written there instead.
pub fn repair_par2(
    par2_path: &Path,
    output_dir: Option<&Path>,
    cancel: &CancelToken,
    progress: Option<&ProgressCallback>,
) -> HyperResult<Par2RepairReport> {
    let start = Instant::now();
    let set = load_par2_set(par2_path)?;
    let base_dir = par2_path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .map(|p| p.to_path_buf())
        .unwrap_or_else(|| PathBuf::from("."));
    let analysis = analyze_set(&set, &base_dir)?;
    let total_files = analysis.files.len();
    let already_complete = analysis.files.iter().all(|f| f.complete());
    if already_complete {
        return Ok(Par2RepairReport {
            par2_path: par2_path.to_path_buf(),
            set_id: hex::encode(set.set_id),
            already_complete: true,
            repaired_files: 0,
            reconstructed_slices: 0,
            verified_files: total_files,
            total_files,
            restored: Vec::new(),
            backups: Vec::new(),
            elapsed_ms: start.elapsed().as_millis() as u64,
        });
    }

    let missing = &analysis.missing;
    let need_slices = missing.len();
    if need_slices > analysis.recovery_available {
        return Err(HyperError::InvalidArgument(format!(
            "PAR2 repair impossible: {need_slices} slice(s) missing but only {} recovery slice(s) available",
            analysis.recovery_available
        )));
    }

    // Select the lowest available recovery exponents.
    let exponents: Vec<u32> = set
        .recovery
        .keys()
        .take(need_slices)
        .copied()
        .collect();
    if exponents.len() != need_slices {
        return Err(HyperError::InvalidArgument(
            "PAR2 repair impossible: not enough valid recovery slices".to_string(),
        ));
    }

    let t = gf_tables();
    let slice_size = set.slice_size;
    let slice_usize = slice_size as usize;
    let total_slices = analysis.total_slices;
    let constants = input_constants(total_slices);

    // Map global slice index -> (file_idx, slice_idx).
    let mut global_of: Vec<(usize, usize)> = Vec::with_capacity(total_slices);
    for (fi, fa) in analysis.files.iter().enumerate() {
        for si in 0..fa.intact.len() {
            global_of.push((fi, si));
        }
    }
    let missing_set: HashSet<(usize, usize)> = missing.iter().copied().collect();

    // Rebuilt slice data in-place (only for files that need rewriting).
    let mut rebuilt: HashMap<(usize, usize), Vec<u8>> = HashMap::new();

    if need_slices > 0 {
        // RHS[r] = Recovery(e_r) XOR sum(present slice * C_j^e_r)
        let mut rhs: Vec<Vec<u8>> = exponents
            .iter()
            .map(|e| set.recovery[e].clone())
            .collect();
        let mut handles: Vec<Option<File>> = analysis
            .files
            .iter()
            .map(|fa| {
                if fa.exists {
                    File::open(&fa.disk_path).ok()
                } else {
                    None
                }
            })
            .collect();
        let mut buf = vec![0u8; slice_usize];
        for (global_idx, &(fi, si)) in global_of.iter().enumerate() {
            cancel.check()?;
            if missing_set.contains(&(fi, si)) {
                continue;
            }
            let fa = &analysis.files[fi];
            let Some(fh) = handles[fi].as_mut() else {
                continue;
            };
            let offset = (si as u64).saturating_mul(slice_size);
            let want = (fa.info.length - offset).min(slice_size) as usize;
            fh.seek(SeekFrom::Start(offset))?;
            fh.read_exact(&mut buf[..want])?;
            if want < slice_usize {
                buf[want..].fill(0);
            }
            let c = constants[global_idx];
            for (r, row) in rhs.iter_mut().enumerate() {
                let factor = gf_factor(c, exponents[r], t);
                xor_mul_slice(row, &buf, factor, t);
            }
            if let Some(cb) = progress {
                cb(ProgressEvent {
                    stage: "par2-repair".to_string(),
                    current_item: format!("{}/{} slices", global_idx + 1, total_slices),
                    processed_entries: global_idx + 1,
                    total_entries: total_slices,
                    processed_bytes: ((global_idx + 1) as u64).saturating_mul(slice_size),
                    total_bytes: (total_slices as u64).saturating_mul(slice_size),
                    speed_bytes_per_sec: 0.0,
                    percent: (global_idx + 1) as f32 / total_slices.max(1) as f32 * 100.0,
                    current_volume: 0,
                    total_volumes: 0,
                });
            }
        }
        drop(handles);

        // Solve A * X = RHS over GF(2^16).
        let n = need_slices;
        let mut matrix = vec![vec![0u16; n]; n];
        for (r, &e) in exponents.iter().enumerate() {
            for (c, &(fi, si)) in missing.iter().enumerate() {
                let global_idx = analysis
                    .files
                    .iter()
                    .take(fi)
                    .map(|f| f.intact.len())
                    .sum::<usize>()
                    + si;
                matrix[r][c] = gf_factor(constants[global_idx], e, t);
            }
        }
        let inv = invert_gf_matrix(&matrix, t).ok_or_else(|| {
            HyperError::CorruptedArchive(
                "PAR2 recovery matrix is singular; recovery slices may be damaged".to_string(),
            )
        })?;
        for (c, &(fi, si)) in missing.iter().enumerate() {
            let mut slice = vec![0u8; slice_usize];
            for (r, row) in rhs.iter().enumerate() {
                let factor = inv[c][r];
                if factor != 0 {
                    xor_mul_slice(&mut slice, row, factor, t);
                }
            }
            rebuilt.insert((fi, si), slice);
        }
    }

    // Rewrite every file that is not complete.
    let policy = SecurityPolicy::default();
    let dest_root = output_dir.unwrap_or(&base_dir);
    let mut restored = Vec::new();
    let mut backups = Vec::new();
    let mut repaired_files = 0usize;
    let mut verified_files = 0usize;
    let mut reconstructed_slices = 0usize;

    for (fi, fa) in analysis.files.iter().enumerate() {
        cancel.check()?;
        if fa.complete() {
            verified_files += 1;
            continue;
        }
        let dest = sanitize_archive_path(&fa.info.name, dest_root, &policy)?;
        if let Some(parent) = dest.parent() {
            if !parent.as_os_str().is_empty() {
                std::fs::create_dir_all(parent)?;
            }
        }
        let tmp = dest.with_file_name(format!(
            "{}.hzp2tmp-{}",
            dest.file_name()
                .map(|n| n.to_string_lossy().to_string())
                .unwrap_or_else(|| "file".to_string()),
            std::process::id()
        ));
        {
            let mut out = BufWriter::with_capacity(256 * 1024, File::create(&tmp)?);
            let mut remaining = fa.info.length;
            let mut source: Option<File> = if fa.exists {
                File::open(&fa.disk_path).ok()
            } else {
                None
            };
            let mut read_buf = vec![0u8; slice_usize];
            for si in 0..fa.intact.len() {
                let want = remaining.min(slice_size) as usize;
                if fa.intact[si] {
                    let src = source.as_mut().ok_or_else(|| {
                        HyperError::CorruptedArchive(format!(
                            "PAR2 internal error: intact slice unavailable for '{}'",
                            fa.info.name
                        ))
                    })?;
                    let offset = (si as u64).saturating_mul(slice_size);
                    src.seek(SeekFrom::Start(offset))?;
                    let mut got = 0usize;
                    while got < want {
                        let n = src.read(&mut read_buf[got..want])?;
                        if n == 0 {
                            break;
                        }
                        got += n;
                    }
                    out.write_all(&read_buf[..got])?;
                } else {
                    let slice = rebuilt.get(&(fi, si)).ok_or_else(|| {
                        HyperError::CorruptedArchive(format!(
                            "PAR2 internal error: missing slice {si} for '{}'",
                            fa.info.name
                        ))
                    })?;
                    out.write_all(&slice[..want])?;
                    reconstructed_slices += 1;
                }
                remaining -= want as u64;
            }
            out.flush()?;
        }
        let written_md5 = md5_file(&tmp)?;
        if written_md5 != fa.info.md5_full {
            let _ = std::fs::remove_file(&tmp);
            return Err(HyperError::CorruptedArchive(format!(
                "PAR2 repair verification failed for '{}' (MD5 mismatch)",
                fa.info.name
            )));
        }
        if let Some(backup) = backup_existing(&dest)? {
            backups.push(backup);
        }
        std::fs::rename(&tmp, &dest)?;
        verified_files += 1;
        repaired_files += 1;
        restored.push(Par2RestoredFile {
            name: fa.info.name.clone(),
            path: dest,
            slices_reconstructed: fa.intact.iter().filter(|&&b| !b).count(),
            bytes: fa.info.length,
        });
    }

    Ok(Par2RepairReport {
        par2_path: par2_path.to_path_buf(),
        set_id: hex::encode(set.set_id),
        already_complete: false,
        repaired_files,
        reconstructed_slices,
        verified_files,
        total_files,
        restored,
        backups,
        elapsed_ms: start.elapsed().as_millis() as u64,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn md5_known_vectors() {
        assert_eq!(hex::encode(md5_bytes(b"")), "d41d8cd98f00b204e9800998ecf8427e");
        assert_eq!(
            hex::encode(md5_bytes(b"abc")),
            "900150983cd24fb0d6963f7d28e17f72"
        );
        assert_eq!(
            hex::encode(md5_bytes(b"The quick brown fox jumps over the lazy dog")),
            "9e107d9d372bb6826bd81d3542a419d6"
        );
        // Streaming update across buffer boundaries.
        let data: Vec<u8> = (0..1000u32).map(|i| (i * 7 + 3) as u8).collect();
        let mut h = Md5::new();
        for chunk in data.chunks(37) {
            h.update(chunk);
        }
        assert_eq!(h.finalize(), md5_bytes(&data));
    }

    #[test]
    fn gf_constants_match_spec_sequence() {
        let c = input_constants(11);
        assert_eq!(
            c,
            vec![2, 4, 16, 128, 256, 2048, 8192, 16384, 4107, 32856, 17132]
        );
        let t = gf_tables();
        for a in [1u16, 2, 3, 12345, 65535] {
            assert_eq!(gf_mul(a, gf_inv(a, t), t), 1);
        }
    }

    #[test]
    fn par2_create_verify_repair_roundtrip() {
        let dir = tempfile::tempdir().unwrap();
        let src = dir.path().join("src");
        std::fs::create_dir_all(&src).unwrap();
        let f1 = src.join("alpha.bin");
        let f2 = src.join("beta.txt");
        let data1: Vec<u8> = (0..50_000u32).map(|i| (i.wrapping_mul(2654435761) >> 24) as u8).collect();
        let data2 = b"hello par2 world ".repeat(500);
        std::fs::write(&f1, &data1).unwrap();
        std::fs::write(&f2, &data2).unwrap();

        let par2_index = dir.path().join("set.par2");
        let opts = Par2CreateOptions {
            redundancy_percent: 100,
            block_count: Some(20),
            ..Default::default()
        };
        let created = create_par2(
            &[f1.clone(), f2.clone()],
            &par2_index,
            &opts,
            &CancelToken::new(),
            None,
        )
        .unwrap();
        assert!(created.index_path.exists());
        assert!(!created.volume_paths.is_empty());
        assert_eq!(created.total_slices, 21);
        assert!(created.volume_paths.len() >= 2);

        let v = verify_par2(&par2_index).unwrap();
        assert!(v.complete);
        assert!(v.repairable);
        assert_eq!(v.files.len(), 2);

        // Delete one file entirely and corrupt the other, plus delete a volume file.
        std::fs::remove_file(&f1).unwrap();
        let mut damaged = data2.clone();
        damaged[100..300].fill(0xFF);
        std::fs::write(&f2, &damaged).unwrap();
        // Remove the first volume (keep remaining recovery slices).
        std::fs::remove_file(&created.volume_paths[0]).unwrap();

        let v2 = verify_par2(&par2_index).unwrap();
        assert!(!v2.complete);
        assert!(v2.missing_slices > 0);
        assert!(v2.repairable);

        let repair = repair_par2(&par2_index, None, &CancelToken::new(), None).unwrap();
        assert!(!repair.already_complete);
        assert_eq!(repair.repaired_files, 2);
        assert_eq!(std::fs::read(&f1).unwrap(), data1);
        assert_eq!(std::fs::read(&f2).unwrap(), data2);
        assert!(!repair.backups.is_empty());

        let v3 = verify_par2(&par2_index).unwrap();
        assert!(v3.complete);
    }
}
