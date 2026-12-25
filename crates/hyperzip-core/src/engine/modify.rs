use super::{
    collect_input_files_with_excludes, gather_candidate_passwords, normalize_entry_rel_path,
    HyperEngine,
};
use crate::error::{HyperError, HyperResult};
use crate::formats::{sevenz_engine, tar_stream, zip_engine};
use crate::par2::{self, default_par2_path};
use crate::smart::InputFile;
use crate::types::{
    ArchiveFormat, CancelToken, CompressOptions, ExtractOptions, ProgressCallback, RepairReport,
};
use std::path::{Path, PathBuf};

impl HyperEngine {
    /// Modify a writable archive (add/replace files, delete entries, or edit comment).
    #[allow(clippy::too_many_arguments)]
    pub fn modify(
        archive_path: &Path,
        add_inputs: &[PathBuf],
        delete_paths: &[String],
        new_comment: Option<Option<&str>>,
        opts: &CompressOptions,
        explicit_password: Option<&str>,
        use_vault: bool,
        cancel: &CancelToken,
        progress: Option<&ProgressCallback>,
    ) -> HyperResult<()> {
        let format = ArchiveFormat::detect(archive_path)
            .ok_or_else(|| HyperError::UnsupportedFormat(archive_path.display().to_string()))?;
        let add_files = collect_input_files_with_excludes(add_inputs, &opts.exclude_patterns)?;
        let passwords = gather_candidate_passwords(explicit_password, use_vault);

        match format {
            ArchiveFormat::Zip => zip_engine::modify_zip(
                archive_path,
                &add_files,
                delete_paths,
                new_comment,
                opts,
                cancel,
                progress,
            ),
            ArchiveFormat::SevenZ => sevenz_engine::modify_7z(
                archive_path,
                &add_files,
                delete_paths,
                opts,
                &passwords,
                cancel,
                progress,
            ),
            f if tar_stream::is_tar_family(f) => tar_stream::modify_tar(
                archive_path,
                f,
                &add_files,
                delete_paths,
                opts,
                cancel,
                progress,
            ),
            other => Err(HyperError::ReadOnlyFormat(other.display_name().to_string())),
        }
    }

    /// Repair a damaged archive:
    /// 1. If a sibling `.par2` recovery set exists, reconstruct damaged bytes mathematically first.
    /// 2. Otherwise (or for damaged ZIP), run raw `PK\x03\x04` local header salvage into `output_dir`.
    pub fn repair(
        archive_path: &Path,
        output_dir: &Path,
        opts: &ExtractOptions,
        cancel: &CancelToken,
    ) -> HyperResult<RepairReport> {
        let start = std::time::Instant::now();
        if par2::has_par2_set(archive_path) {
            let index = default_par2_path(archive_path);
            let par2_path = if index.exists() {
                index
            } else {
                archive_path.to_path_buf()
            };
            if let Ok(rep) = par2::repair_par2(&par2_path, None, cancel, None) {
                return Ok(RepairReport {
                    source_archive: archive_path.to_path_buf(),
                    output_path: archive_path.to_path_buf(),
                    recovered_entries: rep.repaired_files,
                    corrupted_entries: Vec::new(),
                    total_recovered_bytes: std::fs::metadata(archive_path)
                        .map(|m| m.len())
                        .unwrap_or(0),
                    used_recovery_record: true,
                    elapsed_ms: start.elapsed().as_millis() as u64,
                });
            }
        }

        // Fall back to raw ZIP local-header scavenger
        zip_engine::salvage_damaged_zip(archive_path, output_dir, opts, cancel)
    }

    /// Rename a single file or directory entry inside a writable archive (ZIP / 7z / TAR family).
    #[allow(clippy::too_many_arguments)]
    pub fn rename_entry(
        archive_path: &Path,
        old_path: &str,
        new_path: &str,
        opts: &CompressOptions,
        explicit_password: Option<&str>,
        use_vault: bool,
        cancel: &CancelToken,
        progress: Option<&ProgressCallback>,
    ) -> HyperResult<()> {
        Self::rename_entries(
            archive_path,
            &[(old_path.to_string(), new_path.to_string())],
            opts,
            explicit_password,
            use_vault,
            cancel,
            progress,
        )
    }

