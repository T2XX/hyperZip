//! HyperZip Core Engine.
//!
//! Exports the unified `HyperEngine` API, format backends, Security Shield,
//! Smart Engine, PAR2 Recovery Sets, DPAPI Password Vault,
//! Hybrid-Core Lock-Free Pipeline, Encoding Detector, Split Volumes, and Hashing.

pub mod batch;
pub mod config;
pub mod content_search;
pub mod diff;
pub mod encoding;
pub mod engine;
pub mod error;
pub mod formats;
pub mod hash;
pub mod health;
pub mod par2;
pub mod password;
pub mod progress;
pub mod scheduler;
pub mod security;
pub mod sm2_sign;
pub mod smart;
pub mod split;
pub mod theme;
pub mod types;
pub mod vault;

pub use batch::{BatchConvertReport, BatchExtractReport, BatchFailure, ConvertPasswordMode};
pub use config::{CompressTemplate, HyperConfig, ThemeMode};
pub use diff::{
    build_incremental_patch, diff_archives, ArchiveDiffReport, DiffEntry, DiffKind, DiffOptions,
};
pub use encoding::EncodingChoice;
pub use engine::{CompressReport, HyperEngine};
pub use error::{HyperError, HyperResult};
pub use hash::{FileHashes, HashAlgorithm};
pub use health::{corrupt_entries_to_health, HealthBadEntry, HealthReport};
pub use password::{
    evaluate_password_strength, generate_strong_password, PasswordGenOptions, PasswordStrength,
    PasswordStrengthReport,
};
pub use progress::ProgressReader;
pub use security::{
    contains_bidi_override, format_safe_display_name, inspect_entry_risk, is_os_junk_file,
    is_risk_visible, FileRiskKind, FileRiskReport, RiskLevel, SecurityPolicy,
};
pub use sm2_sign::{
    der_to_signature_hex, generate_sm2_keypair, sign_file_sm2, sign_file_sm2_der,
    signature_hex_to_der, sm2_sign_bytes, sm2_verify_bytes, verify_file_sm2, verify_file_sm2_der,
    Sm2KeyPair, Sm2SignatureFile, Sm2VerifyReport, DEFAULT_DIST_ID,
};
pub use types::{
    ArchiveEntry, ArchiveFormat, ArchiveInfo, CancelToken, CodecChoice, CompressOptions,
    CompressionPreset, CorruptEntryReport, ExtractOptions, ExtractReport, FaultPolicy,
    OverwritePolicy, ProgressCallback, ProgressEvent, RepairReport, TestReport,
};
pub use vault::{PasswordVault, Sm2KeySummary, VaultEntrySummary};
