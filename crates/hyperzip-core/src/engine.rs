//! High-level unified facade (`HyperEngine`) orchestrating all formats,
//! Smart Store, Smart Extract, Security Shield, DPAPI Password Vault,
//! Split Volumes, and Reed-Solomon Recovery Records.

use crate::encoding::EncodingChoice;
use crate::error::{HyperError, HyperResult};
use crate::formats::{
    readonly_archives, readonly_images, resolve_smart_extract_dir, sevenz_engine, tar_stream,
    zip_engine,
};
use crate::recovery::{self, default_recovery_path};
use crate::smart::InputFile;
use crate::split;
use crate::types::{
    ArchiveEntry, ArchiveFormat, ArchiveInfo, CancelToken, CompressOptions, ExtractOptions,
    ExtractReport, ProgressCallback, RepairReport, TestReport,
};
use crate::vault::PasswordVault;
use std::path::{Path, PathBuf};

/// Collect input files & directories recursively into normalized `InputFile` entries.
pub fn collect_input_files(inputs: &[PathBuf]) -> HyperResult<Vec<InputFile>> {
    let mut files = Vec::new();
    for input in inputs {
        if !input.exists() {
            return Err(HyperError::Io(std::io::Error::new(
                std::io::ErrorKind::NotFound,
                format!("Input path not found: {}", input.display()),
            )));
        }
        let base_parent = input.parent().unwrap_or_else(|| Path::new(""));
        if input.is_file() {
            let name = input
                .file_name()
                .and_then(|n| n.to_str())
                .unwrap_or("file")
                .to_string();
            let size = input.metadata()?.len();
            files.push(InputFile {
                disk_path: input.clone(),
                archive_path: name,
                size,
                is_dir: false,
            });
        } else if input.is_dir() {
            for entry in walkdir::WalkDir::new(input).into_iter() {
                let entry = entry.map_err(|e| {
                    HyperError::Io(std::io::Error::new(
                        std::io::ErrorKind::Other,
                        e.to_string(),
                    ))
                })?;
                let rel = entry
                    .path()
                    .strip_prefix(base_parent)
                    .unwrap_or(entry.path())
                    .to_string_lossy()
                    .replace('\\', "/");
                if rel.is_empty() {
                    continue;
                }
                let meta = entry.metadata().map_err(|e| {
                    HyperError::Io(std::io::Error::new(
                        std::io::ErrorKind::Other,
                        e.to_string(),
                    ))
                })?;
                files.push(InputFile {
                    disk_path: entry.path().to_path_buf(),
                    archive_path: rel,
                    size: if meta.is_file() { meta.len() } else { 0 },
                    is_dir: meta.is_dir(),
                });
            }
        }
    }
    Ok(files)
}

/// Build the ordered list of candidate passwords (explicit password first, then DPAPI vault).
pub fn gather_candidate_passwords(
    explicit: Option<&str>,
    use_vault: bool,
) -> Vec<String> {
    let mut list = Vec::new();
    if let Some(p) = explicit {
        if !p.is_empty() {
            list.push(p.to_string());
        }
    }
    if use_vault {
        if let Ok(vault) = PasswordVault::open_default() {
            for secret in vault.candidate_passwords() {
                let s = secret.to_string();
                if !list.contains(&s) {
                    list.push(s);
                }
            }
        }
    }
    list
}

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

/// Unified HyperZip V2.0 engine facade.
pub struct HyperEngine;

