//! Error types for HyperZip V2.0 core engine.

use thiserror::Error;

#[derive(Debug, Error)]
pub enum HyperError {
    #[error("I/O error: {0}")]
    Io(#[from] std::io::Error),

    #[error("Unsupported archive format: {0}")]
    UnsupportedFormat(String),

    #[error("Format is read-only and does not support writing/modification: {0}")]
    ReadOnlyFormat(String),

    #[error("Security Shield blocked Zip Slip path traversal: '{0}'")]
    ZipSlipBlocked(String),

    #[error("Security Shield blocked Zip Bomb: {0}")]
    ZipBombBlocked(String),

    #[error("Security Shield blocked symlink escape: '{link}' -> '{target}'")]
    SymlinkEscapeBlocked { link: String, target: String },

    #[error("Password required to open encrypted archive")]
    PasswordRequired,

    #[error("Incorrect password for encrypted archive")]
    WrongPassword,

    #[error("Archive is corrupted: {0}")]
    CorruptedArchive(String),

    #[error("Recovery failed: {0}")]
    RecoveryFailed(String),

    #[error("Operation cancelled by user")]
    Cancelled,

    #[error("Codec error: {0}")]
    Codec(String),

    #[error("Windows integration error: {0}")]
    Win(#[from] hyperzip_win::WinError),

    #[error("Invalid argument: {0}")]
    InvalidArgument(String),

    #[error("Serialization error: {0}")]
    Serde(#[from] serde_json::Error),
}

impl From<walkdir::Error> for HyperError {
    fn from(e: walkdir::Error) -> Self {
        HyperError::Io(std::io::Error::new(std::io::ErrorKind::Other, e.to_string()))
    }
}

pub type HyperResult<T> = Result<T, HyperError>;