    /// Rename / move multiple entries inside a writable archive in **one pass**.
    /// For `.zip`, all file data (including renamed & AES-encrypted entries) is raw-copied with
    /// zero recompression; 7z and TAR rebuild once for the whole batch instead of per entry.
    #[allow(clippy::too_many_arguments)]
    pub fn rename_entries(
        archive_path: &Path,
        mappings: &[(String, String)],
        opts: &CompressOptions,
        explicit_password: Option<&str>,
        use_vault: bool,
        cancel: &CancelToken,
        progress: Option<&ProgressCallback>,
    ) -> HyperResult<()> {
        let format = ArchiveFormat::detect(archive_path)
            .ok_or_else(|| HyperError::UnsupportedFormat(archive_path.display().to_string()))?;
        let rules: Vec<(String, String)> = mappings
            .iter()
            .map(|(o, n)| Ok((normalize_entry_rel_path(o)?, normalize_entry_rel_path(n)?)))
            .collect::<HyperResult<Vec<_>>>()?
            .into_iter()
            .filter(|(o, n)| o != n)
            .collect();
        if rules.is_empty() {
            return Ok(());
        }
        let passwords = gather_candidate_passwords(explicit_password, use_vault);

        match format {
            ArchiveFormat::Zip => {
                zip_engine::rename_zip_entries(archive_path, &rules, cancel, progress)
            }
            ArchiveFormat::SevenZ => sevenz_engine::rename_7z_entries(
                archive_path,
                &rules,
                opts,
                &passwords,
                cancel,
                progress,
            ),
            f if tar_stream::is_tar_family(f) => {
                tar_stream::rename_tar_entries(archive_path, f, &rules, opts, cancel, progress)
            }
            other => Err(HyperError::ReadOnlyFormat(other.display_name().to_string())),
        }
    }

    /// Move multiple entries into `target_dir` (empty or `/` = archive root) in a single pass.
    #[allow(clippy::too_many_arguments)]
    pub fn move_entries(
        archive_path: &Path,
        entry_paths: &[String],
        target_dir: &str,
        opts: &CompressOptions,
        explicit_password: Option<&str>,
        use_vault: bool,
        cancel: &CancelToken,
        progress: Option<&ProgressCallback>,
    ) -> HyperResult<()> {
        let trimmed = target_dir.trim().replace('\\', "/");
        let target_norm = if trimmed.trim_matches('/').is_empty() {
            String::new()
        } else {
            normalize_entry_rel_path(&trimmed)?
        };
        let mut mappings: Vec<(String, String)> = Vec::with_capacity(entry_paths.len());
        for raw in entry_paths {
            let norm = normalize_entry_rel_path(raw)?;
            let file_name = norm.rsplit('/').next().unwrap_or(norm.as_str());
            let dst = if target_norm.is_empty() {
                file_name.to_string()
            } else {
                format!("{target_norm}/{file_name}")
            };
            if dst != norm {
                mappings.push((norm, dst));
            }
        }
        Self::rename_entries(
            archive_path,
            &mappings,
            opts,
            explicit_password,
            use_vault,
            cancel,
            progress,
        )
    }

    /// Set or clear the archive comment. `.zip` uses `O(1)` in-place EOCD patching whenever
    /// possible (zero entry copying, zero recompression); other formats are unsupported.
    pub fn set_archive_comment(archive_path: &Path, comment: Option<&str>) -> HyperResult<()> {
        let format = ArchiveFormat::detect(archive_path)
            .ok_or_else(|| HyperError::UnsupportedFormat(archive_path.display().to_string()))?;
        match format {
            ArchiveFormat::Zip => {
                zip_engine::set_zip_comment(archive_path, comment, &CancelToken::new(), None)
            }
            other => Err(HyperError::InvalidArgument(format!(
                "Archive comment editing is only supported for .zip (got {})",
                other.display_name()
            ))),
        }
    }

    /// Replace an existing file entry's contents inside a writable archive directly from memory
    /// (used by the GUI preview editor to save edited text files back into the archive).
    #[allow(clippy::too_many_arguments)]
    pub fn replace_entry_bytes(
        archive_path: &Path,
        entry_path: &str,
        new_bytes: &[u8],
        opts: &CompressOptions,
        explicit_password: Option<&str>,
        use_vault: bool,
        cancel: &CancelToken,
        progress: Option<&ProgressCallback>,
    ) -> HyperResult<()> {
        let format = ArchiveFormat::detect(archive_path)
            .ok_or_else(|| HyperError::UnsupportedFormat(archive_path.display().to_string()))?;
        let norm_path = normalize_entry_rel_path(entry_path)?;
        let passwords = gather_candidate_passwords(explicit_password, use_vault);

        let mut tmp = tempfile::NamedTempFile::new()?;
        std::io::Write::write_all(&mut tmp, new_bytes)?;
        let item = InputFile {
            disk_path: tmp.path().to_path_buf(),
            archive_path: norm_path,
            size: new_bytes.len() as u64,
            is_dir: false,
        };
        let add_files = [item];

        match format {
            ArchiveFormat::Zip => {
                zip_engine::modify_zip(archive_path, &add_files, &[], None, opts, cancel, progress)
            }
            ArchiveFormat::SevenZ => sevenz_engine::modify_7z(
                archive_path,
                &add_files,
                &[],
                opts,
                &passwords,
                cancel,
                progress,
            ),
            f if tar_stream::is_tar_family(f) => {
                tar_stream::modify_tar(archive_path, f, &add_files, &[], opts, cancel, progress)
            }
            other => Err(HyperError::ReadOnlyFormat(other.display_name().to_string())),
        }
    }
}
