//! Core domain data structures for HyperZip.

use crate::encoding::EncodingChoice;
use crate::security::SecurityPolicy;
use hyperzip_win::cpu::CoreMode;
use serde::{Deserialize, Serialize};
use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

/// All supported archive & disk image formats (PRD Section 4.1).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum ArchiveFormat {
    // Full Read/Write Core Formats
    Zip,
    SevenZ,
    Tar,
    TarGz,
    TarZst,
    TarXz,
    TarBz2,
    TarBr,
    TarLz4,
    Gz,
    Zst,
    Xz,
    Bz2,
    Br,

    // Read-Only Compatibility & Image Formats
    Rar,
    Iso,
    Cab,
    Wim,
    Dmg,
    Ar,
    Deb,
    Rpm,
    Cpio,
    Lzh,
    Lz4,
    Vhd,
    Vhdx,
    Msi,
    Sfx,
    /// NSIS (Nullsoft Scriptable Install System) installer `.exe` (read-only unpacking).
    Nsis,
    /// Inno Setup installer `.exe` (read-only unpacking).
    Inno,
}

impl ArchiveFormat {
    /// Detect format primarily from file extension (supporting compound `.tar.*` extensions),
    /// with magic-byte sniffing fallback (including ISO/UDF descriptors & PE SFX payloads).
    pub fn detect(path: &Path) -> Option<Self> {
        if let Some(fmt) = Self::from_path_extension(path) {
            return Some(fmt);
        }
        // Fallback to magic-byte sniffing if file exists
        if let Ok(mut f) = std::fs::File::open(path) {
            use std::io::{Read, Seek, SeekFrom};
            let mut buf = [0u8; 512];
            if let Ok(n) = f.read(&mut buf) {
                if let Some(fmt) = Self::from_magic(&buf[..n]) {
                    return Some(fmt);
                }
                // Probe ISO 9660 / UDF Volume Descriptor at sector 16 (offset 32768)
                if f.seek(SeekFrom::Start(32768)).is_ok() {
                    let mut iso_hdr = [0u8; 6];
                    if f.read_exact(&mut iso_hdr).is_ok()
                        && (&iso_hdr[1..6] == b"CD001"
                            || &iso_hdr[1..6] == b"BEA01"
                            || &iso_hdr[1..6] == b"NSR02"
                            || &iso_hdr[1..6] == b"NSR03")
                    {
                        return Some(Self::Iso);
                    }
                }
                // Probe PE executable (MZ) for embedded 7z/RAR/ZIP SFX payload
                if n >= 2 && &buf[0..2] == b"MZ" {
                    if crate::formats::installer::detect_nsis_payload(path).is_some() {
                        return Some(Self::Nsis);
                    }
                    if crate::formats::installer::detect_inno_payload(path).is_some() {
                        return Some(Self::Inno);
                    }
                    if crate::formats::installer::detect_sfx_payload(path).is_some() {
                        return Some(Self::Sfx);
                    }
                }
            }
        }
        None
    }

