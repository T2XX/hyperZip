//! High-speed parallel & streaming integrity hashing (BLAKE3, SHA-256, CRC32)
//! and `.sha256` / `.blake3` manifest export & verification (PRD Section 4.3.3).

use crate::error::{HyperError, HyperResult};
use crate::types::CancelToken;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::fs::File;
use std::io::{BufRead, BufReader, Read, Write};
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum HashAlgorithm {
    Blake3,
    Sha256,
    Crc32,
    /// 国密 SM3 (GB/T 32905-2016).
    Sm3,
}

impl HashAlgorithm {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Blake3 => "blake3",
            Self::Sha256 => "sha256",
            Self::Crc32 => "crc32",
            Self::Sm3 => "sm3",
        }
    }
}

/// Compute the 国密 SM3 digest of a byte slice.
pub fn sm3_hex(data: &[u8]) -> String {
    use sm3::Digest;
    let mut h = sm3::Sm3::new();
    h.update(data);
    hex::encode(h.finalize())
}

/// Stream the 国密 SM3 digest of a file (constant memory, cancellation aware).
pub fn sm3_file_hex(path: &Path, cancel: Option<&CancelToken>) -> HyperResult<String> {
    use sm3::Digest;
    let mut reader = BufReader::with_capacity(1024 * 1024, File::open(path)?);
    let mut buf = vec![0u8; 1024 * 1024];
    let mut h = sm3::Sm3::new();
    loop {
        if let Some(c) = cancel {
            c.check()?;
        }
        let n = reader.read(&mut buf)?;
        if n == 0 {
            break;
        }
        h.update(&buf[..n]);
    }
    Ok(hex::encode(h.finalize()))
}

/// Complete digest bundle for a file or byte stream.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FileHashes {
    pub path: PathBuf,
    pub size: u64,
    pub blake3: String,
    pub sha256: String,
    pub crc32: String,
    pub crc32_u32: u32,
    /// 国密 SM3 digest.
    #[serde(default)]
    pub sm3: String,
}

/// Result of verifying a single entry in a hash manifest.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ManifestVerifyEntry {
    pub file: PathBuf,
    pub expected: String,
    pub actual: Option<String>,
    pub ok: bool,
    pub error: Option<String>,
}

/// Full verification report for a `.sha256` / `.blake3` manifest file.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ManifestVerifyReport {
    pub manifest_path: PathBuf,
    pub algorithm: HashAlgorithm,
    pub passed: usize,
    pub failed: usize,
    pub entries: Vec<ManifestVerifyEntry>,
}

/// Compute BLAKE3, SHA-256, and CRC32 for an in-memory buffer.
pub fn compute_bytes_hashes(data: &[u8]) -> FileHashes {
    let mut b3 = blake3::Hasher::new();
    if data.len() >= 256 * 1024 {
        b3.update_rayon(data);
    } else {
        b3.update(data);
    }
    let blake3_hex = b3.finalize().to_hex().to_string();

    let mut sha = Sha256::new();
    sha.update(data);
    let sha256_hex = hex::encode(sha.finalize());

    let mut crc = crc32fast::Hasher::new();
    crc.update(data);
    let crc_val = crc.finalize();

    FileHashes {
        path: PathBuf::new(),
        size: data.len() as u64,
        blake3: blake3_hex,
        sha256: sha256_hex,
        crc32: format!("{crc_val:08x}"),
        crc32_u32: crc_val,
        sm3: sm3_hex(data),
    }
}

