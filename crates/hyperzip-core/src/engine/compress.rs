use super::{collect_input_files_with_excludes, load_gitignore_patterns, HyperEngine};
use crate::error::{HyperError, HyperResult};
use crate::formats::{sevenz_engine, tar_stream, zip_engine};
use crate::par2::{self, default_par2_path};
use crate::smart::InputFile;
use crate::split;
use crate::types::{ArchiveFormat, CancelToken, CompressOptions, ExtractOptions, ProgressCallback};
use std::path::{Path, PathBuf};

/// Summary returned after creating an archive.
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct CompressReport {
    pub output_path: PathBuf,
    pub format: ArchiveFormat,
    pub input_files: usize,
    pub total_input_bytes: u64,
    pub archive_bytes: u64,
    pub volumes: Vec<PathBuf>,
    pub recovery_record: Option<PathBuf>,
    pub elapsed_ms: u64,
}

impl HyperEngine {
    /// Compress files/folders into any writable format (`.zip`, `.7z`, `.tar`, `.tar.zst`, `.tar.gz`,
    /// `.tar.xz`, `.tar.bz2`, `.gz`, `.zst`, `.xz`, `.bz2`), with optional split volumes and
    /// PAR2 recovery set.
    pub fn compress(
        output_path: &Path,
        inputs: &[PathBuf],
        opts: &CompressOptions,
        cancel: &CancelToken,
        progress: Option<&ProgressCallback>,
    ) -> HyperResult<CompressReport> {
        let start = std::time::Instant::now();
        let format = opts
            .format
            .or_else(|| ArchiveFormat::from_path_extension(output_path))
            .ok_or_else(|| HyperError::UnsupportedFormat(output_path.display().to_string()))?;

        if !format.is_writable() {
            return Err(HyperError::ReadOnlyFormat(
                format.display_name().to_string(),
            ));
        }

        let mut merged_excludes = opts.exclude_patterns.clone();
        if opts.respect_gitignore {
            for input in inputs {
                let root_dir = if input.is_dir() {
                    Some(input.as_path())
                } else {
                    input.parent()
                };
                if let Some(dir) = root_dir {
                    for pat in load_gitignore_patterns(dir) {
                        if !merged_excludes.contains(&pat) {
                            merged_excludes.push(pat);
                        }
                    }
                }
            }
        }
        let mut files = collect_input_files_with_excludes(inputs, &merged_excludes)?;
        if opts.privacy_mode {
            files.retain(|f| !crate::security::is_os_junk_file(&f.archive_path));
        }
        let total_input_bytes: u64 = files.iter().map(|f| f.size).sum();
        let input_count = files.len();

        let archive_bytes = match format {
            ArchiveFormat::Zip => {
                zip_engine::create_zip(output_path, &files, opts, cancel, progress)?
            }
            ArchiveFormat::SevenZ => {
                sevenz_engine::create_7z(output_path, &files, opts, cancel, progress)?
            }
            f if tar_stream::is_tar_family(f) || tar_stream::is_single_stream_format(f) => {
                tar_stream::create_tar_or_stream(output_path, f, &files, opts, cancel, progress)?
            }
            other => {
                return Err(HyperError::ReadOnlyFormat(other.display_name().to_string()));
            }
        };

        // Optional split volumes
        let volumes = if let Some(vol_size) = opts.split_volume_size {
            if vol_size > 0 && archive_bytes > vol_size {
                split::split_file(output_path, vol_size, true)?
            } else {
                vec![output_path.to_path_buf()]
            }
        } else {
            vec![output_path.to_path_buf()]
        };

        // Optional PAR2 recovery set (protects the archive or its split volumes)
        let recovery_record = if let Some(pct) = opts.recovery_percent {
            if pct > 0 {
                let index = default_par2_path(&volumes[0]);
                let popts = par2::Par2CreateOptions {
                    redundancy_percent: pct.clamp(1, 100),
                    ..Default::default()
                };
                let rep = par2::create_par2(&volumes, &index, &popts, cancel, progress)?;
                Some(rep.index_path)
            } else {
                None
            }
        } else {
            None
        };

        // Optional delete source files after successful archiving
        if opts.delete_sources_after_compress {
            for input in inputs {
                if !input.exists() {
                    continue;
                }
                if input.is_dir() {
                    let _ = std::fs::remove_dir_all(input);
                } else {
                    let _ = std::fs::remove_file(input);
                }
            }
        }

        Ok(CompressReport {
            output_path: output_path.to_path_buf(),
            format,
            input_files: input_count,
            total_input_bytes,
            archive_bytes,
            volumes,
            recovery_record,
            elapsed_ms: start.elapsed().as_millis() as u64,
        })
    }

