use crate::cli::args::{CliCodec, CliPreset};
use crate::util::{make_progress_callback, parse_encoding, resolve_vault_auto_try};
use anyhow::Result;
use hyperzip_core::diff::{build_incremental_patch, diff_archives, DiffOptions};
use hyperzip_core::encoding::EncodingChoice;
use hyperzip_core::types::{CancelToken, CompressOptions};
use hyperzip_win::cpu::CoreMode;
use std::path::PathBuf;

#[allow(clippy::too_many_arguments)]
pub(crate) fn run_diff(
    base: PathBuf,
    target: PathBuf,
    base_password: Option<String>,
    target_password: Option<String>,
    no_vault: bool,
    encoding: String,
    include_identical: bool,
    json_mode: bool,
) -> Result<()> {
    let opts = DiffOptions {
        base_password: base_password.filter(|s| !s.is_empty()),
        target_password: target_password.filter(|s| !s.is_empty()),
        use_vault: resolve_vault_auto_try(!no_vault)?,
        encoding: parse_encoding(&encoding)?,
        include_identical,
    };
    let report = diff_archives(&base, &target, &opts)?;
    if json_mode {
        println!("{}", serde_json::to_string_pretty(&report)?);
    } else {
        println!(
            "Diff {} -> {}: +{} added, -{} removed, ~{} modified, ~{} size-changed, ={} identical ({} ms)",
            report.base_path.display(),
            report.target_path.display(),
            report.added_count,
            report.removed_count,
            report.modified_count,
            report.size_changed_count,
            report.identical_count,
            report.elapsed_ms
        );
        for e in &report.entries {
            let sizes = match (e.base_size, e.target_size) {
                (Some(b), Some(t)) => format!("{b} -> {t} B"),
                (None, Some(t)) => format!("new {t} B"),
                (Some(b), None) => format!("was {b} B"),
                (None, None) => String::new(),
            };
            println!("  [{}] {} {}", e.kind.label(), e.path, sizes);
        }
    }
    Ok(())
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn run_patch(
    base: PathBuf,
    target: PathBuf,
    output: PathBuf,
    base_password: Option<String>,
    target_password: Option<String>,
    no_vault: bool,
    preset: CliPreset,
    codec: CliCodec,
    level: Option<i32>,
    password: Option<String>,
    encrypt_headers: bool,
    threads: Option<usize>,
    core_mode: CoreMode,
    json_mode: bool,
    cancel: &CancelToken,
) -> Result<()> {
    let diff_opts = DiffOptions {
        base_password: base_password.filter(|s| !s.is_empty()),
        target_password: target_password.filter(|s| !s.is_empty()),
        use_vault: resolve_vault_auto_try(!no_vault)?,
        encoding: EncodingChoice::Auto,
        include_identical: false,
    };
    let comp_opts = CompressOptions {
        format: None,
        preset: preset.into(),
        codec: codec.into(),
        level,
        password: password.filter(|s| !s.is_empty()),
        encrypt_headers,
        threads,
        core_mode,
        ..Default::default()
    };
    let cb = make_progress_callback(json_mode);
    let report = build_incremental_patch(
        &base,
        &target,
        &output,
        &diff_opts,
        &comp_opts,
        cancel,
        Some(&cb),
    )?;
    if !json_mode {
        eprintln!();
        println!(
            "Created incremental patch {} ({} items, {} bytes) in {} ms",
            report.output_path.display(),
            report.input_files,
            report.archive_bytes,
            report.elapsed_ms
        );
    } else {
        println!(
            "{}",
            serde_json::json!({"event":"complete","result":report})
        );
    }
    Ok(())
}
