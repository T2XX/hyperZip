use crate::cli::args::{CliConflict, CliPreset};
use crate::util::{format_bytes, make_progress_callback, parse_encoding, resolve_vault_auto_try};
use anyhow::{bail, Context, Result};
use hyperzip_core::config::HyperConfig;
use hyperzip_core::types::{ArchiveFormat, CancelToken, CompressOptions, ExtractOptions};
use hyperzip_core::HyperEngine;
use hyperzip_win::cpu::CoreMode;
use std::path::{Path, PathBuf};

#[allow(clippy::too_many_arguments)]
pub(crate) fn compress(
    inputs: Vec<PathBuf>,
    to: String,
    output: Option<PathBuf>,
    preset: CliPreset,
    exclude: Vec<String>,
    gitignore: bool,
    template: Option<String>,
    password: Option<String>,
    threads: Option<usize>,
    core_mode: CoreMode,
    json_mode: bool,
    cancel: &CancelToken,
) -> Result<()> {
    let mut format = ArchiveFormat::from_path_extension(Path::new(&format!("a.{to}")))
        .with_context(|| format!("Unsupported target format: {to}"))?;
    let mut opts = CompressOptions {
        format: Some(format),
        preset: preset.into(),
        password: password.clone(),
        threads,
        core_mode,
        exclude_patterns: exclude.clone(),
        respect_gitignore: gitignore,
        ..Default::default()
    };
    if let Some(ref tpl_name) = template {
        let cfg = HyperConfig::load();
        let tpl = cfg
            .find_template(tpl_name)
            .with_context(|| format!("Compression template not found: {tpl_name}"))?;
        tpl.apply_to_options(&mut opts);
        format = tpl.format;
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
    let cb = make_progress_callback(json_mode);
    let reports =
        HyperEngine::compress_each(&inputs, output.as_deref(), format, &opts, cancel, Some(&cb))?;
    if !json_mode {
        eprintln!();
    }
    if json_mode {
        println!(
            "{}",
            serde_json::json!({"event":"complete","results":reports})
        );
    } else {
        for r in &reports {
            println!(
                "Created {} ({} items, {})",
                r.output_path.display(),
                r.input_files,
                format_bytes(r.archive_bytes)
            );
        }
    }
    Ok(())
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn extract(
    archives: Vec<PathBuf>,
    output: Option<PathBuf>,
    conflict: CliConflict,
    password: Option<String>,
    no_vault: bool,
    jobs: Option<usize>,
    threads: Option<usize>,
    core_mode: CoreMode,
    json_mode: bool,
    cancel: &CancelToken,
) -> Result<()> {
    let use_vault = resolve_vault_auto_try(!no_vault)?;
    let opts = ExtractOptions {
        overwrite: true,
        overwrite_policy: conflict.into(),
        password,
        use_password_vault: use_vault,
        threads,
        core_mode,
        ..Default::default()
    };
    let cb = make_progress_callback(json_mode);
    let summary = HyperEngine::extract_each_concurrent(
        &archives,
        output.as_deref(),
        &opts,
        jobs.unwrap_or(0),
        cancel,
        Some(&cb),
    )?;
    if !json_mode {
        eprintln!();
    }
    if json_mode {
        println!(
            "{}",
            serde_json::json!({"event":"complete","results":summary.reports,"failures":summary.failures,"cancelled":summary.cancelled})
        );
    } else {
        for r in &summary.reports {
            println!(
                "Extracted {} files -> {}",
                r.extracted_files,
                r.output_dir.display()
            );
        }
        for f in &summary.failures {
            eprintln!("FAILED {}: {}", f.input.display(), f.error);
        }
        println!(
            "Batch extract finished: {} succeeded, {} failed.",
            summary.succeeded(),
            summary.failed()
        );
    }
    if summary.failed() > 0 || summary.cancelled {
        std::process::exit(1);
    }
    Ok(())
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn convert(
    archives: Vec<PathBuf>,
    to: String,
    output: Option<PathBuf>,
    preset: CliPreset,
    password: Option<String>,
    no_vault: bool,
    jobs: Option<usize>,
    keep_password: bool,
    out_password: Option<String>,
    encoding: String,
    threads: Option<usize>,
    core_mode: CoreMode,
    json_mode: bool,
    cancel: &CancelToken,
) -> Result<()> {
    let target_format = ArchiveFormat::from_path_extension(Path::new(&format!("a.{to}")))
        .with_context(|| format!("Unsupported target format: {to}"))?;
    let enc_choice = parse_encoding(&encoding)?;
    let use_vault = resolve_vault_auto_try(!no_vault)?;
    let ex_opts = ExtractOptions {
        password: password.clone(),
        use_password_vault: use_vault,
        encoding: enc_choice,
        threads,
        core_mode,
        ..Default::default()
    };
    let cp_opts = CompressOptions {
        format: Some(target_format),
        preset: preset.into(),
        threads,
        core_mode,
        ..Default::default()
    };
    let pwd_mode = if let Some(op) = out_password.filter(|s| !s.is_empty()) {
        hyperzip_core::ConvertPasswordMode::Fixed(op)
    } else if keep_password {
        hyperzip_core::ConvertPasswordMode::KeepSource
    } else {
        hyperzip_core::ConvertPasswordMode::None
    };
    if !target_format.supports_encryption()
        && matches!(
            pwd_mode,
            hyperzip_core::ConvertPasswordMode::KeepSource
                | hyperzip_core::ConvertPasswordMode::Fixed(_)
        )
    {
        bail!(
            "Output format {} does not support password encryption; choose .7z or .zip or omit --keep-password/--out-password",
            target_format.display_name()
        );
    }
    let cb = make_progress_callback(json_mode);
    let summary = HyperEngine::convert_batch_concurrent(
        &archives,
        output.as_deref(),
        target_format,
        &ex_opts,
        &cp_opts,
        &pwd_mode,
        jobs.unwrap_or(0),
        cancel,
        Some(&cb),
    )?;
    if !json_mode {
        eprintln!();
    }
    if json_mode {
        println!(
            "{}",
            serde_json::json!({"event":"complete","results":summary.reports,"failures":summary.failures,"cancelled":summary.cancelled})
        );
    } else {
        for r in &summary.reports {
            println!(
                "Converted -> {} ({} items, {}) in {} ms",
                r.output_path.display(),
                r.input_files,
                format_bytes(r.archive_bytes),
                r.elapsed_ms
            );
        }
        for f in &summary.failures {
            eprintln!("FAILED {}: {}", f.input.display(), f.error);
        }
        println!(
            "Batch convert finished: {} succeeded, {} failed.",
            summary.succeeded(),
            summary.failed()
        );
    }
    if summary.failed() > 0 || summary.cancelled {
        std::process::exit(1);
    }
    Ok(())
}
