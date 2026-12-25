use crate::cli::args::{
    CliCodec, CliConflict, CliFaultPolicy, CliHashAlgo, CliPreset, Par2Cmd, PwCmd, ShellCmd,
    Sm2Cmd, TemplateCmd, VaultCmd,
};
use clap::Subcommand;
use std::path::PathBuf;

#[derive(Subcommand)]
pub(crate) enum Commands {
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
        /// Automatically load `.gitignore` rules from input directories
        #[arg(long)]
        gitignore: bool,
        /// Apply a saved compression template from hyperzip.json
        #[arg(long)]
        template: Option<String>,
        /// Disable large-file ZIP parallel compression: large Zstd entries fall back to
        /// single-frame output (strict third-party ZIP+Zstd compatibility) and large Deflate
        /// entries (>= 16 MiB) skip pigz-style multithreaded chunking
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

    /// Run format/ratio/speed benchmarks and engine micro-benchmarks
    Bench {
        /// Number of synthetic 4KB files in the benchmark corpus (default: 4000)
        #[arg(long, default_value_t = 4000)]
        small_files: usize,

        /// Comma-separated formats to compare (e.g. zip,7z,tar.zst,tar.gz,tar.xz,tar.bz2)
        #[arg(long, value_delimiter = ',', value_name = "FORMATS")]
        formats: Option<Vec<String>>,

        /// Comma-separated presets to compare: fast, balanced, ultra (default: all three)
        #[arg(long, value_enum, value_delimiter = ',', conflicts_with = "levels")]
        presets: Option<Vec<CliPreset>>,

        /// Comma-separated explicit compression levels (e.g. 1,5,9; clamped per codec)
        #[arg(long, value_delimiter = ',', value_name = "LEVELS")]
        levels: Option<Vec<i32>>,

        /// Benchmark a custom file or directory instead of the synthetic corpus
        #[arg(long, value_name = "PATH")]
        input: Option<PathBuf>,

        /// Number of rounds per format/level combination (reports the average)
        #[arg(long, default_value_t = 1)]
        rounds: usize,

        /// Skip extraction timing (compression ratio and speed only)
        #[arg(long)]
        skip_extract: bool,

        /// Export report file(s); format inferred from extension (.md, .csv, .html, .json). Repeatable
        #[arg(long, visible_alias = "output", value_name = "PATH")]
        report: Vec<PathBuf>,
    },

    /// Chinese national cryptography SM2 (GM/T 0003-2012) + SM3 signing & verification
    Sm2 {
        #[command(subcommand)]
        action: Sm2Cmd,
    },

    /// Rename an entry inside a writable archive (.zip, .7z, .tar.*)
    #[command(alias = "rename", alias = "mv")]
    Rn {
        archive: PathBuf,
        old_path: String,
        new_path: String,
        /// Decryption password (if encrypted)
        #[arg(short = 'p', long)]
        password: Option<String>,
        #[arg(long)]
        no_vault: bool,
    },

    /// Batch-compress each input file/folder into its own separate archive
    #[command(alias = "bc")]
    BatchCompress {
        #[arg(required = true)]
        inputs: Vec<PathBuf>,
        /// Target archive format extension (e.g. zip, 7z, tar.zst)
        #[arg(long, default_value = "zip")]
        to: String,
        /// Output directory (default: next to each input)
        #[arg(short = 'o', long)]
        output: Option<PathBuf>,
        #[arg(long, value_enum, default_value_t = CliPreset::Balanced)]
        preset: CliPreset,
        #[arg(short = 'x', long = "exclude", value_delimiter = ',')]
        exclude: Vec<String>,
        #[arg(long)]
        gitignore: bool,
        #[arg(long)]
        template: Option<String>,
        #[arg(short = 'p', long)]
        password: Option<String>,
    },

    /// Batch-extract each archive concurrently into its own same-named subfolder
    #[command(alias = "bx")]
    BatchExtract {
        #[arg(required = true)]
        archives: Vec<PathBuf>,
        /// Base output directory (default: next to each archive)
        #[arg(short = 'o', long)]
        output: Option<PathBuf>,
        #[arg(long, value_enum, default_value_t = CliConflict::Overwrite)]
        conflict: CliConflict,
        #[arg(short = 'p', long)]
        password: Option<String>,
        #[arg(long)]
        no_vault: bool,
        /// Number of archives to extract concurrently (default: auto, 1..4; overrides global -j)
        #[arg(long)]
        jobs: Option<usize>,
    },

    /// Batch-convert multiple archives into another writable format (e.g. .7z, .tar.zst)
    #[command(alias = "bconv")]
    BatchConvert {
        #[arg(required = true)]
        archives: Vec<PathBuf>,
        /// Target archive format extension (e.g. 7z, zip, tar.zst, tar.gz)
        #[arg(long, default_value = "7z")]
        to: String,
        /// Output directory (default: next to each source archive)
        #[arg(short = 'o', long)]
        output: Option<PathBuf>,
        #[arg(long, value_enum, default_value_t = CliPreset::Balanced)]
        preset: CliPreset,
        /// Source archive decryption password
        #[arg(short = 'p', long)]
        password: Option<String>,
        #[arg(long)]
        no_vault: bool,
        /// Number of archives to convert concurrently (default: auto, 1..2; overrides global -j)
        #[arg(long)]
        jobs: Option<usize>,
        /// Reuse the source archive's password on converted outputs (zip/7z only)
        #[arg(long, conflicts_with = "out_password")]
        keep_password: bool,
        /// Password for the converted output archives (zip/7z only)
        #[arg(long = "out-password", conflicts_with = "keep_password")]
        out_password: Option<String>,
        /// Source filename encoding to transcode (auto, utf8, gbk, shift-jis, big5, ...)
        #[arg(long, default_value = "auto")]
        encoding: String,
    },

    /// View or edit a ZIP archive comment (in-place O(1) update, no rebuild)
    Comment {
        /// ZIP archive path
        archive: PathBuf,
        /// New comment text (omit to print the current comment)
        text: Option<String>,
        /// Clear the archive comment
        #[arg(long, conflicts_with = "text")]
        clear: bool,
    },

    /// Manage shared compression configuration templates (stored in hyperzip.json)
    Template {
        #[command(subcommand)]
        action: TemplateCmd,
    },
}
