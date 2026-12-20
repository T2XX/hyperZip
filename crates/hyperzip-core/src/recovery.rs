//! Reed-Solomon Error-Correcting Recovery Records (`.hrr`) (PRD Section 4.3.2).
//!
//! Protects archives against bit flips, sector corruption, or partial transmission damage.
//! Uses GF(2^8) Reed-Solomon erasure coding (`reed-solomon-erasure`) + per-shard BLAKE3 hashes
//! to pinpoint and mathematically reconstruct damaged shards automatically.

use crate::error::{HyperError, HyperResult};
use reed_solomon_erasure::galois_8::ReedSolomon;
use serde::{Deserialize, Serialize};
use std::fs::{File, OpenOptions};
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};

const HRR_MAGIC: &[u8; 4] = b"HZRR";
const HRR_VERSION: u32 = 2;

/// Default data shards per Reed-Solomon stripe (K = 20, so M = 2..10 parity shards -> 10%..50% redundancy).
const DEFAULT_DATA_SHARDS: usize = 20;
const MIN_SHARD_SIZE: usize = 4096;
const MAX_SHARD_SIZE: usize = 256 * 1024;

#[derive(Debug, Clone, Serialize, Deserialize)]
struct HrrHeader {
    version: u32,
    original_size: u64,
    original_blake3: String,
    shard_size: usize,
    data_shards: usize,
    parity_shards: usize,
    stripe_count: usize,
    /// For each stripe: `data_shards + parity_shards` BLAKE3 hashes (32 bytes each -> hex).
    stripe_shard_hashes: Vec<Vec<String>>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RecoveryCreateReport {
    pub archive_path: PathBuf,
    pub recovery_path: PathBuf,
    pub original_size: u64,
    pub recovery_size: u64,
    pub redundancy_percent: u8,
    pub data_shards_per_stripe: usize,
    pub parity_shards_per_stripe: usize,
    pub stripe_count: usize,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RecoveryVerifyReport {
    pub archive_path: PathBuf,
    pub recovery_path: PathBuf,
    pub intact: bool,
    pub repairable: bool,
    pub damaged_data_shards: usize,
    pub damaged_parity_shards: usize,
    pub unrepairable_stripes: usize,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RecoveryRepairReport {
    pub archive_path: PathBuf,
    pub recovery_path: PathBuf,
    pub repaired_shards: usize,
    pub verified_blake3_ok: bool,
}

/// Default sidecar path for a given archive (e.g. `backup.7z` -> `backup.7z.hrr`).
pub fn default_recovery_path(archive_path: &Path) -> PathBuf {
    let mut name = archive_path.as_os_str().to_os_string();
    name.push(".hrr");
    PathBuf::from(name)
}

/// Create a Reed-Solomon recovery record (`.hrr`) for `archive_path`.
/// `redundancy_percent` is clamped to `5..=50`.
pub fn create_recovery_record(
    archive_path: &Path,
    redundancy_percent: u8,
    out_hrr_path: Option<&Path>,
) -> HyperResult<RecoveryCreateReport> {
    let hrr_path = out_hrr_path
        .map(PathBuf::from)
        .unwrap_or_else(|| default_recovery_path(archive_path));

    let redundancy = redundancy_percent.clamp(5, 50);
    let data_shards = DEFAULT_DATA_SHARDS;
    let parity_shards = (((data_shards as f64) * (redundancy as f64) / 100.0).ceil() as usize)
        .clamp(1, 20);

    let mut src = File::open(archive_path)?;
    let original_size = src.metadata()?.len();
    if original_size == 0 {
        return Err(HyperError::InvalidArgument(
            "Cannot create recovery record for an empty file".into(),
        ));
    }

    // Choose shard size balanced for file size (small files get 4 KiB shards, huge files up to 256 KiB)
    let ideal_shard = ((original_size as usize) / (data_shards * 4)).max(MIN_SHARD_SIZE);
    let shard_size = ideal_shard.clamp(MIN_SHARD_SIZE, MAX_SHARD_SIZE);
    let stripe_data_bytes = (shard_size * data_shards) as u64;
    let stripe_count = original_size.div_ceil(stripe_data_bytes) as usize;

    let rs = ReedSolomon::new(data_shards, parity_shards)
        .map_err(|e| HyperError::RecoveryFailed(format!("ReedSolomon init failed: {e}")))?;

    let mut full_hasher = blake3::Hasher::new();
    let mut stripe_hashes = Vec::with_capacity(stripe_count);
    let mut all_parity_bytes: Vec<u8> = Vec::with_capacity(stripe_count * parity_shards * shard_size);

    let mut raw_buf = vec![0u8; shard_size * data_shards];
    let mut remaining = original_size;

    for _stripe in 0..stripe_count {
        let to_read = (remaining as usize).min(raw_buf.len());
        raw_buf.fill(0);
        src.read_exact(&mut raw_buf[..to_read])?;
        full_hasher.update(&raw_buf[..to_read]);
        remaining -= to_read as u64;

        let mut shards: Vec<Vec<u8>> = Vec::with_capacity(data_shards + parity_shards);
        for d in 0..data_shards {
            let start = d * shard_size;
            shards.push(raw_buf[start..start + shard_size].to_vec());
        }
        for _ in 0..parity_shards {
            shards.push(vec![0u8; shard_size]);
        }

        rs.encode(&mut shards)
            .map_err(|e| HyperError::RecoveryFailed(format!("RS encode failed: {e}")))?;

        let mut hashes_for_stripe = Vec::with_capacity(data_shards + parity_shards);
        for shard in &shards {
            hashes_for_stripe.push(blake3::hash(shard).to_hex().to_string());
        }
        stripe_hashes.push(hashes_for_stripe);

        for p in &shards[data_shards..] {
            all_parity_bytes.extend_from_slice(p);
        }
    }

    let header = HrrHeader {
        version: HRR_VERSION,
        original_size,
        original_blake3: full_hasher.finalize().to_hex().to_string(),
        shard_size,
        data_shards,
        parity_shards,
        stripe_count,
        stripe_shard_hashes: stripe_hashes,
    };

    let header_json = serde_json::to_vec(&header)?;
    let header_len = header_json.len() as u32;

    let mut out = File::create(&hrr_path)?;
    out.write_all(HRR_MAGIC)?;
    out.write_all(&header_len.to_le_bytes())?;
    out.write_all(&header_json)?;
    out.write_all(&all_parity_bytes)?;
    out.flush()?;

    let recovery_size = out.metadata()?.len();

    Ok(RecoveryCreateReport {
        archive_path: archive_path.to_path_buf(),
        recovery_path: hrr_path,
        original_size,
        recovery_size,
        redundancy_percent: redundancy,
        data_shards_per_stripe: data_shards,
        parity_shards_per_stripe: parity_shards,
        stripe_count,
    })
}

fn read_hrr(hrr_path: &Path) -> HyperResult<(HrrHeader, Vec<u8>)> {
    let mut f = File::open(hrr_path)?;
    let mut magic = [0u8; 4];
    f.read_exact(&mut magic)?;
    if &magic != HRR_MAGIC {
        return Err(HyperError::RecoveryFailed(
            "Invalid recovery record magic (expected HZRR)".into(),
        ));
    }
    let mut len_bytes = [0u8; 4];
    f.read_exact(&mut len_bytes)?;
    let header_len = u32::from_le_bytes(len_bytes) as usize;
    if header_len > 64 * 1024 * 1024 {
        return Err(HyperError::RecoveryFailed(
            "Recovery record header exceeds safe limit".into(),
        ));
    }
    let mut header_json = vec![0u8; header_len];
    f.read_exact(&mut header_json)?;
    let header: HrrHeader = serde_json::from_slice(&header_json)?;
    if header.version != HRR_VERSION {
        return Err(HyperError::RecoveryFailed(format!(
            "Unsupported HRR version {}",
            header.version
        )));
    }
    let mut parity_data = Vec::new();
    f.read_to_end(&mut parity_data)?;
    Ok((header, parity_data))
}

/// Verify an archive against its `.hrr` Reed-Solomon recovery record.
pub fn verify_recovery_record(
    archive_path: &Path,
    hrr_path: &Path,
) -> HyperResult<RecoveryVerifyReport> {
    let (header, parity_data) = read_hrr(hrr_path)?;
    let mut src = File::open(archive_path)?;
    let actual_size = src.metadata()?.len();

    let mut damaged_data = 0usize;
    let mut damaged_parity = 0usize;
    let mut unrepairable_stripes = 0usize;

    let stripe_parity_bytes = header.parity_shards * header.shard_size;
    let mut raw_buf = vec![0u8; header.data_shards * header.shard_size];

    for stripe in 0..header.stripe_count {
        raw_buf.fill(0);
        let stripe_offset = (stripe * header.data_shards * header.shard_size) as u64;
        if stripe_offset < actual_size {
            let avail = (actual_size - stripe_offset).min(raw_buf.len() as u64) as usize;
            src.seek(SeekFrom::Start(stripe_offset))?;
            src.read_exact(&mut raw_buf[..avail])?;
        }

        let expected_hashes = &header.stripe_shard_hashes[stripe];
        let mut bad_in_stripe = 0usize;

        for d in 0..header.data_shards {
            let start = d * header.shard_size;
            let h = blake3::hash(&raw_buf[start..start + header.shard_size])
                .to_hex()
                .to_string();
            if h != expected_hashes[d] {
                damaged_data += 1;
                bad_in_stripe += 1;
            }
        }

        let p_base = stripe * stripe_parity_bytes;
        for p in 0..header.parity_shards {
            let start = p_base + p * header.shard_size;
            let end = start + header.shard_size;
            let ok = if end <= parity_data.len() {
                blake3::hash(&parity_data[start..end]).to_hex().to_string()
                    == expected_hashes[header.data_shards + p]
            } else {
                false
            };
            if !ok {
                damaged_parity += 1;
                bad_in_stripe += 1;
            }
        }

        if bad_in_stripe > header.parity_shards {
            unrepairable_stripes += 1;
        }
    }

    let intact = damaged_data == 0 && actual_size == header.original_size;
    let repairable = unrepairable_stripes == 0;

    Ok(RecoveryVerifyReport {
        archive_path: archive_path.to_path_buf(),
        recovery_path: hrr_path.to_path_buf(),
        intact,
        repairable,
        damaged_data_shards: damaged_data,
        damaged_parity_shards: damaged_parity,
        unrepairable_stripes,
    })
}

/// Automatically repair corrupted or truncated regions of `archive_path` in-place using its `.hrr` record.
pub fn repair_with_recovery_record(
    archive_path: &Path,
    hrr_path: &Path,
) -> HyperResult<RecoveryRepairReport> {
    let (header, parity_data) = read_hrr(hrr_path)?;
    let rs = ReedSolomon::new(header.data_shards, header.parity_shards)
        .map_err(|e| HyperError::RecoveryFailed(format!("ReedSolomon init failed: {e}")))?;

    let mut file = OpenOptions::new().read(true).write(true).open(archive_path)?;
    let actual_size = file.metadata()?.len();
    let stripe_parity_bytes = header.parity_shards * header.shard_size;
    let mut raw_buf = vec![0u8; header.data_shards * header.shard_size];
    let mut repaired_shards = 0usize;

    for stripe in 0..header.stripe_count {
        raw_buf.fill(0);
        let stripe_offset = (stripe * header.data_shards * header.shard_size) as u64;
        if stripe_offset < actual_size {
            let avail = (actual_size - stripe_offset).min(raw_buf.len() as u64) as usize;
            file.seek(SeekFrom::Start(stripe_offset))?;
            file.read_exact(&mut raw_buf[..avail])?;
        }

        let expected_hashes = &header.stripe_shard_hashes[stripe];
        let mut shards: Vec<Option<Vec<u8>>> =
            Vec::with_capacity(header.data_shards + header.parity_shards);
        let mut bad_data_indices = Vec::new();
        let mut missing_count = 0usize;

        for d in 0..header.data_shards {
            let start = d * header.shard_size;
            let slice = &raw_buf[start..start + header.shard_size];
            let h = blake3::hash(slice).to_hex().to_string();
            if h == expected_hashes[d] {
                shards.push(Some(slice.to_vec()));
            } else {
                shards.push(None);
                bad_data_indices.push(d);
                missing_count += 1;
            }
        }

        let p_base = stripe * stripe_parity_bytes;
        for p in 0..header.parity_shards {
            let start = p_base + p * header.shard_size;
            let end = start + header.shard_size;
            if end <= parity_data.len()
                && blake3::hash(&parity_data[start..end]).to_hex().to_string()
                    == expected_hashes[header.data_shards + p]
            {
                shards.push(Some(parity_data[start..end].to_vec()));
            } else {
                shards.push(None);
                missing_count += 1;
            }
        }

        if bad_data_indices.is_empty() {
            continue;
        }
        if missing_count > header.parity_shards {
            return Err(HyperError::RecoveryFailed(format!(
                "Stripe {stripe} has {missing_count} damaged shards, exceeding parity capacity {}",
                header.parity_shards
            )));
        }

        rs.reconstruct(&mut shards).map_err(|e| {
            HyperError::RecoveryFailed(format!("RS reconstruct failed on stripe {stripe}: {e}"))
        })?;

        for d in bad_data_indices {
            if let Some(ref recovered) = shards[d] {
                let write_offset = stripe_offset + (d * header.shard_size) as u64;
                if write_offset < header.original_size {
                    let valid_len = ((header.original_size - write_offset) as usize)
                        .min(header.shard_size);
                    file.seek(SeekFrom::Start(write_offset))?;
                    file.write_all(&recovered[..valid_len])?;
                    repaired_shards += 1;
                }
            }
        }
    }

    file.set_len(header.original_size)?;
    file.flush()?;
    drop(file);

    // Final full-file BLAKE3 verification
    let hashes = crate::hash::compute_file_hashes(archive_path, None)?;
    let verified_ok = hashes.blake3 == header.original_blake3;
    if !verified_ok {
        return Err(HyperError::RecoveryFailed(
            "Repaired file BLAKE3 checksum still does not match original".into(),
        ));
    }

    Ok(RecoveryRepairReport {
        archive_path: archive_path.to_path_buf(),
        recovery_path: hrr_path.to_path_buf(),
        repaired_shards,
        verified_blake3_ok: true,
    })
}
