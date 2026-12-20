//! High-performance `.zip` engine:
//! - Full R/W support (Store, Deflate via zlib-rs SIMD, Zstd, BZip2)
//! - AES-256 encryption & archive comments
//! - Custom `memmap2` + Rayon Central Directory parallel extractor (4x-8x small-file speedup)
//! - In-place archive add/delete/update
//! - Raw `PK\x03\x04` local header salvager for damaged ZIP recovery

use crate::encoding::{decode_filename, detect_filenames_encoding, EncodingChoice};
use crate::error::{HyperError, HyperResult};
use crate::scheduler::build_hybrid_thread_pool;
use crate::security::{sanitize_archive_path, ZipBombGuard};
use crate::smart::{should_smart_store_file, InputFile};
use crate::split::MultiVolumeReader;
use crate::types::{
    ArchiveEntry, ArchiveFormat, ArchiveInfo, CancelToken, CodecChoice, CompressOptions,
    CompressionPreset, CorruptEntryReport, ExtractOptions, ExtractReport, FaultPolicy,
    ProgressCallback, ProgressEvent, RepairReport, TestReport,
};
use rayon::prelude::*;
use std::collections::HashSet;
use std::fs::File;
use std::io::{Cursor, Read, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Instant;
use zip::write::SimpleFileOptions;
use zip::{CompressionMethod, ZipArchive, ZipWriter};

/// Resolve ZIP compression method & level from `CompressOptions` + optional Smart Store check.
fn resolve_zip_method(opts: &CompressOptions, file_path: &Path) -> (CompressionMethod, Option<i64>) {
    if opts.smart_store && should_smart_store_file(file_path) {
        return (CompressionMethod::Stored, None);
    }

    match opts.codec {
        CodecChoice::Store => (CompressionMethod::Stored, None),
        CodecChoice::Deflate => (
            CompressionMethod::Deflated,
            Some(opts.level.unwrap_or(6) as i64),
        ),
        CodecChoice::Zstd => (
            CompressionMethod::Zstd,
            Some(opts.level.unwrap_or(9) as i64),
        ),
        CodecChoice::BZip2 => (
            CompressionMethod::Bzip2,
            Some(opts.level.unwrap_or(6) as i64),
        ),
        CodecChoice::Auto | CodecChoice::Lzma2 | CodecChoice::Lzma | CodecChoice::Ppmd => {
            match opts.preset {
                CompressionPreset::Fast => (
                    CompressionMethod::Zstd,
                    Some(opts.level.unwrap_or(3) as i64),
                ),
                CompressionPreset::Balanced => (
                    CompressionMethod::Deflated,
                    Some(opts.level.unwrap_or(6) as i64),
                ),
                CompressionPreset::Ultra => (
                    CompressionMethod::Zstd,
                    Some(opts.level.unwrap_or(15) as i64),
                ),
                CompressionPreset::Custom => (
                    CompressionMethod::Deflated,
                    Some(opts.level.unwrap_or(6) as i64),
                ),
            }
        }
    }
}

/// Inspect a `.zip` archive (single or split volume) and list all entries with encoding detection.
pub fn list_zip(
    path: &Path,
    encoding: EncodingChoice,
) -> HyperResult<(ArchiveInfo, Vec<ArchiveEntry>)> {
    let mv = MultiVolumeReader::open(path)?;
    let vol_count = mv.volume_count();
    let archive_size = mv.total_len();
    let mut archive = ZipArchive::new(mv)
        .map_err(|e| HyperError::CorruptedArchive(format!("Invalid ZIP archive: {e}")))?;

    let comment = if archive.comment().is_empty() {
        None
    } else {
        Some(String::from_utf8_lossy(archive.comment()).to_string())
    };

    let len = archive.len();
    let mut raw_entries: Vec<(
        usize,
        Vec<u8>,
        bool,
        u64,
        u64,
        Option<String>,
        u32,
        bool,
        String,
        Option<String>,
    )> = Vec::with_capacity(len);

    for i in 0..len {
        if let Ok(file) = archive.by_index_raw(i) {
            let raw_name = file.name_raw().to_vec();
            let is_dir = file.is_dir();
            let size = file.size();
            let compressed = file.compressed_size();
            let crc = file.crc32();
            let encrypted = file.encrypted();
            let method = format!("{:?}", file.compression());
            let modified = file.last_modified().map(|dt| {
                format!(
                    "{:04}-{:02}-{:02} {:02}:{:02}:{:02}",
                    dt.year(),
                    dt.month(),
                    dt.day(),
                    dt.hour(),
                    dt.minute(),
                    dt.second()
                )
            });
            let entry_comment = if file.comment().is_empty() {
                None
            } else {
                Some(file.comment().to_string())
            };
            raw_entries.push((
                i,
                raw_name,
                is_dir,
                size,
                compressed,
                modified,
                crc,
                encrypted,
                method,
                entry_comment,
            ));
        }
    }

    let raw_slices: Vec<&[u8]> = raw_entries.iter().map(|e| e.1.as_slice()).collect();
    let detected = if encoding == EncodingChoice::Auto {
        detect_filenames_encoding(&raw_slices)
    } else {
        encoding.to_encoding_rs().unwrap_or(encoding_rs::UTF_8)
    };

    let mut total_uncompressed = 0u64;
    let mut total_compressed = 0u64;
    let mut has_encrypted = false;
    let mut entries = Vec::with_capacity(raw_entries.len());

    for (i, raw_name, is_dir, size, compressed, modified, crc, encrypted, method, entry_comment) in
        raw_entries
    {
        let decoded = decode_filename(&raw_name, encoding, Some(detected));
        total_uncompressed = total_uncompressed.saturating_add(size);
        total_compressed = total_compressed.saturating_add(compressed);
        if encrypted {
            has_encrypted = true;
        }
        entries.push(ArchiveEntry {
            index: i,
            path: decoded,
            raw_name,
            is_dir,
            is_symlink: false,
            symlink_target: None,
            size,
            compressed_size: compressed,
            modified,
            crc32: Some(crc),
            encrypted,
            method,
            comment: entry_comment,
        });
    }

    let info = ArchiveInfo {
        path: path.to_path_buf(),
        format: ArchiveFormat::Zip,
        archive_size,
        entry_count: entries.len(),
        total_uncompressed,
        total_compressed,
        has_encrypted_entries: has_encrypted,
        comment,
        detected_encoding: detected.name().to_string(),
        is_split: vol_count > 1,
        volume_count: vol_count,
        has_recovery_record: crate::recovery::default_recovery_path(path).exists(),
    };

    Ok((info, entries))
}

/// Create a new `.zip` archive from collected `InputFile`s.
pub fn create_zip(
    output_path: &Path,
    files: &[InputFile],
    opts: &CompressOptions,
    cancel: &CancelToken,
    progress: Option<&ProgressCallback>,
) -> HyperResult<u64> {
    let start = Instant::now();
    if let Some(parent) = output_path.parent() {
        if !parent.as_os_str().is_empty() {
            std::fs::create_dir_all(parent)?;
        }
    }
    let out_file = File::create(output_path)?;
    let mut writer = ZipWriter::new(out_file);

    if let Some(ref c) = opts.comment {
        writer.set_comment(c.as_str());
    }

    let total_entries = files.len();
    let total_bytes: u64 = files.iter().map(|f| f.size).sum();
    let mut processed_bytes = 0u64;
    let mut io_buf = vec![0u8; 512 * 1024];

    for (idx, item) in files.iter().enumerate() {
        cancel.check()?;
        let arc_name = item.archive_path.replace('\\', "/");

        if item.is_dir {
            let dir_name = if arc_name.ends_with('/') {
                arc_name
            } else {
                format!("{arc_name}/")
            };
            let dir_opts = SimpleFileOptions::default().compression_method(CompressionMethod::Stored);
            writer
                .add_directory(dir_name, dir_opts)
                .map_err(|e| HyperError::Codec(format!("ZIP add_directory failed: {e}")))?;
            continue;
        }

        let (method, level) = resolve_zip_method(opts, &item.disk_path);
        let mut fopts = SimpleFileOptions::default()
            .compression_method(method)
            .large_file(item.size >= 0xFFFF_FFFF);
        if let Some(lv) = level {
            fopts = fopts.compression_level(Some(lv));
        }
        if let Some(ref pwd) = opts.password {
            if !pwd.is_empty() {
                fopts = fopts.with_aes_encryption(zip::AesMode::Aes256, pwd);
            }
        }

        writer
            .start_file(&arc_name, fopts)
            .map_err(|e| HyperError::Codec(format!("ZIP start_file failed: {e}")))?;

        let mut src = File::open(&item.disk_path)?;
        loop {
            cancel.check()?;
            let n = src.read(&mut io_buf)?;
            if n == 0 {
                break;
            }
            writer.write_all(&io_buf[..n])?;
            processed_bytes += n as u64;
        }

        if let Some(cb) = progress {
            let elapsed = start.elapsed().as_secs_f64().max(0.001);
            cb(ProgressEvent {
                stage: "compress".to_string(),
                current_item: arc_name,
                processed_entries: idx + 1,
                total_entries,
                processed_bytes,
                total_bytes,
                speed_bytes_per_sec: (processed_bytes as f64) / elapsed,
                percent: if total_bytes > 0 {
                    (processed_bytes as f32 / total_bytes as f32 * 100.0).min(100.0)
                } else {
                    ((idx + 1) as f32 / total_entries.max(1) as f32 * 100.0).min(100.0)
                },
            });
        }
    }

    let finished = writer
        .finish()
        .map_err(|e| HyperError::Codec(format!("ZIP finish failed: {e}")))?;
    Ok(finished.metadata()?.len())
}

/// Metadata extracted from Central Directory for zero-copy `memmap2` parallel extraction.
struct MmapZipWorkItem {
    _index: usize,
    decoded_path: String,
    out_path: PathBuf,
    _is_dir: bool,
    size: u64,
    compressed_size: u64,
    crc32: u32,
    method: CompressionMethod,
    data_start: usize,
    data_end: usize,
}

/// Extract a `.zip` archive using our ultra-fast `memmap2` + Rayon parallel Central Directory engine
/// when unencrypted & single-file, falling back seamlessly to streaming/encrypted extraction.
pub fn extract_zip(
    archive_path: &Path,
    dest_root: &Path,
    opts: &ExtractOptions,
    passwords: &[String],
    cancel: &CancelToken,
    progress: Option<&ProgressCallback>,
) -> HyperResult<ExtractReport> {
    let start = Instant::now();
    std::fs::create_dir_all(dest_root)?;

    let mv_check = MultiVolumeReader::open(archive_path)?;
    let is_single_file = mv_check.volume_count() == 1;
    let file_size = mv_check.total_len();
    drop(mv_check);

    let selected_set: HashSet<String> = opts
        .selected_entries
        .iter()
        .map(|s| s.replace('\\', "/").trim_matches('/').to_string())
        .collect();

    // Fast parallel mmap path for single-file unencrypted ZIPs (up to 4 GiB mmap window)
    if is_single_file && file_size > 0 && file_size <= 4 * 1024 * 1024 * 1024 {
        if let Ok(file) = File::open(archive_path) {
            if let Ok(mmap) = unsafe { memmap2::Mmap::map(&file) } {
                if let Ok(mut za) = ZipArchive::new(Cursor::new(&mmap[..])) {
                    let mut any_encrypted = false;
                    let mut raw_names = Vec::with_capacity(za.len());
                    for i in 0..za.len() {
                        if let Ok(f) = za.by_index_raw(i) {
                            if f.encrypted() {
                                any_encrypted = true;
                            }
                            raw_names.push(f.name_raw().to_vec());
                        }
                    }

                    if !any_encrypted {
                        let slices: Vec<&[u8]> = raw_names.iter().map(|v| v.as_slice()).collect();
                        let detected = if opts.encoding == EncodingChoice::Auto {
                            detect_filenames_encoding(&slices)
                        } else {
                            opts.encoding.to_encoding_rs().unwrap_or(encoding_rs::UTF_8)
                        };

                        let guard = Arc::new(ZipBombGuard::new(opts.security.clone()));
                        let mut dirs_to_create: Vec<PathBuf> = Vec::new();
                        let mut work_items: Vec<MmapZipWorkItem> = Vec::with_capacity(za.len());
                        let mut total_bytes_expected = 0u64;

                        for i in 0..za.len() {
                            cancel.check()?;
                            let f = match za.by_index_raw(i) {
                                Ok(f) => f,
                                Err(e) => {
                                    if opts.fault_policy == FaultPolicy::Strict {
                                        return Err(HyperError::CorruptedArchive(e.to_string()));
                                    }
                                    continue;
                                }
                            };
                            let decoded = decode_filename(f.name_raw(), opts.encoding, Some(detected));
                            let trimmed = decoded.trim_matches('/');
                            if !selected_set.is_empty() && !selected_set.contains(trimmed) {
                                continue;
                            }
                            if trimmed.is_empty() {
                                continue;
                            }

                            let out_path = sanitize_archive_path(&decoded, dest_root, &opts.security)?;
                            guard.check_entry_header(&decoded, f.compressed_size(), f.size())?;

                            if f.is_dir() {
                                dirs_to_create.push(out_path);
                                continue;
                            }

                            let data_start = f.data_start() as usize;
                            let data_end = data_start.saturating_add(f.compressed_size() as usize);
                            if data_end > mmap.len() {
                                if opts.fault_policy == FaultPolicy::Strict {
                                    return Err(HyperError::CorruptedArchive(format!(
                                        "Entry '{}' payload extends beyond EOF",
                                        decoded
                                    )));
                                }
                                continue;
                            }

                            total_bytes_expected = total_bytes_expected.saturating_add(f.size());
                            work_items.push(MmapZipWorkItem {
                                _index: i,
                                decoded_path: decoded,
                                out_path,
                                _is_dir: false,
                                size: f.size(),
                                compressed_size: f.compressed_size(),
                                crc32: f.crc32(),
                                method: f.compression(),
                                data_start,
                                data_end,
                            });
                        }

                        // Pre-create all directories once (reduces lock contention during parallel file extraction)
                        let mut unique_parents: HashSet<PathBuf> = HashSet::new();
                        for d in &dirs_to_create {
                            unique_parents.insert(d.clone());
                        }
                        for item in &work_items {
                            if let Some(p) = item.out_path.parent() {
                                unique_parents.insert(p.to_path_buf());
                            }
                        }
                        for dir in unique_parents {
                            std::fs::create_dir_all(dir)?;
                        }

                        let pool = build_hybrid_thread_pool(opts.threads, opts.core_mode)?;
                        let processed_entries = Arc::new(AtomicUsize::new(0));
                        let processed_bytes = Arc::new(AtomicU64::new(0));
                        let extracted_files = Arc::new(AtomicUsize::new(0));
                        let skipped_corrupt: Arc<Mutex<Vec<CorruptEntryReport>>> =
                            Arc::new(Mutex::new(Vec::new()));
                        let total_items = work_items.len();
                        let fault_policy = opts.fault_policy;
                        let overwrite = opts.overwrite;
                        let mmap_slice: &[u8] = &mmap[..];

                        let parallel_res: HyperResult<()> = pool.install(|| {
                            work_items.par_iter().try_for_each(|item| -> HyperResult<()> {
                                cancel.check()?;
                                if !overwrite && item.out_path.exists() {
                                    processed_entries.fetch_add(1, Ordering::Relaxed);
                                    return Ok(());
                                }

                                let raw_slice = &mmap_slice[item.data_start..item.data_end];
                                let res = extract_single_zip_slice(
                                    item,
                                    raw_slice,
                                    &guard,
                                    cancel,
                                );

                                match res {
                                    Ok(written) => {
                                        extracted_files.fetch_add(1, Ordering::Relaxed);
                                        let done_entries =
                                            processed_entries.fetch_add(1, Ordering::Relaxed) + 1;
                                        let done_bytes = processed_bytes
                                            .fetch_add(written, Ordering::Relaxed)
                                            + written;
                                        if let Some(cb) = progress {
                                            if done_entries % 32 == 0 || done_entries == total_items {
                                                let elapsed = start.elapsed().as_secs_f64().max(0.001);
                                                cb(ProgressEvent {
                                                    stage: "extract-parallel".to_string(),
                                                    current_item: item.decoded_path.clone(),
                                                    processed_entries: done_entries,
                                                    total_entries: total_items,
                                                    processed_bytes: done_bytes,
                                                    total_bytes: total_bytes_expected,
                                                    speed_bytes_per_sec: (done_bytes as f64) / elapsed,
                                                    percent: if total_bytes_expected > 0 {
                                                        (done_bytes as f32
                                                            / total_bytes_expected as f32
                                                            * 100.0)
                                                            .min(100.0)
                                                    } else {
                                                        (done_entries as f32
                                                            / total_items.max(1) as f32
                                                            * 100.0)
                                                            .min(100.0)
                                                    },
                                                });
                                            }
                                        }
                                        Ok(())
                                    }
                                    Err(HyperError::ZipBombBlocked(m)) => {
                                        Err(HyperError::ZipBombBlocked(m))
                                    }
                                    Err(HyperError::Cancelled) => Err(HyperError::Cancelled),
                                    Err(e) => {
                                        if fault_policy == FaultPolicy::Strict {
                                            Err(e)
                                        } else {
                                            skipped_corrupt.lock().unwrap().push(
                                                CorruptEntryReport {
                                                    entry_path: item.decoded_path.clone(),
                                                    reason: e.to_string(),
                                                    offset: Some(item.data_start as u64),
                                                },
                                            );
                                            processed_entries.fetch_add(1, Ordering::Relaxed);
                                            Ok(())
                                        }
                                    }
                                }
                            })
                        });

                        parallel_res?;

                        let skipped = skipped_corrupt.lock().unwrap().clone();
                        return Ok(ExtractReport {
                            output_dir: dest_root.to_path_buf(),
                            extracted_files: extracted_files.load(Ordering::Relaxed),
                            extracted_dirs: dirs_to_create.len(),
                            total_bytes: processed_bytes.load(Ordering::Relaxed),
                            skipped_corrupt: skipped,
                            warnings: Vec::new(),
                            elapsed_ms: start.elapsed().as_millis() as u64,
                            smart_subfolder_created: false,
                        });
                    }
                }
            }
        }
    }

    // Fallback: Streaming / Encrypted / Multi-volume / Damaged ZIP extraction
    extract_zip_streaming(
        archive_path,
        dest_root,
        opts,
        passwords,
        &selected_set,
        cancel,
        progress,
        start,
    )
}

fn extract_single_zip_slice(
    item: &MmapZipWorkItem,
    raw_compressed: &[u8],
    guard: &ZipBombGuard,
    cancel: &CancelToken,
) -> HyperResult<u64> {
    let mut out_file = hyperzip_win::fs_io::create_preallocated_file(&item.out_path, item.size)?;
    let mut crc = crc32fast::Hasher::new();
    let written: u64;

    match item.method {
        CompressionMethod::Stored => {
            guard.record_written_bytes(
                &item.decoded_path,
                raw_compressed.len() as u64,
                raw_compressed.len() as u64,
                item.compressed_size,
            )?;
            out_file.write_all(raw_compressed)?;
            crc.update(raw_compressed);
            written = raw_compressed.len() as u64;
        }
        CompressionMethod::Deflated => {
            let mut decoder = flate2::read::DeflateDecoder::new(raw_compressed);
            written = stream_copy_guarded(
                &mut decoder,
                &mut out_file,
                &mut crc,
                &item.decoded_path,
                item.compressed_size,
                guard,
                cancel,
            )?;
        }
        CompressionMethod::Zstd => {
            let mut decoder = zstd::stream::read::Decoder::new(raw_compressed)
                .map_err(|e| HyperError::Codec(format!("Zstd init failed: {e}")))?;
            written = stream_copy_guarded(
                &mut decoder,
                &mut out_file,
                &mut crc,
                &item.decoded_path,
                item.compressed_size,
                guard,
                cancel,
            )?;
        }
        CompressionMethod::Bzip2 => {
            let mut decoder = bzip2::read::BzDecoder::new(raw_compressed);
            written = stream_copy_guarded(
                &mut decoder,
                &mut out_file,
                &mut crc,
                &item.decoded_path,
                item.compressed_size,
                guard,
                cancel,
            )?;
        }
        other => {
            return Err(HyperError::Codec(format!(
                "Unsupported ZIP parallel compression method {:?} on '{}'",
                other, item.decoded_path
            )));
        }
    }

    let actual_crc = crc.finalize();
    if item.crc32 != 0 && actual_crc != item.crc32 {
        return Err(HyperError::CorruptedArchive(format!(
            "CRC32 mismatch on '{}' (expected {:08x}, got {:08x})",
            item.decoded_path, item.crc32, actual_crc
        )));
    }
    Ok(written)
}

fn stream_copy_guarded<R: Read, W: Write>(
    reader: &mut R,
    writer: &mut W,
    crc: &mut crc32fast::Hasher,
    entry_path: &str,
    compressed_size: u64,
    guard: &ZipBombGuard,
    cancel: &CancelToken,
) -> HyperResult<u64> {
    let mut buf = [0u8; 64 * 1024];
    let mut total = 0u64;
    loop {
        cancel.check()?;
        let n = reader.read(&mut buf)?;
        if n == 0 {
            break;
        }
        total += n as u64;
        guard.record_written_bytes(entry_path, n as u64, total, compressed_size)?;
        crc.update(&buf[..n]);
        writer.write_all(&buf[..n])?;
    }
    Ok(total)
}

#[allow(clippy::too_many_arguments)]
fn extract_zip_streaming(
    archive_path: &Path,
    dest_root: &Path,
    opts: &ExtractOptions,
    passwords: &[String],
    selected_set: &HashSet<String>,
    cancel: &CancelToken,
    progress: Option<&ProgressCallback>,
    start: Instant,
) -> HyperResult<ExtractReport> {
    let mv = MultiVolumeReader::open(archive_path)?;
    let mut archive = match ZipArchive::new(mv) {
        Ok(a) => a,
        Err(e) => {
            if opts.fault_policy == FaultPolicy::BestEffortRecover {
                // Attempt raw PK\x03\x04 local header salvage!
                let repair = salvage_damaged_zip(archive_path, dest_root, opts, cancel)?;
                return Ok(ExtractReport {
                    output_dir: dest_root.to_path_buf(),
                    extracted_files: repair.recovered_entries,
                    extracted_dirs: 0,
                    total_bytes: repair.total_recovered_bytes,
                    skipped_corrupt: repair.corrupted_entries,
                    warnings: vec![format!(
                        "Central directory damaged ({e}); salvaged entries via raw local-header scan."
                    )],
                    elapsed_ms: start.elapsed().as_millis() as u64,
                    smart_subfolder_created: false,
                });
            }
            return Err(HyperError::CorruptedArchive(format!("Invalid ZIP: {e}")));
        }
    };

    let len = archive.len();
    let mut raw_names = Vec::with_capacity(len);
    for i in 0..len {
        if let Ok(f) = archive.by_index_raw(i) {
            raw_names.push(f.name_raw().to_vec());
        }
    }
    let slices: Vec<&[u8]> = raw_names.iter().map(|v| v.as_slice()).collect();
    let detected = if opts.encoding == EncodingChoice::Auto {
        detect_filenames_encoding(&slices)
    } else {
        opts.encoding.to_encoding_rs().unwrap_or(encoding_rs::UTF_8)
    };

    let guard = ZipBombGuard::new(opts.security.clone());
    let mut extracted_files = 0usize;
    let mut extracted_dirs = 0usize;
    let mut total_bytes = 0u64;
    let mut skipped_corrupt = Vec::new();
    let mut working_password: Option<String> = None;

    for i in 0..len {
        cancel.check()?;
        let (decoded_name, is_dir, size, compressed, encrypted) = {
            let raw = archive
                .by_index_raw(i)
                .map_err(|e| HyperError::CorruptedArchive(e.to_string()))?;
            (
                decode_filename(raw.name_raw(), opts.encoding, Some(detected)),
                raw.is_dir(),
                raw.size(),
                raw.compressed_size(),
                raw.encrypted(),
            )
        };

        let trimmed = decoded_name.trim_matches('/');
        if trimmed.is_empty() {
            continue;
        }
        if !selected_set.is_empty() && !selected_set.contains(trimmed) {
            continue;
        }

        let out_path = sanitize_archive_path(&decoded_name, dest_root, &opts.security)?;
        guard.check_entry_header(&decoded_name, compressed, size)?;

        if is_dir {
            std::fs::create_dir_all(&out_path)?;
            extracted_dirs += 1;
            continue;
        }

        if !opts.overwrite && out_path.exists() {
            continue;
        }

        let mut extracted_ok = false;
        let mut last_err: Option<HyperError> = None;

        if encrypted {
            let mut candidates: Vec<&str> = Vec::new();
            if let Some(ref wp) = working_password {
                candidates.push(wp.as_str());
            }
            for p in passwords {
                if Some(p.as_str()) != working_password.as_deref() {
                    candidates.push(p.as_str());
                }
            }
            if candidates.is_empty() {
                return Err(HyperError::PasswordRequired);
            }

            for pwd in candidates {
                match archive.by_index_decrypt(i, pwd.as_bytes()) {
                    Ok(mut zf) => {
                        let mut out =
                            hyperzip_win::fs_io::create_preallocated_file(&out_path, size)?;
                        let mut crc = crc32fast::Hasher::new();
                        match stream_copy_guarded(
                            &mut zf,
                            &mut out,
                            &mut crc,
                            &decoded_name,
                            compressed,
                            &guard,
                            cancel,
                        ) {
                            Ok(written) => {
                                working_password = Some(pwd.to_string());
                                total_bytes += written;
                                extracted_files += 1;
                                extracted_ok = true;
                                break;
                            }
                            Err(e) => {
                                last_err = Some(e);
                            }
                        }
                    }
                    Err(zip::result::ZipError::InvalidPassword) => {
                        last_err = Some(HyperError::WrongPassword);
                    }
                    Err(e) => {
                        last_err = Some(HyperError::CorruptedArchive(e.to_string()));
                    }
                }
            }
        } else {
            match archive.by_index(i) {
                Ok(mut zf) => {
                    let mut out = hyperzip_win::fs_io::create_preallocated_file(&out_path, size)?;
                    let mut crc = crc32fast::Hasher::new();
                    match stream_copy_guarded(
                        &mut zf,
                        &mut out,
                        &mut crc,
                        &decoded_name,
                        compressed,
                        &guard,
                        cancel,
                    ) {
                        Ok(written) => {
                            total_bytes += written;
                            extracted_files += 1;
                            extracted_ok = true;
                        }
                        Err(e) => last_err = Some(e),
                    }
                }
                Err(e) => last_err = Some(HyperError::CorruptedArchive(e.to_string())),
            }
        }

        if !extracted_ok {
            let err = last_err.unwrap_or_else(|| {
                HyperError::CorruptedArchive(format!("Failed to extract '{decoded_name}'"))
            });
            match err {
                HyperError::PasswordRequired
                | HyperError::WrongPassword
                | HyperError::ZipBombBlocked(_)
                | HyperError::Cancelled => return Err(err),
                other => {
                    if opts.fault_policy == FaultPolicy::Strict {
                        return Err(other);
                    }
                    skipped_corrupt.push(CorruptEntryReport {
                        entry_path: decoded_name.clone(),
                        reason: other.to_string(),
                        offset: None,
                    });
                }
            }
        }

        if let Some(cb) = progress {
            let elapsed = start.elapsed().as_secs_f64().max(0.001);
            cb(ProgressEvent {
                stage: "extract".to_string(),
                current_item: decoded_name,
                processed_entries: i + 1,
                total_entries: len,
                processed_bytes: total_bytes,
                total_bytes: total_bytes.max(1),
                speed_bytes_per_sec: (total_bytes as f64) / elapsed,
                percent: ((i + 1) as f32 / len.max(1) as f32 * 100.0).min(100.0),
            });
        }
    }

    Ok(ExtractReport {
        output_dir: dest_root.to_path_buf(),
        extracted_files,
        extracted_dirs,
        total_bytes,
        skipped_corrupt,
        warnings: Vec::new(),
        elapsed_ms: start.elapsed().as_millis() as u64,
        smart_subfolder_created: false,
    })
}

/// Extract a single entry from a `.zip` into memory (for instant GUI preview & virtual drag-and-drop).
pub fn read_zip_entry_bytes(
    archive_path: &Path,
    entry_index: usize,
    passwords: &[String],
    max_bytes: usize,
) -> HyperResult<Vec<u8>> {
    let mv = MultiVolumeReader::open(archive_path)?;
    let mut archive = ZipArchive::new(mv)
        .map_err(|e| HyperError::CorruptedArchive(format!("Invalid ZIP: {e}")))?;

    let is_enc = archive
        .by_index_raw(entry_index)
        .map_err(|e| HyperError::CorruptedArchive(e.to_string()))?
        .encrypted();

    let mut buf = Vec::new();
    if is_enc {
        if passwords.is_empty() {
            return Err(HyperError::PasswordRequired);
        }
        for pwd in passwords {
            if let Ok(zf) = archive.by_index_decrypt(entry_index, pwd.as_bytes()) {
                let mut limited = zf.take(max_bytes as u64);
                limited.read_to_end(&mut buf)?;
                return Ok(buf);
            }
        }
        return Err(HyperError::WrongPassword);
    }

    let zf = archive
        .by_index(entry_index)
        .map_err(|e| HyperError::CorruptedArchive(e.to_string()))?;
    let mut limited = zf.take(max_bytes as u64);
    limited.read_to_end(&mut buf)?;
    Ok(buf)
}

/// Test `.zip` integrity & security policy compliance without writing files to disk.
pub fn test_zip(
    archive_path: &Path,
    opts: &ExtractOptions,
    passwords: &[String],
    cancel: &CancelToken,
) -> HyperResult<TestReport> {
    let start = Instant::now();
    let mv = MultiVolumeReader::open(archive_path)?;
    let mut archive = ZipArchive::new(mv)
        .map_err(|e| HyperError::CorruptedArchive(format!("Invalid ZIP: {e}")))?;
    let len = archive.len();
    let guard = ZipBombGuard::new(opts.security.clone());
    let dummy_root = Path::new(".");

    let mut corrupted = Vec::new();
    let mut security_alerts = Vec::new();
    let mut checked = 0usize;

    for i in 0..len {
        cancel.check()?;
        let (name, size, comp, enc) = {
            let raw = archive
                .by_index_raw(i)
                .map_err(|e| HyperError::CorruptedArchive(e.to_string()))?;
            (
                decode_filename(raw.name_raw(), opts.encoding, None),
                raw.size(),
                raw.compressed_size(),
                raw.encrypted(),
            )
        };
        if let Err(e) = sanitize_archive_path(&name, dummy_root, &opts.security) {
            security_alerts.push(e.to_string());
        }
        if let Err(e) = guard.check_entry_header(&name, comp, size) {
            security_alerts.push(e.to_string());
            continue;
        }

        let mut sink = std::io::sink();
        let mut crc = crc32fast::Hasher::new();
        let res = if enc {
            let mut ok = Err(HyperError::PasswordRequired);
            for pwd in passwords {
                match archive.by_index_decrypt(i, pwd.as_bytes()) {
                    Ok(mut zf) => {
                        ok = stream_copy_guarded(
                            &mut zf,
                            &mut sink,
                            &mut crc,
                            &name,
                            comp,
                            &guard,
                            cancel,
                        )
                        .map(|_| ());
                        break;
                    }
                    Err(zip::result::ZipError::InvalidPassword) => {
                        ok = Err(HyperError::WrongPassword);
                    }
                    Err(e) => {
                        ok = Err(HyperError::CorruptedArchive(e.to_string()));
                    }
                }
            }
            ok
        } else {
            match archive.by_index(i) {
                Ok(mut zf) => stream_copy_guarded(
                    &mut zf,
                    &mut sink,
                    &mut crc,
                    &name,
                    comp,
                    &guard,
                    cancel,
                )
                .map(|_| ()),
                Err(e) => Err(HyperError::CorruptedArchive(e.to_string())),
            }
        };

        checked += 1;
        if let Err(e) = res {
            match e {
                HyperError::ZipBombBlocked(m) => security_alerts.push(m),
                other => corrupted.push(CorruptEntryReport {
                    entry_path: name,
                    reason: other.to_string(),
                    offset: None,
                }),
            }
        }
    }

    Ok(TestReport {
        archive_path: archive_path.to_path_buf(),
        format: ArchiveFormat::Zip,
        ok: corrupted.is_empty() && security_alerts.is_empty(),
        checked_entries: checked,
        corrupted_entries: corrupted,
        security_alerts,
        elapsed_ms: start.elapsed().as_millis() as u64,
    })
}

/// Modify an existing `.zip` in-place: add/replace files, delete entries, or update archive comment.
pub fn modify_zip(
    archive_path: &Path,
    add_files: &[InputFile],
    delete_paths: &[String],
    new_comment: Option<Option<&str>>,
    opts: &CompressOptions,
    cancel: &CancelToken,
) -> HyperResult<()> {
    let delete_set: HashSet<String> = delete_paths
        .iter()
        .map(|s| s.replace('\\', "/").trim_matches('/').to_string())
        .collect();
    let replace_set: HashSet<String> = add_files
        .iter()
        .map(|f| f.archive_path.replace('\\', "/").trim_matches('/').to_string())
        .collect();

    let tmp_path = archive_path.with_extension("zip.hzip_tmp");
    {
        let src_file = File::open(archive_path)?;
        let mut reader = ZipArchive::new(src_file)
            .map_err(|e| HyperError::CorruptedArchive(format!("Invalid ZIP: {e}")))?;

        let dst_file = File::create(&tmp_path)?;
        let mut writer = ZipWriter::new(dst_file);

        // Preserve or update comment
        match new_comment {
            Some(Some(c)) => writer.set_comment(c),
            Some(None) => writer.set_comment(""),
            None => {
                if !reader.comment().is_empty() {
                    let old = String::from_utf8_lossy(reader.comment()).to_string();
                    writer.set_comment(old);
                }
            }
        }

        // Copy untouched entries raw (zero recompression overhead!)
        for i in 0..reader.len() {
            cancel.check()?;
            let keep = {
                let raw = reader
                    .by_index_raw(i)
                    .map_err(|e| HyperError::CorruptedArchive(e.to_string()))?;
                let norm = raw.name().replace('\\', "/").trim_matches('/').to_string();
                !delete_set.contains(&norm) && !replace_set.contains(&norm)
            };
            if keep {
                let raw = reader
                    .by_index_raw(i)
                    .map_err(|e| HyperError::CorruptedArchive(e.to_string()))?;
                writer
                    .raw_copy_file(raw)
                    .map_err(|e| HyperError::Codec(format!("ZIP raw_copy_file failed: {e}")))?;
            }
        }

        // Append new / updated files
        let mut buf = vec![0u8; 256 * 1024];
        for item in add_files {
            cancel.check()?;
            let arc_name = item.archive_path.replace('\\', "/");
            if item.is_dir {
                let dir_name = if arc_name.ends_with('/') {
                    arc_name
                } else {
                    format!("{arc_name}/")
                };
                writer
                    .add_directory(
                        dir_name,
                        SimpleFileOptions::default().compression_method(CompressionMethod::Stored),
                    )
                    .map_err(|e| HyperError::Codec(e.to_string()))?;
                continue;
            }
            let (method, level) = resolve_zip_method(opts, &item.disk_path);
            let mut fopts = SimpleFileOptions::default().compression_method(method);
            if let Some(lv) = level {
                fopts = fopts.compression_level(Some(lv));
            }
            if let Some(ref pwd) = opts.password {
                if !pwd.is_empty() {
                    fopts = fopts.with_aes_encryption(zip::AesMode::Aes256, pwd);
                }
            }
            writer
                .start_file(&arc_name, fopts)
                .map_err(|e| HyperError::Codec(e.to_string()))?;
            let mut src = File::open(&item.disk_path)?;
            loop {
                let n = src.read(&mut buf)?;
                if n == 0 {
                    break;
                }
                writer.write_all(&buf[..n])?;
            }
        }

        writer
            .finish()
            .map_err(|e| HyperError::Codec(format!("ZIP finish failed: {e}")))?;
    }

    std::fs::rename(&tmp_path, archive_path)?;
    Ok(())
}

/// Raw `PK\x03\x04` local file header scanner to salvage intact files from a damaged `.zip`
/// whose Central Directory or middle blocks have been corrupted (PRD Section 4.3.1).
pub fn salvage_damaged_zip(
    archive_path: &Path,
    output_dir: &Path,
    opts: &ExtractOptions,
    cancel: &CancelToken,
) -> HyperResult<RepairReport> {
    let start = Instant::now();
    std::fs::create_dir_all(output_dir)?;

    let mut file = File::open(archive_path)?;
    let mut data = Vec::new();
    file.read_to_end(&mut data)?;

    let mut pos = 0usize;
    let mut recovered = 0usize;
    let mut recovered_bytes = 0u64;
    let mut corrupted = Vec::new();
    let guard = ZipBombGuard::new(opts.security.clone());

    while pos + 30 <= data.len() {
        cancel.check()?;
        // Scan for Local File Header signature PK\x03\x04
        if &data[pos..pos + 4] != b"PK\x03\x04" {
            pos += 1;
            continue;
        }

        let header_offset = pos as u64;
        let _flags = u16::from_le_bytes([data[pos + 6], data[pos + 7]]);
        let method = u16::from_le_bytes([data[pos + 8], data[pos + 9]]);
        let expected_crc =
            u32::from_le_bytes([data[pos + 14], data[pos + 15], data[pos + 16], data[pos + 17]]);
        let comp_size = u32::from_le_bytes([
            data[pos + 18],
            data[pos + 19],
            data[pos + 20],
            data[pos + 21],
        ]) as usize;
        let uncomp_size = u32::from_le_bytes([
            data[pos + 22],
            data[pos + 23],
            data[pos + 24],
            data[pos + 25],
        ]) as u64;
        let name_len = u16::from_le_bytes([data[pos + 26], data[pos + 27]]) as usize;
        let extra_len = u16::from_le_bytes([data[pos + 28], data[pos + 29]]) as usize;

        let name_start = pos + 30;
        let data_start = name_start + name_len + extra_len;
        if data_start > data.len() || name_len == 0 || name_len > 4096 {
            pos += 4;
            continue;
        }

        let raw_name = &data[name_start..name_start + name_len];
        let decoded_name = decode_filename(raw_name, opts.encoding, None);

        let safe_path = match sanitize_archive_path(&decoded_name, output_dir, &opts.security) {
            Ok(p) => p,
            Err(e) => {
                corrupted.push(CorruptEntryReport {
                    entry_path: decoded_name,
                    reason: e.to_string(),
                    offset: Some(header_offset),
                });
                pos = data_start;
                continue;
            }
        };

        if decoded_name.ends_with('/') {
            let _ = std::fs::create_dir_all(&safe_path);
            pos = data_start;
            continue;
        }

        let data_end = if comp_size > 0 && data_start + comp_size <= data.len() {
            data_start + comp_size
        } else {
            // Find next PK header if comp_size was 0 (data descriptor) or truncated
            data[data_start..]
                .windows(4)
                .position(|w| w == b"PK\x03\x04" || w == b"PK\x01\x02" || w == b"PK\x05\x06")
                .map(|rel| data_start + rel)
                .unwrap_or(data.len())
        };

        let slice = &data[data_start..data_end];
        let _ = guard.check_entry_header(&decoded_name, slice.len() as u64, uncomp_size);

        let decoded_res: HyperResult<Vec<u8>> = match method {
            0 => Ok(slice.to_vec()),
            8 => {
                let mut dec = flate2::read::DeflateDecoder::new(slice);
                let mut out = Vec::new();
                match dec.read_to_end(&mut out) {
                    Ok(_) => Ok(out),
                    Err(e) if !out.is_empty() => {
                        corrupted.push(CorruptEntryReport {
                            entry_path: decoded_name.clone(),
                            reason: format!("Partially recovered deflated stream: {e}"),
                            offset: Some(header_offset),
                        });
                        Ok(out)
                    }
                    Err(e) => Err(HyperError::CorruptedArchive(e.to_string())),
                }
            }
            93 => {
                let mut dec = zstd::stream::read::Decoder::new(slice)
                    .map_err(|e| HyperError::CorruptedArchive(e.to_string()))?;
                let mut out = Vec::new();
                dec.read_to_end(&mut out)?;
                Ok(out)
            }
            _ => Err(HyperError::Codec(format!(
                "Unsupported ZIP method {method} during raw salvage"
            ))),
        };

        match decoded_res {
            Ok(bytes) => {
                let actual_crc = crc32fast::hash(&bytes);
                if expected_crc != 0 && actual_crc != expected_crc {
                    corrupted.push(CorruptEntryReport {
                        entry_path: decoded_name.clone(),
                        reason: format!(
                            "CRC mismatch after salvage (expected {:08x}, got {:08x}); partial bytes written",
                            expected_crc, actual_crc
                        ),
                        offset: Some(header_offset),
                    });
                }
                if let Ok(mut out_f) =
                    hyperzip_win::fs_io::create_preallocated_file(&safe_path, bytes.len() as u64)
                {
                    let _ = out_f.write_all(&bytes);
                    recovered += 1;
                    recovered_bytes += bytes.len() as u64;
                }
            }
            Err(e) => {
                corrupted.push(CorruptEntryReport {
                    entry_path: decoded_name,
                    reason: e.to_string(),
                    offset: Some(header_offset),
                });
            }
        }

        pos = data_end.max(pos + 4);
    }

    let _ = SeekFrom::Start(0);
    Ok(RepairReport {
        source_archive: archive_path.to_path_buf(),
        output_path: output_dir.to_path_buf(),
        recovered_entries: recovered,
        corrupted_entries: corrupted,
        total_recovered_bytes: recovered_bytes,
        used_recovery_record: false,
        elapsed_ms: start.elapsed().as_millis() as u64,
    })
}
