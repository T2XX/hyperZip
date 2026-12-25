#[cfg(windows)]
use super::create::{GPU_MIN_RECOVERY_BLOCKS, GPU_MIN_TOTAL_BYTES, GPU_MIN_WORK};
#[cfg(windows)]
use super::gf::{fill_factor_table, GfTables, FACTOR_TABLE_U32S};
use super::gf::{gf_factor, gf_tables, input_constants, invert_gf_matrix, xor_mul_slice};
use super::md5::md5_file;
use super::parse::load_par2_set;
use super::verify::analyze_set;
use crate::error::{HyperError, HyperResult};
use crate::security::{sanitize_archive_path, SecurityPolicy};
use crate::types::{CancelToken, ProgressCallback, ProgressEvent};
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use std::fs::File;
use std::io::{BufWriter, Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::time::Instant;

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

fn emit_repair_event(
    progress: Option<&ProgressCallback>,
    current_item: String,
    done: usize,
    total: usize,
    slice_size: u64,
) {
    let Some(cb) = progress else { return };
    cb(ProgressEvent {
        stage: "par2-repair".to_string(),
        current_item,
        processed_entries: done,
        total_entries: total,
        processed_bytes: (done as u64).saturating_mul(slice_size),
        total_bytes: (total as u64).saturating_mul(slice_size),
        speed_bytes_per_sec: 0.0,
        percent: done as f32 / total.max(1) as f32 * 100.0,
        current_volume: 0,
        total_volumes: 0,
    });
}

#[cfg(windows)]
#[allow(clippy::too_many_arguments)]
fn submit_rhs_gpu_chunk(
    acc: &mut hyperzip_win::gf16_gpu::Gf16Accumulator<'_>,
    chunk_buf: &[u8],
    chunk_count: usize,
    chunk_global: &[usize],
    exponents: &[u32],
    constants: &[u16],
    t: &GfTables,
    tables: &mut Vec<u32>,
    tmp: &mut [u32; FACTOR_TABLE_U32S],
    processed: usize,
    total_slices: usize,
    slice_size: u64,
    slice_usize: usize,
    progress: Option<&ProgressCallback>,
) -> HyperResult<bool> {
    tables.clear();
    for &gi in chunk_global {
        let c = constants[gi];
        for &e in exponents {
            let factor = gf_factor(c, e, t);
            fill_factor_table(factor, t, tmp);
            tables.extend_from_slice(&tmp[..]);
        }
    }
    let mut tick = || {
        emit_repair_event(
            progress,
            format!("{processed}/{total_slices} slices (GPU)"),
            processed,
            total_slices,
            slice_size,
        );
    };
    match acc.submit(
        &chunk_buf[..chunk_count * slice_usize],
        chunk_count,
        tables,
        &mut tick,
    ) {
        Ok(()) => {
            emit_repair_event(
                progress,
                format!("{processed}/{total_slices} slices (GPU)"),
                processed,
                total_slices,
                slice_size,
            );
            Ok(true)
        }
        Err(_) => Ok(false),
    }
}

#[cfg(windows)]
#[allow(clippy::too_many_arguments)]
fn try_build_rhs_gpu(
    files: &[super::verify::FileAnalysis],
    missing_set: &HashSet<(usize, usize)>,
    global_of: &[(usize, usize)],
    exponents: &[u32],
    init_rows: &[Vec<u8>],
    slice_size: u64,
    slice_usize: usize,
    constants: &[u16],
    t: &GfTables,
    cancel: &CancelToken,
    progress: Option<&ProgressCallback>,
) -> HyperResult<Option<Vec<Vec<u8>>>> {
    use hyperzip_win::gf16_gpu::Gf16Gpu;
    let n = exponents.len();
    let total_bytes: u64 = files.iter().map(|f| f.info.length).sum();
    let present = global_of
        .iter()
        .filter(|g| !missing_set.contains(g))
        .count();
    let work = present as u128 * n as u128 * (slice_size / 2) as u128;
    if n == 0
        || total_bytes < GPU_MIN_TOTAL_BYTES
        || n < GPU_MIN_RECOVERY_BLOCKS
        || work < GPU_MIN_WORK
    {
        return Ok(None);
    }
    if init_rows.len() != n || init_rows.iter().any(|r| r.len() != slice_usize) {
        return Ok(None);
    }
    let mut init = Vec::with_capacity(n * slice_usize);
    for row in init_rows {
        init.extend_from_slice(row);
    }
    let mut gpu = match Gf16Gpu::new() {
        Ok(g) => g,
        Err(_) => return Ok(None),
    };
    let mut acc = match gpu.begin(n, slice_usize, Some(&init)) {
        Ok(a) => a,
        Err(_) => return Ok(None),
    };
    let cap = acc.max_chunk_slices();
    let mut chunk_buf = vec![0u8; cap * slice_usize];
    let mut chunk_global: Vec<usize> = Vec::with_capacity(cap);
    let mut tables: Vec<u32> = Vec::new();
    let mut tmp = [0u32; FACTOR_TABLE_U32S];
    let mut chunk_count = 0usize;
    let mut processed = 0usize;
    let mut handles: Vec<Option<File>> = files
        .iter()
        .map(|fa| {
            if fa.exists {
                File::open(&fa.disk_path).ok()
            } else {
                None
            }
        })
        .collect();
    let total_slices = global_of.len();
    for (gi, &(fi, si)) in global_of.iter().enumerate() {
        cancel.check()?;
        processed += 1;
        if missing_set.contains(&(fi, si)) {
            continue;
        }
        let fa = &files[fi];
        let Some(fh) = handles[fi].as_mut() else {
            continue;
        };
        let offset = (si as u64).saturating_mul(slice_size);
        let want = (fa.info.length - offset).min(slice_size) as usize;
        let off = chunk_count * slice_usize;
        let dst = &mut chunk_buf[off..off + slice_usize];
        if fh.seek(SeekFrom::Start(offset)).is_err() || fh.read_exact(&mut dst[..want]).is_err() {
            return Ok(None);
        }
        if want < slice_usize {
            dst[want..].fill(0);
        }
        chunk_global.push(gi);
        chunk_count += 1;
        if chunk_count == cap {
            let ok = submit_rhs_gpu_chunk(
                &mut acc,
                &chunk_buf,
                chunk_count,
                &chunk_global,
                exponents,
                constants,
                t,
                &mut tables,
                &mut tmp,
                processed,
                total_slices,
                slice_size,
                slice_usize,
                progress,
            )?;
            if !ok {
                return Ok(None);
            }
            chunk_count = 0;
            chunk_global.clear();
        }
    }
    if chunk_count > 0 {
        let ok = submit_rhs_gpu_chunk(
            &mut acc,
            &chunk_buf,
            chunk_count,
            &chunk_global,
            exponents,
            constants,
            t,
            &mut tables,
            &mut tmp,
            processed,
            total_slices,
            slice_size,
            slice_usize,
            progress,
        )?;
        if !ok {
            return Ok(None);
        }
    }
    let done = total_slices;
    let mut tick = || {
        emit_repair_event(
            progress,
            format!("{done}/{total_slices} slices (GPU)"),
            done,
            total_slices,
            slice_size,
        );
    };
    let out = match acc.finish(&mut tick) {
        Ok(o) => o,
        Err(_) => return Ok(None),
    };
    if out.len() != n * slice_usize {
        return Ok(None);
    }
    let rows: Vec<Vec<u8>> = out.chunks_exact(slice_usize).map(|c| c.to_vec()).collect();
    emit_repair_event(
        progress,
        format!("{done}/{total_slices} slices (GPU)"),
        done,
        total_slices,
        slice_size,
    );
    Ok(Some(rows))
}

#[cfg(windows)]
fn try_solve_gpu(
    rhs: &[Vec<u8>],
    inv: &[Vec<u16>],
    slice_size: u64,
    slice_usize: usize,
    t: &GfTables,
    cancel: &CancelToken,
    progress: Option<&ProgressCallback>,
) -> HyperResult<Option<Vec<Vec<u8>>>> {
    use hyperzip_win::gf16_gpu::Gf16Gpu;
    let n = rhs.len();
    let work = n as u128 * n as u128 * (slice_size / 2) as u128;
    if n == 0
        || inv.len() != n
        || n < GPU_MIN_RECOVERY_BLOCKS
        || work < GPU_MIN_WORK
        || rhs.iter().any(|r| r.len() != slice_usize)
    {
        return Ok(None);
    }
    let mut gpu = match Gf16Gpu::new() {
        Ok(g) => g,
        Err(_) => return Ok(None),
    };
    let mut acc = match gpu.begin(n, slice_usize, None) {
        Ok(a) => a,
        Err(_) => return Ok(None),
    };
    let cap = acc.max_chunk_slices();
    let mut chunk_buf = vec![0u8; cap * slice_usize];
    let mut tables: Vec<u32> = Vec::new();
    let mut tmp = [0u32; FACTOR_TABLE_U32S];
    let mut start = 0usize;
    while start < n {
        cancel.check()?;
        let cnt = cap.min(n - start);
        for (k, row) in rhs[start..start + cnt].iter().enumerate() {
            chunk_buf[k * slice_usize..(k + 1) * slice_usize].copy_from_slice(row);
        }
        tables.clear();
        for src in 0..cnt {
            let r = start + src;
            for row in inv.iter().take(n) {
                fill_factor_table(row[r], t, &mut tmp);
                tables.extend_from_slice(&tmp);
            }
        }
        let done = start + cnt;
        let mut tick = || {
            emit_repair_event(
                progress,
                format!("solving {done}/{n} slices (GPU)"),
                done,
                n,
                slice_size,
            );
        };
        if acc
            .submit(&chunk_buf[..cnt * slice_usize], cnt, &tables, &mut tick)
            .is_err()
        {
            return Ok(None);
        }
        start += cnt;
    }
    let mut tick = || {
        emit_repair_event(
            progress,
            format!("solving {n}/{n} slices (GPU)"),
            n,
            n,
            slice_size,
        );
    };
    let out = match acc.finish(&mut tick) {
        Ok(o) => o,
        Err(_) => return Ok(None),
    };
    if out.len() != n * slice_usize {
        return Ok(None);
    }
    let rows: Vec<Vec<u8>> = out.chunks_exact(slice_usize).map(|c| c.to_vec()).collect();
    emit_repair_event(
        progress,
        format!("solving {n}/{n} slices (GPU)"),
        n,
        n,
        slice_size,
    );
    Ok(Some(rows))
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
    let exponents: Vec<u32> = set.recovery.keys().take(need_slices).copied().collect();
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
        let mut rhs: Vec<Vec<u8>> = exponents.iter().map(|e| set.recovery[e].clone()).collect();
        #[cfg(windows)]
        let gpu_rhs = try_build_rhs_gpu(
            &analysis.files,
            &missing_set,
            &global_of,
            &exponents,
            &rhs,
            slice_size,
            slice_usize,
            &constants,
            t,
            cancel,
            progress,
        )?;
        #[cfg(not(windows))]
        let gpu_rhs: Option<Vec<Vec<u8>>> = None;
        if let Some(gpu_rhs) = gpu_rhs {
            rhs = gpu_rhs;
        } else {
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
        }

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
        #[cfg(windows)]
        let gpu_solved = try_solve_gpu(&rhs, &inv, slice_size, slice_usize, t, cancel, progress)?;
        #[cfg(not(windows))]
        let gpu_solved: Option<Vec<Vec<u8>>> = None;
        if let Some(rows) = gpu_solved {
            for ((fi, si), slice) in missing.iter().copied().zip(rows) {
                rebuilt.insert((fi, si), slice);
            }
        } else {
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