    pub fn from_path_extension(path: &Path) -> Option<Self> {
        let name = path.file_name()?.to_string_lossy().to_ascii_lowercase();
        // Strip split-volume trailing suffix like `.001`, `.part1.rar`, or `.r00`
        let base_name = strip_volume_suffix(&name);

        if base_name.ends_with(".tar.gz") || base_name.ends_with(".tgz") {
            return Some(Self::TarGz);
        }
        if base_name.ends_with(".tar.zst")
            || base_name.ends_with(".tzst")
            || base_name.ends_with(".tar.zstd")
        {
            return Some(Self::TarZst);
        }
        if base_name.ends_with(".tar.xz") || base_name.ends_with(".txz") {
            return Some(Self::TarXz);
        }
        if base_name.ends_with(".tar.bz2")
            || base_name.ends_with(".tbz2")
            || base_name.ends_with(".tbz")
        {
            return Some(Self::TarBz2);
        }
        if base_name.ends_with(".tar.br") || base_name.ends_with(".tbr") {
            return Some(Self::TarBr);
        }
        if base_name.ends_with(".tar.lz4") || base_name.ends_with(".tlz4") {
            return Some(Self::TarLz4);
        }

        let ext = Path::new(base_name)
            .extension()?
            .to_string_lossy()
            .to_ascii_lowercase();

        match ext.as_str() {
            "zip" | "jar" | "war" | "apk" | "epub" | "docx" | "xlsx" | "pptx" | "cbz" | "vsix"
            | "whl" | "nupkg" | "xpi" | "odt" | "ods" | "odp" | "crx" | "xap" | "kmz" | "ipa" => {
                Some(Self::Zip)
            }
            "7z" => Some(Self::SevenZ),
            "tar" => Some(Self::Tar),
            "gz" | "gzip" => Some(Self::Gz),
            "zst" | "zstd" => Some(Self::Zst),
            "xz" => Some(Self::Xz),
            "bz2" | "bzip2" => Some(Self::Bz2),
            "br" | "brotli" => Some(Self::Br),
            "rar" | "cbr" => Some(Self::Rar),
            "iso" => Some(Self::Iso),
            "cab" => Some(Self::Cab),
            "wim" | "esd" | "swm" => Some(Self::Wim),
            "dmg" => Some(Self::Dmg),
            "ar" | "a" | "lib" => Some(Self::Ar),
            "deb" => Some(Self::Deb),
            "rpm" => Some(Self::Rpm),
            "cpio" => Some(Self::Cpio),
            "lzh" | "lha" => Some(Self::Lzh),
            "lz4" => Some(Self::Lz4),
            "vhd" => Some(Self::Vhd),
            "vhdx" => Some(Self::Vhdx),
            "msi" | "msp" | "mst" | "cfb" => Some(Self::Msi),
            e if e.len() == 3
                && e.starts_with('r')
                && e[1..].chars().all(|c| c.is_ascii_digit()) =>
            {
                Some(Self::Rar)
            }
            e if e.len() == 3
                && e.starts_with('z')
                && e[1..].chars().all(|c| c.is_ascii_digit()) =>
            {
                Some(Self::Zip)
            }
            _ => None,
        }
    }

    pub fn from_magic(header: &[u8]) -> Option<Self> {
        if header.len() >= 4
            && (&header[0..4] == b"PK\x03\x04"
                || &header[0..4] == b"PK\x05\x06"
                || &header[0..4] == b"PK\x07\x08")
        {
            return Some(Self::Zip);
        }
        if header.len() >= 8 && &header[0..8] == b"\xD0\xCF\x11\xE0\xA1\xB1\x1A\xE1" {
            return Some(Self::Msi);
        }
        if header.len() >= 6 && &header[0..6] == b"7z\xBC\xAF\x27\x1C" {
            return Some(Self::SevenZ);
        }
        if header.len() >= 7 && &header[0..7] == b"Rar!\x1A\x07\x00"
            || header.len() >= 8 && &header[0..8] == b"Rar!\x1A\x07\x01\x00"
        {
            return Some(Self::Rar);
        }
        if header.len() >= 4 && &header[0..4] == b"\x28\xB5\x2F\xFD" {
            return Some(Self::Zst);
        }
        if header.len() >= 2 && header[0] == 0x1F && header[1] == 0x8B {
            return Some(Self::Gz);
        }
        if header.len() >= 6 && &header[0..6] == b"\xFD7zXZ\x00" {
            return Some(Self::Xz);
        }
        if header.len() >= 3 && &header[0..3] == b"BZh" {
            return Some(Self::Bz2);
        }
        if header.len() >= 4 && &header[0..4] == b"\x04\x22\x4D\x18" {
            return Some(Self::Lz4);
        }
        if header.len() >= 4 && &header[0..4] == b"MSCF" {
            return Some(Self::Cab);
        }
        if header.len() >= 8 && &header[0..8] == b"MSWIM\0\0\0" {
            return Some(Self::Wim);
        }
        if header.len() >= 8 && &header[0..8] == b"!<arch>\n" {
            return Some(Self::Ar);
        }
        if header.len() >= 4 && &header[0..4] == b"\xED\xAB\xEE\xDB" {
            return Some(Self::Rpm);
        }
        if header.len() >= 6
            && (&header[0..6] == b"070701"
                || &header[0..6] == b"070702"
                || &header[0..6] == b"070707")
        {
            return Some(Self::Cpio);
        }
        if header.len() >= 8 && &header[0..8] == b"vhdxfile" {
            return Some(Self::Vhdx);
        }
        if header.len() >= 265 && &header[257..262] == b"ustar" {
            return Some(Self::Tar);
        }
        if header.len() >= 7 && &header[2..5] == b"-lh" {
            return Some(Self::Lzh);
        }
        None
    }

