//! Split Volume Compression (`.001`, `.002`, ...) and Zero-Temp-File Multi-Volume Reader (PRD Section 4.3.2).

use crate::error::{HyperError, HyperResult};
use serde::{Deserialize, Serialize};
use std::fs::File;
use std::io::{self, Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};

/// Preset volume sizes (PRD Section 4.3.2).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum VolumePreset {
    Mb100,
    Mb500,
    Gb2,
    Gb4,
    /// FAT32 max single file size (4 GiB - 1 MiB safety margin).
    Fat32,
    Custom(u64),
}

impl VolumePreset {
    pub fn bytes(&self) -> u64 {
        match self {
            Self::Mb100 => 100 * 1024 * 1024,
            Self::Mb500 => 500 * 1024 * 1024,
            Self::Gb2 => 2 * 1024 * 1024 * 1024,
            Self::Gb4 => 4 * 1024 * 1024 * 1024,
            Self::Fat32 => 4095 * 1024 * 1024,
            Self::Custom(b) => *b,
        }
    }

    pub fn parse_size_str(s: &str) -> HyperResult<u64> {
        let lower = s.trim().to_ascii_lowercase();
        if lower == "fat32" {
            return Ok(Self::Fat32.bytes());
        }
        let (num_part, mult) =
            if let Some(n) = lower.strip_suffix("gb").or_else(|| lower.strip_suffix('g')) {
                (n, 1024u64 * 1024 * 1024)
            } else if let Some(n) = lower.strip_suffix("mb").or_else(|| lower.strip_suffix('m')) {
                (n, 1024u64 * 1024)
            } else if let Some(n) = lower.strip_suffix("kb").or_else(|| lower.strip_suffix('k')) {
                (n, 1024u64)
            } else if let Some(n) = lower.strip_suffix('b') {
                (n, 1u64)
            } else {
                (lower.as_str(), 1u64)
            };
        let val: u64 = num_part.trim().parse().map_err(|_| {
            HyperError::InvalidArgument(format!("Invalid volume size specification: '{s}'"))
        })?;
        if val == 0 {
            return Err(HyperError::InvalidArgument(
                "Volume size must be greater than zero".into(),
            ));
        }
        Ok(val.saturating_mul(mult))
    }
}

/// Split an archive file into numbered volumes (`archive.7z.001`, `archive.7z.002`, ...)
/// using NTFS preallocation for optimal sequential NVMe throughput.
pub fn split_file(
    source: &Path,
    volume_size: u64,
    remove_source: bool,
) -> HyperResult<Vec<PathBuf>> {
    if volume_size == 0 {
        return Err(HyperError::InvalidArgument(
            "Volume size must be > 0".into(),
        ));
    }

    let mut src = hyperzip_win::fs_io::open_sequential_read(source)?;
    let total_size = src.metadata()?.len();
    let mut volumes = Vec::new();
    let mut buf = vec![0u8; 1024 * 1024]; // 1 MiB bounded I/O buffer
    let mut remaining_total = total_size;
    let mut part_idx = 1usize;

    while remaining_total > 0 || part_idx == 1 {
        let part_len = remaining_total.min(volume_size);
        let mut vol_os = source.as_os_str().to_os_string();
        vol_os.push(format!(".{part_idx:03}"));
        let vol_path = PathBuf::from(vol_os);

        let mut dst = hyperzip_win::fs_io::create_preallocated_file(&vol_path, part_len)?;
        let mut left_in_part = part_len;
        while left_in_part > 0 {
            let chunk = (left_in_part as usize).min(buf.len());
            let n = src.read(&mut buf[..chunk])?;
            if n == 0 {
                break;
            }
            dst.write_all(&buf[..n])?;
            left_in_part -= n as u64;
            remaining_total -= n as u64;
        }
        dst.flush()?;
        volumes.push(vol_path);
        part_idx += 1;
        if remaining_total == 0 {
            break;
        }
    }

    drop(src);
    if remove_source {
        let _ = std::fs::remove_file(source);
    }

    Ok(volumes)
}

