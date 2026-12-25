use super::extract::stream_copy_guarded;
use super::*;

/// Test `.zip` integrity & security policy compliance without writing files to disk.
///
/// `max_entry_bytes` / `max_total_bytes` bound the work: when set, entries
/// larger than the per-entry cap and every entry past the cumulative
/// decompression budget are skipped (counted in `skipped_entries`) so a fast
/// pass over large archives stays responsive.
pub fn test_zip(
    archive_path: &Path,
    opts: &ExtractOptions,
    passwords: &[String],
    cancel: &CancelToken,
    max_entry_bytes: Option<u64>,
    max_total_bytes: Option<u64>,
    progress: Option<&ProgressCallback>,
) -> HyperResult<TestReport> {
    let start = Instant::now();
    let mv = MultiVolumeReader::open(archive_path)?;
    let mut archive = ZipArchive::new(mv)
        .map_err(|e| HyperError::CorruptedArchive(format!("Invalid ZIP: {e}")))?;
    let len = archive.len();
    let guard = ZipBombGuard::new(opts.security.clone());
    let dummy_root = Path::new(".");

    let mut security_alerts = Vec::new();
    let mut to_verify: Vec<ZipVerifyEntry> = Vec::new();
    let mut skipped = 0usize;
    let mut budget_used = 0u64;

    // Phase 1 (sequential, metadata only): apply the security rules and build
    // the work list. Decompression — the expensive part — happens in parallel.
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
        let over_budget = max_total_bytes.is_some_and(|limit| budget_used >= limit);
        if over_budget || max_entry_bytes.is_some_and(|limit| size > limit) {
            skipped += 1;
            continue;
        }
        budget_used = budget_used.saturating_add(size);
        to_verify.push(ZipVerifyEntry {
            index: i,
            name,
            comp,
            enc,
        });
    }
    drop(archive);

    // Phase 2: verify every scheduled entry on all available cores.
    let checked = to_verify.len();
    let mut corrupted = Vec::new();
    for (_index, name, err) in
        verify_zip_entries(archive_path, opts, passwords, cancel, &to_verify, progress)?
    {
        match err {
            HyperError::ZipBombBlocked(m) => security_alerts.push(m),
            other => corrupted.push(CorruptEntryReport {
                entry_path: name,
                reason: other.to_string(),
                offset: None,
            }),
        }
    }

    Ok(TestReport {
        archive_path: archive_path.to_path_buf(),
        format: ArchiveFormat::Zip,
        ok: corrupted.is_empty() && security_alerts.is_empty(),
        checked_entries: checked,
        skipped_entries: skipped,
        corrupted_entries: corrupted,
        security_alerts,
        elapsed_ms: start.elapsed().as_millis() as u64,
    })
}

/// One ZIP entry scheduled for CRC-verified streaming decompression.
#[derive(Clone)]
pub(super) struct ZipVerifyEntry {
    index: usize,
    name: String,
    comp: u64,
    enc: bool,
}

/// Verify `entries` in parallel (one archive handle per worker thread) and
/// return `(entry_index, entry_name, error)` tuples in entry order.
pub(super) fn verify_zip_entries(
    archive_path: &Path,
    opts: &ExtractOptions,
    passwords: &[String],
    cancel: &CancelToken,
    entries: &[ZipVerifyEntry],
    progress: Option<&ProgressCallback>,
) -> HyperResult<Vec<(usize, String, HyperError)>> {
    if entries.is_empty() {
        emit_health_progress(progress, "health", 0, 0);
        return Ok(Vec::new());
    }
    let total = entries.len();
    let done = Arc::new(AtomicUsize::new(0));
    let hw = std::thread::available_parallelism()
        .map(|n| n.get())
        .unwrap_or(4);
    let threads = opts.threads.unwrap_or(hw).clamp(1, 64).min(total);
    if threads <= 1 {
        return verify_zip_chunk(
            archive_path,
            opts,
            passwords,
            cancel,
            entries,
            &done,
            total,
            progress,
        );
    }

    let entries = Arc::new(entries.to_vec());
    let chunk = entries.len().div_ceil(threads);
    let mut handles = Vec::with_capacity(threads);
    for t in 0..threads {
        let lo = t * chunk;
        let hi = (lo + chunk).min(entries.len());
        if lo >= hi {
            break;
        }
        let entries = Arc::clone(&entries);
        let done = Arc::clone(&done);
        let path = archive_path.to_path_buf();
        let opts = opts.clone();
        let passwords = passwords.to_vec();
        let cancel = cancel.clone();
        let progress = progress.cloned();
        handles.push(std::thread::spawn(move || {
            verify_zip_chunk(
                &path,
                &opts,
                &passwords,
                &cancel,
                &entries[lo..hi],
                &done,
                total,
                progress.as_ref(),
            )
        }));
    }

    let mut failures = Vec::new();
    for h in handles {
        let mut part = h
            .join()
            .map_err(|_| HyperError::Codec("ZIP verify worker panicked".to_string()))??;
        failures.append(&mut part);
    }
    failures.sort_by_key(|(index, _, _)| *index);
    Ok(failures)
}

/// Verify one contiguous slice of entries using a private archive handle.
#[allow(clippy::too_many_arguments)]
pub(super) fn verify_zip_chunk(
    archive_path: &Path,
    opts: &ExtractOptions,
    passwords: &[String],
    cancel: &CancelToken,
    entries: &[ZipVerifyEntry],
    done: &Arc<AtomicUsize>,
    total: usize,
    progress: Option<&ProgressCallback>,
) -> HyperResult<Vec<(usize, String, HyperError)>> {
    if entries.is_empty() {
        return Ok(Vec::new());
    }
    let mv = MultiVolumeReader::open(archive_path)?;
    let mut archive = ZipArchive::new(mv)
        .map_err(|e| HyperError::CorruptedArchive(format!("Invalid ZIP: {e}")))?;
    let guard = ZipBombGuard::new(opts.security.clone());
    let mut failures = Vec::new();
    // Throttle progress to roughly 100 updates for the whole scan.
    let step = (total / 100).max(1);

    for e in entries {
        cancel.check()?;
        let mut sink = std::io::sink();
        let mut crc = crc32fast::Hasher::new();
        let res = if e.enc {
            let mut ok = Err(HyperError::PasswordRequired);
            for pwd in passwords {
                match archive.by_index_decrypt(e.index, pwd.as_bytes()) {
                    Ok(mut zf) => {
                        ok = stream_copy_guarded(
                            &mut zf, &mut sink, &mut crc, &e.name, e.comp, &guard, cancel,
                        )
                        .map(|_| ());
                        break;
                    }
                    Err(zip::result::ZipError::InvalidPassword) => {
                        ok = Err(HyperError::WrongPassword);
                    }
                    Err(err) => {
                        ok = Err(HyperError::CorruptedArchive(err.to_string()));
                    }
                }
            }
            ok
        } else {
            match archive.by_index(e.index) {
                Ok(mut zf) => stream_copy_guarded(
                    &mut zf, &mut sink, &mut crc, &e.name, e.comp, &guard, cancel,
                )
                .map(|_| ()),
                Err(err) => Err(HyperError::CorruptedArchive(err.to_string())),
            }
        };
        if let Err(err) = res {
            failures.push((e.index, e.name.clone(), err));
        }

        let finished = done.fetch_add(1, Ordering::Relaxed) + 1;
        if finished.is_multiple_of(step) || finished == total {
            emit_health_progress(progress, "health", finished, total);
        }
    }
    Ok(failures)
}