    pub fn is_writable(&self) -> bool {
        matches!(
            self,
            Self::Zip
                | Self::SevenZ
                | Self::Tar
                | Self::TarGz
                | Self::TarZst
                | Self::TarXz
                | Self::TarBz2
                | Self::TarBr
                | Self::TarLz4
                | Self::Gz
                | Self::Zst
                | Self::Xz
                | Self::Bz2
                | Self::Lz4
                | Self::Br
        )
    }

    /// Default canonical file extension (without leading dot) for writable formats.
    pub fn default_extension(&self) -> &'static str {
        match self {
            Self::Zip => "zip",
            Self::SevenZ => "7z",
            Self::Tar => "tar",
            Self::TarGz => "tar.gz",
            Self::TarZst => "tar.zst",
            Self::TarXz => "tar.xz",
            Self::TarBz2 => "tar.bz2",
            Self::TarBr => "tar.br",
            Self::TarLz4 => "tar.lz4",
            Self::Gz => "gz",
            Self::Zst => "zst",
            Self::Xz => "xz",
            Self::Bz2 => "bz2",
            Self::Br => "br",
            Self::Lz4 => "lz4",
            Self::Rar => "rar",
            Self::Iso => "iso",
            Self::Cab => "cab",
            Self::Wim => "wim",
            Self::Dmg => "dmg",
            Self::Ar => "ar",
            Self::Deb => "deb",
            Self::Rpm => "rpm",
            Self::Cpio => "cpio",
            Self::Lzh => "lzh",
            Self::Vhd => "vhd",
            Self::Vhdx => "vhdx",
            Self::Msi => "msi",
            Self::Sfx | Self::Nsis | Self::Inno => "exe",
        }
    }

    pub fn is_streaming_compound(&self) -> bool {
        matches!(
            self,
            Self::TarGz | Self::TarZst | Self::TarXz | Self::TarBz2 | Self::TarBr | Self::TarLz4
        )
    }

    pub fn supports_encryption(&self) -> bool {
        matches!(self, Self::Zip | Self::SevenZ)
    }

    /// Read-only *container* formats that the user might naturally expect to edit
    /// (i.e. they hold files the user could plausibly want to add/remove), but which
    /// cannot be modified in-place due to licensing or format constraints.
    ///
    /// This is used by the GUI to show a friendly "read-only" banner and offer
    /// one-click repacking to a writable `.7z` / `.zip` instead of a silent error.
    ///
    /// Disk images (ISO, VHD, DMG, WIM, MSI, SFX, NSIS, Inno) are intentionally
    /// excluded — they are not "archives" in the user's mental model, so the banner
    /// would be out of place.
    pub fn is_readonly_container(&self) -> bool {
        matches!(
            self,
            Self::Rar | Self::Cab | Self::Ar | Self::Deb | Self::Rpm | Self::Cpio | Self::Lzh
        )
    }

    pub fn display_name(&self) -> &'static str {
        match self {
            Self::Zip => "ZIP",
            Self::SevenZ => "7-Zip (.7z)",
            Self::Tar => "TAR",
            Self::TarGz => "TAR+GZip (.tar.gz)",
            Self::TarZst => "TAR+Zstd (.tar.zst)",
            Self::TarXz => "TAR+XZ (.tar.xz)",
            Self::TarBz2 => "TAR+BZip2 (.tar.bz2)",
            Self::TarBr => "TAR+Brotli (.tar.br)",
            Self::TarLz4 => "TAR+LZ4 (.tar.lz4)",
            Self::Gz => "GZip (.gz)",
            Self::Zst => "Zstd (.zst)",
            Self::Xz => "XZ (.xz)",
            Self::Bz2 => "BZip2 (.bz2)",
            Self::Br => "Brotli (.br)",
            Self::Rar => "RAR (Read-Only)",
            Self::Iso => "ISO 9660 / UDF Image (Read-Only)",
            Self::Cab => "Microsoft CAB (Read-Only)",
            Self::Wim => "Windows WIM/ESD Image (Read-Only)",
            Self::Dmg => "Apple DMG Image (Read-Only)",
            Self::Ar => "Unix AR (Read-Only)",
            Self::Deb => "Debian Package (.deb) (Read-Only)",
            Self::Rpm => "RPM Package (.rpm) (Read-Only)",
            Self::Cpio => "CPIO Archive (Read-Only)",
            Self::Lzh => "LZH / LHA (Read-Only)",
            Self::Lz4 => "LZ4 Frame (.lz4)",
            Self::Vhd => "VHD Disk Image (Read-Only)",
            Self::Vhdx => "VHDX Disk Image (Read-Only)",
            Self::Msi => "Windows MSI / OLE Compound (Read-Only)",
            Self::Sfx => "SFX Self-Extracting Executable (Read-Only)",
            Self::Nsis => "NSIS Installer (.exe) (Read-Only)",
            Self::Inno => "Inno Setup Installer (.exe) (Read-Only)",
        }
    }

    pub fn all_formats() -> &'static [ArchiveFormat] {
        &[
            Self::Zip,
            Self::SevenZ,
            Self::Tar,
            Self::TarGz,
            Self::TarZst,
            Self::TarXz,
            Self::TarBz2,
            Self::TarBr,
            Self::TarLz4,
            Self::Gz,
            Self::Zst,
            Self::Xz,
            Self::Bz2,
            Self::Br,
            Self::Rar,
            Self::Iso,
            Self::Cab,
            Self::Wim,
            Self::Dmg,
            Self::Ar,
            Self::Deb,
            Self::Rpm,
            Self::Cpio,
            Self::Lzh,
            Self::Lz4,
            Self::Vhd,
            Self::Vhdx,
            Self::Msi,
            Self::Sfx,
            Self::Nsis,
            Self::Inno,
        ]
    }

    /// Filename extensions accepted by native "open archive" pickers.
    /// Covers every pattern recognized by `from_path_extension`, plus `.exe` installer payloads
    /// and `.001` as the entry point of split volumes.
    pub fn open_dialog_extensions() -> &'static [&'static str] {
        &[
            "zip", "7z", "tar", "tar.gz", "tgz", "tar.zst", "tzst", "tar.zstd", "tar.xz", "txz",
            "tar.bz2", "tbz2", "tbz", "tar.br", "tbr", "tar.lz4", "tlz4", "gz", "gzip", "zst",
            "zstd", "xz", "bz2", "bzip2", "br", "brotli", "lz4", "rar", "cbr", "iso", "cab", "wim",
            "esd", "swm", "dmg", "ar", "a", "lib", "deb", "rpm", "cpio", "lzh", "lha", "vhd",
            "vhdx", "msi", "msp", "mst", "cfb", "exe", "001", "jar", "war", "apk", "epub", "docx",
            "xlsx", "pptx", "cbz", "vsix", "whl", "nupkg", "xpi", "odt", "ods", "odp", "crx",
            "xap", "kmz", "ipa",
        ]
    }

    /// Writable archive containers offered by native "save archive" pickers.
    pub fn save_dialog_formats() -> &'static [(&'static str, &'static [&'static str])] {
        &[
            ("ZIP", &["zip"]),
            ("7-Zip", &["7z"]),
            ("TAR.ZST", &["tar.zst"]),
            ("TAR.GZ", &["tar.gz"]),
            ("TAR.XZ", &["tar.xz"]),
            ("TAR.BZ2", &["tar.bz2"]),
            ("TAR.BR", &["tar.br"]),
            ("TAR.LZ4", &["tar.lz4"]),
            ("TAR", &["tar"]),
        ]
    }
}

