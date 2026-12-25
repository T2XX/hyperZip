use super::md5::{md5_bytes, md5_file};
use super::parse::{load_par2_set, FileDescInfo, ParsedSet, SliceChecksum};
use crate::error::{HyperError, HyperResult};
use crate::security::{sanitize_archive_path, SecurityPolicy};
use serde::{Deserialize, Serialize};
use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};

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

pub(super) struct FileAnalysis {
    pub(super) info: FileDescInfo,
    file_id: [u8; 16],
    pub(super) disk_path: PathBuf,
    pub(super) exists: bool,
    full_ok: bool,
    pub(super) intact: Vec<bool>,
}

impl FileAnalysis {
    pub(super) fn complete(&self) -> bool {
        self.full_ok && self.intact.iter().all(|&b| b)
    }
    fn intact_count(&self) -> usize {
        self.intact.iter().filter(|&&b| b).count()
    }
}

pub(super) struct SetAnalysis {
    pub(super) files: Vec<FileAnalysis>,
    pub(super) total_slices: usize,
    intact_slices: usize,
    pub(super) missing: Vec<(usize, usize)>, // (file_idx, slice_idx)
    pub(super) recovery_available: usize,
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

pub(super) fn analyze_set(set: &ParsedSet, base_dir: &Path) -> HyperResult<SetAnalysis> {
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
            HyperError::CorruptedArchive(format!("PAR2 set is missing IFSC for '{}'", info.name))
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
            scan_slices(&disk_path, info, checks, set.slice_size)?
        } else {
            vec![false; expected_slices]
        };
        let full_ok = exists
            && std::fs::metadata(&disk_path)
                .map(|m| m.len())
                .unwrap_or(u64::MAX)
                == info.length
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
    for (i, slot) in out.iter_mut().enumerate() {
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
            *slot = chk.md5 == md5 && chk.crc32 == crc;
        }
    }
    Ok(out)
}
