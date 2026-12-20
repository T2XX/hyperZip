//! `hzip` — High-performance CLI for HyperZip V2.0 (PRD Section 4.6).
//!
//! Modern `ouch`-inspired ergonomics (`hzip a`, `hzip x`, `hzip l`, `hzip t`, `hzip d`,
//! `hzip hash`, `hzip recover`, `hzip repair`, `hzip split`, `hzip join`, `hzip vault`,
//! `hzip shell`, `hzip info`, `hzip bench`) with `--threads`, `--core-mode`, `--smart-store`,
//! and `--json` NDJSON streaming progress for seamless external automation.

use anyhow::{bail, Context, Result};
use clap::{Parser, Subcommand, ValueEnum};
use hyperzip_core::config::{config_path, is_portable_mode, HyperConfig};
use hyperzip_core::encoding::EncodingChoice;
use hyperzip_core::hash::{self, HashAlgorithm};
use hyperzip_core::recovery;
use hyperzip_core::split::{self, VolumePreset};
use hyperzip_core::types::{
    ArchiveFormat, CancelToken, CodecChoice, CompressOptions, CompressionPreset, ExtractOptions,
    FaultPolicy, ProgressCallback, ProgressEvent,
};
use hyperzip_core::vault::PasswordVault;
use hyperzip_core::HyperEngine;
use hyperzip_win::cpu::{detect_cpu_topology, detect_simd, CoreMode};
use serde::Serialize;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Instant;

#[derive(Parser)]
#[command(
    name = "hzip",
    version = "2.0.0",
    about = "HyperZip V2.0 — Ultra-fast native Rust multi-format archiver for Windows",
    long_about = None
)]
struct Cli {
    /// Emit structured JSON / NDJSON progress & results for automation
    #[arg(long, global = true)]
    json: bool,

    /// Worker thread count (default: auto based on core-mode)
    #[arg(short = 'j', long, global = true)]
    threads: Option<usize>,

    /// Hybrid CPU core scheduling mode: all | p-only | e-only (background silent mode)
    #[arg(long, global = true, value_enum, default_value_t = CliCoreMode::All)]
    core_mode: CliCoreMode,

    #[command(subcommand)]
    command: Commands,
}

#[derive(Clone, Copy, ValueEnum)]
enum CliCoreMode {
    All,
    POnly,
    EOnly,
}

impl From<CliCoreMode> for CoreMode {
    fn from(m: CliCoreMode) -> Self {
        match m {
            CliCoreMode::All => CoreMode::All,
            CliCoreMode::POnly => CoreMode::POnly,
            CliCoreMode::EOnly => CoreMode::EOnly,
        }
    }
}

#[derive(Clone, Copy, ValueEnum)]
enum CliPreset {
    Fast,
    Balanced,
    Ultra,
    Custom,
}

impl From<CliPreset> for CompressionPreset {
    fn from(p: CliPreset) -> Self {
        match p {
            CliPreset::Fast => CompressionPreset::Fast,
            CliPreset::Balanced => CompressionPreset::Balanced,
            CliPreset::Ultra => CompressionPreset::Ultra,
            CliPreset::Custom => CompressionPreset::Custom,
        }
    }
}

#[derive(Clone, Copy, ValueEnum)]
enum CliCodec {
    Auto,
    Store,
    Deflate,
    Zstd,
    Lzma2,
    Lzma,
    Bzip2,
    Ppmd,
}

impl From<CliCodec> for CodecChoice {
    fn from(c: CliCodec) -> Self {
        match c {
            CliCodec::Auto => CodecChoice::Auto,
            CliCodec::Store => CodecChoice::Store,
            CliCodec::Deflate => CodecChoice::Deflate,
            CliCodec::Zstd => CodecChoice::Zstd,
            CliCodec::Lzma2 => CodecChoice::Lzma2,
            CliCodec::Lzma => CodecChoice::Lzma,
            CliCodec::Bzip2 => CodecChoice::BZip2,
            CliCodec::Ppmd => CodecChoice::Ppmd,
        }
    }
}

#[derive(Clone, Copy, ValueEnum)]
enum CliFaultPolicy {
    Strict,
    SkipCorrupt,
    BestEffort,
}