fn strip_volume_suffix(name: &str) -> &str {
    // e.g. archive.zip.001 -> archive.zip
    if let Some(dot) = name.rfind('.') {
        let suffix = &name[dot + 1..];
        if suffix.len() == 3 && suffix.chars().all(|c| c.is_ascii_digit()) {
            return &name[..dot];
        }
        // e.g. archive.r00 -> archive.rar (caller handles `.rNN` via from_path_extension? handle below)
    }
    name
}

/// Metadata for a single entry inside an archive.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ArchiveEntry {
    pub index: usize,
    pub path: String,
    #[serde(skip)]
    pub raw_name: Vec<u8>,
    pub is_dir: bool,
    pub is_symlink: bool,
    pub symlink_target: Option<String>,
    pub size: u64,
    pub compressed_size: u64,
    pub modified: Option<String>,
    pub crc32: Option<u32>,
    pub encrypted: bool,
    pub method: String,
    pub comment: Option<String>,
}

/// Summary metadata for an opened archive.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ArchiveInfo {
    pub path: PathBuf,
    pub format: ArchiveFormat,
    pub archive_size: u64,
    pub entry_count: usize,
    pub total_uncompressed: u64,
    pub total_compressed: u64,
    pub has_encrypted_entries: bool,
    pub comment: Option<String>,
    pub detected_encoding: String,
    pub is_split: bool,
    pub volume_count: usize,
    pub has_recovery_record: bool,
}