/// Discover all contiguous volumes belonging to `first_volume`:
/// - Numeric split sets: `foo.zip.001`, `foo.zip.002`, ...
/// - RAR5 modern sets: `foo.part1.rar`, `foo.part2.rar`, ... (or zero-padded `part01.rar`, `part001.rar`)
/// - RAR legacy sets: `foo.rar`, `foo.r00`, `foo.r01`, ...
pub fn discover_volumes(path: &Path) -> Vec<PathBuf> {
    let name = match path.file_name().and_then(|n| n.to_str()) {
        Some(n) => n,
        None => return vec![path.to_path_buf()],
    };
    let parent = path.parent().unwrap_or_else(|| Path::new("."));
    let lower = name.to_ascii_lowercase();

    // 1. Match `<base>.001` .. `<base>.9999`
    if let Some(dot) = name.rfind('.') {
        let suffix = &name[dot + 1..];
        if suffix.len() == 3 && suffix.chars().all(|c| c.is_ascii_digit()) {
            let base = &name[..dot];
            let mut list = Vec::new();
            for i in 1..=9999 {
                let candidate = parent.join(format!("{base}.{i:03}"));
                if candidate.exists() {
                    list.push(candidate);
                } else {
                    break;
                }
            }
            if !list.is_empty() {
                return list;
            }
        }
    }

    // 2. Match RAR5 `<base>.part1.rar`, `<base>.part01.rar`, `<base>.part001.rar`, ...
    if lower.ends_with(".rar") {
        let without_rar = &name[..name.len() - 4];
        if let Some(dot) = without_rar.rfind('.') {
            let tag = &without_rar[dot + 1..];
            let tag_lower = tag.to_ascii_lowercase();
            if let Some(digits) = tag_lower.strip_prefix("part") {
                if !digits.is_empty() && digits.chars().all(|c| c.is_ascii_digit()) {
                    let base = &without_rar[..dot];
                    let pad = digits.len();
                    let mut list = Vec::new();
                    for i in 1..=9999 {
                        let candidate = if pad > 1 {
                            parent.join(format!("{base}.part{i:0pad$}.rar"))
                        } else {
                            parent.join(format!("{base}.part{i}.rar"))
                        };
                        if candidate.exists() {
                            list.push(candidate);
                        } else {
                            break;
                        }
                    }
                    if !list.is_empty() {
                        return list;
                    }
                }
            }
        }

        // 3. Match legacy RAR `<base>.rar`, `<base>.r00`, `<base>.r01`, ...
        let base = &name[..name.len() - 4];
        let r00 = parent.join(format!("{base}.r00"));
        if r00.exists() {
            let mut list = vec![path.to_path_buf()];
            for i in 0..=99 {
                let candidate = parent.join(format!("{base}.r{i:02}"));
                if candidate.exists() {
                    list.push(candidate);
                } else {
                    break;
                }
            }
            return list;
        }
    }

    // 4. Match if user opened `.r00` directly
    if let Some(dot) = lower.rfind('.') {
        let ext = &lower[dot + 1..];
        if ext.len() == 3 && ext.starts_with('r') && ext[1..].chars().all(|c| c.is_ascii_digit()) {
            let base = &name[..dot];
            let first = parent.join(format!("{base}.rar"));
            let mut list = Vec::new();
            if first.exists() {
                list.push(first);
            }
            for i in 0..=99 {
                let candidate = parent.join(format!("{base}.r{i:02}"));
                if candidate.exists() {
                    list.push(candidate);
                } else {
                    break;
                }
            }
            if !list.is_empty() {
                return list;
            }
        }
    }

    vec![path.to_path_buf()]
}

/// Recombine numbered volumes back into a single file.
pub fn join_volumes(first_volume: &Path, output: &Path) -> HyperResult<u64> {
    let vols = discover_volumes(first_volume);
    if vols.is_empty() {
        return Err(HyperError::InvalidArgument("No volumes found".into()));
    }
    let total_size: u64 = vols
        .iter()
        .map(|p| std::fs::metadata(p).map(|m| m.len()).unwrap_or(0))
        .sum();
    let mut dst = hyperzip_win::fs_io::create_preallocated_file(output, total_size)?;
    let mut buf = vec![0u8; 1024 * 1024];
    let mut written = 0u64;

    for vol in &vols {
        let mut src = hyperzip_win::fs_io::open_sequential_read(vol)?;
        loop {
            let n = src.read(&mut buf)?;
            if n == 0 {
                break;
            }
            dst.write_all(&buf[..n])?;
            written += n as u64;
        }
    }
    dst.flush()?;
    Ok(written)
}

/// Virtual `Read + Seek` stream over a sequence of split volume files (`.001`, `.002`, ...)
/// with zero temporary file concatenation on disk.
pub struct MultiVolumeReader {
    volumes: Vec<VolumeSegment>,
    total_len: u64,
    pos: u64,
    current_idx: usize,
    current_file: Option<File>,
}

struct VolumeSegment {
    path: PathBuf,
    start_offset: u64,
    len: u64,
}