    /// Compress each input file/folder into its own separate archive under `output_dir`.
    pub fn compress_each(
        inputs: &[PathBuf],
        output_dir: Option<&Path>,
        format: ArchiveFormat,
        opts: &CompressOptions,
        cancel: &CancelToken,
        progress: Option<&ProgressCallback>,
    ) -> HyperResult<Vec<CompressReport>> {
        if !format.is_writable() {
            return Err(HyperError::ReadOnlyFormat(
                format.display_name().to_string(),
            ));
        }
        let ext = format.default_extension();
        let mut reports = Vec::with_capacity(inputs.len());
        let mut per_opts = opts.clone();
        per_opts.format = Some(format);

        for input in inputs {
            cancel.check()?;
            let stem = if input.is_dir() {
                input.file_name()
            } else {
                input.file_stem().or_else(|| input.file_name())
            }
            .and_then(|s| s.to_str())
            .filter(|s| !s.is_empty())
            .unwrap_or("archive");
            let base_dir = output_dir
                .or_else(|| input.parent().filter(|p| !p.as_os_str().is_empty()))
                .unwrap_or_else(|| Path::new("."));
            std::fs::create_dir_all(base_dir)?;
            let out_path = base_dir.join(format!("{stem}.{ext}"));
            let rep = Self::compress(
                &out_path,
                std::slice::from_ref(input),
                &per_opts,
                cancel,
                progress,
            )?;
            reports.push(rep);
        }
        Ok(reports)
    }

    /// Convert any readable archive into a writable target format (e.g. `.rar`/`.zip` -> `.7z` or `.tar.zst`).
    pub fn convert(
        archive_path: &Path,
        output_path: &Path,
        extract_opts: &ExtractOptions,
        compress_opts: &CompressOptions,
        cancel: &CancelToken,
        progress: Option<&ProgressCallback>,
    ) -> HyperResult<CompressReport> {
        let target_format = compress_opts
            .format
            .or_else(|| ArchiveFormat::from_path_extension(output_path))
            .ok_or_else(|| HyperError::UnsupportedFormat(output_path.display().to_string()))?;
        if !target_format.is_writable() {
            return Err(HyperError::ReadOnlyFormat(
                target_format.display_name().to_string(),
            ));
        }
        let start = std::time::Instant::now();
        let tmp_dir = tempfile::tempdir()?;
        let mut ex_opts = extract_opts.clone();
        ex_opts.smart_extract = false;

        let extract_prog = crate::progress::scale_progress(progress, "convert", 0.0, 50.0);
        Self::extract(
            archive_path,
            tmp_dir.path(),
            &ex_opts,
            cancel,
            extract_prog.as_ref(),
        )?;

        let mut files = Vec::new();
        for entry in walkdir::WalkDir::new(tmp_dir.path()).into_iter().flatten() {
            if entry.path() == tmp_dir.path() {
                continue;
            }
            let rel = entry
                .path()
                .strip_prefix(tmp_dir.path())
                .unwrap_or(entry.path())
                .to_string_lossy()
                .replace('\\', "/");
            if rel.is_empty() {
                continue;
            }
            let meta = entry
                .metadata()
                .map_err(|e| HyperError::Io(std::io::Error::other(e.to_string())))?;
            files.push(InputFile {
                disk_path: entry.path().to_path_buf(),
                archive_path: rel,
                size: if meta.is_file() { meta.len() } else { 0 },
                is_dir: meta.is_dir(),
            });
        }

        let total_input_bytes: u64 = files.iter().map(|f| f.size).sum();
        let input_count = files.len();
        if let Some(parent) = output_path.parent().filter(|p| !p.as_os_str().is_empty()) {
            std::fs::create_dir_all(parent)?;
        }

        let create_prog = crate::progress::scale_progress(progress, "convert", 50.0, 50.0);
        let archive_bytes = match target_format {
            ArchiveFormat::Zip => zip_engine::create_zip(
                output_path,
                &files,
                compress_opts,
                cancel,
                create_prog.as_ref(),
            )?,
            ArchiveFormat::SevenZ => sevenz_engine::create_7z(
                output_path,
                &files,
                compress_opts,
                cancel,
                create_prog.as_ref(),
            )?,
            f if tar_stream::is_tar_family(f) || tar_stream::is_single_stream_format(f) => {
                tar_stream::create_tar_or_stream(
                    output_path,
                    f,
                    &files,
                    compress_opts,
                    cancel,
                    create_prog.as_ref(),
                )?
            }
            other => return Err(HyperError::ReadOnlyFormat(other.display_name().to_string())),
        };

        Ok(CompressReport {
            output_path: output_path.to_path_buf(),
            format: target_format,
            input_files: input_count,
            total_input_bytes,
            archive_bytes,
            volumes: vec![output_path.to_path_buf()],
            recovery_record: None,
            elapsed_ms: start.elapsed().as_millis() as u64,
        })
    }

    /// Batch-convert multiple archives into `target_format` (e.g. `.7z` or `.tar.zst`).
    pub fn convert_batch(
        archives: &[PathBuf],
        output_dir: Option<&Path>,
        target_format: ArchiveFormat,
        extract_opts: &ExtractOptions,
        compress_opts: &CompressOptions,
        cancel: &CancelToken,
        progress: Option<&ProgressCallback>,
    ) -> HyperResult<Vec<CompressReport>> {
        let ext = target_format.default_extension();
        let mut per_opts = compress_opts.clone();
        per_opts.format = Some(target_format);
        let mut reports = Vec::with_capacity(archives.len());

        for archive in archives {
            cancel.check()?;
            let stem = crate::formats::smart_archive_stem(archive);
            let base_dir = output_dir
                .or_else(|| archive.parent().filter(|p| !p.as_os_str().is_empty()))
                .unwrap_or_else(|| Path::new("."));
            let out_path = base_dir.join(format!("{stem}.{ext}"));
            let rep = Self::convert(
                archive,
                &out_path,
                extract_opts,
                &per_opts,
                cancel,
                progress,
            )?;
            reports.push(rep);
        }
        Ok(reports)
    }
}