/// Compression presets (PRD Section 4.2.3).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "kebab-case")]
pub enum CompressionPreset {
    /// Zstd Lv 1-3 (maximum speed)
    Fast,
    /// Zstd Lv 9-12 / Deflate Lv 6 (default)
    #[default]
    Balanced,
    /// 7z LZMA2 Ultra + Solid type clustering (maximum compression ratio)
    Ultra,
    /// Fully customizable parameters
    Custom,
}

/// Compression codec choice.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "kebab-case")]
pub enum CodecChoice {
    #[default]
    Auto,
    Store,
    Deflate,
    Zstd,
    Lzma2,
    Lzma,
    BZip2,
    Ppmd,
}

/// Fault tolerance policy during extraction or repair (PRD Section 4.3.1).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "kebab-case")]
pub enum FaultPolicy {
    /// Fail immediately on any corrupt entry or header.
    #[default]
    Strict,
    /// Skip corrupt entries and continue extracting healthy entries.
    SkipCorrupt,
    /// Attempt raw header scavenging and partial block salvage on damaged archives.
    BestEffortRecover,
}

/// Options controlling archive creation.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CompressOptions {
    pub format: Option<ArchiveFormat>,
    pub preset: CompressionPreset,
    pub codec: CodecChoice,
    /// Compression level (codec-dependent; `None` uses preset default).
    pub level: Option<i32>,
    /// Dictionary size in MB for LZMA2 / Custom mode.
    pub dict_size_mb: Option<u32>,
    /// Block size in MB for chunked compression.
    pub block_size_mb: Option<u32>,
    /// Enable Smart Store (auto-store incompressible media/archives).
    pub smart_store: bool,
    /// Enable type-clustered solid sorting (especially effective for `.7z`).
    pub solid_type_cluster: bool,
    /// Optional AES-256 encryption password.
    pub password: Option<String>,
    /// Encrypt archive header/filenames (`.7z`).
    pub encrypt_headers: bool,
    /// Optional archive comment (`.zip`).
    pub comment: Option<String>,
    /// Optional split volume size in bytes (e.g. 100MB, 500MB, 4GB).
    pub split_volume_size: Option<u64>,
    /// Optional PAR2 recovery set redundancy percentage (1..=100).
    pub recovery_percent: Option<u8>,
    /// Worker thread count (`None` = auto based on core_mode).
    pub threads: Option<usize>,
    /// P/E hybrid core scheduling mode.
    pub core_mode: CoreMode,
    /// Privacy / Clean Mode: strip NTFS ACL/owner metadata, zero/normalize timestamps,
    /// and filter OS junk files (`.DS_Store`, `Thumbs.db`, `desktop.ini`, etc.).
    #[serde(default)]
    pub privacy_mode: bool,
    /// Delete source files/directories after successful archiving.
    #[serde(default)]
    pub delete_sources_after_compress: bool,
    /// Optional exclude patterns (e.g. `target/`, `node_modules/`, `.git/`, `*.tmp`).
    /// Excluded directories are pruned before traversal so large build caches are never scanned.
    #[serde(default)]
    pub exclude_patterns: Vec<String>,
    /// Automatically load `.gitignore` rules from input directories when collecting files.
    #[serde(default)]
    pub respect_gitignore: bool,
    /// ZIP large-file parallel compression: pigz-style multithreaded Deflate (>= 16 MiB,
    /// stitched into one standard Deflate stream) and chunk-parallel Zstd (>= 16 MiB,
    /// independent per-chunk frames merged into one entry). Disabling also falls back to
    /// single-frame Zstd for strict third-party ZIP+Zstd readers that only decode one frame.
    #[serde(default = "default_true")]
    pub zip_mt_zstd: bool,
}

