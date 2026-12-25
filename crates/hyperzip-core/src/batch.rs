//! Concurrent batch smart extraction and batch format conversion.
//!
//! - Bounded OS-thread worker pools (no new external dependencies) with shared cancellation.
//! - Per-item fault isolation: one damaged / wrong-password archive never aborts the whole batch.
//! - Weighted aggregate progress so the GUI / CLI shows a single smooth overall progress bar.
//! - Format-conversion password policy (strip / keep source / fixed output password) and
//!   automatic filename encoding transcoding (`EncodingChoice` in `ExtractOptions`).

use crate::engine::{gather_candidate_passwords, CompressReport, HyperEngine};
use crate::error::{HyperError, HyperResult};
use crate::formats::{readonly_archives, sevenz_engine, smart_archive_stem};
use crate::types::{
    ArchiveFormat, CancelToken, CompressOptions, ExtractOptions, ExtractReport, ProgressCallback,
    ProgressEvent,
};
use serde::{Deserialize, Serialize};
use std::collections::HashSet;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

/// One failed item in a batch operation (other items continue running).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BatchFailure {
    pub input: PathBuf,
    pub error: String,
}

/// Outcome of a concurrent batch extraction.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct BatchExtractReport {
    /// Successful extraction reports, in the same order as the input list.
    pub reports: Vec<ExtractReport>,
    /// Failed items (also ordered by original input position).
    pub failures: Vec<BatchFailure>,
    /// True when the batch was stopped early via the shared cancel token.
    pub cancelled: bool,
}

impl BatchExtractReport {
    pub fn succeeded(&self) -> usize {
        self.reports.len()
    }

    pub fn failed(&self) -> usize {
        self.failures.len()
    }

    pub fn is_all_ok(&self) -> bool {
        self.failures.is_empty() && !self.cancelled
    }
}

/// Outcome of a concurrent batch format conversion.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct BatchConvertReport {
    /// Successful conversion reports, in the same order as the input list.
    pub reports: Vec<CompressReport>,
    /// Failed items (also ordered by original input position).
    pub failures: Vec<BatchFailure>,
    /// True when the batch was stopped early via the shared cancel token.
    pub cancelled: bool,
}

impl BatchConvertReport {
    pub fn succeeded(&self) -> usize {
        self.reports.len()
    }

    pub fn failed(&self) -> usize {
        self.failures.len()
    }

    pub fn is_all_ok(&self) -> bool {
        self.failures.is_empty() && !self.cancelled
    }
}

/// How encryption passwords on converted output archives are chosen.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub enum ConvertPasswordMode {
    /// Strip passwords (output archive is unencrypted).
    #[default]
    None,
    /// Reuse the source archive's password on the output (only for formats supporting encryption,
    /// i.e. `.7z` / `.zip`; ignored for `.tar.zst` and other TAR family formats).
    KeepSource,
    /// Use a fixed output password regardless of source password.
    Fixed(String),
}

/// Default parallel job count for batch extraction (bounded to avoid disk thrashing).
pub fn default_extract_jobs() -> usize {
    std::thread::available_parallelism()
        .map(|n| n.get())
        .unwrap_or(2)
        .clamp(1, 4)
}

/// Default parallel job count for batch conversion (compression is CPU-heavy and already threaded).
pub fn default_convert_jobs() -> usize {
    std::thread::available_parallelism()
        .map(|n| n.get())
        .unwrap_or(1)
        .clamp(1, 2)
}

fn normalized_job_count(requested: usize, default_jobs: usize, items: usize) -> usize {
    if items == 0 {
        return 0;
    }
    let base = if requested == 0 {
        default_jobs
    } else {
        requested
    };
    base.clamp(1, items).min(32)
}

#[derive(Clone, Default)]
struct SlotProgress {
    percent: f32,
    current_item: String,
    speed: f64,
}

struct BatchProgressShared {
    slots: Vec<SlotProgress>,
    weights: Vec<f32>,
    names: Vec<String>,
    stage: String,
}

