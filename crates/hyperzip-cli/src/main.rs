//! `hzip` — High-performance CLI for HyperZip  (PRD Section 4.6).
//!
//! Modern `ouch`-inspired ergonomics (`hzip a`, `hzip x`, `hzip l`, `hzip t`, `hzip d`,
//! `hzip hash`, `hzip par2`, `hzip repair`, `hzip split`, `hzip join`, `hzip vault`,
//! `hzip shell`, `hzip info`, `hzip bench`) with `--threads`, `--core-mode`, `--smart-store`,
//! and `--json` NDJSON streaming progress for seamless external automation.

use anyhow::{bail, Context, Result};
use clap::{Parser, Subcommand, ValueEnum};
use hyperzip_core::config::{config_path, is_portable_mode, HyperConfig};
use hyperzip_core::diff::{build_incremental_patch, diff_archives, DiffOptions};
use hyperzip_core::encoding::EncodingChoice;
use hyperzip_core::hash::{self, HashAlgorithm};
use hyperzip_core::par2::{self, Par2CreateOptions};
use hyperzip_core::split::{self, VolumePreset};
use hyperzip_core::types::{
    ArchiveFormat, CancelToken, CodecChoice, CompressOptions, CompressionPreset, ExtractOptions,
    FaultPolicy, OverwritePolicy, ProgressCallback, ProgressEvent,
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
    about = "HyperZip  — Ultra-fast native Rust multi-format archiver for Windows",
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
enum CliConflict {
    Overwrite,
    Skip,
    Rename,
}

impl From<CliConflict> for OverwritePolicy {
    fn from(c: CliConflict) -> Self {
        match c {
            CliConflict::Overwrite => OverwritePolicy::Overwrite,
            CliConflict::Skip => OverwritePolicy::Skip,
            CliConflict::Rename => OverwritePolicy::AutoRename,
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
        /// Create a PAR2 recovery set (.par2) with N% redundancy (5..50)
        #[arg(long)]
        recovery: Option<u8>,
        /// Update/append into an existing archive instead of recreating
        #[arg(short = 'u', long)]
        update: bool,
        /// Privacy / Clean Mode: strip timestamps, ACL/owner metadata, and OS junk files
        #[arg(long)]
        privacy: bool,
        /// Delete source files/folders after successful archiving
        #[arg(long)]
        delete_sources: bool,
        /// Exclude patterns (comma-separated or repeatable, e.g. -x target/,node_modules/,.git/,*.tmp)
        #[arg(short = 'x', long = "exclude", value_delimiter = ',')]
        exclude: Vec<String>,
        /// Disable chunk-parallel compression of large Zstd ZIP entries (single-frame,
        /// strict compatibility with third-party ZIP+Zstd readers; slower)
        #[arg(long)]
        no_zip_parallel: bool,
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
        /// Conflict policy for existing files: overwrite | skip | rename (auto "name (1).ext")
        #[arg(long, value_enum, default_value_t = CliConflict::Overwrite)]
        conflict: CliConflict,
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
        /// Disable Mark of the Web (Zone.Identifier) inheritance on extracted files
        #[arg(long)]
        no_motw: bool,
        /// Run Windows Defender (MpCmdRun.exe) scan before extracting
        #[arg(long)]
        defender_scan: bool,
        /// Run Windows AMSI in-memory scan on extracted files
        #[arg(long)]
        amsi_scan: bool,
        /// Block extraction of filenames containing RTLO / bidi override characters
        /// (now on by default; see `--no-block-rtlo` to disable)
        #[arg(long)]
        block_rtlo: bool,
        /// Disable the default RTLO / bidi override hard block during extraction
        #[arg(long)]
        no_block_rtlo: bool,
        /// Skip Windows Defender (MpCmdRun.exe) custom scan even when enabled.
        /// Useful when Defender false-positives on legitimate packed/self-extracting archives.
        #[arg(long)]
        no_defender: bool,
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
        /// Algorithm for export/verify (verify auto-detects from manifest extension when omitted)
        #[arg(long, value_enum)]
        algo: Option<CliHashAlgo>,
        /// Verify a manifest file (.sha256 / .blake3 / .crc32)
        #[arg(long)]
        verify: Option<PathBuf>,
    },

    /// Repair/salvage a damaged archive (uses sibling .par2 if present, else raw ZIP scavenger)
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

    /// Compare two archives entry-by-entry (added / removed / modified / identical)
    Diff {
        /// Base (older) archive
        base: PathBuf,
        /// Target (newer) archive
        target: PathBuf,
        /// Password for the base archive
        #[arg(short = 'p', long)]
        base_password: Option<String>,
        /// Password for the target archive
        #[arg(long)]
        target_password: Option<String>,
        /// Disable automatic DPAPI Password Vault trial
        #[arg(long)]
        no_vault: bool,
        /// Filename encoding override
        #[arg(long, default_value = "auto")]
        encoding: String,
        /// Include unchanged (identical) entries in the report
        #[arg(long)]
        include_identical: bool,
    },

    /// Build an incremental patch archive with entries added/changed in target vs base
    Patch {
        /// Base (older) archive
        base: PathBuf,
        /// Target (newer) archive
        target: PathBuf,
        /// Output patch archive path (e.g. patch.zip, patch.7z)
        output: PathBuf,
        /// Password for the base archive
        #[arg(short = 'p', long)]
        base_password: Option<String>,
        /// Password for the target archive
        #[arg(long)]
        target_password: Option<String>,
        /// Disable automatic DPAPI Password Vault trial
        #[arg(long)]
        no_vault: bool,
        /// Compression preset for the patch archive
        #[arg(long, value_enum, default_value_t = CliPreset::Balanced)]
        preset: CliPreset,
        /// Explicit codec override for the patch archive
        #[arg(long, value_enum, default_value_t = CliCodec::Auto)]
        codec: CliCodec,
        /// Compression level override for the patch archive
        #[arg(long)]
        level: Option<i32>,
        /// AES-256 password for the patch archive itself
        #[arg(long)]
        password: Option<String>,
        /// Encrypt patch archive filenames/headers (.7z)
        #[arg(long)]
        encrypt_headers: bool,
    },

    /// Repack a read-only archive (RAR/CAB/ISO/MSI/...) into a writable ZIP/7z/TAR archive
    Convert {
        /// Input archive (any readable format)
        input: PathBuf,
        /// Output archive (.zip, .7z, .tar.zst, ...)
        output: PathBuf,
        /// Password for the input archive
        #[arg(short = 'p', long)]
        password: Option<String>,
        /// Disable automatic DPAPI Password Vault trial for the input archive
        #[arg(long)]
        no_vault: bool,
        /// Compression preset for the output archive
        #[arg(long, value_enum, default_value_t = CliPreset::Balanced)]
        preset: CliPreset,
        /// Explicit codec override for the output archive
        #[arg(long, value_enum, default_value_t = CliCodec::Auto)]
        codec: CliCodec,
        /// Compression level override for the output archive
        #[arg(long)]
        level: Option<i32>,
        /// AES-256 password for the output archive
        #[arg(long = "out-password")]
        out_password: Option<String>,
        /// Encrypt output archive filenames/headers (.7z)
        #[arg(long)]
        encrypt_headers: bool,
        /// Split the output archive into volumes (e.g. 500MB)
        #[arg(long)]
        split: Option<String>,
        /// Create a PAR2 recovery set (.par2) with N% redundancy (5..50)
        #[arg(long)]
        recovery: Option<u8>,
        /// Delete the input archive after a successful conversion
        #[arg(long)]
        delete_source: bool,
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

    /// Create, verify, or repair standard PAR2 (.par2) recovery sets
    Par2 {
        #[command(subcommand)]
        action: Par2Cmd,
    },

    /// Manage Windows DPAPI local encrypted Password Vault
    Vault {
        #[command(subcommand)]
        action: VaultCmd,
    },

    /// Strong password generator & offline weak-password checker
    Pw {
        #[command(subcommand)]
        action: PwCmd,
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
enum Par2Cmd {
    /// Create a PAR2 recovery set (.par2 index + .volXX+YY.par2 volumes)
    Create {
        #[arg(required = true)]
        files: Vec<PathBuf>,
        /// Redundancy percentage (1..=100, default 10)
        #[arg(short = 'r', long, default_value_t = 10)]
        redundancy: u8,
        /// Number of source slices per file set (auto when omitted)
        #[arg(long)]
        blocks: Option<u32>,
        /// Explicit slice size (e.g. 512KB, 1MB)
        #[arg(long)]
        block_size: Option<String>,
        /// Explicit recovery block count (overrides --redundancy)
        #[arg(long)]
        recovery_blocks: Option<u32>,
        /// Output index path (default: <first file>.par2)
        #[arg(short = 'o', long)]
        output: Option<PathBuf>,
    },
    /// Verify data files against a PAR2 recovery set
    Verify {
        par2: PathBuf,
    },
    /// Repair damaged/missing data files using a PAR2 recovery set
    Repair {
        par2: PathBuf,
        /// Restore repaired files into this directory instead of in place
        #[arg(short = 'o', long)]
        output: Option<PathBuf>,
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
enum PwCmd {
    /// Generate a high-entropy random password using OS CSPRNG
    Gen {
        #[arg(short = 'l', long, default_value_t = 20)]
        length: usize,
        #[arg(long)]
        no_symbols: bool,
        #[arg(long)]
        save_label: Option<String>,
    },
    /// Evaluate password strength and check against common weak passwords
    Check {
        password: String,
    },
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

fn ensure_vault_unlocked() -> Result<()> {
    if HyperConfig::load().require_windows_hello_for_vault {
        PasswordVault::verify_with_windows_hello("验证 Windows Hello 身份以访问 HyperZip 本地密码本")?;
    }
    Ok(())
}

fn resolve_vault_auto_try(requested: bool) -> Result<bool> {
    if !requested {
        return Ok(false);
    }
    let cfg = HyperConfig::load();
    if !cfg.auto_try_vault {
        return Ok(false);
    }
    if cfg.require_windows_hello_for_vault {
        PasswordVault::verify_with_windows_hello("验证 Windows Hello 身份以允许命令行访问本地密码本")?;
    }
    Ok(true)
}

fn parse_encoding(s: &str) -> Result<EncodingChoice> {
    EncodingChoice::from_cli_str(s).with_context(|| {
        format!("Unknown encoding '{s}'. Supported: auto, utf-8, gbk, gb18030, shift-jis, big5, euc-kr, windows-1252")
    })
}

fn same_file(a: &Path, b: &Path) -> bool {
    match (std::fs::canonicalize(a), std::fs::canonicalize(b)) {
        (Ok(x), Ok(y)) => x == y,
        _ => a == b,
    }
}

fn run_par2_command(action: Par2Cmd, json_mode: bool, cancel: &CancelToken) -> Result<()> {
    match action {
        Par2Cmd::Create {
            files,
            redundancy,
            blocks,
            block_size,
            recovery_blocks,
            output,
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
                let parent = files.first().and_then(|p| p.parent()).unwrap_or(Path::new(""));
                parent.join(format!("{first}.par2"))
            });
            let opts = Par2CreateOptions {
                redundancy_percent: redundancy,
                block_count: blocks,
                block_size,
                recovery_block_count: recovery_blocks,
            };
            let cb = make_progress_callback(json_mode);
            let report = par2::create_par2(&files, &index, &opts, &cancel, Some(&cb))?;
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
                        if f.complete { "OK" } else if f.exists { "DAMAGED" } else { "MISSING" },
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
            let report =
                par2::repair_par2(&par2, output.as_deref(), &cancel, Some(&cb))?;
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
            privacy,
            delete_sources,
            exclude,
            no_zip_parallel,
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
                privacy_mode: privacy,
                delete_sources_after_compress: delete_sources,
                exclude_patterns: exclude,
                zip_mt_zstd: !no_zip_parallel,
            };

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
                    if let Some(ref par2_index) = report.recovery_record {
                        println!("PAR2 recovery set created: {}", par2_index.display());
                    }
                }
            }
        }

        Commands::X {
            archive,
            output,
            smart,
            overwrite,
            conflict,
            password,
            no_vault,
            encoding,
            fault_policy,
            only,
            max_ratio,
            no_motw,
            defender_scan,
            amsi_scan,
            block_rtlo,
            no_block_rtlo,
            no_defender,
        } => {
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
        }

        Commands::L {
            archive,
            encoding,
            password,
            filter,
            no_vault,
        } => {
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
                use_password_vault: resolve_vault_auto_try(true)?,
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
                resolve_vault_auto_try(true)?,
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
            let algorithm: HashAlgorithm = algo.unwrap_or(CliHashAlgo::Sha256).into();
            if let Some(manifest) = verify {
                let algo_override = algo.map(HashAlgorithm::from);
                let report = hash::verify_manifest(&manifest, algo_override, Some(&cancel))?;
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

        Commands::Repair {
            archive,
            output,
            encoding,
        } => {
            let opts = ExtractOptions {
                encoding: parse_encoding(&encoding)?,
                fault_policy: FaultPolicy::BestEffortRecover,
                use_password_vault: resolve_vault_auto_try(true)?,
                ..Default::default()
            };
            let rep = HyperEngine::repair(&archive, &output, &opts, &cancel)?;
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
        }

        Commands::Diff {
            base,
            target,
            base_password,
            target_password,
            no_vault,
            encoding,
            include_identical,
        } => {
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
        }

        Commands::Patch {
            base,
            target,
            output,
            base_password,
            target_password,
            no_vault,
            preset,
            codec,
            level,
            password,
            encrypt_headers,
        } => {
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
                &cancel,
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
        }

        Commands::Convert {
            input,
            output,
            password,
            no_vault,
            preset,
            codec,
            level,
            out_password,
            encrypt_headers,
            split,
            recovery,
            delete_source,
        } => {
            let fmt = ArchiveFormat::from_path_extension(&output).ok_or_else(|| {
                anyhow::anyhow!("Unknown output archive extension: {}", output.display())
            })?;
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
            let extract_res = HyperEngine::extract(&input, &stage, &extract_opts, &cancel, None);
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
            let comp_res = HyperEngine::compress(&output, &children, &comp_opts, &cancel, Some(&cb));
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

        Commands::Par2 { action } => run_par2_command(action, json_mode, &cancel)?,

        Commands::Vault { action } => {
            ensure_vault_unlocked()?;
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
                    &[],
                    &[],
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
                println!("Supported Formats ({}):", ArchiveFormat::all_formats().len());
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
        }

        Commands::Pw { action } => match action {
            PwCmd::Gen {
                length,
                no_symbols,
                save_label,
            } => {
                let opts = hyperzip_core::PasswordGenOptions {
                    length,
                    symbols: !no_symbols,
                    ..Default::default()
                };
                let pw = hyperzip_core::generate_strong_password(&opts);
                let report = hyperzip_core::evaluate_password_strength(&pw);
                if let Some(label) = save_label {
                    ensure_vault_unlocked()?;
                    let mut vault = PasswordVault::open_default()?;
                    vault.add(label, &pw)?;
                }
                if json_mode {
                    println!(
                        "{}",
                        serde_json::json!({
                            "password": pw.as_str(),
                            "strength": report,
                        })
                    );
                } else {
                    println!("{}", pw.as_str());
                    eprintln!(
                        "Strength: {} ({}/100, {:.1} bits entropy)",
                        report.level.label_en(),
                        report.score,
                        report.entropy_bits
                    );
                }
            }
            PwCmd::Check { password } => {
                let report = hyperzip_core::evaluate_password_strength(&password);
                if json_mode {
                    println!("{}", serde_json::to_string_pretty(&report)?);
                } else {
                    println!(
                        "Strength: {} ({}/100, {:.1} bits entropy)",
                        report.level.label_en(),
                        report.score,
                        report.entropy_bits
                    );
                    for w in &report.warnings {
                        println!("  [!] {w}");
                    }
                    for s in &report.suggestions {
                        println!("  [tip] {s}");
                    }
                }
            }
        },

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

    let payload = "HyperZip  SIMD Benchmark Payload — Rust zero-copy parallel engine!\n".repeat(60);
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
        println!("HyperZip  Benchmark ({small_files} x 4KB files, {}):", format_bytes(comp_rep.total_input_bytes));
        println!("  ZIP Compress (Fast/Zstd):      {zip_compress_ms} ms -> {}", format_bytes(comp_rep.archive_bytes));
        println!("  ZIP Parallel Extract (mmap):   {par_ms} ms");
        println!("  ZIP Single-Thread Extract:     {st_ms} ms");
        println!("  Parallel Speedup:              {speedup:.2}x");
        println!("  TAR.ZST Streaming (zero-temp): {tz_ms} ms -> {}", format_bytes(tz_rep.archive_bytes));
        println!("  BLAKE3+SHA256+CRC32 (32 MB):   {b3_mb_s:.1} MB/s");
    }

    Ok(())
}
