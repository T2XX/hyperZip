use crate::cli::commands::Commands;
use clap::{Parser, Subcommand, ValueEnum};
use hyperzip_core::hash::HashAlgorithm;
use hyperzip_core::types::{CodecChoice, CompressionPreset, FaultPolicy, OverwritePolicy};
use hyperzip_win::cpu::CoreMode;
use std::path::PathBuf;

#[derive(Parser)]
#[command(
    name = "hzip",
    version = "2.0.2",
    about = "HyperZip  — Ultra-fast native Rust multi-format archiver for Windows",
    long_about = None
)]
pub(crate) struct Cli {
    /// Emit structured JSON / NDJSON progress & results for automation
    #[arg(long, global = true)]
    pub(crate) json: bool,

    /// Worker thread count (default: auto based on core-mode)
    #[arg(short = 'j', long, global = true)]
    pub(crate) threads: Option<usize>,

    /// Hybrid CPU core scheduling mode: all | p-only | e-only (background silent mode)
    #[arg(long, global = true, value_enum, default_value_t = CliCoreMode::All)]
    pub(crate) core_mode: CliCoreMode,

    #[command(subcommand)]
    pub(crate) command: Commands,
}

#[derive(Clone, Copy, ValueEnum)]
pub(crate) enum CliCoreMode {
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
pub(crate) enum CliPreset {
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
pub(crate) enum CliCodec {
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
pub(crate) enum CliConflict {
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
pub(crate) enum CliFaultPolicy {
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
pub(crate) enum CliHashAlgo {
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
pub(crate) enum TemplateCmd {
    /// List saved compression templates
    List,
    /// Save or update a named compression template
    Save {
        name: String,
        /// Target format extension (zip, 7z, tar.zst, ...)
        #[arg(long, default_value = "7z")]
        format: String,
        #[arg(long, value_enum, default_value_t = CliPreset::Balanced)]
        preset: CliPreset,
        #[arg(long)]
        level: Option<i32>,
        #[arg(long)]
        split: Option<String>,
        #[arg(long, default_value_t = true, action = clap::ArgAction::Set)]
        smart_store: bool,
        #[arg(long)]
        encrypt_headers: bool,
        #[arg(long)]
        privacy: bool,
        #[arg(short = 'x', long = "exclude", value_delimiter = ',')]
        exclude: Vec<String>,
        #[arg(long)]
        gitignore: bool,
    },
    /// Remove a saved compression template by name
    Remove { name: String },
}

#[derive(Subcommand)]
pub(crate) enum Sm2Cmd {
    /// Generate a new SM2 keypair (hex encoded)
    Keygen {
        /// Optional distinguishing identifier (default: 1234567812345678)
        #[arg(long)]
        dist_id: Option<String>,
    },
    /// Sign a file or archive with SM2-SM3 and write a `.sm2` signature envelope
    Sign {
        file: PathBuf,
        /// Read SM2 private key (64-char hex) from a file (recommended over --secret-key)
        #[arg(long)]
        key_file: Option<PathBuf>,
        /// Read SM2 private key (64-char hex) from standard input
        #[arg(long)]
        secret_key_stdin: bool,
        /// SM2 private key (64-char hex). Prefer --key-file, --secret-key-stdin, or HYPERZIP_SM2_SECRET_KEY
        #[arg(long, env = "HYPERZIP_SM2_SECRET_KEY")]
        secret_key: Option<String>,
        /// Optional distinguishing identifier (default: 1234567812345678)
        #[arg(long)]
        dist_id: Option<String>,
        /// Output signature file path (default: <file>.sm2)
        #[arg(short = 'o', long)]
        output: Option<PathBuf>,
    },
    /// Verify a file or archive against a `.sm2` signature envelope
    Verify {
        file: PathBuf,
        /// Signature file path (default: <file>.sm2)
        #[arg(long)]
        sig: Option<PathBuf>,
        /// Optional trusted public key (SEC1 hex) to enforce signer identity
        #[arg(long)]
        public_key: Option<String>,
    },
}

#[derive(Subcommand)]
pub(crate) enum Par2Cmd {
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
        /// Disable DX12 GPU acceleration for recovery block generation
        #[arg(long)]
        no_gpu: bool,
    },
    /// Verify data files against a PAR2 recovery set
    Verify { par2: PathBuf },
    /// Repair damaged/missing data files using a PAR2 recovery set
    Repair {
        par2: PathBuf,
        /// Restore repaired files into this directory instead of in place
        #[arg(short = 'o', long)]
        output: Option<PathBuf>,
    },
}

#[derive(Subcommand)]
pub(crate) enum VaultCmd {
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
pub(crate) enum PwCmd {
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
    Check { password: String },
}

#[derive(Subcommand)]
pub(crate) enum ShellCmd {
    /// Register Windows context menu & optionally associate archive extensions
    Register {
        #[arg(long)]
        associate: bool,
    },
    /// Remove Windows context menu & associations cleanly
    Unregister,
}
