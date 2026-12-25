use crate::util::{format_bytes, parse_encoding, resolve_vault_auto_try, truncate_str};
use anyhow::Result;
use hyperzip_core::config::{config_path, is_portable_mode, HyperConfig};
use hyperzip_core::types::{ArchiveFormat, CancelToken, ExtractOptions};
use hyperzip_core::HyperEngine;
use hyperzip_win::cpu::{detect_cpu_topology, detect_simd, CoreMode};
use std::path::PathBuf;

pub(crate) fn list(
    archive: PathBuf,
    encoding: String,
    password: Option<String>,
    filter: Option<String>,
    no_vault: bool,
    json_mode: bool,
) -> Result<()> {
    let enc = parse_encoding(&encoding)?;
    let (info, mut entries) = HyperEngine::list(
        &archive,
        enc,
        password.as_deref(),
        resolve_vault_auto_try(!no_vault)?,
    )?;

    if let Some(ref pat) = filter {
        if let Ok(re) = regex::Regex::new(pat) {
            entries.retain(|e| re.is_match(&e.path));
        } else {
            let lower = pat.to_ascii_lowercase();
            entries.retain(|e| e.path.to_ascii_lowercase().contains(&lower));
        }
    }

    if json_mode {
        println!("{}", serde_json::json!({"info": info, "entries": entries}));
    } else {
        println!(
            "Archive: {} [{}] | Size: {} | Entries: {} | Encoding: {}",
            info.path.display(),
            info.format.display_name(),
            format_bytes(info.archive_size),
            entries.len(),
            info.detected_encoding
        );
        if let Some(ref c) = info.comment {
            println!("Comment: {c}");
        }
        println!(
            "{:<12} {:<12} {:<8} {:<12} Path",
            "Size", "Packed", "Flags", "Method"
        );
        println!("{}", "-".repeat(78));
        for e in &entries {
            let flags = format!(
                "{}{}",
                if e.is_dir { "D" } else { "-" },
                if e.encrypted { "E" } else { "-" }
            );
            println!(
                "{:<12} {:<12} {:<8} {:<12} {}",
                format_bytes(e.size),
                format_bytes(e.compressed_size),
                flags,
                truncate_str(&e.method, 11),
                e.path
            );
        }
    }
    Ok(())
}

pub(crate) fn test(
    archive: PathBuf,
    password: Option<String>,
    encoding: String,
    threads: Option<usize>,
    core_mode: CoreMode,
    json_mode: bool,
    cancel: &CancelToken,
) -> Result<()> {
    let opts = ExtractOptions {
        password,
        encoding: parse_encoding(&encoding)?,
        use_password_vault: resolve_vault_auto_try(true)?,
        threads,
        core_mode,
        ..Default::default()
    };
    let report = HyperEngine::test(&archive, &opts, cancel)?;
    if json_mode {
        println!("{}", serde_json::to_string_pretty(&report)?);
    } else {
        println!(
            "Test {} [{}]: {} ({} entries checked in {} ms)",
            report.archive_path.display(),
            report.format.display_name(),
            if report.ok { "OK" } else { "FAILED" },
            report.checked_entries,
            report.elapsed_ms
        );
        for alert in &report.security_alerts {
            println!("  [SECURITY ALERT] {alert}");
        }
        for c in &report.corrupted_entries {
            println!("  [CORRUPT] {}: {}", c.entry_path, c.reason);
        }
    }
    if !report.ok {
        std::process::exit(2);
    }
    Ok(())
}

pub(crate) fn info(json_mode: bool) -> Result<()> {
    let simd = detect_simd();
    let topo = detect_cpu_topology();
    let portable = is_portable_mode();
    let cfg_p = config_path();
    let _ = HyperConfig::load();
    let formats: Vec<_> = ArchiveFormat::all_formats()
        .iter()
        .map(|f| {
            serde_json::json!({
                "name": f.display_name(),
                "writable": f.is_writable(),
                "streaming_compound": f.is_streaming_compound(),
                "encryption": f.supports_encryption()
            })
        })
        .collect();

    if json_mode {
        println!(
            "{}",
            serde_json::to_string_pretty(&serde_json::json!({
                "version": "2.0.2",
                "simd": simd,
                "cpu_topology": topo,
                "portable_mode": portable,
                "config_path": cfg_p,
                "formats": formats
            }))?
        );
    } else {
        println!("HyperZip — System & Engine Diagnostics");
        println!("==============================================");
        println!(
            "CPU Arch: {} | Best SIMD Path: {} (AVX-512={}, AVX2={}, AES-NI={}, PCLMUL={})",
            simd.arch, simd.best_path, simd.avx512f, simd.avx2, simd.aes_ni, simd.pclmulqdq
        );
        println!(
            "CPU Cores: {} logical | Hybrid P/E: {} (P-cores={}, E-cores={})",
            topo.logical_cores,
            topo.is_hybrid,
            topo.p_core_cpu_set_ids.len(),
            topo.e_core_cpu_set_ids.len()
        );
        println!("Portable Mode: {} | Config: {}", portable, cfg_p.display());
        println!(
            "Supported Formats ({}):",
            ArchiveFormat::all_formats().len()
        );
        for f in ArchiveFormat::all_formats() {
            let mut caps = vec![if f.is_writable() { "R/W" } else { "Read-Only" }];
            if f.is_streaming_compound() {
                caps.push("Stream");
            }
            if f.supports_encryption() {
                caps.push("Encrypt");
            }
            println!("  - {:<34} [{}]", f.display_name(), caps.join(", "));
        }
    }
    Ok(())
}
