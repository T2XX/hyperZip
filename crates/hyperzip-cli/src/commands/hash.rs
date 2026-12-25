use crate::cli::args::CliHashAlgo;
use crate::util::format_bytes;
use anyhow::{bail, Result};
use hyperzip_core::hash;
use hyperzip_core::hash::HashAlgorithm;
use hyperzip_core::types::CancelToken;
use std::path::PathBuf;

pub(crate) fn run(
    paths: Vec<PathBuf>,
    export: Option<PathBuf>,
    algo: Option<CliHashAlgo>,
    verify: Option<PathBuf>,
    json_mode: bool,
    cancel: &CancelToken,
) -> Result<()> {
    let algorithm: HashAlgorithm = algo.unwrap_or(CliHashAlgo::Sha256).into();
    if let Some(manifest) = verify {
        let algo_override = algo.map(HashAlgorithm::from);
        let report = hash::verify_manifest(&manifest, algo_override, Some(cancel))?;
        if json_mode {
            println!("{}", serde_json::to_string_pretty(&report)?);
        } else {
            println!(
                "Verified {} ({}): {} passed, {} failed",
                report.manifest_path.display(),
                report.algorithm.as_str(),
                report.passed,
                report.failed
            );
            for e in &report.entries {
                println!(
                    "  [{}] {} {}",
                    if e.ok { "OK" } else { "FAIL" },
                    e.file.display(),
                    e.error.as_deref().unwrap_or("")
                );
            }
        }
        if report.failed > 0 {
            std::process::exit(2);
        }
    } else if let Some(out_manifest) = export {
        let hashes = hash::export_manifest(&paths, algorithm, &out_manifest, Some(cancel))?;
        if json_mode {
            println!(
                "{}",
                serde_json::json!({"manifest": out_manifest, "files": hashes})
            );
        } else {
            println!(
                "Exported {} checksum(s) ({}) to {}",
                hashes.len(),
                algorithm.as_str(),
                out_manifest.display()
            );
        }
    } else {
        if paths.is_empty() {
            bail!("Provide at least one file path or use --verify <manifest>");
        }
        let mut results = Vec::new();
        for p in &paths {
            results.push(hash::compute_file_hashes(p, Some(cancel))?);
        }
        if json_mode {
            println!("{}", serde_json::to_string_pretty(&results)?);
        } else {
            for h in &results {
                println!("File:   {} ({})", h.path.display(), format_bytes(h.size));
                println!("BLAKE3: {}", h.blake3);
                println!("SHA256: {}", h.sha256);
                println!("CRC32:  {}", h.crc32);
                println!();
            }
        }
    }
    Ok(())
}