impl From<CliFaultPolicy> for FaultPolicy {
    fn from(p: CliFaultPolicy) -> Self {
        match p {
            CliFaultPolicy::Strict => FaultPolicy::Strict,
            CliFaultPolicy::SkipCorrupt => FaultPolicy::SkipCorrupt,
            CliFaultPolicy::BestEffort => FaultPolicy::BestEffortRecover,
        }
    }
}

#[derive(Clone, Copy, ValueEnum)]
enum CliHashAlgo {
    Blake3,
    Sha256,
    Crc32,
}

impl From<CliHashAlgo> for HashAlgorithm {
    fn from(a: CliHashAlgo) -> Self {
        match a {
            CliHashAlgo::Blake3 => HashAlgorithm::Blake3,
            CliHashAlgo::Sha256 => HashAlgorithm::Sha256,
            CliHashAlgo::Crc32 => HashAlgorithm::Crc32,
        }
    }
}

#[derive(Subcommand)]
enum Commands {
    /// Compress files/folders into an archive (or update existing archive)
    #[command(alias = "add", alias = "compress")]
    A {
        /// Destination archive path (e.g. out.zip, out.7z, out.tar.zst)
        archive: PathBuf,
        /// Input files or directories to compress
        #[arg(required = true)]
        inputs: Vec<PathBuf>,
        /// Compression preset (fast | balanced | ultra | custom)
        #[arg(long, value_enum, default_value_t = CliPreset::Balanced)]
        preset: CliPreset,
        /// Explicit codec override
        #[arg(long, value_enum, default_value_t = CliCodec::Auto)]
        codec: CliCodec,
        /// Compression level override
        #[arg(long)]
        level: Option<i32>,
        /// Dictionary size in MB (for 7z LZMA2/LZMA)
        #[arg(long)]
        dict_mb: Option<u32>,
        /// Block size in MB (for multi-threaded chunked compression)
        #[arg(long)]
        block_mb: Option<u32>,
        /// Auto-switch pre-compressed media/archives to Store (default: enabled)
        #[arg(long, default_value_t = true, action = clap::ArgAction::Set)]
        smart_store: bool,
        /// Enable type-clustered solid sorting (default: enabled)
        #[arg(long, default_value_t = true, action = clap::ArgAction::Set)]
        solid_cluster: bool,
        /// AES-256 encryption password
        #[arg(short = 'p', long)]
        password: Option<String>,
        /// Encrypt filenames/headers (.7z)
        #[arg(long)]
        encrypt_headers: bool,
        /// Archive comment (.zip)
        #[arg(long)]
        comment: Option<String>,
        /// Split into volumes (e.g. 100MB, 500MB, 2GB, 4GB, fat32)
        #[arg(long)]
        split: Option<String>,
        /// Create Reed-Solomon recovery record (.hrr) with N% redundancy (5..50)
        #[arg(long)]
        recovery: Option<u8>,
        /// Update/append into an existing archive instead of recreating
        #[arg(short = 'u', long)]
        update: bool,
    },

    /// Extract an archive
    #[command(alias = "extract")]
    X {
        /// Archive path to extract
        archive: PathBuf,
        /// Destination directory (default: current directory)
        #[arg(short = 'o', long, default_value = ".")]
        output: PathBuf,
        /// Smart Extract: single root -> direct; multiple loose items -> auto subfolder
        #[arg(long)]
        smart: bool,
        /// Overwrite existing files (default: true)
        #[arg(long, default_value_t = true, action = clap::ArgAction::Set)]
        overwrite: bool,
        /// Decryption password
        #[arg(short = 'p', long)]
        password: Option<String>,
        /// Disable automatic DPAPI Password Vault trial
        #[arg(long)]
        no_vault: bool,
        /// Filename encoding: auto | utf-8 | gbk | gb18030 | shift-jis | big5 | euc-kr | windows-1252
        #[arg(long, default_value = "auto")]
        encoding: String,
        /// Fault policy for damaged archives: strict | skip-corrupt | best-effort
        #[arg(long, value_enum, default_value_t = CliFaultPolicy::Strict)]
        fault_policy: CliFaultPolicy,
        /// Extract only specific entry path(s)
        #[arg(long)]
        only: Vec<String>,
        /// Zip Bomb max compression ratio threshold (default: 100.0)
        #[arg(long)]
        max_ratio: Option<f64>,
    },