impl HyperEngine {
    /// Inspect an archive and return its metadata + entry listing across all 24 supported formats.
    pub fn list(
        archive_path: &Path,
        encoding: EncodingChoice,
        explicit_password: Option<&str>,
        use_vault: bool,
    ) -> HyperResult<(ArchiveInfo, Vec<ArchiveEntry>)> {
        let format = ArchiveFormat::detect(archive_path).ok_or_else(|| {
            HyperError::UnsupportedFormat(archive_path.display().to_string())
        })?;
        let passwords = gather_candidate_passwords(explicit_password, use_vault);

        match format {
            ArchiveFormat::Zip => zip_engine::list_zip(archive_path, encoding),
            ArchiveFormat::SevenZ => sevenz_engine::list_7z(archive_path, &passwords),
            f if tar_stream::is_tar_family(f) || tar_stream::is_single_stream_format(f) => {
                tar_stream::list_tar_or_stream(archive_path, f, encoding)
            }
            ArchiveFormat::Rar => readonly_archives::list_rar(archive_path, &passwords),
            ArchiveFormat::Cab => readonly_archives::list_cab(archive_path),
            ArchiveFormat::Lzh => readonly_archives::list_lzh(archive_path, encoding),
            ArchiveFormat::Ar | ArchiveFormat::Deb => {
                readonly_archives::list_ar_or_deb(archive_path, format)
            }
            ArchiveFormat::Cpio => readonly_archives::list_cpio(archive_path),
            ArchiveFormat::Rpm => readonly_archives::list_rpm(archive_path),
            ArchiveFormat::Iso => readonly_images::list_iso(archive_path),
            ArchiveFormat::Wim => readonly_images::list_wim(archive_path),
            ArchiveFormat::Dmg => readonly_images::list_dmg(archive_path),
            ArchiveFormat::Vhd | ArchiveFormat::Vhdx => {
                readonly_images::list_vhd_or_vhdx(archive_path, format)
            }
            _ => Err(HyperError::UnsupportedFormat(format!("{:?}", format))),
        }
    }

    /// Compress files/folders into any writable format (`.zip`, `.7z`, `.tar`, `.tar.zst`, `.tar.gz`,
    /// `.tar.xz`, `.tar.bz2`, `.gz`, `.zst`, `.xz`, `.bz2`), with optional split volumes and
    /// Reed-Solomon `.hrr` recovery record.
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
            .ok_or_else(|| {
                HyperError::UnsupportedFormat(output_path.display().to_string())
            })?;

        if !format.is_writable() {
            return Err(HyperError::ReadOnlyFormat(format.display_name().to_string()));
        }

        let files = collect_input_files(inputs)?;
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

