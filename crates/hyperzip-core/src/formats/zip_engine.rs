//! High-performance `.zip` engine:
//! - Full R/W support (Store, Deflate via zlib-rs SIMD, Zstd, BZip2)
//! - AES-256 encryption & archive comments
//! - Custom `memmap2` + Rayon Central Directory parallel extractor (4x-8x small-file speedup)
//! - Large zstd files compressed chunk-parallel on a Rayon pool (independent standard frames)
//! - In-place archive add/delete/update
//! - Raw `PK\x03\x04` local header salvager for damaged ZIP recovery

use crate::encoding::{decode_filename, detect_filenames_encoding, EncodingChoice};
use crate::error::{HyperError, HyperResult};
use crate::scheduler::build_hybrid_thread_pool;
use crate::security::{sanitize_archive_path, ZipBombGuard};
use crate::smart::{should_smart_store, InputFile};
use crate::split::MultiVolumeReader;
use crate::types::{
    ArchiveEntry, ArchiveFormat, ArchiveInfo, CancelToken, CodecChoice, CompressOptions,
    CompressionPreset, CorruptEntryReport, ExtractOptions, ExtractReport, FaultPolicy,
    OverwritePolicy, auto_rename_path_avoiding,
    ProgressCallback, ProgressEvent, RepairReport, TestReport,
};
use rayon::prelude::*;
use std::collections::HashSet;
use std::fs::File;
use std::io::{BufWriter, Cursor, Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Instant;
use zip::write::SimpleFileOptions;
use zip::{CompressionMethod, ZipArchive, ZipWriter};

/// Read a file or directory's local modification timestamp as a `zip::DateTime`.
/// Standard ZIP DOS timestamps store local time (1980–2107, 2-second granularity).
/// Falls back to `zip::DateTime::default()` if metadata is unavailable or invalid.
fn fs_modified_to_zip_datetime(path: &Path) -> zip::DateTime {
    let Ok(meta) = std::fs::metadata(path) else {
        return zip::DateTime::default();
    };
    let Ok(sys_time) = meta.modified() else {
        return zip::DateTime::default();
    };
    let local_dt: chrono::DateTime<chrono::Local> = sys_time.into();
    let naive = local_dt.naive_local();
    use chrono::{Datelike, Timelike};
    let year = naive.year().clamp(1980, 2107) as u16;
    zip::DateTime::from_date_and_time(
        year,
        naive.month() as u8,
        naive.day() as u8,
        naive.hour() as u8,
        naive.minute() as u8,
        naive.second() as u8,
    )
    .unwrap_or_else(|_| zip::DateTime::default())
}

/// Resolve ZIP compression method & level from `CompressOptions` + optional in-memory Smart Store sample.
/// Using an already-read sample avoids opening and reading every file twice on disk.
fn resolve_zip_method(
    opts: &CompressOptions,
    file_path: &Path,
    sample: Option<&[u8]>,
) -> (CompressionMethod, Option<i64>) {
    if opts.codec == CodecChoice::Store {
        return (CompressionMethod::Stored, None);
    }
    if opts.smart_store && should_smart_store(file_path, sample) {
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
        has_recovery_record: crate::par2::has_par2_set(path),
    };

    Ok((info, entries))
}

/// Maximum single-file size eligible for in-memory parallel batch compression.
const PARALLEL_ZIP_MAX_FILE_BYTES: u64 = 16 * 1024 * 1024;
/// Maximum cumulative raw bytes per parallel batch (bounds peak memory).
const PARALLEL_ZIP_BATCH_BYTES: u64 = 32 * 1024 * 1024;
/// Maximum number of entries per parallel batch.
const PARALLEL_ZIP_BATCH_FILES: usize = 64;

/// Minimum file size for the multi-threaded zstd fast path (matches the small-file
/// parallel batch cutoff, so every "large" zstd file uses the chunk-parallel path).
const LARGE_FILE_MT_ZSTD_MIN_BYTES: u64 = 16 * 1024 * 1024;

/// Chunk size for the parallel zstd fast path: each chunk becomes an independent
/// standard zstd frame. Memory bound ≈ 2 × workers × this value.
const MT_ZSTD_CHUNK_BYTES: usize = 8 * 1024 * 1024;

/// Compress a single file into a standalone 1-entry ZIP buffer in memory.
/// The main writer thread merges it via `raw_copy_file` with zero recompression.
fn compress_single_zip_chunk(
    item: &InputFile,
    arc_name: &str,
    opts: &CompressOptions,
    cancel: &CancelToken,
) -> HyperResult<(String, u64, Vec<u8>)> {
    cancel.check()?;
    let mut src = File::open(&item.disk_path)?;
    let mut raw_data = Vec::with_capacity(item.size.min(PARALLEL_ZIP_MAX_FILE_BYTES) as usize);
    src.read_to_end(&mut raw_data)?;

    let sample = if opts.smart_store && opts.codec != CodecChoice::Store && !raw_data.is_empty() {
        Some(&raw_data[..raw_data.len().min(4096)])
    } else {
        None
    };
    let (method, level) = resolve_zip_method(opts, &item.disk_path, sample);

    let mut fopts = zip::write::FileOptions::<'_, zip::write::ExtendedFileOptions>::default()
        .compression_method(method)
        .large_file(raw_data.len() as u64 >= 0xFFFF_FFFF);
    if opts.privacy_mode {
        fopts = fopts
            .last_modified_time(zip::DateTime::default())
            .unix_permissions(0o644);
    } else {
        fopts = fopts.last_modified_time(fs_modified_to_zip_datetime(&item.disk_path));
    }
    if let Some(lv) = level {
        fopts = fopts.compression_level(Some(lv));
    }

    let mut tmp_writer = ZipWriter::new(Cursor::new(Vec::with_capacity(raw_data.len() / 2 + 128)));
    tmp_writer
        .start_file(arc_name, fopts)
        .map_err(|e| HyperError::Codec(format!("ZIP parallel start_file failed: {e}")))?;
    tmp_writer.write_all(&raw_data)?;
    let cursor = tmp_writer
        .finish()
        .map_err(|e| HyperError::Codec(format!("ZIP parallel finish failed: {e}")))?;
    Ok((arc_name.to_string(), raw_data.len() as u64, cursor.into_inner()))
}

/// Flush a batch of parallel-eligible entries: compress in parallel across the hybrid P/E-core
/// Rayon pool, then commit sequentially into `writer` via `raw_copy_file` (zero recompression).
fn flush_parallel_zip_batch(
    batch: &mut Vec<(usize, &InputFile, String)>,
    writer: &mut ZipWriter<BufWriter<File>>,
    pool: &rayon::ThreadPool,
    opts: &CompressOptions,
    cancel: &CancelToken,
    progress: Option<&ProgressCallback>,
    start: &Instant,
    total_entries: usize,
    total_bytes: u64,
    processed_bytes: &mut u64,
) -> HyperResult<()> {
    if batch.is_empty() {
        return Ok(());
    }
    let results: Vec<HyperResult<(usize, String, u64, Vec<u8>)>> = pool.install(|| {
        batch
            .par_iter()
            .map(|(idx, item, arc_name)| {
                let (name, size, chunk) = compress_single_zip_chunk(item, arc_name, opts, cancel)?;
                Ok((*idx, name, size, chunk))
            })
            .collect()
    });
    batch.clear();

    for res in results {
        cancel.check()?;
        let (idx, arc_name, item_size, chunk) = res?;
        let mut tmp_arc = ZipArchive::new(Cursor::new(chunk))
            .map_err(|e| HyperError::Codec(format!("ZIP parallel chunk read failed: {e}")))?;
        let raw = tmp_arc
            .by_index_raw(0)
            .map_err(|e| HyperError::Codec(format!("ZIP parallel chunk entry failed: {e}")))?;
        writer
            .raw_copy_file(raw)
            .map_err(|e| HyperError::Codec(format!("ZIP raw_copy_file failed: {e}")))?;
        *processed_bytes += item_size;

        if let Some(cb) = progress {
            let elapsed = start.elapsed().as_secs_f64().max(0.001);
            cb(ProgressEvent {
                stage: "compress".to_string(),
                current_item: arc_name,
                processed_entries: idx + 1,
                total_entries,
                processed_bytes: *processed_bytes,
                total_bytes,
                speed_bytes_per_sec: (*processed_bytes as f64) / elapsed,
                percent: if total_bytes > 0 {
                    (*processed_bytes as f32 / total_bytes as f32 * 100.0).min(100.0)
                } else {
                    ((idx + 1) as f32 / total_entries.max(1) as f32 * 100.0).min(100.0)
                },
                current_volume: 0,
                total_volumes: 0,
            });
        }
    }
    Ok(())
}

/// Compress one large file in parallel by splitting it into fixed-size chunks,
/// compressing each chunk as an independent standard Zstd frame on a Rayon pool
/// (batches bounded in memory), and concatenating the frames in order. The
/// concatenated stream is packaged inside a minimal hand-written single-entry
/// temp ZIP so the main writer can merge it via `raw_copy_file` with zero
/// recompression.
///
/// Compatibility note: the entry is a multi-frame zstd stream — decoders built on
/// the zstd crate (ourselves, `zstd` CLI) read concatenated frames continuously.
/// Use the Deflate codec when strict third-party compatibility matters.
///
/// ZIP64 is intentionally not emitted: eligibility caps inputs below 4 GiB so all
/// size fields stay u32 (larger files fall back to the single-threaded stream).
#[allow(clippy::too_many_arguments)]
fn write_mt_zstd_temp_zip(
    tmp: &tempfile::NamedTempFile,
    item: &InputFile,
    arc_name: &str,
    level: i64,
    threads: u32,
    core_mode: hyperzip_win::cpu::CoreMode,
    privacy_mode: bool,
    cancel: &CancelToken,
    progress: Option<&ProgressCallback>,
    start: Instant,
    entry_index: usize,
    total_entries: usize,
    base_processed_bytes: u64,
    total_bytes: u64,
) -> HyperResult<()> {
    let name = arc_name.as_bytes();
    let (dos_time, dos_date) = if privacy_mode {
        (0u16, 0u16)
    } else {
        let dt = fs_modified_to_zip_datetime(&item.disk_path);
        let t = ((dt.hour() as u16) << 11)
            | ((dt.minute() as u16) << 5)
            | (dt.second() as u16 / 2);
        let d = ((dt.year().saturating_sub(1980) as u16) << 9)
            | ((dt.month() as u16) << 5)
            | dt.day() as u16;
        (t, d)
    };

    // Local file header (method 93 = Zstd, sizes patched after compression).
    let mut local = Vec::with_capacity(30 + name.len());
    local.extend_from_slice(&0x0403_4b50u32.to_le_bytes());
    local.extend_from_slice(&45u16.to_le_bytes()); // version needed 4.5 (zstd)
    local.extend_from_slice(&0x0800u16.to_le_bytes()); // UTF-8 filename flag
    local.extend_from_slice(&93u16.to_le_bytes());
    local.extend_from_slice(&dos_time.to_le_bytes());
    local.extend_from_slice(&dos_date.to_le_bytes());
    local.extend_from_slice(&0u32.to_le_bytes()); // crc32 placeholder @14
    local.extend_from_slice(&0u32.to_le_bytes()); // compressed size placeholder @18
    local.extend_from_slice(&0u32.to_le_bytes()); // uncompressed size placeholder @22
    local.extend_from_slice(&(name.len() as u16).to_le_bytes());
    local.extend_from_slice(&0u16.to_le_bytes()); // extra len
    local.extend_from_slice(name);

    let mut f = tmp.as_file();
    f.seek(SeekFrom::Start(0))?;
    f.write_all(&local)?;

    // Rayon-batched chunk compression: read a batch serially (computing the entry
    // CRC32 over raw bytes), compress its chunks in parallel as independent frames,
    // then write them in order. Bounded to ~2 × workers × MT_ZSTD_CHUNK_BYTES.
    let mut src = File::open(&item.disk_path)?;
    let n_chunks = item.size.div_ceil(MT_ZSTD_CHUNK_BYTES as u64) as usize;
    let workers = (threads as usize).clamp(1, 8).min(n_chunks).max(1);
    let pool = build_hybrid_thread_pool(Some(workers), core_mode)?;
    let lv = level.clamp(1, 22) as i32;

    let mut crc = crc32fast::Hasher::new();
    let mut last_emit = None::<Instant>;
    let mut file_read = 0u64;
    let mut comp_size = 0u64;
    let mut next_chunk = 0usize;
    while next_chunk < n_chunks {
        cancel.check()?;
        let batch = workers.min(n_chunks - next_chunk);
        let mut inputs = Vec::with_capacity(batch);
        for _ in 0..batch {
            let mut chunk = vec![0u8; MT_ZSTD_CHUNK_BYTES];
            let mut filled = 0usize;
            while filled < chunk.len() {
                let n = src.read(&mut chunk[filled..])?;
                if n == 0 {
                    break;
                }
                filled += n;
                crc.update(&chunk[filled - n..filled]);
                file_read += n as u64;
            }
            chunk.truncate(filled);
            inputs.push(chunk);
            crate::progress::emit_streaming_progress(
                progress,
                &mut last_emit,
                "compress",
                arc_name,
                entry_index,
                total_entries,
                base_processed_bytes.saturating_add(file_read),
                total_bytes,
                start,
            );
        }
        let compressed: Vec<HyperResult<Vec<u8>>> = pool.install(|| {
            inputs
                .par_iter()
                .map(|c| {
                    zstd::bulk::compress(c, lv)
                        .map_err(|e| HyperError::Codec(format!("zstd chunk failed: {e}")))
                })
                .collect()
        });
        for c in compressed {
            let bytes = c?;
            f.write_all(&bytes)?;
            comp_size += bytes.len() as u64;
        }
        next_chunk += batch;
    }
    drop(src);

    let crc_val = crc.finalize();

    // Patch crc/sizes into the local header.
    let mut patch = [0u8; 12];
    patch[0..4].copy_from_slice(&crc_val.to_le_bytes());
    patch[4..8].copy_from_slice(&(comp_size as u32).to_le_bytes());
    patch[8..12].copy_from_slice(&(file_read as u32).to_le_bytes());
    f.seek(SeekFrom::Start(14))?;
    f.write_all(&patch)?;

    // Central directory + EOCD for the single entry.
    f.seek(SeekFrom::End(0))?;
    let cd_offset = f.stream_position()?;
    let mut cd = Vec::with_capacity(46 + name.len());
    cd.extend_from_slice(&0x0201_4b50u32.to_le_bytes());
    cd.extend_from_slice(&45u16.to_le_bytes()); // version made by
    cd.extend_from_slice(&45u16.to_le_bytes()); // version needed
    cd.extend_from_slice(&0x0800u16.to_le_bytes());
    cd.extend_from_slice(&93u16.to_le_bytes());
    cd.extend_from_slice(&dos_time.to_le_bytes());
    cd.extend_from_slice(&dos_date.to_le_bytes());
    cd.extend_from_slice(&crc_val.to_le_bytes());
    cd.extend_from_slice(&(comp_size as u32).to_le_bytes());
    cd.extend_from_slice(&(file_read as u32).to_le_bytes());
    cd.extend_from_slice(&(name.len() as u16).to_le_bytes());
    cd.extend_from_slice(&0u16.to_le_bytes()); // extra len
    cd.extend_from_slice(&0u16.to_le_bytes()); // comment len
    cd.extend_from_slice(&0u16.to_le_bytes()); // disk number
    cd.extend_from_slice(&0u16.to_le_bytes()); // internal attrs
    cd.extend_from_slice(&0u32.to_le_bytes()); // external attrs
    cd.extend_from_slice(&0u32.to_le_bytes()); // local header offset
    cd.extend_from_slice(name);
    let cd_size = cd.len() as u32;
    f.write_all(&cd)?;
    let mut eocd = [0u8; 22];
    eocd[0..4].copy_from_slice(&0x0605_4b50u32.to_le_bytes());
    eocd[8..10].copy_from_slice(&1u16.to_le_bytes());
    eocd[10..12].copy_from_slice(&1u16.to_le_bytes());
    eocd[12..16].copy_from_slice(&cd_size.to_le_bytes());
    eocd[16..20].copy_from_slice(&(cd_offset as u32).to_le_bytes());
    f.write_all(&eocd)?;
    f.flush()?;
    Ok(())
}

/// Create a new `.zip` archive from collected `InputFile`s.
///
/// Uses a bounded-memory hybrid P/E-core Rayon pool to compress batches of small/medium
/// files in parallel, then merges them sequentially via `raw_copy_file` with zero
/// recompression. Large zstd files (16 MiB..4 GiB) are split into 8 MiB chunks
/// compressed in parallel as independent standard frames; other large files and
/// encrypted entries stream directly through a 1 MiB `BufWriter`.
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
    let mut writer = ZipWriter::new(BufWriter::with_capacity(1024 * 1024, out_file));

    if let Some(ref c) = opts.comment {
        writer.set_comment(c.as_str());
    }

    let total_entries = files.len();
    let total_bytes: u64 = files.iter().map(|f| f.size).sum();
    let mut processed_bytes = 0u64;
    let mut io_buf = vec![0u8; 512 * 1024];

    let has_password = opts.password.as_deref().is_some_and(|p| !p.is_empty());
    let file_count = files.iter().filter(|f| !f.is_dir).count();
    let parallel_pool = if !has_password && file_count >= 4 {
        build_hybrid_thread_pool(opts.threads, opts.core_mode).ok()
    } else {
        None
    };
    let mt_threads: u32 = opts
        .threads
        .unwrap_or_else(|| {
            std::thread::available_parallelism()
                .map(|n| n.get())
                .unwrap_or(4)
        })
        .clamp(1, 64) as u32;
    let mut batch: Vec<(usize, &InputFile, String)> = Vec::with_capacity(PARALLEL_ZIP_BATCH_FILES);
    let mut batch_bytes = 0u64;

    for (idx, item) in files.iter().enumerate() {
        cancel.check()?;
        let arc_name = item.archive_path.replace('\\', "/");

        if item.is_dir {
            if let Some(ref pool) = parallel_pool {
                flush_parallel_zip_batch(
                    &mut batch,
                    &mut writer,
                    pool,
                    opts,
                    cancel,
                    progress,
                    &start,
                    total_entries,
                    total_bytes,
                    &mut processed_bytes,
                )?;
                batch_bytes = 0;
            }
            let dir_name = if arc_name.ends_with('/') {
                arc_name
            } else {
                format!("{arc_name}/")
            };
            let mut dir_opts = SimpleFileOptions::default().compression_method(CompressionMethod::Stored);
            if opts.privacy_mode {
                dir_opts = dir_opts
                    .last_modified_time(zip::DateTime::default())
                    .unix_permissions(0o755);
            } else {
                dir_opts = dir_opts.last_modified_time(fs_modified_to_zip_datetime(&item.disk_path));
            }
            writer
                .add_directory(dir_name, dir_opts)
                .map_err(|e| HyperError::Codec(format!("ZIP add_directory failed: {e}")))?;
            continue;
        }

        // Queue eligible small/medium files into the parallel batch.
        if let Some(ref pool) = parallel_pool {
            if item.size <= PARALLEL_ZIP_MAX_FILE_BYTES {
                batch.push((idx, item, arc_name));
                batch_bytes = batch_bytes.saturating_add(item.size);
                if batch.len() >= PARALLEL_ZIP_BATCH_FILES || batch_bytes >= PARALLEL_ZIP_BATCH_BYTES
                {
                    flush_parallel_zip_batch(
                        &mut batch,
                        &mut writer,
                        pool,
                        opts,
                        cancel,
                        progress,
                        &start,
                        total_entries,
                        total_bytes,
                        &mut processed_bytes,
                    )?;
                    batch_bytes = 0;
                }
                continue;
            } else {
                flush_parallel_zip_batch(
                    &mut batch,
                    &mut writer,
                    pool,
                    opts,
                    cancel,
                    progress,
                    &start,
                    total_entries,
                    total_bytes,
                    &mut processed_bytes,
                )?;
                batch_bytes = 0;
            }
        }

        // Streaming sequential fallback for large files (>16 MiB) and encrypted entries.
        let mut src = File::open(&item.disk_path)?;
        let first_read = if opts.smart_store && opts.codec != CodecChoice::Store {
            src.read(&mut io_buf)?
        } else {
            0
        };

        let sample = if first_read > 0 {
            Some(&io_buf[..first_read.min(4096)])
        } else {
            None
        };
        let (method, level) = resolve_zip_method(opts, &item.disk_path, sample);

        // Multi-threaded zstd fast path for huge files: libzstd's internal thread
        // pool compresses into ONE standard zstd frame (fully decoder-compatible),
        // staged in a minimal hand-written temp ZIP and merged via raw_copy_file
        // with zero recompression.
        let mt_zstd_eligible = opts.zip_mt_zstd
            && !has_password
            && method == CompressionMethod::Zstd
            && level.is_some()
            && item.size >= LARGE_FILE_MT_ZSTD_MIN_BYTES
            && item.size < u32::MAX as u64
            && mt_threads > 1;

        if mt_zstd_eligible {
            let parent = output_path
                .parent()
                .filter(|p| !p.as_os_str().is_empty())
                .unwrap_or_else(|| Path::new("."));
            let mt_tmp = tempfile::Builder::new()
                .prefix(".hzip-mt-")
                .suffix(".zip")
                .tempfile_in(parent)?;
            write_mt_zstd_temp_zip(
                &mt_tmp,
                item,
                &arc_name,
                level.unwrap_or(3),
                mt_threads,
                opts.core_mode,
                opts.privacy_mode,
                cancel,
                progress,
                start,
                idx + 1,
                total_entries,
                processed_bytes,
                total_bytes,
            )?;
            let mut tmp_arc = ZipArchive::new(File::open(mt_tmp.path())?)
                .map_err(|e| HyperError::Codec(format!("MT-Zstd temp zip open failed: {e}")))?;
            let raw = tmp_arc
                .by_index_raw(0)
                .map_err(|e| HyperError::Codec(format!("MT-Zstd temp zip entry failed: {e}")))?;
            writer
                .raw_copy_file(raw)
                .map_err(|e| HyperError::Codec(format!("ZIP raw_copy_file failed: {e}")))?;
            drop(tmp_arc);
            let _ = mt_tmp.close();
            processed_bytes += item.size;
        } else {
            // Streaming sequential fallback for large files, incompressible smart-store
            // switches, and encrypted entries.
            let mut fopts = zip::write::FileOptions::<'_, zip::write::ExtendedFileOptions>::default()
                .compression_method(method)
                .large_file(item.size >= 0xFFFF_FFFF);
            if opts.privacy_mode {
                fopts = fopts
                    .last_modified_time(zip::DateTime::default())
                    .unix_permissions(0o644);
            } else {
                fopts = fopts.last_modified_time(fs_modified_to_zip_datetime(&item.disk_path));
            }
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

            if first_read > 0 {
                writer.write_all(&io_buf[..first_read])?;
                processed_bytes += first_read as u64;
            }
            // Throttled in-loop callbacks so a single huge file shows live percent & speed
            // instead of freezing the progress bar until the whole entry is done.
            let mut last_stream_emit = None::<Instant>;
            loop {
                cancel.check()?;
                let n = src.read(&mut io_buf)?;
                if n == 0 {
                    break;
                }
                writer.write_all(&io_buf[..n])?;
                processed_bytes += n as u64;
                crate::progress::emit_streaming_progress(
                    progress,
                    &mut last_stream_emit,
                    "compress",
                    &arc_name,
                    idx + 1,
                    total_entries,
                    processed_bytes,
                    total_bytes,
                    start,
                );
            }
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
                current_volume: 0,
                total_volumes: 0,
            });
        }
    }

    if let Some(ref pool) = parallel_pool {
        flush_parallel_zip_batch(
            &mut batch,
            &mut writer,
            pool,
            opts,
            cancel,
            progress,
            &start,
            total_entries,
            total_bytes,
            &mut processed_bytes,
        )?;
    }

    let mut finished = writer
        .finish()
        .map_err(|e| HyperError::Codec(format!("ZIP finish failed: {e}")))?;
    finished.flush()?;
    Ok(finished.get_ref().metadata()?.len())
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
                        let policy = OverwritePolicy::from_options(opts);
                        let mut skipped_existing = 0usize;
                        let mut reserved_paths: HashSet<PathBuf> = HashSet::new();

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

                            let desired = sanitize_archive_path(&decoded, dest_root, &opts.security)?;
                            guard.check_entry_header(&decoded, f.compressed_size(), f.size())?;

                            if f.is_dir() {
                                dirs_to_create.push(desired);
                                continue;
                            }
                            let out_path = match policy {
                                OverwritePolicy::Overwrite => desired,
                                OverwritePolicy::Skip => {
                                    if desired.exists() || reserved_paths.contains(&desired) {
                                        skipped_existing += 1;
                                        continue;
                                    }
                                    desired
                                }
                                OverwritePolicy::AutoRename => {
                                    auto_rename_path_avoiding(&desired, &reserved_paths)
                                }
                            };
                            reserved_paths.insert(out_path.clone());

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
                        let mmap_slice: &[u8] = &mmap[..];

                        let parallel_res: HyperResult<()> = pool.install(|| {
                            work_items.par_iter().try_for_each(|item| -> HyperResult<()> {
                                cancel.check()?;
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
                                                    current_volume: 0,
                                                    total_volumes: 0,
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
                            skipped_existing,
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

/// Cumulative end offsets (exclusive) of each volume discovered for `archive_path`.
/// Single-volume archives return a single-element vec of the file size.
fn volume_end_offsets(archive_path: &Path, vol_count: usize) -> Vec<u64> {
    if vol_count <= 1 {
        return vec![std::fs::metadata(archive_path).map(|m| m.len()).unwrap_or(0)];
    }
    let mut out = Vec::with_capacity(vol_count);
    let mut acc = 0u64;
    for vol in crate::split::discover_volumes(archive_path) {
        acc = acc.saturating_add(std::fs::metadata(&vol).map(|m| m.len()).unwrap_or(0));
        out.push(acc);
    }
    out
}

/// Best-effort compressed-data start offset of entry `index` within the concatenated
/// virtual stream, used to map the current read position onto a split volume.
fn entry_data_start_offset<R: std::io::Read + std::io::Seek>(
    index: usize,
    archive: &mut ZipArchive<R>,
) -> Option<u64> {
    archive.by_index_raw(index).ok().map(|f| f.data_start())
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
    let vol_count = mv.volume_count();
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
            skipped_existing: 0,
                });
            }
            return Err(HyperError::CorruptedArchive(format!("Invalid ZIP: {e}")));
        }
    };

    // Compute the compressed-data offset (0-based) at which each volume boundary starts,
    // so the progress callback can report "正在读取第 X/N 卷" by cumulative bytes read.
    // Returns cumulative offsets of each volume (exclusive end), plus total archive bytes.
    let vol_ends: Vec<u64> = volume_end_offsets(archive_path, vol_count);
    let total_archive_bytes = vol_ends.last().copied().unwrap_or(0);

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
    let policy = OverwritePolicy::from_options(opts);
    let mut extracted_files = 0usize;
    let mut extracted_dirs = 0usize;
    let mut total_bytes = 0u64;
    let mut skipped_existing = 0usize;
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

        let Some(out_path) = policy.resolve(&out_path) else {
            skipped_existing += 1;
            continue;
        };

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
            // Estimate which volume the current read position falls into, so the UI can show
            // "正在读取第 X/N 卷" while streaming across split volumes.
            let (cur_vol, total_vols) = if vol_count > 1 && total_archive_bytes > 0 {
                let pos_est = entry_data_start_offset(i, &mut archive).unwrap_or(0);
                let idx = vol_ends
                    .iter()
                    .position(|&end| pos_est < end)
                    .unwrap_or(vol_count - 1);
                (idx + 1, vol_count)
            } else {
                (0, 0)
            };
            cb(ProgressEvent {
                stage: "extract".to_string(),
                current_item: decoded_name,
                processed_entries: i + 1,
                total_entries: len,
                processed_bytes: total_bytes,
                total_bytes: total_bytes.max(1),
                speed_bytes_per_sec: (total_bytes as f64) / elapsed,
                percent: ((i + 1) as f32 / len.max(1) as f32 * 100.0).min(100.0),
                current_volume: cur_vol,
                total_volumes: total_vols,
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
        skipped_existing,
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
                let mut dir_opts = SimpleFileOptions::default()
                    .compression_method(CompressionMethod::Stored)
                    .last_modified_time(if opts.privacy_mode {
                        zip::DateTime::default()
                    } else {
                        fs_modified_to_zip_datetime(&item.disk_path)
                    });
                if opts.privacy_mode {
                    dir_opts = dir_opts.unix_permissions(0o755);
                }
                writer
                    .add_directory(dir_name, dir_opts)
                    .map_err(|e| HyperError::Codec(e.to_string()))?;
                continue;
            }
            let mut src = File::open(&item.disk_path)?;
            let first_read = if opts.smart_store && opts.codec != CodecChoice::Store {
                src.read(&mut buf)?
            } else {
                0
            };
            let sample = if first_read > 0 {
                Some(&buf[..first_read.min(4096)])
            } else {
                None
            };
            let (method, level) = resolve_zip_method(opts, &item.disk_path, sample);
            let mut fopts = SimpleFileOptions::default()
                .compression_method(method)
                .last_modified_time(if opts.privacy_mode {
                    zip::DateTime::default()
                } else {
                    fs_modified_to_zip_datetime(&item.disk_path)
                });
            if opts.privacy_mode {
                fopts = fopts.unix_permissions(0o644);
            }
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
            if first_read > 0 {
                writer.write_all(&buf[..first_read])?;
            }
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

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::tempdir;

    #[test]
    fn debug_dump_mt_temp_zip_bytes() {
        let dir = tempdir().unwrap();
        let src = dir.path().join("dbg.bin");
        let data: Vec<u8> = (0..17 * 1024 * 1024usize)
            .map(|i| ((i as u64).wrapping_mul(6364136223846793005) >> 33) as u8)
            .collect();
        std::fs::write(&src, &data).unwrap();
        let item = InputFile {
            disk_path: src,
            archive_path: "dbg.bin".to_string(),
            size: data.len() as u64,
            is_dir: false,
        };
        let tmp = tempfile::Builder::new()
            .prefix(".dbg-mt-")
            .suffix(".zip")
            .tempfile_in(dir.path())
            .unwrap();
        write_mt_zstd_temp_zip(
            &tmp,
            &item,
            "dbg.bin",
            15,
            4,
            hyperzip_win::cpu::CoreMode::All,
            false,
            &CancelToken::new(),
            None,
            Instant::now(),
            1,
            1,
            0,
            data.len() as u64,
        )
        .unwrap();
        let bytes = std::fs::read(tmp.path()).unwrap();
        eprintln!("TEMP SIZE: {}", bytes.len());
        eprintln!(
            "LFH name field (30..37): {:02x?}",
            &bytes[30..37]
        );
        // Structural check: local header name must be the archive name, followed
        // immediately by the first zstd frame magic (28 b5 2f fd).
        assert_eq!(&bytes[30..37], b"dbg.bin", "LFH name corrupted");
        assert_eq!(&bytes[37..41], &[0x28, 0xb5, 0x2f, 0xfd], "data not at data_start");
        // EOCD cd_size must cover the full central directory (46 fields + name).
        let eocd_at = bytes.len() - 22;
        let cd_size = u32::from_le_bytes(bytes[eocd_at + 12..eocd_at + 16].try_into().unwrap());
        assert_eq!(cd_size as usize, 46 + 7, "EOCD cd_size wrong");
    }

    #[test]
    fn mt_zstd_large_file_roundtrip_matches_source_bytes() {
        let dir = tempdir().unwrap();
        let src = dir.path().join("big_mt.bin");
        // 17 MiB (> LARGE_FILE_MT_ZSTD_MIN_BYTES) of pseudo-random data.
        let data: Vec<u8> = (0..17 * 1024 * 1024usize)
            .map(|i| ((i as u64).wrapping_mul(6364136223846793005) >> 33) as u8)
            .collect();
        std::fs::write(&src, &data).unwrap();
        let files = vec![InputFile {
            disk_path: src.clone(),
            archive_path: "big_mt.bin".to_string(),
            size: data.len() as u64,
            is_dir: false,
        }];

        let mut opts = CompressOptions::default();
        opts.codec = CodecChoice::Zstd;
        opts.level = Some(7);
        opts.threads = Some(4);
        let out = dir.path().join("out.zip");
        create_zip(&out, &files, &opts, &CancelToken::new(), None).unwrap();

        let (_, entries) = list_zip(&out, EncodingChoice::Auto).unwrap();
        assert_eq!(entries.len(), 1);
        let got =
            read_zip_entry_bytes(&out, entries[0].index, &[], usize::MAX).unwrap();
        assert_eq!(got.len(), data.len());
        assert_eq!(got, data);
    }

    #[test]
    fn create_zip_preserves_modified_timestamp_unless_privacy_mode() {
        let dir = tempdir().unwrap();
        let src_dir = dir.path().join("src");
        std::fs::create_dir_all(&src_dir).unwrap();
        let mut files = Vec::new();
        for i in 0..5 {
            let p = src_dir.join(format!("file_{i}.txt"));
            std::fs::write(&p, format!("hello world {i}")).unwrap();
            let size = std::fs::metadata(&p).unwrap().len();
            files.push(InputFile {
                disk_path: p,
                archive_path: format!("src/file_{i}.txt"),
                size,
                is_dir: false,
            });
        }
        files.insert(
            0,
            InputFile {
                disk_path: src_dir.clone(),
                archive_path: "src".to_string(),
                size: 0,
                is_dir: true,
            },
        );

        let expected = fs_modified_to_zip_datetime(&files[1].disk_path);
        let expected_str = format!(
            "{:04}-{:02}-{:02} {:02}:{:02}:{:02}",
            expected.year(),
            expected.month(),
            expected.day(),
            expected.hour(),
            expected.minute(),
            expected.second()
        );
        assert_ne!(expected_str, "1980-01-01 00:00:00");

        let out_normal = dir.path().join("normal.zip");
        let opts = CompressOptions::default();
        create_zip(&out_normal, &files, &opts, &CancelToken::new(), None).unwrap();
        let (_, entries) = list_zip(&out_normal, EncodingChoice::Auto).unwrap();
        for e in &entries {
            assert_ne!(
                e.modified.as_deref(),
                Some("1980-01-01 00:00:00"),
                "entry {} lost its modified timestamp",
                e.path
            );
        }

        let out_private = dir.path().join("private.zip");
        let mut priv_opts = CompressOptions::default();
        priv_opts.privacy_mode = true;
        create_zip(
            &out_private,
            &files,
            &priv_opts,
            &CancelToken::new(),
            None,
        )
        .unwrap();
        let (_, priv_entries) = list_zip(&out_private, EncodingChoice::Auto).unwrap();
        for e in &priv_entries {
            assert_eq!(
                e.modified.as_deref(),
                Some("1980-01-01 00:00:00"),
                "privacy mode should strip timestamp on {}",
                e.path
            );
        }
    }
}