/// Discover all contiguous volumes belonging to `first_volume`, returning an
/// error with `"missing split volume '<expected_path>'"` if a numbering gap is
/// detected (e.g. `.001` and `.003` exist, so `.002` is missing).
pub fn discover_volumes_checked(path: &Path) -> io::Result<Vec<PathBuf>> {
    let name = match path.file_name().and_then(|n| n.to_str()) {
        Some(n) => n,
        None => return Ok(vec![path.to_path_buf()]),
    };
    let parent = path.parent().unwrap_or_else(|| Path::new("."));
    let lower = name.to_ascii_lowercase();

    // 1. Check `<base>.001` .. `<base>.9999` for gaps
    if let Some(dot) = name.rfind('.') {
        let suffix = &name[dot + 1..];
        if suffix.len() == 3 && suffix.chars().all(|c| c.is_ascii_digit()) {
            let base = &name[..dot];
            let mut present_indices: Vec<usize> = Vec::new();
            if let Ok(rd) = std::fs::read_dir(parent) {
                let prefix = format!("{base}.").to_ascii_lowercase();
                for entry in rd.flatten() {
                    let fname = entry.file_name().to_string_lossy().to_string();
                    let fname_lower = fname.to_ascii_lowercase();
                    if let Some(rest) = fname_lower.strip_prefix(&prefix) {
                        if rest.len() == 3 && rest.chars().all(|c| c.is_ascii_digit()) {
                            if let Ok(n) = rest.parse::<usize>() {
                                if n >= 1 {
                                    present_indices.push(n);
                                }
                            }
                        }
                    }
                }
            }
            if let Some(&max_idx) = present_indices.iter().max() {
                let mut list = Vec::with_capacity(max_idx);
                for i in 1..=max_idx {
                    let candidate = parent.join(format!("{base}.{i:03}"));
                    if candidate.exists() {
                        list.push(candidate);
                    } else {
                        return Err(io::Error::new(
                            io::ErrorKind::NotFound,
                            format!(
                                "missing split volume '{}' (expected part {i}/{max_idx} of {})",
                                candidate.display(),
                                path.display()
                            ),
                        ));
                    }
                }
                return Ok(list);
            }
        }
    }

    // 2. Check RAR5 `<base>.part1.rar`, `<base>.part01.rar`, ... for gaps
    if lower.ends_with(".rar") {
        let without_rar = &name[..name.len() - 4];
        if let Some(dot) = without_rar.rfind('.') {
            let tag_lower = without_rar[dot + 1..].to_ascii_lowercase();
            if let Some(digits) = tag_lower.strip_prefix("part") {
                if !digits.is_empty() && digits.chars().all(|c| c.is_ascii_digit()) {
                    let base = &without_rar[..dot];
                    let pad = digits.len();
                    let mut present_indices: Vec<usize> = Vec::new();
                    if let Ok(rd) = std::fs::read_dir(parent) {
                        let prefix = format!("{base}.part").to_ascii_lowercase();
                        for entry in rd.flatten() {
                            let fname_lower =
                                entry.file_name().to_string_lossy().to_ascii_lowercase();
                            if let Some(rest) = fname_lower
                                .strip_prefix(&prefix)
                                .and_then(|s| s.strip_suffix(".rar"))
                            {
                                if !rest.is_empty() && rest.chars().all(|c| c.is_ascii_digit()) {
                                    if let Ok(n) = rest.parse::<usize>() {
                                        if n >= 1 {
                                            present_indices.push(n);
                                        }
                                    }
                                }
                            }
                        }
                    }
                    if let Some(&max_idx) = present_indices.iter().max() {
                        let mut list = Vec::with_capacity(max_idx);
                        for i in 1..=max_idx {
                            let candidate = if pad > 1 {
                                parent.join(format!("{base}.part{i:0pad$}.rar"))
                            } else {
                                parent.join(format!("{base}.part{i}.rar"))
                            };
                            if candidate.exists() {
                                list.push(candidate);
                            } else {
                                return Err(io::Error::new(
                                    io::ErrorKind::NotFound,
                                    format!(
                                        "missing split volume '{}' (expected part {i}/{max_idx} of {})",
                                        candidate.display(),
                                        path.display()
                                    ),
                                ));
                            }
                        }
                        return Ok(list);
                    }
                }
            }
        }
    }

    Ok(discover_volumes(path))
}

impl MultiVolumeReader {
    pub fn open(first_or_any_volume: &Path) -> io::Result<Self> {
        let paths = discover_volumes_checked(first_or_any_volume)?;
        let mut volumes = Vec::with_capacity(paths.len());
        let mut offset = 0u64;
        for p in &paths {
            let len = match std::fs::metadata(p) {
                Ok(m) => m.len(),
                Err(e) => {
                    return Err(io::Error::new(
                        e.kind(),
                        format!(
                            "missing split volume '{}' (expected next part of {first_or_any_volume:?})",
                            p.display()
                        ),
                    ));
                }
            };
            volumes.push(VolumeSegment {
                path: p.clone(),
                start_offset: offset,
                len,
            });
            offset += len;
        }
        let first_file = if !volumes.is_empty() {
            Some(hyperzip_win::fs_io::open_sequential_read(&volumes[0].path)?)
        } else {
            None
        };
        Ok(Self {
            volumes,
            total_len: offset,
            pos: 0,
            current_idx: 0,
            current_file: first_file,
        })
    }

