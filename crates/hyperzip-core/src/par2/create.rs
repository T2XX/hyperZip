use super::gf::{
    fill_factor_table, gf_factor, gf_tables, input_constants, xor_mul_slice, GfTables,
    FACTOR_TABLE_U32S,
};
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
    /// Use D3D12 compute shader acceleration when available (default true).
    pub use_gpu: bool,
}

impl Default for Par2CreateOptions {
    fn default() -> Self {
        Self {
            redundancy_percent: 10,
            block_count: None,
            block_size: None,
            recovery_block_count: None,
            use_gpu: true,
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

#[cfg(all(windows, not(test)))]
pub(super) const GPU_MIN_WORK: u128 = 32_000_000;
#[cfg(all(windows, test))]
pub(super) const GPU_MIN_WORK: u128 = 8_000_000;
#[cfg(all(windows, not(test)))]
pub(super) const GPU_MIN_TOTAL_BYTES: u64 = 256 * 1024 * 1024;
#[cfg(all(windows, test))]
pub(super) const GPU_MIN_TOTAL_BYTES: u64 = 1;
#[cfg(all(windows, not(test)))]
pub(super) const GPU_MIN_RECOVERY_BLOCKS: usize = 32;
#[cfg(all(windows, test))]
pub(super) const GPU_MIN_RECOVERY_BLOCKS: usize = 1;

fn emit_create_progress(
    progress: Option<&ProgressCallback>,
    done_units: u64,
    recovery_count: usize,
    slice_size: u64,
    gpu: bool,
) {
    let Some(cb) = progress else { return };
    let done = (done_units as usize).min(recovery_count);
    let suffix = if gpu { " (GPU)" } else { "" };
    cb(ProgressEvent {
        stage: "par2-create".to_string(),
        current_item: format!("recovery blocks {done}/{recovery_count}{suffix}"),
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

#[cfg(windows)]
#[allow(clippy::too_many_arguments)]
fn submit_create_gpu_chunk(
    acc: &mut hyperzip_win::gf16_gpu::Gf16Accumulator<'_>,
    chunk_buf: &[u8],
    chunk_count: usize,
    chunk_global_start: usize,
    start_exp: usize,
    rows: usize,
    total_slices: usize,
    recovery_count: usize,
    slice_size: u64,
    slice_usize: usize,
    constants: &[u16],
    t: &GfTables,
    tables: &mut Vec<u32>,
    tmp: &mut [u32; FACTOR_TABLE_U32S],
    slices_done: usize,
    progress: Option<&ProgressCallback>,
) -> HyperResult<bool> {
    tables.clear();
    for s in 0..chunk_count {
        let c = constants[chunk_global_start + s];
        for r in 0..rows {
            let factor = gf_factor(c, (start_exp + r) as u32, t);
            fill_factor_table(factor, t, tmp);
            tables.extend_from_slice(tmp);
        }
    }
    let done_units =
        start_exp as u64 + ((rows as u64 * slices_done as u64) / total_slices.max(1) as u64);
    let mut tick = || emit_create_progress(progress, done_units, recovery_count, slice_size, true);
    match acc.submit(
        &chunk_buf[..chunk_count * slice_usize],
        chunk_count,
        tables,
        &mut tick,
    ) {
        Ok(()) => {
            emit_create_progress(progress, done_units, recovery_count, slice_size, true);
            Ok(true)
        }
        Err(_) => Ok(false),
    }
}

#[cfg(windows)]
#[allow(clippy::too_many_arguments)]
fn try_generate_recovery_gpu(
    prepared: &[PreparedFile],
    constants: &[u16],
    total_slices: usize,
    recovery_count: usize,
    slice_size: u64,
    slice_usize: usize,
    t: &GfTables,
    cancel: &CancelToken,
    progress: Option<&ProgressCallback>,
) -> HyperResult<Option<Vec<Vec<u8>>>> {
    use hyperzip_win::gf16_gpu::Gf16Gpu;
    let total_bytes: u64 = prepared.iter().map(|p| p.size).sum();
    let work = total_slices as u128 * recovery_count as u128 * (slice_size / 2) as u128;
    if total_bytes < GPU_MIN_TOTAL_BYTES
        || recovery_count < GPU_MIN_RECOVERY_BLOCKS
        || work < GPU_MIN_WORK
    {
        return Ok(None);
    }
    let mut gpu = match Gf16Gpu::new() {
        Ok(g) => g,
        Err(_) => return Ok(None),
    };
    let batch_rows = (RECOVERY_BATCH_BYTES / slice_usize).max(1);
    let mut recovery: Vec<Vec<u8>> = Vec::with_capacity(recovery_count);
    let mut start_exp = 0usize;
    while start_exp < recovery_count {
        cancel.check()?;
        let rows = batch_rows.min(recovery_count - start_exp);
        let mut acc = match gpu.begin(rows, slice_usize, None) {
            Ok(a) => a,
            Err(_) => return Ok(None),
        };
        let chunk_cap = acc.max_chunk_slices();
        let mut chunk_buf = vec![0u8; chunk_cap * slice_usize];
        let mut tables: Vec<u32> = Vec::new();
        let mut tmp = [0u32; FACTOR_TABLE_U32S];
        let mut chunk_count = 0usize;
        let mut chunk_global_start = 0usize;
        let mut global_idx = 0usize;
        let mut slices_done = 0usize;
        for pf in prepared {
            if pf.slice_count == 0 {
                continue;
            }
            let mut f = match File::open(&pf.disk_path) {
                Ok(f) => f,
                Err(_) => return Ok(None),
            };
            let mut remaining = pf.size;
            for _ in 0..pf.slice_count {
                cancel.check()?;
                let want = remaining.min(slice_size) as usize;
                if chunk_count == 0 {
                    chunk_global_start = global_idx;
                }
                let off = chunk_count * slice_usize;
                let dst = &mut chunk_buf[off..off + slice_usize];
                if f.read_exact(&mut dst[..want]).is_err() {
                    return Ok(None);
                }
                if want < slice_usize {
                    dst[want..].fill(0);
                }
                remaining -= want as u64;
                global_idx += 1;
                slices_done += 1;
                chunk_count += 1;
                if chunk_count == chunk_cap {
                    let ok = submit_create_gpu_chunk(
                        &mut acc,
                        &chunk_buf,
                        chunk_count,
                        chunk_global_start,
                        start_exp,
                        rows,
                        total_slices,
                        recovery_count,
                        slice_size,
                        slice_usize,
                        constants,
                        t,
                        &mut tables,
                        &mut tmp,
                        slices_done,
                        progress,
                    )?;
                    if !ok {
                        return Ok(None);
                    }
                    chunk_count = 0;
                }
            }
        }
        if chunk_count > 0 {
            let ok = submit_create_gpu_chunk(
                &mut acc,
                &chunk_buf,
                chunk_count,
                chunk_global_start,
                start_exp,
                rows,
                total_slices,
                recovery_count,
                slice_size,
                slice_usize,
                constants,
                t,
                &mut tables,
                &mut tmp,
                slices_done,
                progress,
            )?;
            if !ok {
                return Ok(None);
            }
        }
        let done_units = (start_exp + rows) as u64;
        let mut tick =
            || emit_create_progress(progress, done_units, recovery_count, slice_size, true);
        let out = match acc.finish(&mut tick) {
            Ok(o) => o,
            Err(_) => return Ok(None),
        };
        for chunk in out.chunks_exact(slice_usize) {
            recovery.push(chunk.to_vec());
        }
        start_exp += rows;
        emit_create_progress(
            progress,
            (start_exp.min(recovery_count)) as u64,
            recovery_count,
            slice_size,
            true,
        );
    }
    Ok(Some(recovery))
}

#[cfg(not(windows))]
#[allow(clippy::too_many_arguments)]
fn try_generate_recovery_gpu(
    _prepared: &[PreparedFile],
    _constants: &[u16],
    _total_slices: usize,
    _recovery_count: usize,
    _slice_size: u64,
    _slice_usize: usize,
    _t: &GfTables,
    _cancel: &CancelToken,
    _progress: Option<&ProgressCallback>,
) -> HyperResult<Option<Vec<Vec<u8>>>> {
    Ok(None)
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
        let mut gpu_done = false;
        #[cfg(windows)]
        if opts.use_gpu {
            let gpu_result = try_generate_recovery_gpu(
                &prepared,
                &constants,
                total_slices,
                recovery_count,
                slice_size,
                slice_usize,
                t,
                cancel,
                progress,
            )?;
            if let Some(rec) = gpu_result {
                recovery = rec;
                gpu_done = true;
            }
        }
        let _ = &mut gpu_done;
        if !gpu_done {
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
