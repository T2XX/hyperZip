//! Windows power control: shutdown, restart, hibernate.
//!
//! Used by the "auto-shutdown when all queue tasks finish" feature. The helpers
//! defer execution by `delay_secs` so the user can cancel from a toast or from
//! the queue panel before the machine powers off.

use crate::{WinError, WinResult};
use std::process::Command;

/// Scheduled shutdown action.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PowerAction {
    /// Shut down the machine after `delay_secs`.
    Shutdown,
    /// Restart the machine after `delay_secs`.
    Restart,
    /// Hibernate (suspend-to-disk) after `delay_secs`.
    Hibernate,
}

impl PowerAction {
    pub fn label(&self) -> &'static str {
        match self {
            PowerAction::Shutdown => "关机",
            PowerAction::Restart => "重启",
            PowerAction::Hibernate => "休眠",
        }
    }
}

/// Issue a delayed power action using Windows `shutdown.exe`.
///
/// `delay_secs` should be at least 5 seconds so the user has a window to cancel
/// with [`cancel_pending_power_action`].
pub fn schedule_power_action(action: PowerAction, delay_secs: u32) -> WinResult<()> {
    #[cfg(windows)]
    {
        let flag = match action {
            PowerAction::Shutdown => "/s",
            PowerAction::Restart => "/r",
            PowerAction::Hibernate => {
                // `shutdown.exe /h` works for hibernate; `/t` is ignored.
                let status = Command::new("shutdown.exe")
                    .args(["/h", "/f"])
                    .status()?;
                if !status.success() {
                    return Err(WinError::Api(format!(
                        "shutdown /h exited with {}",
                        status.code().unwrap_or(-1)
                    )));
                }
                return Ok(());
            }
        };
        let status = Command::new("shutdown.exe")
            .args([flag, "/t", &delay_secs.to_string(), "/f"])
            .status()?;
        if !status.success() {
            return Err(WinError::Api(format!(
                "shutdown {flag} /t {delay_secs} exited with {}",
                status.code().unwrap_or(-1)
            )));
        }
        Ok(())
    }
    #[cfg(not(windows))]
    {
        let _ = (action, delay_secs);
        Err(WinError::Unsupported)
    }
}

/// Cancel a previously scheduled delayed power action.
pub fn cancel_pending_power_action() -> WinResult<()> {
    #[cfg(windows)]
    {
        let status = Command::new("shutdown.exe").args(["/a"]).status()?;
        if !status.success() {
            return Err(WinError::Api(format!(
                "shutdown /a exited with {}",
                status.code().unwrap_or(-1)
            )));
        }
        Ok(())
    }
    #[cfg(not(windows))]
    {
        Err(WinError::Unsupported)
    }
}

/// Returns true if the OS can actually schedule power actions (Windows).
pub fn is_supported() -> bool {
    #[cfg(windows)]
    {
        true
    }
    #[cfg(not(windows))]
    {
        false
    }
}