    /// List archive contents
    #[command(alias = "list")]
    L {
        /// Archive path
        archive: PathBuf,
        /// Filename encoding override
        #[arg(long, default_value = "auto")]
        encoding: String,
        /// Decryption password
        #[arg(short = 'p', long)]
        password: Option<String>,
        /// Filter entries by substring or regex
        #[arg(short = 'f', long)]
        filter: Option<String>,
        /// Disable DPAPI Password Vault auto-trial
        #[arg(long)]
        no_vault: bool,
    },

    /// Test archive integrity and run Security Shield audit
    #[command(alias = "test")]
    T {
        /// Archive path
        archive: PathBuf,
        /// Decryption password
        #[arg(short = 'p', long)]
        password: Option<String>,
        /// Filename encoding override
        #[arg(long, default_value = "auto")]
        encoding: String,
    },

    /// Delete entries from a writable archive (.zip, .7z, .tar.*)
    #[command(alias = "delete")]
    D {
        /// Archive path
        archive: PathBuf,
        /// Entry paths inside the archive to delete
        #[arg(required = true)]
        entries: Vec<String>,
        /// Decryption password (if modifying encrypted .7z)
        #[arg(short = 'p', long)]
        password: Option<String>,
    },

    /// Compute or verify BLAKE3 / SHA-256 / CRC32 hashes and checksum manifests
    Hash {
        /// Files to hash (or manifest file when --verify is set)
        paths: Vec<PathBuf>,
        /// Export manifest to file (e.g. checksums.sha256 or checksums.blake3)
        #[arg(long)]
        export: Option<PathBuf>,
        /// Algorithm for export/verify
        #[arg(long, value_enum, default_value_t = CliHashAlgo::Sha256)]
        algo: CliHashAlgo,
        /// Verify a manifest file (.sha256 / .blake3 / .crc32)
        #[arg(long)]
        verify: Option<PathBuf>,
    },

    /// Create, verify, or apply Reed-Solomon (.hrr) recovery records
    Recover {
        #[command(subcommand)]
        action: RecoverCmd,
    },

    /// Repair/salvage a damaged archive (uses .hrr if present, else raw ZIP scavenger)
    Repair {
        /// Damaged archive path
        archive: PathBuf,
        /// Output directory for salvaged files
        #[arg(short = 'o', long, default_value = "recovered")]
        output: PathBuf,
        /// Filename encoding override
        #[arg(long, default_value = "auto")]
        encoding: String,
    },

    /// Split a file into numbered volumes (.001, .002, ...)
    Split {
        file: PathBuf,
        /// Volume size (e.g. 100MB, 500MB, 2GB, 4GB, fat32)
        #[arg(short = 's', long, default_value = "100MB")]
        size: String,
        /// Delete original file after splitting
        #[arg(long)]
        remove_source: bool,
    },

    /// Recombine split volumes (.001, .002, ...) back into a single file
    Join {
        first_volume: PathBuf,
        #[arg(short = 'o', long)]
        output: PathBuf,
    },

    /// Manage Windows DPAPI local encrypted Password Vault
    Vault {
        #[command(subcommand)]
        action: VaultCmd,
    },

    /// Manage Windows 11/10 Explorer right-click menu & file associations
    Shell {
        #[command(subcommand)]
        action: ShellCmd,
    },

    /// Display CPU SIMD capabilities, P/E hybrid core topology, and supported formats
    Info,

    /// Run built-in performance benchmarks (parallel ZIP, Smart Store, streaming tar.zst, BLAKE3)
    Bench {
        /// Number of small 4KB files to test (default: 4000)
        #[arg(long, default_value_t = 4000)]
        small_files: usize,
    },
}

#[derive(Subcommand)]
enum RecoverCmd {
    /// Generate Reed-Solomon recovery record (.hrr)
    Create {
        archive: PathBuf,
        /// Redundancy percentage (5..=50, default 10)
        #[arg(short = 'r', long, default_value_t = 10)]
        redundancy: u8,
        /// Custom output .hrr path
        #[arg(short = 'o', long)]
        output: Option<PathBuf>,
    },
    /// Verify archive integrity against its .hrr recovery record
    Verify {
        archive: PathBuf,
        #[arg(long)]
        hrr: Option<PathBuf>,
    },
    /// Automatically reconstruct damaged archive shards in-place using .hrr
    Repair {
        archive: PathBuf,
        #[arg(long)]
        hrr: Option<PathBuf>,
    },
}

