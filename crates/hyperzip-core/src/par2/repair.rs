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