        // Optional Reed-Solomon recovery record
        let recovery_record = if let Some(pct) = opts.recovery_percent {
            if pct > 0 {
                let rep = recovery::create_recovery_record(output_path, pct, None)?;
                Some(rep.recovery_path)
            } else {
                None
            }
        } else {
            None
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

    /// Extract any supported archive format with Smart Extract, Security Shield,
    /// DPAPI Password Vault auto-unlock, hybrid P/E-core thread scheduling, and fault tolerance.
    pub fn extract(
        archive_path: &Path,
        dest_dir: &Path,
        opts: &ExtractOptions,
        cancel: &CancelToken,
        progress: Option<&ProgressCallback>,
    ) -> HyperResult<ExtractReport> {
        let format = ArchiveFormat::detect(archive_path).ok_or_else(|| {
            HyperError::UnsupportedFormat(archive_path.display().to_string())
        })?;
        let passwords = gather_candidate_passwords(opts.password.as_deref(), opts.use_password_vault);

        // Smart Extract: decide whether to create a dedicated subfolder
        let (effective_dest, created_smart_sub) = if opts.smart_extract {
            match Self::list(
                archive_path,
                opts.encoding,
                opts.password.as_deref(),
                opts.use_password_vault,
            ) {
                Ok((_, entries)) => resolve_smart_extract_dir(archive_path, dest_dir, &entries),
                Err(_) => (dest_dir.to_path_buf(), false),
            }
        } else {
            (dest_dir.to_path_buf(), false)
        };

        let mut report = match format {
            ArchiveFormat::Zip => zip_engine::extract_zip(
                archive_path,
                &effective_dest,
                opts,
                &passwords,
                cancel,
                progress,
            )?,
            ArchiveFormat::SevenZ => sevenz_engine::extract_7z(
                archive_path,
                &effective_dest,
                opts,
                &passwords,
                cancel,
                progress,
            )?,
            f if tar_stream::is_tar_family(f) || tar_stream::is_single_stream_format(f) => {
                tar_stream::extract_tar_or_stream(
                    archive_path,
                    f,
                    &effective_dest,
                    opts,
                    cancel,
                    progress,
                )?
            }
            ArchiveFormat::Rar => readonly_archives::extract_rar(
                archive_path,
                &effective_dest,
                opts,
                &passwords,
                cancel,
            )?,
            ArchiveFormat::Cab => {
                readonly_archives::extract_cab(archive_path, &effective_dest, opts, cancel)?
            }
            ArchiveFormat::Lzh => {
                readonly_archives::extract_lzh(archive_path, &effective_dest, opts, cancel)?
            }
            ArchiveFormat::Ar | ArchiveFormat::Deb => {
                readonly_archives::extract_ar_or_deb(archive_path, &effective_dest, opts, cancel)?
            }
            ArchiveFormat::Cpio => {
                let f = std::fs::File::open(archive_path)?;
                readonly_archives::extract_cpio_from_reader(
                    std::io::BufReader::new(f),
                    &effective_dest,
                    opts,
                    cancel,
                )?
            }
            ArchiveFormat::Rpm => {
                readonly_archives::extract_rpm(archive_path, &effective_dest, opts, cancel)?
            }
            ArchiveFormat::Iso => {
                readonly_images::extract_iso(archive_path, &effective_dest, opts, cancel)?
            }
            ArchiveFormat::Wim => {
                readonly_images::extract_wim(archive_path, &effective_dest, opts, cancel)?
            }
            ArchiveFormat::Dmg => {
                readonly_images::extract_dmg(archive_path, &effective_dest, opts, cancel)?
            }
            ArchiveFormat::Vhd | ArchiveFormat::Vhdx => readonly_images::extract_vhd_or_vhdx(
                archive_path,
                format,
                &effective_dest,
                opts,
                cancel,
            )?,
            _ => return Err(HyperError::UnsupportedFormat(format!("{:?}", format))),
        };

        report.smart_subfolder_created = created_smart_sub;
        Ok(report)
    }

    /// Read raw bytes of a single archive entry into memory (for instant GUI Preview & Virtual Drag-Drop).
    pub fn read_entry_bytes(
        archive_path: &Path,
        entry: &ArchiveEntry,
        encoding: EncodingChoice,
        explicit_password: Option<&str>,
        use_vault: bool,
        max_bytes: usize,
    ) -> HyperResult<Vec<u8>> {
        let format = ArchiveFormat::detect(archive_path).ok_or_else(|| {
            HyperError::UnsupportedFormat(archive_path.display().to_string())
        })?;
        let passwords = gather_candidate_passwords(explicit_password, use_vault);

        match format {
            ArchiveFormat::Zip => {
                zip_engine::read_zip_entry_bytes(archive_path, entry.index, &passwords, max_bytes)
            }
            ArchiveFormat::SevenZ => {
                sevenz_engine::read_7z_entry_bytes(archive_path, &entry.path, &passwords, max_bytes)
            }
            f if tar_stream::is_tar_family(f) || tar_stream::is_single_stream_format(f) => {
                tar_stream::read_tar_or_stream_entry_bytes(
                    archive_path,
                    f,
                    &entry.path,
                    encoding,
                    max_bytes,
                )
            }
            ArchiveFormat::Rar => {
                readonly_archives::read_rar_entry_bytes(archive_path, &entry.path, &passwords, max_bytes)
            }
            ArchiveFormat::Cab => {
                readonly_archives::read_cab_entry_bytes(archive_path, &entry.path, max_bytes)
            }
            ArchiveFormat::Lzh => {
                readonly_archives::read_lzh_entry_bytes(archive_path, &entry.path, encoding, max_bytes)
            }
            ArchiveFormat::Ar | ArchiveFormat::Deb => {
                readonly_archives::read_ar_entry_bytes(archive_path, &entry.path, max_bytes)
            }
            ArchiveFormat::Cpio => {
                let f = std::fs::File::open(archive_path)?;
                readonly_archives::read_cpio_entry_bytes(
                    std::io::BufReader::new(f),
                    &entry.path,
                    max_bytes,
                )
            }
            ArchiveFormat::Rpm => {
                readonly_archives::read_rpm_entry_bytes(archive_path, &entry.path, max_bytes)
            }
            ArchiveFormat::Iso => {
                readonly_images::read_iso_entry_bytes(archive_path, &entry.path, max_bytes)
            }
            ArchiveFormat::Wim => {
                readonly_images::read_wim_entry_bytes(archive_path, &entry.path, max_bytes)
            }
            ArchiveFormat::Dmg => {
                readonly_images::read_dmg_entry_bytes(archive_path, &entry.path, max_bytes)
            }
            ArchiveFormat::Vhd | ArchiveFormat::Vhdx => {
                readonly_images::read_vhd_entry_bytes(archive_path, format, &entry.path, max_bytes)
            }
            _ => Err(HyperError::UnsupportedFormat(format!("{:?}", format))),
        }
    }

    /// Test archive integrity and run full Security Shield audit (Zip Slip / Zip Bomb / Symlink Escape).
    pub fn test(
        archive_path: &Path,
        opts: &ExtractOptions,
        cancel: &CancelToken,
    ) -> HyperResult<TestReport> {
        let format = ArchiveFormat::detect(archive_path).ok_or_else(|| {
            HyperError::UnsupportedFormat(archive_path.display().to_string())
        })?;
        let passwords = gather_candidate_passwords(opts.password.as_deref(), opts.use_password_vault);

        match format {
            ArchiveFormat::Zip => zip_engine::test_zip(archive_path, opts, &passwords, cancel),
            ArchiveFormat::SevenZ => sevenz_engine::test_7z(archive_path, opts, &passwords, cancel),
            f if tar_stream::is_tar_family(f) || tar_stream::is_single_stream_format(f) => {
                tar_stream::test_tar_or_stream(archive_path, f, opts, cancel)
            }
            ArchiveFormat::Rar
            | ArchiveFormat::Cab
            | ArchiveFormat::Lzh
            | ArchiveFormat::Ar
            | ArchiveFormat::Deb
            | ArchiveFormat::Cpio
            | ArchiveFormat::Rpm => {
                readonly_archives::test_readonly_archive(archive_path, format, opts, &passwords)
            }
            ArchiveFormat::Iso
            | ArchiveFormat::Wim
            | ArchiveFormat::Dmg
            | ArchiveFormat::Vhd
            | ArchiveFormat::Vhdx => readonly_images::test_readonly_image(archive_path, format, opts),
            _ => Err(HyperError::UnsupportedFormat(format!("{:?}", format))),
        }
    }

    /// Modify a writable archive (add/replace files, delete entries, or edit comment).
    pub fn modify(
        archive_path: &Path,
        add_inputs: &[PathBuf],
        delete_paths: &[String],
        new_comment: Option<Option<&str>>,
        opts: &CompressOptions,
        explicit_password: Option<&str>,
        use_vault: bool,
        cancel: &CancelToken,
    ) -> HyperResult<()> {
        let format = ArchiveFormat::detect(archive_path).ok_or_else(|| {
            HyperError::UnsupportedFormat(archive_path.display().to_string())
        })?;
        let add_files = collect_input_files(add_inputs)?;
        let passwords = gather_candidate_passwords(explicit_password, use_vault);

        match format {
            ArchiveFormat::Zip => zip_engine::modify_zip(
                archive_path,
                &add_files,
                delete_paths,
                new_comment,
                opts,
                cancel,
            ),
            ArchiveFormat::SevenZ => sevenz_engine::modify_7z(
                archive_path,
                &add_files,
                delete_paths,
                opts,
                &passwords,
                cancel,
            ),
            f if tar_stream::is_tar_family(f) => {
                tar_stream::modify_tar(archive_path, f, &add_files, delete_paths, opts, cancel)
            }
            other => Err(HyperError::ReadOnlyFormat(other.display_name().to_string())),
        }
    }

    /// Repair a damaged archive:
    /// 1. If a `.hrr` Reed-Solomon recovery record exists, reconstruct damaged bytes mathematically first!
    /// 2. Otherwise (or for damaged ZIP), run raw `PK\x03\x04` local header salvage into `output_dir`.
    pub fn repair(
        archive_path: &Path,
        output_dir: &Path,
        opts: &ExtractOptions,
        cancel: &CancelToken,
    ) -> HyperResult<RepairReport> {
        let start = std::time::Instant::now();
        let hrr = default_recovery_path(archive_path);
        if hrr.exists() {
            if let Ok(rep) = recovery::repair_with_recovery_record(archive_path, &hrr) {
                return Ok(RepairReport {
                    source_archive: archive_path.to_path_buf(),
                    output_path: archive_path.to_path_buf(),
                    recovered_entries: rep.repaired_shards,
                    corrupted_entries: Vec::new(),
                    total_recovered_bytes: std::fs::metadata(archive_path)?.len(),
                    used_recovery_record: true,
                    elapsed_ms: start.elapsed().as_millis() as u64,
                });
            }
        }

        // Fall back to raw ZIP local-header scavenger
        zip_engine::salvage_damaged_zip(archive_path, output_dir, opts, cancel)
    }
}