#[derive(Subcommand)]
enum VaultCmd {
    /// Encrypt and save a password via Windows DPAPI
    Add {
        #[arg(short = 'l', long)]
        label: String,
        #[arg(short = 'p', long)]
        password: String,
    },
    /// List stored password labels (never prints plaintext)
    List,
    /// Remove a password entry by ID
    Remove { id: u64 },
}

#[derive(Subcommand)]
enum ShellCmd {
    /// Register Windows context menu & optionally associate archive extensions
    Register {
        #[arg(long)]
        associate: bool,
    },
    /// Remove Windows context menu & associations cleanly
    Unregister,
}

fn make_progress_callback(json_mode: bool) -> ProgressCallback {
    Arc::new(move |ev: ProgressEvent| {
        if json_mode {
            #[derive(Serialize)]
            struct JsonProgress<'a> {
                event: &'static str,
                #[serde(flatten)]
                data: &'a ProgressEvent,
            }
            if let Ok(line) = serde_json::to_string(&JsonProgress {
                event: "progress",
                data: &ev,
            }) {
                println!("{line}");
            }
        } else {
            let mb_s = ev.speed_bytes_per_sec / (1024.0 * 1024.0);
            eprint!(
                "\r[{:>5.1}%] {:>6}/{:<6} ({:>6.1} MB/s) {}    ",
                ev.percent,
                ev.processed_entries,
                ev.total_entries,
                mb_s,
                truncate_str(&ev.current_item, 40)
            );
        }
    })
}

fn truncate_str(s: &str, max_chars: usize) -> String {
    let chars: Vec<char> = s.chars().collect();
    if chars.len() <= max_chars {
        s.to_string()
    } else {
        let tail: String = chars[chars.len() - (max_chars - 3)..].iter().collect();
        format!("...{tail}")
    }
}

fn format_bytes(b: u64) -> String {
    const KB: f64 = 1024.0;
    const MB: f64 = KB * 1024.0;
    const GB: f64 = MB * 1024.0;
    let f = b as f64;
    if f >= GB {
        format!("{:.2} GB", f / GB)
    } else if f >= MB {
        format!("{:.2} MB", f / MB)
    } else if f >= KB {
        format!("{:.2} KB", f / KB)
    } else {
        format!("{b} B")
    }
}

fn parse_encoding(s: &str) -> Result<EncodingChoice> {
    EncodingChoice::from_cli_str(s).with_context(|| {
        format!("Unknown encoding '{s}'. Supported: auto, utf-8, gbk, gb18030, shift-jis, big5, euc-kr, windows-1252")
    })
}

