use super::md5::md5_bytes;
use super::packet::{PKT_MAGIC, TYPE_FILEDESC, TYPE_IFSC, TYPE_MAIN, TYPE_RECV};
use crate::error::{HyperError, HyperResult};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};

#[derive(Debug, Clone)]
pub(super) struct FileDescInfo {
    pub(super) md5_full: [u8; 16],
    pub(super) length: u64,
    pub(super) name: String,
}

#[derive(Debug, Clone, Copy)]
pub(super) struct SliceChecksum {
    pub(super) md5: [u8; 16],
    pub(super) crc32: u32,
}

#[derive(Default)]
pub(super) struct ParsedSet {
    pub(super) set_id: [u8; 16],
    pub(super) slice_size: u64,
    pub(super) main_file_ids: Vec<[u8; 16]>,
    pub(super) filedesc: HashMap<[u8; 16], FileDescInfo>,
    pub(super) ifsc: HashMap<[u8; 16], Vec<SliceChecksum>>,
    pub(super) recovery: BTreeMap<u32, Vec<u8>>,
    pub(super) damaged_packets: usize,
    pub(super) source_files: Vec<PathBuf>,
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
        } else if ptype == TYPE_RECV && body.len() >= 4 {
            let exp = u32::from_le_bytes(body[0..4].try_into().unwrap());
            let data = body[4..].to_vec();
            set.recovery.entry(exp).or_insert(data);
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
            if (nl == format!("{base_lower}.par2")
                || (nl.starts_with(&format!("{base_lower}.vol")) && nl.ends_with(".par2")))
                && seen.insert(nl)
            {
                found.push(e.path());
            }
        }
    }
    Ok(found)
}

pub(super) fn load_par2_set(par2_path: &Path) -> HyperResult<ParsedSet> {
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