fn make_slot_progress(
    shared: &Arc<Mutex<BatchProgressShared>>,
    slot: usize,
    outer: &ProgressCallback,
) -> ProgressCallback {
    let shared = Arc::clone(shared);
    let outer = outer.clone();
    Arc::new(move |ev: ProgressEvent| {
        let event = {
            let Ok(mut g) = shared.lock() else {
                return;
            };
            if slot >= g.slots.len() {
                return;
            }
            g.slots[slot].percent = ev.percent.clamp(0.0, 100.0);
            g.slots[slot].current_item = ev.current_item.clone();
            g.slots[slot].speed = ev.speed_bytes_per_sec;

            let mut weighted = 0.0_f32;
            let mut wsum = 0.0_f32;
            let mut done_count = 0usize;
            let mut total_speed = 0.0_f64;
            for (i, s) in g.slots.iter().enumerate() {
                let w = g.weights[i];
                weighted += s.percent * w;
                wsum += w;
                if s.percent >= 99.999 {
                    done_count += 1;
                }
                total_speed += s.speed;
            }
            let pct = if wsum > 0.0 { weighted / wsum } else { 0.0 };
            let current_item = if g.slots[slot].current_item.is_empty() {
                g.names[slot].clone()
            } else {
                format!("{} · {}", g.names[slot], g.slots[slot].current_item)
            };
            ProgressEvent {
                stage: g.stage.clone(),
                current_item,
                processed_entries: done_count,
                total_entries: g.slots.len(),
                processed_bytes: ev.processed_bytes,
                total_bytes: ev.total_bytes,
                speed_bytes_per_sec: total_speed,
                percent: pct.clamp(0.0, 100.0),
                current_volume: 0,
                total_volumes: 0,
            }
        };
        outer(event);
    })
}

fn emit_batch_done_progress(
    shared: &Arc<Mutex<BatchProgressShared>>,
    cancel: &CancelToken,
    outer: Option<&ProgressCallback>,
) {
    if cancel.is_cancelled() {
        return;
    }
    if let Some(cb) = outer {
        let (n, stage) = match shared.lock() {
            Ok(g) => (g.slots.len(), g.stage.clone()),
            Err(_) => (0, "batch".to_string()),
        };
        cb(ProgressEvent {
            stage,
            current_item: String::new(),
            processed_entries: n,
            total_entries: n.max(1),
            processed_bytes: 0,
            total_bytes: 0,
            speed_bytes_per_sec: 0.0,
            percent: 100.0,
            current_volume: 0,
            total_volumes: 0,
        });
    }
}

/// Run `work(i)` for `i` in `0..n` on a bounded scoped thread pool.
fn run_scoped_pool<F>(n: usize, jobs: usize, cancel: &CancelToken, work: F)
where
    F: Fn(usize) + Sync,
{
    let next = AtomicUsize::new(0);
    std::thread::scope(|s| {
        for _ in 0..jobs {
            let next = &next;
            let work = &work;
            s.spawn(move || loop {
                if cancel.is_cancelled() {
                    break;
                }
                let i = next.fetch_add(1, Ordering::Relaxed);
                if i >= n {
                    break;
                }
                work(i);
            });
        }
    });
}

fn archive_weight(path: &Path) -> f32 {
    std::fs::metadata(path).map(|m| m.len()).unwrap_or(1).max(1) as f32
}

fn item_display_name(path: &Path) -> String {
    path.file_name()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_else(|| path.display().to_string())
}

fn same_file_path(a: &Path, b: &Path) -> bool {
    if let (Ok(ca), Ok(cb)) = (a.canonicalize(), b.canonicalize()) {
        return ca == cb;
    }
    a.to_string_lossy()
        .eq_ignore_ascii_case(&b.to_string_lossy())
}

