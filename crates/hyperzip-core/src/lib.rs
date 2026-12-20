//! HyperZip V2.0 Core Engine.
//!
//! Exports the unified `HyperEngine` API, format backends, Security Shield,
//! Smart Engine, Reed-Solomon Recovery Records, DPAPI Password Vault,
//! Hybrid-Core Lock-Free Pipeline, Encoding Detector, Split Volumes, and Hashing.

pub mod config;
pub mod encoding;
pub mod engine;
pub mod error;
pub mod formats;
pub mod hash;
pub mod recovery;
pub mod scheduler;
pub mod security;
pub mod smart;
pub mod split;
pub mod types;
pub mod vault;

pub use config::{HyperConfig, ThemeMode};
pub use encoding::EncodingChoice;
pub use engine::{CompressReport, HyperEngine};
pub use error::{HyperError, HyperResult};
pub use hash::{FileHashes, HashAlgorithm};
pub use security::SecurityPolicy;
pub use types::{
    ArchiveEntry, ArchiveFormat, ArchiveInfo, CancelToken, CodecChoice, CompressOptions,
    CompressionPreset, CorruptEntryReport, ExtractOptions, ExtractReport, FaultPolicy,
    ProgressCallback, ProgressEvent, RepairReport, TestReport,
};
pub use vault::PasswordVault;
