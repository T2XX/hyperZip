//! Windows 10/11 native OS integration layer for HyperZip.
//!
//! Provides:
//! - CPU SIMD feature detection & P/E hybrid core affinity scheduling (`cpu`)
//! - Windows DPAPI local secret encryption (`dpapi`)
//! - NTFS `SetEndOfFile` file preallocation (`fs_io`)
//! - `ITaskbarList3` taskbar progress integration (`taskbar`)
//! - Windows dark/light theme & DPI queries (`theme`)
//! - Virtual file stream drag-and-drop via `IDataObject` + `DoDragDrop` (`drag_drop`)
//! - Windows 11/10 Explorer context menu & file association registration (`shell_reg`)
//! - Mark of the Web (`:Zone.Identifier`) ADS inheritance (`motw`)
//! - AMSI in-memory buffer & Windows Defender (`MpCmdRun.exe`) scanning (`av_scan`)
//! - Windows Hello / Credential UI verification gate (`hello`)

pub mod av_scan;
pub mod clipboard;
pub mod cpu;
pub mod dpapi;
pub mod drag_drop;
pub mod fs_io;
#[cfg(windows)]
pub mod gf16_gpu;
pub mod hello;
pub mod lzms;
pub mod motw;
pub mod power;
pub mod shell_batch;
pub mod shell_reg;
pub mod taskbar;
pub mod theme;
pub mod toast;

use thiserror::Error;

#[derive(Debug, Error)]
pub enum WinError {
    #[error("Windows API error: {0}")]
    Api(String),
    #[error("I/O error: {0}")]
    Io(#[from] std::io::Error),
    #[error("Unsupported on this platform")]
    Unsupported,
}

pub type WinResult<T> = Result<T, WinError>;

#[cfg(windows)]
impl From<windows_core::Error> for WinError {
    fn from(e: windows_core::Error) -> Self {
        WinError::Api(e.to_string())
    }
}