impl HyperEngine {
    /// Concurrently extract multiple archives, each into its own independent same-named folder
    /// (`<output_dir or archive_parent>/<archive_stem>`). Individual failures are collected in
    /// [`BatchExtractReport::failures`] instead of aborting remaining archives.
    #[allow(clippy::too_many_arguments)]
    pub fn extract_each_concurrent(
        archives: &[PathBuf],
        output_dir: Option<&Path>,
        opts: &ExtractOptions,
        jobs: usize,
        cancel: &CancelToken,
        progress: Option<&ProgressCallback>,
    ) -> HyperResult<BatchExtractReport> {
        let n = archives.len();
        if n == 0 {
            return Ok(BatchExtractReport::default());
        }
        let workers = normalized_job_count(jobs, default_extract_jobs(), n);
        let mut used_dests: HashSet<String> = HashSet::new();
        let mut dests = Vec::with_capacity(n);
        let mut weights = Vec::with_capacity(n);
        let mut names = Vec::with_capacity(n);
        for arc in archives {
            let base = output_dir
                .map(Path::to_path_buf)
                .or_else(|| {
                    arc.parent()
                        .filter(|p| !p.as_os_str().is_empty())
                        .map(Path::to_path_buf)
                })
                .unwrap_or_else(|| PathBuf::from("."));
            let stem = smart_archive_stem(arc);
            let mut dest = base.join(&stem);
            let mut k = 2u32;
            while !used_dests.insert(dest.to_string_lossy().to_ascii_lowercase()) {
                dest = base.join(format!("{stem} ({k})"));
                k += 1;
            }
            dests.push(dest);
            weights.push(archive_weight(arc));
            names.push(item_display_name(arc));
        }

        let mut per_opts = opts.clone();
        per_opts.smart_extract = false;

        let shared = Arc::new(Mutex::new(BatchProgressShared {
            slots: vec![SlotProgress::default(); n],
            weights,
            names,
            stage: "batch_extract".to_string(),
        }));

        let slots: Vec<Mutex<Option<HyperResult<ExtractReport>>>> =
            (0..n).map(|_| Mutex::new(None)).collect();
        run_scoped_pool(n, workers, cancel, |i| {
            let cb = progress.map(|p| make_slot_progress(&shared, i, p));
            let res = Self::extract(&archives[i], &dests[i], &per_opts, cancel, cb.as_ref());
            if let Ok(mut slot) = slots[i].lock() {
                *slot = Some(res);
            }
        });
        emit_batch_done_progress(&shared, cancel, progress);

        let mut out = BatchExtractReport {
            cancelled: cancel.is_cancelled(),
            ..Default::default()
        };
        for (i, slot) in slots.into_iter().enumerate() {
            match slot.into_inner().ok().flatten() {
                Some(Ok(rep)) => out.reports.push(rep),
                Some(Err(HyperError::Cancelled)) => {
                    out.cancelled = true;
                    out.failures.push(BatchFailure {
                        input: archives[i].clone(),
                        error: HyperError::Cancelled.to_string(),
                    });
                }
                Some(Err(e)) => out.failures.push(BatchFailure {
                    input: archives[i].clone(),
                    error: e.to_string(),
                }),
                None => {
                    if out.cancelled {
                        out.failures.push(BatchFailure {
                            input: archives[i].clone(),
                            error: HyperError::Cancelled.to_string(),
                        });
                    } else {
                        out.failures.push(BatchFailure {
                            input: archives[i].clone(),
                            error: "Task did not produce a result".to_string(),
                        });
                    }
                }
            }
        }
        Ok(out)
    }