    pub fn volume_count(&self) -> usize {
        self.volumes.len()
    }

    pub fn total_len(&self) -> u64 {
        self.total_len
    }

    /// Index (0-based) of the volume file currently serving reads. Useful for
    /// "正在读取第 X/N 卷" progress display. Resolved lazily on first read.
    pub fn current_volume_index(&self) -> usize {
        self.current_idx.min(self.volumes.len().saturating_sub(1))
    }

    /// Snapshot of the discovered volume paths, in order.
    pub fn volume_paths(&self) -> Vec<PathBuf> {
        self.volumes.iter().map(|v| v.path.clone()).collect()
    }

    fn locate_segment(&mut self, global_pos: u64) -> io::Result<Option<(usize, u64)>> {
        if global_pos >= self.total_len {
            return Ok(None);
        }
        let idx = self
            .volumes
            .partition_point(|seg| seg.start_offset + seg.len <= global_pos);
        if idx >= self.volumes.len() {
            return Ok(None);
        }
        let local_offset = global_pos - self.volumes[idx].start_offset;
        if self.current_idx != idx || self.current_file.is_none() {
            self.current_file = Some(hyperzip_win::fs_io::open_sequential_read(
                &self.volumes[idx].path,
            )?);
            self.current_idx = idx;
        }
        if let Some(ref mut f) = self.current_file {
            f.seek(SeekFrom::Start(local_offset))?;
        }
        Ok(Some((idx, local_offset)))
    }
}

impl Read for MultiVolumeReader {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        if buf.is_empty() || self.pos >= self.total_len {
            return Ok(0);
        }
        let Some((idx, local_offset)) = self.locate_segment(self.pos)? else {
            return Ok(0);
        };
        let remaining_in_seg = (self.volumes[idx].len - local_offset) as usize;
        let to_read = buf.len().min(remaining_in_seg);
        let n = self
            .current_file
            .as_mut()
            .unwrap()
            .read(&mut buf[..to_read])?;
        self.pos += n as u64;
        Ok(n)
    }
}

impl Seek for MultiVolumeReader {
    fn seek(&mut self, style: SeekFrom) -> io::Result<u64> {
        let new_pos: i128 = match style {
            SeekFrom::Start(p) => p as i128,
            SeekFrom::End(delta) => (self.total_len as i128) + (delta as i128),
            SeekFrom::Current(delta) => (self.pos as i128) + (delta as i128),
        };
        if new_pos < 0 {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "Cannot seek before start of multi-volume stream",
            ));
        }
        self.pos = new_pos as u64;
        Ok(self.pos)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn discover_volumes_checked_detects_missing_gap() {
        let dir = tempfile::tempdir().unwrap();
        let v1 = dir.path().join("archive.7z.001");
        let v3 = dir.path().join("archive.7z.003");
        std::fs::write(&v1, b"part1").unwrap();
        std::fs::write(&v3, b"part3").unwrap();

        let err = discover_volumes_checked(&v1).unwrap_err();
        let msg = err.to_string();
        assert!(
            msg.contains("missing split volume"),
            "unexpected err: {msg}"
        );
        assert!(msg.contains("archive.7z.002"), "unexpected err: {msg}");
    }

    #[test]
    fn discover_volumes_checked_accepts_contiguous_set() {
        let dir = tempfile::tempdir().unwrap();
        let v1 = dir.path().join("archive.zip.001");
        let v2 = dir.path().join("archive.zip.002");
        let v3 = dir.path().join("archive.zip.003");
        std::fs::write(&v1, b"1").unwrap();
        std::fs::write(&v2, b"2").unwrap();
        std::fs::write(&v3, b"3").unwrap();

        let list = discover_volumes_checked(&v1).unwrap();
        assert_eq!(list.len(), 3);
    }

    #[test]
    fn discover_volumes_checked_detects_rar_part_gap() {
        let dir = tempfile::tempdir().unwrap();
        let p1 = dir.path().join("data.part1.rar");
        let p3 = dir.path().join("data.part3.rar");
        std::fs::write(&p1, b"1").unwrap();
        std::fs::write(&p3, b"3").unwrap();

        let err = discover_volumes_checked(&p1).unwrap_err();
        let msg = err.to_string();
        assert!(
            msg.contains("missing split volume"),
            "unexpected err: {msg}"
        );
        assert!(msg.contains("data.part2.rar"), "unexpected err: {msg}");
    }
}
