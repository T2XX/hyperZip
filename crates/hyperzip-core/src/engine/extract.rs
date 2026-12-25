use super::{gather_candidate_passwords, HyperEngine};
use crate::encoding::EncodingChoice;
use crate::error::{HyperError, HyperResult};
use crate::formats::{
    installer, readonly_archives, readonly_images, resolve_smart_extract_dir, sevenz_engine,
    tar_stream, zip_engine,
};
use crate::types::{
    ArchiveEntry, ArchiveFormat, ArchiveInfo, CancelToken, ExtractOptions, ExtractReport,
    ProgressCallback, TestReport,
};
use rayon::prelude::*;
use std::path::{Path, PathBuf};

impl HyperEngine {
    /// Inspect an archive and return its metadata + entry listing across all 24 supported formats.
    pub fn list(
        archive_path: &Path,
        encoding: EncodingChoice,
        explicit_password: Option<&str>,
        use_vault: bool,
    ) -> HyperResult<(ArchiveInfo, Vec<ArchiveEntry>)> {
        let format = ArchiveFormat::detect(archive_path)
            .ok_or_else(|| HyperError::UnsupportedFormat(archive_path.display().to_string()))?;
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
            ArchiveFormat::Msi => installer::list_msi(archive_path),
            ArchiveFormat::Sfx => installer::list_sfx(archive_path, encoding, &passwords),
            ArchiveFormat::Nsis => installer::list_nsis(archive_path),
            ArchiveFormat::Inno => installer::list_inno(archive_path),
            _ => Err(HyperError::UnsupportedFormat(format!("{:?}", format))),
        }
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
        let format = ArchiveFormat::detect(archive_path)
            .ok_or_else(|| HyperError::UnsupportedFormat(archive_path.display().to_string()))?;

        // Optional Windows Defender pre-extraction scan (`MpCmdRun.exe`)
        if opts.security.defender_scan_before_extract && !opts.security.skip_defender_protection {
            if let hyperzip_win::av_scan::ScanVerdict::Malicious { detail } =
                hyperzip_win::av_scan::scan_file_defender(archive_path)
            {
                return Err(HyperError::ThreatDetected(detail));
            }
        }