fn default_true() -> bool {
    true
}

impl Default for CompressOptions {
    fn default() -> Self {
        Self {
            format: None,
            preset: CompressionPreset::Balanced,
            codec: CodecChoice::Auto,
            level: None,
            dict_size_mb: None,
            block_size_mb: None,
            smart_store: true,
            solid_type_cluster: true,
            password: None,
            encrypt_headers: false,
            comment: None,
            split_volume_size: None,
            recovery_percent: None,
            threads: None,
            core_mode: CoreMode::All,
            privacy_mode: false,
            delete_sources_after_compress: false,
            exclude_patterns: Vec::new(),
            respect_gitignore: false,
            zip_mt_zstd: true,
        }
    }
}

/// Options controlling archive extraction.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ExtractOptions {
    /// Smart Extract: single root -> extract directly; multiple loose entries -> create subfolder.
    pub smart_extract: bool,
    /// Overwrite existing files. When `false`, acts as `OverwritePolicy::Skip`.
    pub overwrite: bool,
    /// What to do when a target file already exists (`Overwrite` / `Skip` / `AutoRename`).
    /// Ignored when `overwrite` is `false`.
    #[serde(default)]
    pub overwrite_policy: OverwritePolicy,
    /// Optional explicit password.
    pub password: Option<String>,
    /// Automatically try passwords from local Windows DPAPI Password Vault.
    pub use_password_vault: bool,
    /// Filename encoding override (`Auto` uses `chardetng`).
    pub encoding: EncodingChoice,
    /// Fault tolerance policy for damaged archives.
    pub fault_policy: FaultPolicy,
    /// Security policy (Zip Slip, Zip Bomb, symlink escape).
    pub security: SecurityPolicy,
    /// Optional subset of entry paths to extract (empty = extract all).
    pub selected_entries: Vec<String>,
    /// Worker thread count (`None` = auto).
    pub threads: Option<usize>,
    /// P/E hybrid core scheduling mode.
    pub core_mode: CoreMode,
}

/// Strategy when an extracted file would overwrite an existing file on disk.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum OverwritePolicy {
    #[default]
    Overwrite,
    Skip,
    AutoRename,
}

impl OverwritePolicy {
    /// Resolve the actual output path for `desired`, or `None` when the entry should be skipped.
    pub fn resolve(&self, desired: &Path) -> Option<PathBuf> {
        match self {
            OverwritePolicy::Overwrite => Some(desired.to_path_buf()),
            OverwritePolicy::Skip => {
                if desired.exists() {
                    None
                } else {
                    Some(desired.to_path_buf())
                }
            }
            OverwritePolicy::AutoRename => {
                Some(auto_rename_path_avoiding(desired, &HashSet::new()))
            }
        }
    }
}

/// Return `desired` if free, otherwise `name (1).ext`, `name (2).ext`, ...
/// Paths in `reserved` are treated as already taken (used by parallel extractors).
pub fn auto_rename_path_avoiding(desired: &Path, reserved: &HashSet<PathBuf>) -> PathBuf {
    if !desired.exists() && !reserved.contains(desired) {
        return desired.to_path_buf();
    }
    let parent = desired.parent().unwrap_or_else(|| Path::new(""));
    let stem = desired
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("file");
    let ext = desired.extension().and_then(|s| s.to_str());
    for i in 1u64..1_000_000 {
        let name = match ext {
            Some(e) => format!("{stem} ({i}).{e}"),
            None => format!("{stem} ({i})"),
        };
        let cand = if parent.as_os_str().is_empty() {
            PathBuf::from(&name)
        } else {
            parent.join(&name)
        };
        if !cand.exists() && !reserved.contains(&cand) {
            return cand;
        }
    }
    desired.to_path_buf()
}