/// Compute BLAKE3, SHA-256, CRC32, and SM3 for a file on disk using safe,
/// bounded-memory streaming (4 MiB chunks) with parallel hasher updates via `rayon`.
/// Avoids `unsafe` memory mapping so concurrent external truncation cannot cause UB.
pub fn compute_file_hashes(path: &Path, cancel: Option<&CancelToken>) -> HyperResult<FileHashes> {
    const CHUNK_SIZE: usize = 4 * 1024 * 1024;
    let file = File::open(path)?;
    let size = file.metadata()?.len();

    let mut reader = BufReader::with_capacity(CHUNK_SIZE, file);
    let mut buf = vec![0u8; CHUNK_SIZE];
    let mut b3 = blake3::Hasher::new();
    let mut sha = Sha256::new();
    let mut crc = crc32fast::Hasher::new();
    let mut sm3 = {
        use sm3::Digest;
        sm3::Sm3::new()
    };

    loop {
        if let Some(c) = cancel {
            c.check()?;
        }
        let n = reader.read(&mut buf)?;
        if n == 0 {
            break;
        }
        let chunk = &buf[..n];
        if n >= 256 * 1024 {
            rayon::join(
                || {
                    b3.update_rayon(chunk);
                },
                || {
                    rayon::join(
                        || {
                            sha.update(chunk);
                        },
                        || {
                            rayon::join(
                                || {
                                    crc.update(chunk);
                                },
                                || {
                                    use sm3::Digest;
                                    sm3.update(chunk);
                                },
                            )
                        },
                    )
                },
            );
        } else {
            b3.update(chunk);
            sha.update(chunk);
            crc.update(chunk);
            {
                use sm3::Digest;
                sm3.update(chunk);
            }
        }
    }

    let crc_val = crc.finalize();
    let sm3_val = {
        use sm3::Digest;
        hex::encode(sm3.finalize())
    };
    Ok(FileHashes {
        path: path.to_path_buf(),
        size,
        blake3: b3.finalize().to_hex().to_string(),
        sha256: hex::encode(sha.finalize()),
        crc32: format!("{crc_val:08x}"),
        crc32_u32: crc_val,
        sm3: sm3_val,
    })
}

/// Compute a single hash digest for a file (fast path for single-algorithm
/// manifest export and verification without computing unrelated algorithms).
pub fn compute_file_hash(
    path: &Path,
    algo: HashAlgorithm,
    cancel: Option<&CancelToken>,
) -> HyperResult<String> {
    const CHUNK_SIZE: usize = 4 * 1024 * 1024;
    let file = File::open(path)?;
    let mut reader = BufReader::with_capacity(CHUNK_SIZE, file);
    let mut buf = vec![0u8; CHUNK_SIZE];
    match algo {
        HashAlgorithm::Blake3 => {
            let mut h = blake3::Hasher::new();
            loop {
                if let Some(c) = cancel {
                    c.check()?;
                }
                let n = reader.read(&mut buf)?;
                if n == 0 {
                    break;
                }
                let chunk = &buf[..n];
                if n >= 256 * 1024 {
                    h.update_rayon(chunk);
                } else {
                    h.update(chunk);
                }
            }
            Ok(h.finalize().to_hex().to_string())
        }
        HashAlgorithm::Sha256 => {
            let mut h = Sha256::new();
            loop {
                if let Some(c) = cancel {
                    c.check()?;
                }
                let n = reader.read(&mut buf)?;
                if n == 0 {
                    break;
                }
                h.update(&buf[..n]);
            }
            Ok(hex::encode(h.finalize()))
        }
        HashAlgorithm::Crc32 => {
            let mut h = crc32fast::Hasher::new();
            loop {
                if let Some(c) = cancel {
                    c.check()?;
                }
                let n = reader.read(&mut buf)?;
                if n == 0 {
                    break;
                }
                h.update(&buf[..n]);
            }
            Ok(format!("{:08x}", h.finalize()))
        }
        HashAlgorithm::Sm3 => {
            use sm3::Digest;
            let mut h = sm3::Sm3::new();
            loop {
                if let Some(c) = cancel {
                    c.check()?;
                }
                let n = reader.read(&mut buf)?;
                if n == 0 {
                    break;
                }
                h.update(&buf[..n]);
            }
            Ok(hex::encode(h.finalize()))
        }
    }
}

