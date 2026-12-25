use super::*;

/// Metadata extracted from Central Directory for zero-copy `memmap2` parallel extraction.
pub(super) struct MmapZipWorkItem {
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

    let volumes = crate::split::discover_volumes(archive_path);
    let is_single_file = volumes.len() == 1;

    let selected_set: HashSet<String> = opts
        .selected_entries
        .iter()
        .map(|s| s.replace('\\', "/").trim_matches('/').to_string())
        .collect();

    // Fast parallel mmap path for single-file unencrypted ZIPs (up to 4 GiB mmap window)
    if is_single_file {
        if let Ok(file) = File::open(archive_path) {
            let file_size = file.metadata().map(|m| m.len()).unwrap_or(0);
            if file_size > 0 && file_size <= 4 * 1024 * 1024 * 1024 {
                if let Ok(mmap) = unsafe { memmap2::Mmap::map(&file) } {
                    // Kick off async kernel read-ahead of the mapped archive while we
                    // parse the central directory and pre-create directories.
                    hyperzip_win::fs_io::prefetch_mmap_slice(&mmap[..]);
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
                            let slices: Vec<&[u8]> =
                                raw_names.iter().map(|v| v.as_slice()).collect();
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
                                            return Err(HyperError::CorruptedArchive(
                                                e.to_string(),
                                            ));
                                        }
                                        continue;
                                    }
                                };
                                let decoded =
                                    decode_filename(f.name_raw(), opts.encoding, Some(detected));
                                let trimmed = decoded.trim_matches('/');
                                if !selected_set.is_empty() && !selected_set.contains(trimmed) {
                                    continue;
                                }
                                if trimmed.is_empty() {
                                    continue;
                                }

                                let desired =
                                    sanitize_archive_path(&decoded, dest_root, &opts.security)?;
                                guard.check_entry_header(
                                    &decoded,
                                    f.compressed_size(),
                                    f.size(),
                                )?;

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
                                let data_end =
                                    data_start.saturating_add(f.compressed_size() as usize);
                                if data_end > mmap.len() {
                                    if opts.fault_policy == FaultPolicy::Strict {
                                        return Err(HyperError::CorruptedArchive(format!(
                                            "Entry '{}' payload extends beyond EOF",
                                            decoded
                                        )));
                                    }
                                    continue;
                                }

                                total_bytes_expected =
                                    total_bytes_expected.saturating_add(f.size());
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
                            let report_bytes = Arc::new(AtomicU64::new(0));
                            let parallel_last_emit = Arc::new(Mutex::new(None::<Instant>));
                            let extracted_files = Arc::new(AtomicUsize::new(0));
                            let skipped_corrupt: Arc<Mutex<Vec<CorruptEntryReport>>> =
                                Arc::new(Mutex::new(Vec::new()));
                            let total_items = work_items.len();
                            let fault_policy = opts.fault_policy;
                            let mmap_slice: &[u8] = &mmap[..];

                            let parallel_res: HyperResult<()> = pool.install(|| {
                                work_items
                                    .par_iter()
                                    .try_for_each(|item| -> HyperResult<()> {
                                        cancel.check()?;
                                        let raw_slice = &mmap_slice[item.data_start..item.data_end];
                                        let stream_prog = progress.map(|cb| SliceStreamProgress {
                                            report_bytes: Arc::clone(&report_bytes),
                                            total_bytes: total_bytes_expected,
                                            total_entries: total_items,
                                            start,
                                            last_emit: Arc::clone(&parallel_last_emit),
                                            cb: cb.clone(),
                                        });
                                        let res = extract_single_zip_slice(
                                            item,
                                            raw_slice,
                                            &guard,
                                            cancel,
                                            stream_prog.as_ref(),
                                        );

                                        match res {
                                            Ok(written) => {
                                                extracted_files.fetch_add(1, Ordering::Relaxed);
                                                let done_entries = processed_entries
                                                    .fetch_add(1, Ordering::Relaxed)
                                                    + 1;
                                                processed_bytes
                                                    .fetch_add(written, Ordering::Relaxed);
                                                let done_bytes =
                                                    report_bytes.load(Ordering::Relaxed);
                                                if let Some(cb) = progress {
                                                    let now = Instant::now();
                                                    let mut due =
                                                        done_entries == total_items;
                                                    {
                                                        let mut guard =
                                                            parallel_last_emit.lock().unwrap();
                                                        let window = match *guard {
                                                            None => true,
                                                            Some(t) => {
                                                                now.duration_since(t)
                                                                    >= crate::progress::PROGRESS_EMIT_INTERVAL
                                                            }
                                                        };
                                                        if due || window {
                                                            *guard = Some(now);
                                                            due = true;
                                                        }
                                                    }
                                                    if due {
                                                        let elapsed = start
                                                            .elapsed()
                                                            .as_secs_f64()
                                                            .max(0.001);
                                                        cb(ProgressEvent {
                                                            stage: "extract-parallel".to_string(),
                                                            current_item: item.decoded_path.clone(),
                                                            processed_entries: done_entries,
                                                            total_entries: total_items,
                                                            processed_bytes: done_bytes,
                                                            total_bytes: total_bytes_expected,
                                                            speed_bytes_per_sec: (done_bytes
                                                                as f64)
                                                                / elapsed,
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
                                            Err(HyperError::Cancelled) => {
                                                Err(HyperError::Cancelled)
                                            }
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
                                                    processed_entries
                                                        .fetch_add(1, Ordering::Relaxed);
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

pub(super) struct SliceStreamProgress {
    report_bytes: Arc<AtomicU64>,
    total_bytes: u64,
    total_entries: usize,
    start: Instant,
    last_emit: Arc<Mutex<Option<Instant>>>,
    cb: ProgressCallback,
}

struct SliceProgressReader<'a, R: Read> {
    inner: R,
    prog: &'a SliceStreamProgress,
    item_name: &'a str,
}

impl<R: Read> Read for SliceProgressReader<'_, R> {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        let n = self.inner.read(buf)?;
        if n > 0 {
            let s = self.prog;
            let done_bytes = s.report_bytes.fetch_add(n as u64, Ordering::Relaxed) + n as u64;
            let now = Instant::now();
            let mut due = false;
            {
                let mut guard = s.last_emit.lock().unwrap();
                let window = match *guard {
                    None => true,
                    Some(t) => now.duration_since(t) >= crate::progress::PROGRESS_EMIT_INTERVAL,
                };
                if window {
                    *guard = Some(now);
                    due = true;
                }
            }
            if due {
                let elapsed = s.start.elapsed().as_secs_f64().max(0.001);
                (s.cb)(ProgressEvent {
                    stage: "extract-parallel".to_string(),
                    current_item: self.item_name.to_string(),
                    processed_entries: 0,
                    total_entries: s.total_entries,
                    processed_bytes: done_bytes,
                    total_bytes: s.total_bytes,
                    speed_bytes_per_sec: (done_bytes as f64) / elapsed,
                    percent: if s.total_bytes > 0 {
                        (done_bytes as f32 / s.total_bytes as f32 * 100.0).min(100.0)
                    } else {
                        0.0
                    },
                    current_volume: 0,
                    total_volumes: 0,
                });
            }
        }
        Ok(n)
    }
}

pub(super) fn extract_single_zip_slice(
    item: &MmapZipWorkItem,
    raw_compressed: &[u8],
    guard: &ZipBombGuard,
    cancel: &CancelToken,
    stream: Option<&SliceStreamProgress>,
) -> HyperResult<u64> {
    let mut out_file = hyperzip_win::fs_io::create_preallocated_file(&item.out_path, item.size)?;
    let mut crc = crc32fast::Hasher::new();

    // Small files (< 64 KiB, typically NTFS-resident): decode into one bounded buffer
    // and issue a single WriteFile instead of multiple 64 KiB streaming writes.
    if item.size < hyperzip_win::fs_io::PREALLOCATE_MIN_BYTES {
        let limit = item.size.saturating_add(1);
        let buf: Vec<u8> = match item.method {
            CompressionMethod::Deflated => {
                read_small_zip_entry(flate2::read::DeflateDecoder::new(raw_compressed), limit)?
            }
            CompressionMethod::Zstd => {
                let decoder = zstd::stream::read::Decoder::new(raw_compressed)
                    .map_err(|e| HyperError::Codec(format!("Zstd init failed: {e}")))?;
                read_small_zip_entry(decoder, limit)?
            }
            CompressionMethod::Bzip2 => {
                read_small_zip_entry(bzip2::read::BzDecoder::new(raw_compressed), limit)?
            }
            CompressionMethod::Stored => raw_compressed.to_vec(),
            other => {
                return Err(HyperError::Codec(format!(
                    "Unsupported ZIP parallel compression method {:?} on '{}'",
                    other, item.decoded_path
                )));
            }
        };
        let written = buf.len() as u64;
        guard.record_written_bytes(&item.decoded_path, written, written, item.compressed_size)?;
        crc.update(&buf);
        out_file.write_all(&buf)?;
        if let Some(s) = stream {
            s.report_bytes.fetch_add(written, Ordering::Relaxed);
        }
        let actual_crc = crc.finalize();
        if item.crc32 != 0 && actual_crc != item.crc32 {
            return Err(HyperError::CorruptedArchive(format!(
                "CRC32 mismatch on '{}' (expected {:08x}, got {:08x})",
                item.decoded_path, item.crc32, actual_crc
            )));
        }
        return Ok(written);
    }

    let written: u64 = match item.method {
        CompressionMethod::Stored => {
            guard.record_written_bytes(
                &item.decoded_path,
                raw_compressed.len() as u64,
                raw_compressed.len() as u64,
                item.compressed_size,
            )?;
            out_file.write_all(raw_compressed)?;
            crc.update(raw_compressed);
            if let Some(s) = stream {
                s.report_bytes
                    .fetch_add(raw_compressed.len() as u64, Ordering::Relaxed);
            }
            raw_compressed.len() as u64
        }
        CompressionMethod::Deflated => {
            let mut decoder = flate2::read::DeflateDecoder::new(raw_compressed);
            match stream {
                Some(s) => stream_copy_guarded(
                    &mut SliceProgressReader {
                        inner: decoder,
                        prog: s,
                        item_name: &item.decoded_path,
                    },
                    &mut out_file,
                    &mut crc,
                    &item.decoded_path,
                    item.compressed_size,
                    guard,
                    cancel,
                )?,
                None => stream_copy_guarded(
                    &mut decoder,
                    &mut out_file,
                    &mut crc,
                    &item.decoded_path,
                    item.compressed_size,
                    guard,
                    cancel,
                )?,
            }
        }
        CompressionMethod::Zstd => {
            let mut decoder = zstd::stream::read::Decoder::new(raw_compressed)
                .map_err(|e| HyperError::Codec(format!("Zstd init failed: {e}")))?;
            match stream {
                Some(s) => stream_copy_guarded(
                    &mut SliceProgressReader {
                        inner: decoder,
                        prog: s,
                        item_name: &item.decoded_path,
                    },
                    &mut out_file,
                    &mut crc,
                    &item.decoded_path,
                    item.compressed_size,
                    guard,
                    cancel,
                )?,
                None => stream_copy_guarded(
                    &mut decoder,
                    &mut out_file,
                    &mut crc,
                    &item.decoded_path,
                    item.compressed_size,
                    guard,
                    cancel,
                )?,
            }
        }
        CompressionMethod::Bzip2 => {
            let mut decoder = bzip2::read::BzDecoder::new(raw_compressed);
            match stream {
                Some(s) => stream_copy_guarded(
                    &mut SliceProgressReader {
                        inner: decoder,
                        prog: s,
                        item_name: &item.decoded_path,
                    },
                    &mut out_file,
                    &mut crc,
                    &item.decoded_path,
                    item.compressed_size,
                    guard,
                    cancel,
                )?,
                None => stream_copy_guarded(
                    &mut decoder,
                    &mut out_file,
                    &mut crc,
                    &item.decoded_path,
                    item.compressed_size,
                    guard,
                    cancel,
                )?,
            }
        }
        other => {
            return Err(HyperError::Codec(format!(
                "Unsupported ZIP parallel compression method {:?} on '{}'",
                other, item.decoded_path
            )));
        }
    };

    let actual_crc = crc.finalize();
    if item.crc32 != 0 && actual_crc != item.crc32 {
        return Err(HyperError::CorruptedArchive(format!(
            "CRC32 mismatch on '{}' (expected {:08x}, got {:08x})",
            item.decoded_path, item.crc32, actual_crc
        )));
    }
    Ok(written)
}

fn read_small_zip_entry<R: Read>(reader: R, max_bytes: u64) -> HyperResult<Vec<u8>> {
    let mut limited = reader.take(max_bytes);
    let mut buf = Vec::with_capacity(max_bytes.saturating_sub(1) as usize);
    limited.read_to_end(&mut buf)?;
    Ok(buf)
}

pub(super) fn stream_copy_guarded<R: Read, W: Write>(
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
pub(super) fn volume_end_offsets(archive_path: &Path, vol_count: usize) -> Vec<u64> {
    if vol_count <= 1 {
        return vec![std::fs::metadata(archive_path)
            .map(|m| m.len())
            .unwrap_or(0)];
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
pub(super) fn entry_data_start_offset<R: std::io::Read + std::io::Seek>(
    index: usize,
    archive: &mut ZipArchive<R>,
) -> Option<u64> {
    archive.by_index_raw(index).ok().map(|f| f.data_start())
}

#[allow(clippy::too_many_arguments)]
pub(super) fn extract_zip_streaming(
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
    let mut total_uncompressed = 0u64;
    for i in 0..len {
        if let Ok(f) = archive.by_index_raw(i) {
            raw_names.push(f.name_raw().to_vec());
            if !f.is_dir() {
                total_uncompressed = total_uncompressed.saturating_add(f.size());
            }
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
                    Ok(zf) => {
                        let mut out =
                            hyperzip_win::fs_io::create_preallocated_file(&out_path, size)?;
                        let mut crc = crc32fast::Hasher::new();
                        let mut reader = crate::progress::ProgressReader::new(
                            zf,
                            progress,
                            "extract",
                            &decoded_name,
                            i + 1,
                            len,
                            total_bytes,
                            total_uncompressed,
                            start,
                        );
                        match stream_copy_guarded(
                            &mut reader,
                            &mut out,
                            &mut crc,
                            &decoded_name,
                            compressed,
                            &guard,
                            cancel,
                        ) {
                            Ok(written) => {
                                reader.finish();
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
                Ok(zf) => {
                    let mut out = hyperzip_win::fs_io::create_preallocated_file(&out_path, size)?;
                    let mut crc = crc32fast::Hasher::new();
                    let mut reader = crate::progress::ProgressReader::new(
                        zf,
                        progress,
                        "extract",
                        &decoded_name,
                        i + 1,
                        len,
                        total_bytes,
                        total_uncompressed,
                        start,
                    );
                    match stream_copy_guarded(
                        &mut reader,
                        &mut out,
                        &mut crc,
                        &decoded_name,
                        compressed,
                        &guard,
                        cancel,
                    ) {
                        Ok(written) => {
                            reader.finish();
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
                total_bytes: if total_uncompressed > 0 {
                    total_uncompressed
                } else {
                    total_bytes.max(1)
                },
                speed_bytes_per_sec: (total_bytes as f64) / elapsed,
                percent: if total_uncompressed > 0 {
                    (total_bytes as f32 / total_uncompressed as f32 * 100.0).min(100.0)
                } else {
                    ((i + 1) as f32 / len.max(1) as f32 * 100.0).min(100.0)
                },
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
