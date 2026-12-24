//! High-level unified facade (`HyperEngine`) orchestrating all formats,
//! Smart Store, Smart Extract, Security Shield, DPAPI Password Vault,
//! Split Volumes, and PAR2 Recovery Sets.

use crate::encoding::EncodingChoice;
use crate::error::{HyperError, HyperResult};
use crate::formats::{
    installer, readonly_archives, readonly_images, resolve_smart_extract_dir, sevenz_engine,
    tar_stream, zip_engine,
};
use crate::par2::{self, default_par2_path};
use crate::smart::InputFile;
use crate::split;
use crate::types::{
    ArchiveEntry, ArchiveFormat, ArchiveInfo, CancelToken, CompressOptions, ExtractOptions,
    ExtractReport, ProgressCallback, RepairReport, TestReport,
};
use crate::vault::PasswordVault;
use std::path::{Path, PathBuf};

/// Simple case-insensitive glob matching supporting `*` and `?` wildcards.
fn simple_glob_match(pattern: &str, text: &str) -> bool {
    let p = pattern.as_bytes();
    let t = text.as_bytes();
    let (mut pi, mut ti) = (0usize, 0usize);
    let (mut star_idx, mut match_idx) = (None::<usize>, 0usize);
    while ti < t.len() {
        if pi < p.len() && (p[pi] == b'?' || p[pi].eq_ignore_ascii_case(&t[ti])) {
            pi += 1;
            ti += 1;
        } else if pi < p.len() && p[pi] == b'*' {
            star_idx = Some(pi);
            match_idx = ti;
            pi += 1;
        } else if let Some(s) = star_idx {
            pi = s + 1;
            match_idx += 1;
            ti = match_idx;
        } else {
            return false;
        }
    }
    while pi < p.len() && p[pi] == b'*' {
        pi += 1;
    }
    pi == p.len()
}

/// Check whether an archive-relative path matches any user-specified exclude pattern.
///
/// Supported forms (case-insensitive on Windows):
/// - Directory / segment name: `target`, `target/`, `node_modules/`, `.git`
/// - Extension / wildcard glob: `*.tmp`, `*.log`, `build-*`
/// - Relative path glob: `src/*/cache`
pub fn should_exclude_path(archive_path: &str, is_dir: bool, patterns: &[String]) -> bool {
    if patterns.is_empty() {
        return false;
    }
    let norm = archive_path.replace('\\', "/");
    let norm_trimmed = norm.trim_matches('/');
    if norm_trimmed.is_empty() {
        return false;
    }
    let file_name = norm_trimmed.rsplit('/').next().unwrap_or(norm_trimmed);

    for raw in patterns {
        let trimmed = raw.trim();
        if trimmed.is_empty() {
            continue;
        }
        let pat_norm = trimmed.replace('\\', "/");
        let dir_only = pat_norm.ends_with('/');
        let pat = pat_norm.trim_matches('/');
        if pat.is_empty() {
            continue;
        }
        if dir_only && !is_dir && !norm_trimmed.contains('/') {
            continue;
        }

        if pat.contains('/') {
            // Path-level pattern: match full relative path or prefix.
            if simple_glob_match(pat, norm_trimmed)
                || norm_trimmed
                    .to_ascii_lowercase()
                    .starts_with(&format!("{}/", pat.to_ascii_lowercase()))
            {
                return true;
            }
        } else if pat.contains('*') || pat.contains('?') {
            if simple_glob_match(pat, file_name) {
                return true;
            }
            if !dir_only && norm_trimmed.split('/').any(|seg| simple_glob_match(pat, seg)) {
                return true;
            }
        } else {
            // Segment name match (matches `target` or `target/` anywhere in the tree).
            if dir_only {
                let segments: Vec<&str> = norm_trimmed.split('/').collect();
                let check_slice = if is_dir {
                    &segments[..]
                } else {
                    &segments[..segments.len().saturating_sub(1)]
                };
                if check_slice.iter().any(|seg| seg.eq_ignore_ascii_case(pat)) {
                    return true;
                }
            } else if norm_trimmed
                .split('/')
                .any(|seg| seg.eq_ignore_ascii_case(pat))
            {
                return true;
            }
        }
    }
    false
}

/// Collect input files & directories recursively into normalized `InputFile` entries.
pub fn collect_input_files(inputs: &[PathBuf]) -> HyperResult<Vec<InputFile>> {
    collect_input_files_with_excludes(inputs, &[])
}