fn main() -> Result<()> {
    let cli = Cli::parse();
    let json_mode = cli.json;
    let core_mode: CoreMode = cli.core_mode.into();
    let threads = cli.threads;
    let cancel = CancelToken::new();

    match cli.command {
        Commands::A {
            archive,
            inputs,
            preset,
            codec,
            level,
            dict_mb,
            block_mb,
            smart_store,
            solid_cluster,
            password,
            encrypt_headers,
            comment,
            split,
            recovery,
            update,
        } => {
            let split_bytes = match split {
                Some(ref s) => Some(VolumePreset::parse_size_str(s)?),
                None => None,
            };
            let opts = CompressOptions {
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
            };

            if update && archive.exists() {
                HyperEngine::modify(
                    &archive,
                    &inputs,
                    &[],
                    comment.as_deref().map(Some),
                    &opts,
                    password.as_deref(),
                    true,
                    &cancel,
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
                let report = HyperEngine::compress(&archive, &inputs, &opts, &cancel, Some(&cb))?;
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
                    if let Some(ref hrr) = report.recovery_record {
                        println!("Recovery record created: {}", hrr.display());
                    }
                }
            }
        }

        Commands::X {
            archive,
            output,
            smart,
            overwrite,
            password,
            no_vault,
            encoding,
            fault_policy,
            only,
            max_ratio,
        } => {
            let mut opts = ExtractOptions {
                smart_extract: smart,
                overwrite,
                password,
                use_password_vault: !no_vault,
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
            let cb = make_progress_callback(json_mode);
            let report = HyperEngine::extract(&archive, &output, &opts, &cancel, Some(&cb))?;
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
                if !report.skipped_corrupt.is_empty() {
                    println!(
                        "Warning: {} corrupted entries were skipped:",
                        report.skipped_corrupt.len()
                    );
                    for c in &report.skipped_corrupt {
                        println!("  - {}: {}", c.entry_path, c.reason);
                    }
                }
            }
        }

        Commands::L {
            archive,
            encoding,
            password,
            filter,
            no_vault,
        } => {
            let enc = parse_encoding(&encoding)?;
            let (info, mut entries) =
                HyperEngine::list(&archive, enc, password.as_deref(), !no_vault)?;

            if let Some(ref pat) = filter {
                if let Ok(re) = regex::Regex::new(pat) {
                    entries.retain(|e| re.is_match(&e.path));
                } else {
                    let lower = pat.to_ascii_lowercase();
                    entries.retain(|e| e.path.to_ascii_lowercase().contains(&lower));
                }
            }

            if json_mode {
                println!(
                    "{}",
                    serde_json::json!({"info": info, "entries": entries})
                );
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
                    "{:<12} {:<12} {:<8} {:<12} {}",
                    "Size", "Packed", "Flags", "Method", "Path"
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
        }

        Commands::T {
            archive,
            password,
            encoding,
        } => {
            let opts = ExtractOptions {
                password,
                encoding: parse_encoding(&encoding)?,
                threads,
                core_mode,
                ..Default::default()
            };
            let report = HyperEngine::test(&archive, &opts, &cancel)?;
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
        }

        Commands::D {
            archive,
            entries,
            password,
        } => {
            HyperEngine::modify(
                &archive,
                &[],
                &entries,
                None,
                &CompressOptions::default(),
                password.as_deref(),
                true,
                &cancel,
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
        }

        Commands::Hash {
            paths,
            export,
            algo,
            verify,
        } => {
            let algorithm: HashAlgorithm = algo.into();
            if let Some(manifest) = verify {
                let report = hash::verify_manifest(&manifest, Some(algorithm), Some(&cancel))?;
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
                let hashes = hash::export_manifest(&paths, algorithm, &out_manifest, Some(&cancel))?;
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
                    results.push(hash::compute_file_hashes(p, Some(&cancel))?);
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
        }

        Commands::Recover { action } => match action {
            RecoverCmd::Create {
                archive,
                redundancy,
                output,
            } => {
                let rep = recovery::create_recovery_record(&archive, redundancy, output.as_deref())?;
                if json_mode {
                    println!("{}", serde_json::to_string_pretty(&rep)?);
                } else {
                    println!(
                        "Created recovery record {} ({}% redundancy, {} stripes, {}+{} shards/stripe)",
                        rep.recovery_path.display(),
                        rep.redundancy_percent,
                        rep.stripe_count,
                        rep.data_shards_per_stripe,
                        rep.parity_shards_per_stripe
                    );
                }
            }
            RecoverCmd::Verify { archive, hrr } => {
                let hrr_path = hrr.unwrap_or_else(|| recovery::default_recovery_path(&archive));
                let rep = recovery::verify_recovery_record(&archive, &hrr_path)?;
                if json_mode {
                    println!("{}", serde_json::to_string_pretty(&rep)?);
                } else {
                    println!(
                        "Recovery verify: intact={} repairable={} damaged_data={} damaged_parity={}",
                        rep.intact,
                        rep.repairable,
                        rep.damaged_data_shards,
                        rep.damaged_parity_shards
                    );
                }
            }
            RecoverCmd::Repair { archive, hrr } => {
                let hrr_path = hrr.unwrap_or_else(|| recovery::default_recovery_path(&archive));
                let rep = recovery::repair_with_recovery_record(&archive, &hrr_path)?;
                if json_mode {
                    println!("{}", serde_json::to_string_pretty(&rep)?);
                } else {
                    println!(
                        "Repaired {} damaged shard(s) in {} — BLAKE3 verified: {}",
                        rep.repaired_shards,
                        rep.archive_path.display(),
                        rep.verified_blake3_ok
                    );
                }
            }
        },

        Commands::Repair {
            archive,
            output,
            encoding,
        } => {
            let opts = ExtractOptions {
                encoding: parse_encoding(&encoding)?,
                fault_policy: FaultPolicy::BestEffortRecover,
                ..Default::default()
            };
            let rep = HyperEngine::repair(&archive, &output, &opts, &cancel)?;
            if json_mode {
                println!("{}", serde_json::to_string_pretty(&rep)?);
            } else {
                println!(
                    "Repair complete ({} ms) | Used .hrr: {} | Recovered: {} | Bytes: {} | Corrupt reports: {}",
                    rep.elapsed_ms,
                    rep.used_recovery_record,
                    rep.recovered_entries,
                    format_bytes(rep.total_recovered_bytes),
                    rep.corrupted_entries.len()
                );
            }
        }

        Commands::Split {
            file,
            size,
            remove_source,
        } => {
            let vol_bytes = VolumePreset::parse_size_str(&size)?;
            let vols = split::split_file(&file, vol_bytes, remove_source)?;
            if json_mode {
                println!("{}", serde_json::json!({"volumes": vols}));
            } else {
                println!("Created {} split volume(s):", vols.len());
                for v in &vols {
                    println!("  {}", v.display());
                }
            }
        }

        Commands::Join {
            first_volume,
            output,
        } => {
            let bytes = split::join_volumes(&first_volume, &output)?;
            if json_mode {
                println!(
                    "{}",
                    serde_json::json!({"output": output, "bytes": bytes})
                );
            } else {
                println!(
                    "Joined volumes into {} ({})",
                    output.display(),
                    format_bytes(bytes)
                );
            }
        }

        Commands::Vault { action } => {
            let mut vault = PasswordVault::open_default()?;
            match action {
                VaultCmd::Add { label, password } => {
                    let id = vault.add(label, &password)?;
                    if json_mode {
                        println!("{}", serde_json::json!({"added_id": id}));
                    } else {
                        println!("Saved password to Windows DPAPI vault (id={id}).");
                    }
                }
                VaultCmd::List => {
                    let entries = vault.list();
                    if json_mode {
                        println!("{}", serde_json::to_string_pretty(&entries)?);
                    } else if entries.is_empty() {
                        println!("Password vault is empty.");
                    } else {
                        for e in entries {
                            println!("[#{}] {} (added {})", e.id, e.label, e.created_at);
                        }
                    }
                }
                VaultCmd::Remove { id } => {
                    let ok = vault.remove(id)?;
                    if json_mode {
                        println!("{}", serde_json::json!({"removed": ok, "id": id}));
                    } else if ok {
                        println!("Removed password entry #{id}.");
                    } else {
                        println!("Entry #{id} not found.");
                    }
                }
            }
        }

        Commands::Shell { action } => match action {
            ShellCmd::Register { associate } => {
                if is_portable_mode() {
                    bail!("Portable mode is active; refusing to write Windows Registry keys.");
                }
                let exe = std::env::current_exe()?;
                let dir = exe.parent().unwrap_or_else(|| Path::new("."));
                let gui = dir.join("hyperzip.exe");
                let cli_path = dir.join("hzip.exe");
                let dll = dir.join("hyperzip_shell.dll");
                let dll_opt = if dll.exists() { Some(dll.as_path()) } else { None };
                hyperzip_win::shell_reg::register_shell_integration(
                    &gui,
                    &cli_path,
                    dll_opt,
                    associate,
                )?;
                println!("Registered HyperZip Windows Explorer context menu.");
            }
            ShellCmd::Unregister => {
                hyperzip_win::shell_reg::unregister_shell_integration()?;
                println!("Unregistered HyperZip Windows Explorer shell entries.");
            }
        },

        Commands::Info => {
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
                        "version": "2.0.0",
                        "simd": simd,
                        "cpu_topology": topo,
                        "portable_mode": portable,
                        "config_path": cfg_p,
                        "formats": formats
                    }))?
                );
            } else {
                println!("HyperZip V2.0.0 — System & Engine Diagnostics");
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
                println!("Supported Formats ({}):", ArchiveFormat::all_formats().len());
                for f in ArchiveFormat::all_formats() {
                    println!(
                        "  - {:<34} [{}]",
                        f.display_name(),
                        if f.is_writable() { "R/W" } else { "Read-Only" }
                    );
                }
            }
        }

        Commands::Bench { small_files } => {
            run_builtin_benchmark(small_files, threads, core_mode, json_mode)?;
        }
    }

    Ok(())
}

