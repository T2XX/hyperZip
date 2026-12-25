use super::*;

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
pub(super) fn compress_single_zip_chunk(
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
    Ok((
        arc_name.to_string(),
        raw_data.len() as u64,
        cursor.into_inner(),
    ))
}

/// Flush a batch of parallel-eligible entries: compress in parallel across the hybrid P/E-core
/// Rayon pool, then commit sequentially into `writer` via `raw_copy_file` (zero recompression).
#[allow(clippy::too_many_arguments)]
pub(super) fn flush_parallel_zip_batch(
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
    type ChunkResult = (usize, String, u64, Vec<u8>);
    let results: Vec<HyperResult<ChunkResult>> = pool.install(|| {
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
pub(super) fn write_mt_zstd_temp_zip(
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
        let t = ((dt.hour() as u16) << 11) | ((dt.minute() as u16) << 5) | (dt.second() as u16 / 2);
        let d =
            (dt.year().saturating_sub(1980) << 9) | ((dt.month() as u16) << 5) | dt.day() as u16;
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
            let mut dir_opts =
                SimpleFileOptions::default().compression_method(CompressionMethod::Stored);
            if opts.privacy_mode {
                dir_opts = dir_opts
                    .last_modified_time(zip::DateTime::default())
                    .unix_permissions(0o755);
            } else {
                dir_opts =
                    dir_opts.last_modified_time(fs_modified_to_zip_datetime(&item.disk_path));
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
                if batch.len() >= PARALLEL_ZIP_BATCH_FILES
                    || batch_bytes >= PARALLEL_ZIP_BATCH_BYTES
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
            let mut fopts =
                zip::write::FileOptions::<'_, zip::write::ExtendedFileOptions>::default()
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
