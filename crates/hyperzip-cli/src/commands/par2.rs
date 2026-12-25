use crate::cli::args::Par2Cmd;
use crate::util::{format_bytes, make_progress_callback, parse_encoding, resolve_vault_auto_try};
use anyhow::{bail, Result};
use hyperzip_core::par2::Par2CreateOptions;
use hyperzip_core::split::VolumePreset;
use hyperzip_core::types::{CancelToken, ExtractOptions, FaultPolicy};
use hyperzip_core::{par2, HyperEngine};
use std::path::{Path, PathBuf};

pub(crate) fn run_par2_command(
    action: Par2Cmd,
    json_mode: bool,
    cancel: &CancelToken,
) -> Result<()> {
    match action {
        Par2Cmd::Create {
            files,
            redundancy,
            blocks,
            block_size,
            recovery_blocks,
            output,
            no_gpu,
        } => {
            if !(1..=100).contains(&redundancy) {
                bail!("--redundancy must be between 1 and 100");
            }
            let block_size = match block_size {
                Some(ref s) => Some(VolumePreset::parse_size_str(s)?),
                None => None,
            };
            let index = output.unwrap_or_else(|| {
                let first = files
                    .first()
                    .and_then(|p| p.file_name())
                    .map(|n| n.to_string_lossy().into_owned())
                    .unwrap_or_else(|| "recovery".to_string());
                let parent = files
                    .first()
                    .and_then(|p| p.parent())
                    .unwrap_or(Path::new(""));
                parent.join(format!("{first}.par2"))
            });
            let opts = Par2CreateOptions {
                redundancy_percent: redundancy,
                block_count: blocks,
                block_size,
                recovery_block_count: recovery_blocks,
                use_gpu: !no_gpu,
            };
            let cb = make_progress_callback(json_mode);
            let report = par2::create_par2(&files, &index, &opts, cancel, Some(&cb))?;
            if json_mode {
                println!(
                    "{}",
                    serde_json::json!({"event":"complete","result":report})
                );
            } else {
                eprintln!();
                println!(
                    "Created PAR2 set {} ({} file(s), {} source slice(s), {} recovery slice(s), slice size {} B) in {} ms",
                    report.index_path.display(),
                    report.files.len(),
                    report.total_slices,
                    report.recovery_slices,
                    report.slice_size,
                    report.elapsed_ms
                );
                for v in &report.volume_paths {
                    println!("  {}", v.display());
                }
            }
        }
        Par2Cmd::Verify { par2 } => {
            let report = par2::verify_par2(&par2)?;
            if json_mode {
                println!(
                    "{}",
                    serde_json::json!({"event":"complete","result":report})
                );
            } else {
                println!(
                    "PAR2 {}: {} ({} / {} slices intact, {} recovery slices available, {} damaged packet(s))",
                    report.par2_path.display(),
                    if report.complete {
                        "COMPLETE"
                    } else if report.repairable {
                        "DAMAGED (repairable)"
                    } else {
                        "DAMAGED (not repairable)"
                    },
                    report.intact_slices,
                    report.total_slices,
                    report.recovery_slices_available,
                    report.damaged_packets
                );
                for f in &report.files {
                    println!(
                        "  [{}] {} ({}/{} slices)",
                        if f.complete {
                            "OK"
                        } else if f.exists {
                            "DAMAGED"
                        } else {
                            "MISSING"
                        },
                        f.name,
                        f.intact_slices,
                        f.expected_slices
                    );
                }
            }
            if !report.complete && !report.repairable {
                std::process::exit(2);
            }
        }
        Par2Cmd::Repair { par2, output } => {
            let cb = make_progress_callback(json_mode);
            let report = par2::repair_par2(&par2, output.as_deref(), cancel, Some(&cb))?;
            if json_mode {
                println!(
                    "{}",
                    serde_json::json!({"event":"complete","result":report})
                );
            } else {
                eprintln!();
                if report.already_complete {
                    println!("All files verified intact; nothing to repair.");
                } else {
                    println!(
                        "Repaired {} file(s), reconstructed {} slice(s); verified {}/{} file(s) in {} ms",
                        report.repaired_files,
                        report.reconstructed_slices,
                        report.verified_files,
                        report.total_files,
                        report.elapsed_ms
                    );
                    for r in &report.restored {
                        println!("  restored {} -> {}", r.name, r.path.display());
                    }
                    for b in &report.backups {
                        println!("  backup kept: {}", b.display());
                    }
                }
            }
            if report.verified_files < report.total_files {
                std::process::exit(2);
            }
        }
    }
    Ok(())
}

pub(crate) fn repair(
    archive: PathBuf,
    output: PathBuf,
    encoding: String,
    json_mode: bool,
    cancel: &CancelToken,
) -> Result<()> {
    let opts = ExtractOptions {
        encoding: parse_encoding(&encoding)?,
        fault_policy: FaultPolicy::BestEffortRecover,
        use_password_vault: resolve_vault_auto_try(true)?,
        ..Default::default()
    };
    let rep = HyperEngine::repair(&archive, &output, &opts, cancel)?;
    if json_mode {
        println!("{}", serde_json::to_string_pretty(&rep)?);
    } else {
        println!(
            "Repair complete ({} ms) | Used PAR2: {} | Recovered: {} | Bytes: {} | Corrupt reports: {}",
            rep.elapsed_ms,
            rep.used_recovery_record,
            rep.recovered_entries,
            format_bytes(rep.total_recovered_bytes),
            rep.corrupted_entries.len()
        );
    }
    Ok(())
}