/// Collect input files & directories recursively while pruning excluded directories
/// during `WalkDir` traversal so huge build caches (e.g. `target/`, `node_modules/`)
/// are never even scanned.
pub fn collect_input_files_with_excludes(
    inputs: &[PathBuf],
    exclude_patterns: &[String],
) -> HyperResult<Vec<InputFile>> {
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
            if should_exclude_path(&name, false, exclude_patterns) {
                continue;
            }
            let size = input.metadata()?.len();
            files.push(InputFile {
                disk_path: input.clone(),
                archive_path: name,
                size,
                is_dir: false,
            });
        } else if input.is_dir() {
            let walker = walkdir::WalkDir::new(input).into_iter().filter_entry(|e| {
                if exclude_patterns.is_empty() {
                    return true;
                }
                let rel = e
                    .path()
                    .strip_prefix(base_parent)
                    .unwrap_or(e.path())
                    .to_string_lossy()
                    .replace('\\', "/");
                if rel.is_empty() {
                    return true;
                }
                !should_exclude_path(&rel, e.file_type().is_dir(), exclude_patterns)
            });
            for entry in walker {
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

/// Unified .0 engine facade.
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
            ArchiveFormat::Msi => installer::list_msi(archive_path),
            ArchiveFormat::Sfx => installer::list_sfx(archive_path, encoding, &passwords),
            ArchiveFormat::Nsis => installer::list_nsis(archive_path),
            ArchiveFormat::Inno => installer::list_inno(archive_path),
            _ => Err(HyperError::UnsupportedFormat(format!("{:?}", format))),
        }
    }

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
            .ok_or_else(|| {
                HyperError::UnsupportedFormat(output_path.display().to_string())
            })?;

        if !format.is_writable() {
            return Err(HyperError::ReadOnlyFormat(format.display_name().to_string()));
        }

        let mut files = collect_input_files_with_excludes(inputs, &opts.exclude_patterns)?;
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

        // Optional Windows Defender pre-extraction scan (`MpCmdRun.exe`)
        if opts.security.defender_scan_before_extract && !opts.security.skip_defender_protection {
            if let hyperzip_win::av_scan::ScanVerdict::Malicious { detail } =
                hyperzip_win::av_scan::scan_file_defender(archive_path)
            {
                return Err(HyperError::ThreatDetected(detail));
            }
        }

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
                let mut motw_count = 0usize;
                for entry in walkdir::WalkDir::new(&effective_dest).into_iter().flatten() {
                    if entry.file_type().is_file() {
                        if let Ok(true) = hyperzip_win::motw::write_zone_identifier(entry.path(), &zone) {
                            motw_count += 1;
                        }
                    }
                }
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
            for entry in walkdir::WalkDir::new(&effective_dest).into_iter().flatten() {
                if !entry.file_type().is_file() {
                    continue;
                }
                let Ok(meta) = entry.metadata() else { continue };
                if meta.len() == 0 || meta.len() > MAX_AMSI_SCAN_FILE {
                    continue;
                }
                if let Ok(buf) = std::fs::read(entry.path()) {
                    let name = entry.path().to_string_lossy();
                    if let hyperzip_win::av_scan::ScanVerdict::Malicious { detail } =
                        hyperzip_win::av_scan::scan_buffer_amsi(&name, &buf)
                    {
                        let _ = std::fs::remove_file(entry.path());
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
            ArchiveFormat::Msi => {
                installer::read_msi_entry_bytes(archive_path, &entry.path, max_bytes)
            }
            ArchiveFormat::Sfx => {
                installer::read_sfx_entry_bytes(archive_path, entry, &passwords, max_bytes)
            }
            ArchiveFormat::Nsis => installer::read_nsis_entry_bytes(archive_path, &entry.path, max_bytes),
            ArchiveFormat::Inno => installer::read_inno_entry_bytes(archive_path, &entry.path, max_bytes),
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

        // Optional Windows Defender pre-extraction scan (`MpCmdRun.exe`)
        if opts.security.defender_scan_before_extract && !opts.security.skip_defender_protection {
            if let hyperzip_win::av_scan::ScanVerdict::Malicious { detail } =
                hyperzip_win::av_scan::scan_file_defender(archive_path)
            {
                return Err(HyperError::ThreatDetected(detail));
            }
        }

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
}

#[cfg(test)]
mod tests {
    use super::should_exclude_path;

    #[test]
    fn exclude_patterns_match_dirs_globs_and_case() {
        let patterns = vec![
            "target/".to_string(),
            "node_modules".to_string(),
            ".git/".to_string(),
            "*.tmp".to_string(),
            "*.LOG".to_string(),
        ];

        assert!(should_exclude_path("project/target", true, &patterns));
        assert!(should_exclude_path("project/target/debug/app.exe", false, &patterns));
        assert!(should_exclude_path("project/TARGET", true, &patterns));
        assert!(should_exclude_path("web/node_modules", true, &patterns));
        assert!(should_exclude_path("web/node_modules/pkg/index.js", false, &patterns));
        assert!(should_exclude_path("repo/.git", true, &patterns));
        assert!(should_exclude_path("repo/cache.tmp", false, &patterns));
        assert!(should_exclude_path("repo/debug.log", false, &patterns));

        assert!(!should_exclude_path("project/src/main.rs", false, &patterns));
        assert!(!should_exclude_path("project/target.txt", false, &patterns));
        assert!(!should_exclude_path("project/my_target/file.rs", false, &patterns));
    }
}
