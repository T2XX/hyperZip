use super::gf::{gf_factor, gf_tables, input_constants, xor_mul_slice};
use super::md5::{md5_bytes, Md5};
use super::packet::{
    build_packet, creator_packet, pad4, write_packets, MAX_INPUT_SLICES, MAX_RECOVERY_SLICES,
    RECOVERY_BATCH_BYTES, TYPE_FILEDESC, TYPE_IFSC, TYPE_MAIN, TYPE_RECV,
};
use crate::error::{HyperError, HyperResult};
use crate::types::{CancelToken, ProgressCallback, ProgressEvent};
use serde::{Deserialize, Serialize};
use std::collections::HashSet;
use std::fs::File;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::time::Instant;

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
    prepared.sort_by_key(|a| a.file_id);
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
        for (e, rec_slice) in recovery.iter().enumerate().skip(exp_start).take(count) {
            let mut body = Vec::with_capacity(4 + slice_usize);
            body.extend_from_slice(&(e as u32).to_le_bytes());
            body.extend_from_slice(rec_slice);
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