/// Export a standard `.sha256` / `.blake3` / `.crc32` / `.sm3` checksum manifest file
/// compatible with `sha256sum` / `b3sum` (`<hex>  <filename>`).
pub fn export_manifest(
    files: &[PathBuf],
    algo: HashAlgorithm,
    out_path: &Path,
    cancel: Option<&CancelToken>,
) -> HyperResult<Vec<FileHashes>> {
    let mut results = Vec::with_capacity(files.len());
    for f in files {
        results.push(compute_file_hashes(f, cancel)?);
    }

    let base_dir = out_path.parent().unwrap_or_else(|| Path::new("."));
    let mut out = File::create(out_path)?;
    for h in &results {
        let digest = match algo {
            HashAlgorithm::Blake3 => &h.blake3,
            HashAlgorithm::Sha256 => &h.sha256,
            HashAlgorithm::Crc32 => &h.crc32,
            HashAlgorithm::Sm3 => &h.sm3,
        };
        let display = h
            .path
            .strip_prefix(base_dir)
            .unwrap_or(&h.path)
            .to_string_lossy()
            .replace('\\', "/");
        writeln!(out, "{digest}  {display}")?;
    }
    Ok(results)
}

/// Verify all entries listed in a `.sha256` / `.blake3` / `.crc32` manifest file.
pub fn verify_manifest(
    manifest_path: &Path,
    algo_override: Option<HashAlgorithm>,
    cancel: Option<&CancelToken>,
) -> HyperResult<ManifestVerifyReport> {
    let algo = algo_override.unwrap_or_else(|| {
        match manifest_path
            .extension()
            .and_then(|e| e.to_str())
            .map(|s| s.to_ascii_lowercase())
            .as_deref()
        {
            Some("blake3") | Some("b3") => HashAlgorithm::Blake3,
            Some("crc32") | Some("sfv") => HashAlgorithm::Crc32,
            Some("sm3") => HashAlgorithm::Sm3,
            _ => HashAlgorithm::Sha256,
        }
    });

    let base_dir = manifest_path.parent().unwrap_or_else(|| Path::new("."));
    let file = File::open(manifest_path)?;
    let reader = BufReader::new(file);

    let mut entries = Vec::new();
    let mut passed = 0usize;
    let mut failed = 0usize;

    for line_res in reader.lines() {
        if let Some(c) = cancel {
            c.check()?;
        }
        let line = line_res?;
        let trimmed = line.trim();
        if trimmed.is_empty() || trimmed.starts_with('#') {
            continue;
        }

        // Parse `<hex>  <filename>` or `<hex> *<filename>`
        let mut parts = trimmed.splitn(2, |c: char| c.is_whitespace());
        let expected = match parts.next() {
            Some(h) => h.trim().to_ascii_lowercase(),
            None => continue,
        };
        let raw_name = match parts.next() {
            Some(n) => n.trim().trim_start_matches('*'),
            None => {
                return Err(HyperError::InvalidArgument(format!(
                    "Malformed manifest line: {trimmed}"
                )));
            }
        };

        let target_path = if Path::new(raw_name).is_absolute() {
            PathBuf::from(raw_name)
        } else {
            base_dir.join(raw_name)
        };

        match compute_file_hash(&target_path, algo, cancel) {
            Ok(actual) => {
                let ok = actual.eq_ignore_ascii_case(&expected);
                if ok {
                    passed += 1;
                } else {
                    failed += 1;
                }
                entries.push(ManifestVerifyEntry {
                    file: target_path,
                    expected,
                    actual: Some(actual),
                    ok,
                    error: if ok {
                        None
                    } else {
                        Some("Checksum mismatch".to_string())
                    },
                });
            }
            Err(e) => {
                failed += 1;
                entries.push(ManifestVerifyEntry {
                    file: target_path,
                    expected,
                    actual: None,
                    ok: false,
                    error: Some(e.to_string()),
                });
            }
        }
    }

    Ok(ManifestVerifyReport {
        manifest_path: manifest_path.to_path_buf(),
        algorithm: algo,
        passed,
        failed,
        entries,
    })
}