        let passwords =
            gather_candidate_passwords(opts.password.as_deref(), opts.use_password_vault);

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
            ArchiveFormat::Msi => {
                installer::extract_msi(archive_path, &effective_dest, opts, cancel)?
            }
            ArchiveFormat::Sfx => {
                installer::extract_sfx(archive_path, &effective_dest, opts, &passwords, cancel)?
            }
            ArchiveFormat::Nsis => {
                installer::extract_nsis(archive_path, &effective_dest, opts, cancel)?
            }
            ArchiveFormat::Inno => {
                installer::extract_inno(archive_path, &effective_dest, opts, cancel)?
            }
            _ => return Err(HyperError::UnsupportedFormat(format!("{:?}", format))),
        };

        report.smart_subfolder_created = created_smart_sub;

        // Propagate Mark of the Web (`:Zone.Identifier`) from source archive to every extracted file
        if opts.security.propagate_motw {
            if let Ok(Some(zone)) = hyperzip_win::motw::read_zone_identifier(archive_path) {
                let motw_count = walkdir::WalkDir::new(&effective_dest)
                    .into_iter()
                    .flatten()
                    .filter(|e| e.file_type().is_file())
                    .map(|e| e.into_path())
                    .par_bridge()
                    .filter(|path| {
                        matches!(
                            hyperzip_win::motw::write_zone_identifier(path, &zone),
                            Ok(true)
                        )
                    })
                    .count();
                if motw_count > 0 && zone.is_untrusted_origin() {
                    report.warnings.push(format!(
                        "MotW (ZoneId={}) propagated to {} extracted file(s)",
                        zone.zone_id().unwrap_or(3),
                        motw_count
                    ));
                }
            }
        }

        // Optional AMSI in-memory scan for small/medium extracted files when enabled
        if opts.security.amsi_scan_enabled {
            const MAX_AMSI_SCAN_FILE: u64 = 16 * 1024 * 1024; // 16 MiB cap per file
            let candidates: Vec<PathBuf> = walkdir::WalkDir::new(&effective_dest)
                .into_iter()
                .flatten()
                .filter(|e| e.file_type().is_file())
                .map(|e| e.into_path())
                .collect();
            for path in candidates {
                let Ok(meta) = std::fs::metadata(&path) else {
                    continue;
                };
                if meta.len() == 0 || meta.len() > MAX_AMSI_SCAN_FILE {
                    continue;
                }
                if let Ok(buf) = std::fs::read(&path) {
                    let name = path.to_string_lossy();
                    if let hyperzip_win::av_scan::ScanVerdict::Malicious { detail } =
                        hyperzip_win::av_scan::scan_buffer_amsi(&name, &buf)
                    {
                        let _ = std::fs::remove_file(&path);
                        return Err(HyperError::ThreatDetected(detail));
                    }
                }
            }
        }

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
        let format = ArchiveFormat::detect(archive_path)
            .ok_or_else(|| HyperError::UnsupportedFormat(archive_path.display().to_string()))?;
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
            ArchiveFormat::Rar => readonly_archives::read_rar_entry_bytes(
                archive_path,
                &entry.path,
                &passwords,
                max_bytes,
            ),
            ArchiveFormat::Cab => {
                readonly_archives::read_cab_entry_bytes(archive_path, &entry.path, max_bytes)
            }
            ArchiveFormat::Lzh => readonly_archives::read_lzh_entry_bytes(
                archive_path,
                &entry.path,
                encoding,
                max_bytes,
            ),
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
            ArchiveFormat::Msi => {
                installer::read_msi_entry_bytes(archive_path, &entry.path, max_bytes)
            }
            ArchiveFormat::Sfx => {
                installer::read_sfx_entry_bytes(archive_path, entry, &passwords, max_bytes)
            }
            ArchiveFormat::Nsis => {
                installer::read_nsis_entry_bytes(archive_path, &entry.path, max_bytes)
            }
            ArchiveFormat::Inno => {
                installer::read_inno_entry_bytes(archive_path, &entry.path, max_bytes)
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
        let format = ArchiveFormat::detect(archive_path)
            .ok_or_else(|| HyperError::UnsupportedFormat(archive_path.display().to_string()))?;

        // Optional Windows Defender pre-extraction scan (`MpCmdRun.exe`)
        if opts.security.defender_scan_before_extract && !opts.security.skip_defender_protection {
            if let hyperzip_win::av_scan::ScanVerdict::Malicious { detail } =
                hyperzip_win::av_scan::scan_file_defender(archive_path)
            {
                return Err(HyperError::ThreatDetected(detail));
            }
        }

        let passwords =
            gather_candidate_passwords(opts.password.as_deref(), opts.use_password_vault);

        match format {
            ArchiveFormat::Zip => {
                zip_engine::test_zip(archive_path, opts, &passwords, cancel, None, None, None)
            }
            ArchiveFormat::SevenZ => {
                sevenz_engine::test_7z(archive_path, opts, &passwords, cancel, None, None, None)
            }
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
            | ArchiveFormat::Vhdx => {
                readonly_images::test_readonly_image(archive_path, format, opts)
            }
            _ => Err(HyperError::UnsupportedFormat(format!("{:?}", format))),
        }
    }

    /// Extract each archive into its own same-named subfolder next to the archive (or inside `output_dir`).
    pub fn extract_each(
        archives: &[PathBuf],
        output_dir: Option<&Path>,
        opts: &ExtractOptions,
        cancel: &CancelToken,
        progress: Option<&ProgressCallback>,
    ) -> HyperResult<Vec<ExtractReport>> {
        let mut reports = Vec::with_capacity(archives.len());
        let mut per_opts = opts.clone();
        per_opts.smart_extract = false;

        for archive in archives {
            cancel.check()?;
            let stem = crate::formats::smart_archive_stem(archive);
            let base_dir = output_dir
                .or_else(|| archive.parent().filter(|p| !p.as_os_str().is_empty()))
                .unwrap_or_else(|| Path::new("."));
            let dest = base_dir.join(stem);
            let rep = Self::extract(archive, &dest, &per_opts, cancel, progress)?;
            reports.push(rep);
        }
        Ok(reports)
    }
}