    /// Concurrently convert multiple archives to `target_format`, preserving each archive's internal
    /// directory structure and applying `password_mode` to output encryption when supported.
    /// Individual failures are collected instead of aborting the rest of the batch.
    #[allow(clippy::too_many_arguments)]
    pub fn convert_batch_concurrent(
        archives: &[PathBuf],
        output_dir: Option<&Path>,
        target_format: ArchiveFormat,
        extract_opts: &ExtractOptions,
        compress_opts: &CompressOptions,
        password_mode: &ConvertPasswordMode,
        jobs: usize,
        cancel: &CancelToken,
        progress: Option<&ProgressCallback>,
    ) -> HyperResult<BatchConvertReport> {
        if !target_format.is_writable() {
            return Err(HyperError::ReadOnlyFormat(
                target_format.display_name().to_string(),
            ));
        }
        let n = archives.len();
        if n == 0 {
            return Ok(BatchConvertReport::default());
        }
        let workers = normalized_job_count(jobs, default_convert_jobs(), n);
        let ext = target_format.default_extension();

        let mut used_outputs: HashSet<String> = HashSet::new();
        let mut out_paths = Vec::with_capacity(n);
        let mut weights = Vec::with_capacity(n);
        let mut names = Vec::with_capacity(n);
        for arc in archives {
            let base_dir = output_dir
                .map(Path::to_path_buf)
                .or_else(|| {
                    arc.parent()
                        .filter(|p| !p.as_os_str().is_empty())
                        .map(Path::to_path_buf)
                })
                .unwrap_or_else(|| PathBuf::from("."));
            let stem = smart_archive_stem(arc);
            let mut candidate = base_dir.join(format!("{stem}.{ext}"));
            let mut k = 2u32;
            while used_outputs.contains(&candidate.to_string_lossy().to_ascii_lowercase())
                || same_file_path(&candidate, arc)
            {
                candidate = base_dir.join(format!("{stem} ({k}).{ext}"));
                k += 1;
            }
            used_outputs.insert(candidate.to_string_lossy().to_ascii_lowercase());
            out_paths.push(candidate);
            weights.push(archive_weight(arc));
            names.push(item_display_name(arc));
        }

        let shared = Arc::new(Mutex::new(BatchProgressShared {
            slots: vec![SlotProgress::default(); n],
            weights,
            names,
            stage: "batch_convert".to_string(),
        }));

        let supports_pwd = target_format.supports_encryption();
        let slots: Vec<Mutex<Option<HyperResult<CompressReport>>>> =
            (0..n).map(|_| Mutex::new(None)).collect();

        run_scoped_pool(n, workers, cancel, |i| {
            let cb = progress.map(|p| make_slot_progress(&shared, i, p));
            let out_pwd =
                resolve_output_password(&archives[i], extract_opts, password_mode, supports_pwd);
            let mut cp_opts = compress_opts.clone();
            cp_opts.format = Some(target_format);
            cp_opts.password = out_pwd;
            if !supports_pwd || cp_opts.password.is_none() {
                cp_opts.encrypt_headers = false;
            }
            // Do not create split volumes or delete sources implicitly during batch convert.
            cp_opts.delete_sources_after_compress = false;

            let res = Self::convert(
                &archives[i],
                &out_paths[i],
                extract_opts,
                &cp_opts,
                cancel,
                cb.as_ref(),
            );
            if let Ok(mut slot) = slots[i].lock() {
                *slot = Some(res);
            }
        });
        emit_batch_done_progress(&shared, cancel, progress);

        let mut out = BatchConvertReport {
            cancelled: cancel.is_cancelled(),
            ..Default::default()
        };
        for (i, slot) in slots.into_iter().enumerate() {
            match slot.into_inner().ok().flatten() {
                Some(Ok(rep)) => out.reports.push(rep),
                Some(Err(HyperError::Cancelled)) => {
                    out.cancelled = true;
                    out.failures.push(BatchFailure {
                        input: archives[i].clone(),
                        error: HyperError::Cancelled.to_string(),
                    });
                }
                Some(Err(e)) => out.failures.push(BatchFailure {
                    input: archives[i].clone(),
                    error: e.to_string(),
                }),
                None => {
                    out.failures.push(BatchFailure {
                        input: archives[i].clone(),
                        error: if out.cancelled {
                            HyperError::Cancelled.to_string()
                        } else {
                            "Task did not produce a result".to_string()
                        },
                    });
                }
            }
        }
        Ok(out)
    }
}

fn resolve_output_password(
    archive: &Path,
    extract_opts: &ExtractOptions,
    mode: &ConvertPasswordMode,
    supports_pwd: bool,
) -> Option<String> {
    if !supports_pwd {
        return None;
    }
    match mode {
        ConvertPasswordMode::None => None,
        ConvertPasswordMode::Fixed(p) => {
            if p.is_empty() {
                None
            } else {
                Some(p.clone())
            }
        }
        ConvertPasswordMode::KeepSource => {
            if let Some(p) = extract_opts.password.as_deref().filter(|p| !p.is_empty()) {
                return Some(p.to_string());
            }
            let candidates = gather_candidate_passwords(None, extract_opts.use_password_vault);
            probe_archive_password(archive, &candidates)
        }
    }
}

/// Find which candidate password can actually decrypt a protected entry of `archive`.
fn probe_archive_password(archive: &Path, candidates: &[String]) -> Option<String> {
    if candidates.is_empty() {
        return None;
    }
    let format = ArchiveFormat::detect(archive)?;
    match format {
        ArchiveFormat::Zip => {
            let file = std::fs::File::open(archive).ok()?;
            let mut z = zip::ZipArchive::new(file).ok()?;
            for i in 0..z.len() {
                let is_enc = z
                    .by_index_raw(i)
                    .map(|f| f.encrypted() && !f.is_dir())
                    .unwrap_or(false);
                if !is_enc {
                    continue;
                }
                for pwd in candidates {
                    if let Ok(mut f) = z.by_index_decrypt(i, pwd.as_bytes()) {
                        let mut b = [0u8; 1];
                        if f.read(&mut b).is_ok() {
                            return Some(pwd.clone());
                        }
                    }
                }
            }
            None
        }
        ArchiveFormat::SevenZ => {
            for pwd in candidates {
                if sevenz_engine::list_7z(archive, std::slice::from_ref(pwd)).is_ok() {
                    return Some(pwd.clone());
                }
            }
            None
        }
        ArchiveFormat::Rar => {
            for pwd in candidates {
                if readonly_archives::list_rar(archive, std::slice::from_ref(pwd)).is_ok() {
                    return Some(pwd.clone());
                }
            }
            None
        }
        _ => None,
    }
}