fn run_builtin_benchmark(
    small_files: usize,
    threads: Option<usize>,
    core_mode: CoreMode,
    json_mode: bool,
) -> Result<()> {
    let tmp = tempfile::tempdir()?;
    let src_dir = tmp.path().join("small_set");
    std::fs::create_dir_all(&src_dir)?;

    let payload = "HyperZip V2.0 SIMD Benchmark Payload — Rust zero-copy parallel engine!\n".repeat(60);
    for i in 0..small_files {
        let p = src_dir.join(format!("file_{i:06}.txt"));
        std::fs::write(&p, &payload)?;
    }

    let cancel = CancelToken::new();
    let zip_path = tmp.path().join("bench.zip");
    let t0 = Instant::now();
    let comp_rep = HyperEngine::compress(
        &zip_path,
        &[src_dir.clone()],
        &CompressOptions {
            preset: CompressionPreset::Fast,
            threads,
            core_mode,
            ..Default::default()
        },
        &cancel,
        None,
    )?;
    let zip_compress_ms = t0.elapsed().as_millis() as u64;

    // Parallel extract benchmark
    let out_par = tmp.path().join("out_par");
    let t1 = Instant::now();
    let par_rep = HyperEngine::extract(
        &zip_path,
        &out_par,
        &ExtractOptions {
            threads,
            core_mode,
            ..Default::default()
        },
        &cancel,
        None,
    )?;
    let par_ms = t1.elapsed().as_millis().max(1) as u64;

    // Single-threaded extract comparison
    let out_st = tmp.path().join("out_st");
    let t2 = Instant::now();
    let _st_rep = HyperEngine::extract(
        &zip_path,
        &out_st,
        &ExtractOptions {
            threads: Some(1),
            core_mode: CoreMode::All,
            ..Default::default()
        },
        &cancel,
        None,
    )?;
    let st_ms = t2.elapsed().as_millis().max(1) as u64;

    // Streaming .tar.zst zero-temp benchmark
    let tar_zst_path = tmp.path().join("bench.tar.zst");
    let t3 = Instant::now();
    let tz_rep = HyperEngine::compress(
        &tar_zst_path,
        &[src_dir.clone()],
        &CompressOptions {
            preset: CompressionPreset::Fast,
            threads,
            core_mode,
            ..Default::default()
        },
        &cancel,
        None,
    )?;
    let tz_ms = t3.elapsed().as_millis().max(1) as u64;

    // BLAKE3 SIMD throughput on 32 MiB buffer
    let big_buf = vec![0xA5u8; 32 * 1024 * 1024];
    let t4 = Instant::now();
    let _hashes = hash::compute_bytes_hashes(&big_buf);
    let b3_ms = t4.elapsed().as_secs_f64().max(0.0001);
    let b3_mb_s = 32.0 / b3_ms;

    let speedup = (st_ms as f64) / (par_ms as f64);

    if json_mode {
        println!(
            "{}",
            serde_json::to_string_pretty(&serde_json::json!({
                "small_files": small_files,
                "total_bytes": comp_rep.total_input_bytes,
                "zip_compress_ms": zip_compress_ms,
                "zip_parallel_extract_ms": par_ms,
                "zip_single_thread_extract_ms": st_ms,
                "parallel_speedup_x": speedup,
                "tar_zst_stream_ms": tz_ms,
                "tar_zst_bytes": tz_rep.archive_bytes,
                "blake3_32mb_mb_per_sec": b3_mb_s,
                "extracted_files": par_rep.extracted_files
            }))?
        );
    } else {
        println!("HyperZip V2.0 Benchmark ({small_files} x 4KB files, {}):", format_bytes(comp_rep.total_input_bytes));
        println!("  ZIP Compress (Fast/Zstd):      {zip_compress_ms} ms -> {}", format_bytes(comp_rep.archive_bytes));
        println!("  ZIP Parallel Extract (mmap):   {par_ms} ms");
        println!("  ZIP Single-Thread Extract:     {st_ms} ms");
        println!("  Parallel Speedup:              {speedup:.2}x");
        println!("  TAR.ZST Streaming (zero-temp): {tz_ms} ms -> {}", format_bytes(tz_rep.archive_bytes));
        println!("  BLAKE3+SHA256+CRC32 (32 MB):   {b3_mb_s:.1} MB/s");
    }

    Ok(())
}
