use crate::cli::args::{CliCodec, CliConflict, CliFaultPolicy, CliPreset};
use crate::util::{
    format_bytes, make_progress_callback, parse_encoding, resolve_vault_auto_try, same_file,
};
use anyhow::{bail, Context, Result};
use hyperzip_core::config::HyperConfig;
use hyperzip_core::encoding::EncodingChoice;
use hyperzip_core::split::VolumePreset;
use hyperzip_core::types::{
    ArchiveFormat, CancelToken, CompressOptions, ExtractOptions, FaultPolicy,
};
use hyperzip_core::HyperEngine;
use hyperzip_win::cpu::CoreMode;
use std::path::PathBuf;

#[allow(clippy::too_many_arguments)]
pub(crate) fn compress(
    archive: PathBuf,
    inputs: Vec<PathBuf>,
    preset: CliPreset,
    codec: CliCodec,
    level: Option<i32>,
    dict_mb: Option<u32>,
    block_mb: Option<u32>,
    smart_store: bool,
    solid_cluster: bool,
    password: Option<String>,
    encrypt_headers: bool,
    comment: Option<String>,
    split: Option<String>,
    recovery: Option<u8>,
    update: bool,
    privacy: bool,
    delete_sources: bool,
    exclude: Vec<String>,
    gitignore: bool,
    template: Option<String>,
    no_zip_parallel: bool,
    threads: Option<usize>,
    core_mode: CoreMode,
    json_mode: bool,
    cancel: &CancelToken,
) -> Result<()> {
    let split_bytes = match split {
        Some(ref s) => Some(VolumePreset::parse_size_str(s)?),
        None => None,
    };
    let mut opts = CompressOptions {
        format: None,
        preset: preset.into(),
        codec: codec.into(),
        level,
        dict_size_mb: dict_mb,
        block_size_mb: block_mb,
        smart_store,
        solid_type_cluster: solid_cluster,
        password: password.clone(),
        encrypt_headers,
        comment: comment.clone(),
        split_volume_size: split_bytes,
        recovery_percent: recovery,
        threads,
        core_mode,
        privacy_mode: privacy,
        delete_sources_after_compress: delete_sources,
        exclude_patterns: exclude.clone(),
        respect_gitignore: gitignore,
        zip_mt_zstd: !no_zip_parallel,
    };
    if let Some(ref tpl_name) = template {
        let cfg = HyperConfig::load();
        let tpl = cfg
            .find_template(tpl_name)
            .with_context(|| format!("Compression template not found: {tpl_name}"))?;
        tpl.apply_to_options(&mut opts);
        opts.format = None; // Keep archive extension driving format unless overridden
        for pat in &exclude {
            if !opts.exclude_patterns.contains(pat) {
                opts.exclude_patterns.push(pat.clone());
            }
        }
        if gitignore {
            opts.respect_gitignore = true;
        }
        if password.is_some() {
            opts.password = password.clone();
        }
    }

    let use_vault = resolve_vault_auto_try(true)?;
    if update && archive.exists() {
        HyperEngine::modify(
            &archive,
            &inputs,
            &[],
            comment.as_deref().map(Some),
            &opts,
            password.as_deref(),
            use_vault,
            cancel,
            None,
        )?;
        if json_mode {
            println!(
                "{}",
                serde_json::json!({"event":"complete","action":"update","archive":archive})
            );
        } else {
            println!("Updated archive: {}", archive.display());
        }
    } else {
        let cb = make_progress_callback(json_mode);
        let report = HyperEngine::compress(&archive, &inputs, &opts, cancel, Some(&cb))?;
        if !json_mode {
            eprintln!();
        }
        if json_mode {
            println!(
                "{}",
                serde_json::json!({"event":"complete","result":report})
            );
        } else {
            let ratio = if report.total_input_bytes > 0 {
                (report.archive_bytes as f64 / report.total_input_bytes as f64) * 100.0
            } else {
                100.0
            };
            println!(
                "Created {} ({}) — {} items, {} -> {} ({:.1}%) in {} ms",
                report.output_path.display(),
                report.format.display_name(),
                report.input_files,
                format_bytes(report.total_input_bytes),
                format_bytes(report.archive_bytes),
                ratio,
                report.elapsed_ms
            );
            if report.volumes.len() > 1 {
                println!("Split into {} volumes.", report.volumes.len());
            }
            if let Some(ref par2_index) = report.recovery_record {
                println!("PAR2 recovery set created: {}", par2_index.display());
            }
        }
    }
    Ok(())
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn extract(
    archive: PathBuf,
    output: PathBuf,
    smart: bool,
    overwrite: bool,
    conflict: CliConflict,
    password: Option<String>,
    no_vault: bool,
    encoding: String,
    fault_policy: CliFaultPolicy,
    only: Vec<String>,
    max_ratio: Option<f64>,
    no_motw: bool,
    defender_scan: bool,
    amsi_scan: bool,
    block_rtlo: bool,
    no_block_rtlo: bool,
    no_defender: bool,
    threads: Option<usize>,
    core_mode: CoreMode,
    json_mode: bool,
    cancel: &CancelToken,
) -> Result<()> {
    let mut opts = ExtractOptions {
        smart_extract: smart,
        overwrite,
        overwrite_policy: conflict.into(),
        password,
        use_password_vault: resolve_vault_auto_try(!no_vault)?,
        encoding: parse_encoding(&encoding)?,
        fault_policy: fault_policy.into(),
        selected_entries: only,
        threads,
        core_mode,
        ..Default::default()
    };
    if let Some(r) = max_ratio {
        opts.security.max_compression_ratio = r;
    }
    if no_motw {
        opts.security.propagate_motw = false;
    }
    if defender_scan {
        opts.security.defender_scan_before_extract = true;
    }
    if amsi_scan {
        opts.security.amsi_scan_enabled = true;
    }
    // `block_rtlo_names` now defaults to `true`. `--block-rtlo` remains an
    // explicit on switch (no-op vs. default), `--no-block-rtlo` is the opt-out.
    if block_rtlo {
        opts.security.block_rtlo_names = true;
    }
    if no_block_rtlo {
        opts.security.block_rtlo_names = false;
        eprintln!("--no-block-rtlo: RTLO/bidi override hard block disabled (visual escaping still applies)");
    }
    if no_defender {
        opts.security.skip_defender_protection = true;
        eprintln!("--no-defender: skipping Windows Defender (MpCmdRun.exe) custom scan");
    }
    let cb = make_progress_callback(json_mode);
    let report = HyperEngine::extract(&archive, &output, &opts, cancel, Some(&cb))?;
    if !json_mode {
        eprintln!();
    }
    if json_mode {
        println!(
            "{}",
            serde_json::json!({"event":"complete","result":report})
        );
    } else {
        println!(
            "Extracted {} files, {} dirs ({}) to {} in {} ms",
            report.extracted_files,
            report.extracted_dirs,
            format_bytes(report.total_bytes),
            report.output_dir.display(),
            report.elapsed_ms
        );
        if report.skipped_existing > 0 {
            println!(
                "Skipped {} existing file(s) per conflict policy.",
                report.skipped_existing
            );
        }
        if !report.skipped_corrupt.is_empty() {
            println!(
                "Warning: {} corrupted entries were skipped:",
                report.skipped_corrupt.len()
            );
            for c in &report.skipped_corrupt {
                println!("  - {}: {}", c.entry_path, c.reason);
            }
        }
        for w in &report.warnings {
            println!("[Security] {w}");
        }
    }
    Ok(())
}

pub(crate) fn delete(
    archive: PathBuf,
    entries: Vec<String>,
    password: Option<String>,
    json_mode: bool,
    cancel: &CancelToken,
) -> Result<()> {
    HyperEngine::modify(
        &archive,
        &[],
        &entries,
        None,
        &CompressOptions::default(),
        password.as_deref(),
        resolve_vault_auto_try(true)?,
        cancel,
        None,
    )?;
    if json_mode {
        println!(
            "{}",
            serde_json::json!({"event":"complete","action":"delete","deleted":entries})
        );
    } else {
        println!(
            "Deleted {} entry(ies) from {}",
            entries.len(),
            archive.display()
        );
    }
    Ok(())
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn convert(
    input: PathBuf,
    output: PathBuf,
    password: Option<String>,
    no_vault: bool,
    preset: CliPreset,
    codec: CliCodec,
    level: Option<i32>,
    out_password: Option<String>,
    encrypt_headers: bool,
    split: Option<String>,
    recovery: Option<u8>,
    delete_source: bool,
    threads: Option<usize>,
    core_mode: CoreMode,
    json_mode: bool,
    cancel: &CancelToken,
) -> Result<()> {
    let fmt = ArchiveFormat::from_path_extension(&output)
        .ok_or_else(|| anyhow::anyhow!("Unknown output archive extension: {}", output.display()))?;
    if !fmt.is_writable() {
        bail!(
            "Output format {} is read-only; choose .zip, .7z, .tar.*, or a stream format",
            fmt.display_name()
        );
    }
    if same_file(&input, &output) {
        bail!("Input and output must be different files");
    }
    let unique = format!(
        "{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0)
    );
    let stage = std::env::temp_dir()
        .join("HyperZip")
        .join("convert")
        .join(&unique);
    std::fs::create_dir_all(&stage)?;
    let extract_opts = ExtractOptions {
        overwrite: true,
        password: password.filter(|s| !s.is_empty()),
        use_password_vault: resolve_vault_auto_try(!no_vault)?,
        encoding: EncodingChoice::Auto,
        fault_policy: FaultPolicy::SkipCorrupt,
        core_mode,
        threads,
        ..Default::default()
    };
    let extract_res = HyperEngine::extract(&input, &stage, &extract_opts, cancel, None);
    if let Err(e) = extract_res {
        let _ = std::fs::remove_dir_all(&stage);
        return Err(e.into());
    }
    let children: Vec<PathBuf> = std::fs::read_dir(&stage)?
        .filter_map(|e| e.ok().map(|e| e.path()))
        .collect();
    if children.is_empty() {
        let _ = std::fs::remove_dir_all(&stage);
        bail!(
            "Input archive {} contains no extractable entries",
            input.display()
        );
    }
    let split_bytes = match split {
        Some(ref s) => Some(VolumePreset::parse_size_str(s)?),
        None => None,
    };
    let comp_opts = CompressOptions {
        format: Some(fmt),
        preset: preset.into(),
        codec: codec.into(),
        level,
        password: out_password.filter(|s| !s.is_empty()),
        encrypt_headers,
        split_volume_size: split_bytes,
        recovery_percent: recovery,
        threads,
        core_mode,
        ..Default::default()
    };
    let cb = make_progress_callback(json_mode);
    let comp_res = HyperEngine::compress(&output, &children, &comp_opts, cancel, Some(&cb));
    let _ = std::fs::remove_dir_all(&stage);
    let report = comp_res?;
    if delete_source {
        if input.is_dir() {
            let _ = std::fs::remove_dir_all(&input);
        } else {
            let _ = std::fs::remove_file(&input);
        }
    }
    if !json_mode {
        eprintln!();
        println!(
            "Converted {} -> {} ({}, {} items, {} bytes) in {} ms",
            input.display(),
            report.output_path.display(),
            report.format.display_name(),
            report.input_files,
            report.archive_bytes,
            report.elapsed_ms
        );
        if report.volumes.len() > 1 {
            println!("Split into {} volumes.", report.volumes.len());
        }
        if let Some(ref par2_index) = report.recovery_record {
            println!("PAR2 recovery set created: {}", par2_index.display());
        }
    } else {
        println!(
            "{}",
            serde_json::json!({"event":"complete","result":report})
        );
    }
    Ok(())
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn rename(
    archive: PathBuf,
    old_path: String,
    new_path: String,
    password: Option<String>,
    no_vault: bool,
    threads: Option<usize>,
    core_mode: CoreMode,
    json_mode: bool,
    cancel: &CancelToken,
) -> Result<()> {
    let opts = CompressOptions {
        password: password.clone(),
        threads,
        core_mode,
        ..Default::default()
    };
    let use_vault = resolve_vault_auto_try(!no_vault)?;
    HyperEngine::rename_entry(
        &archive,
        &old_path,
        &new_path,
        &opts,
        password.as_deref(),
        use_vault,
        cancel,
        None,
    )?;
    if json_mode {
        println!(
            "{}",
            serde_json::json!({"event":"complete","action":"rename","archive":archive,"old_path":old_path,"new_path":new_path})
        );
    } else {
        println!(
            "Renamed '{old_path}' -> '{new_path}' in {}",
            archive.display()
        );
    }
    Ok(())
}

pub(crate) fn comment(
    archive: PathBuf,
    text: Option<String>,
    clear: bool,
    json_mode: bool,
) -> Result<()> {
    if clear || text.is_some() {
        let new_c = if clear { None } else { text.as_deref() };
        HyperEngine::set_archive_comment(&archive, new_c)?;
        if json_mode {
            println!(
                "{}",
                serde_json::json!({"event":"complete","action":"comment","archive":archive,"comment":new_c})
            );
        } else {
            println!("Updated comment in {}", archive.display());
        }
    } else {
        let (info, _) = HyperEngine::list(&archive, EncodingChoice::Auto, None, false)?;
        if json_mode {
            println!("{}", serde_json::json!({"comment": info.comment}));
        } else if let Some(c) = info.comment {
            println!("{c}");
        } else {
            println!("(no comment)");
        }
    }
    Ok(())
}