impl OverwritePolicy {
    /// Effective policy accounting for the legacy `overwrite: bool` flag.
    pub fn from_options(opts: &ExtractOptions) -> Self {
        if !opts.overwrite {
            OverwritePolicy::Skip
        } else {
            opts.overwrite_policy
        }
    }
}

impl Default for ExtractOptions {
    fn default() -> Self {
        Self {
            smart_extract: false,
            overwrite: true,
            overwrite_policy: OverwritePolicy::Overwrite,
            password: None,
            use_password_vault: true,
            encoding: EncodingChoice::Auto,
            fault_policy: FaultPolicy::Strict,
            security: SecurityPolicy::default(),
            selected_entries: Vec::new(),
            threads: None,
            core_mode: CoreMode::All,
        }
    }
}

/// Structured progress event emitted during operations (consumed by GUI & CLI `--json`).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ProgressEvent {
    pub stage: String,
    pub current_item: String,
    pub processed_entries: usize,
    pub total_entries: usize,
    pub processed_bytes: u64,
    pub total_bytes: u64,
    pub speed_bytes_per_sec: f64,
    pub percent: f32,
    /// 1-based index of the split volume currently being read (1 when not multi-volume).
    #[serde(default)]
    pub current_volume: usize,
    /// Total number of discovered split volumes (0/1 when not multi-volume).
    #[serde(default)]
    pub total_volumes: usize,
}

pub type ProgressCallback = Arc<dyn Fn(ProgressEvent) + Send + Sync>;

/// Thread-safe cooperative cancellation token.
#[derive(Debug, Clone, Default)]
pub struct CancelToken {
    flag: Arc<AtomicBool>,
}

impl CancelToken {
    pub fn new() -> Self {
        Self {
            flag: Arc::new(AtomicBool::new(false)),
        }
    }

    pub fn cancel(&self) {
        self.flag.store(true, Ordering::SeqCst);
    }

    pub fn is_cancelled(&self) -> bool {
        self.flag.load(Ordering::Relaxed)
    }

    /// Shared flag handle for engines that poll cancellation through an `AtomicBool`.
    pub fn flag(&self) -> Arc<AtomicBool> {
        Arc::clone(&self.flag)
    }

    pub fn check(&self) -> crate::HyperResult<()> {
        if self.is_cancelled() {
            Err(crate::HyperError::Cancelled)
        } else {
            Ok(())
        }
    }
}

/// Report returned after extraction.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ExtractReport {
    pub output_dir: PathBuf,
    pub extracted_files: usize,
    pub extracted_dirs: usize,
    pub total_bytes: u64,
    pub skipped_corrupt: Vec<CorruptEntryReport>,
    pub warnings: Vec<String>,
    pub elapsed_ms: u64,
    pub smart_subfolder_created: bool,
    /// Number of existing files left untouched because of the conflict policy.
    #[serde(default)]
    pub skipped_existing: usize,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CorruptEntryReport {
    pub entry_path: String,
    pub reason: String,
    pub offset: Option<u64>,
}

/// Report returned after archive integrity test (`hzip t`).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TestReport {
    pub archive_path: PathBuf,
    pub format: ArchiveFormat,
    pub ok: bool,
    pub checked_entries: usize,
    /// Entries intentionally not verified because they exceed the caller's
    /// size limit (fast / small-file-only checks).
    #[serde(default)]
    pub skipped_entries: usize,
    pub corrupted_entries: Vec<CorruptEntryReport>,
    pub security_alerts: Vec<String>,
    pub elapsed_ms: u64,
}

/// Report returned after archive repair/salvage (`hzip repair`).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RepairReport {
    pub source_archive: PathBuf,
    pub output_path: PathBuf,
    pub recovered_entries: usize,
    pub corrupted_entries: Vec<CorruptEntryReport>,
    pub total_recovered_bytes: u64,
    pub used_recovery_record: bool,
    pub elapsed_ms: u64,
}
