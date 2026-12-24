//! Windows Hello biometric / PIN verification gate for the Password Vault.
//!
//! Uses `CredUIPromptForWindowsCredentialsW` via `credui.dll` (loaded at runtime)
//! to invoke the native Windows Security / Windows Hello prompt (fingerprint, face, or PIN)
//! before unlocking vault secrets.

use crate::WinResult;

/// Result of a Windows Hello verification prompt.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum HelloStatus {
    /// User passed biometric / PIN verification.
    Verified,
    /// User cancelled the prompt.
    Cancelled,
    /// Windows Hello / credential prompt is unavailable on this platform or session.
    Unavailable(String),
    /// Authentication failed.
    Failed(String),
}

impl HelloStatus {
    pub fn is_verified(&self) -> bool {
        matches!(self, HelloStatus::Verified)
    }
}

/// Check if Windows Hello / native Windows Security credential verification is available.
pub fn is_windows_hello_available() -> bool {
    #[cfg(windows)]
    {
        use windows::core::PCWSTR;
        use windows::Win32::Foundation::FreeLibrary;
        use windows::Win32::System::LibraryLoader::{GetProcAddress, LoadLibraryW};
        unsafe {
            let dll: Vec<u16> = "credui.dll\0".encode_utf16().collect();
            if let Ok(m) = LoadLibraryW(PCWSTR(dll.as_ptr())) {
                let has =
                    GetProcAddress(m, windows::core::s!("CredUIPromptForWindowsCredentialsW"))
                        .is_some();
                let _ = FreeLibrary(m);
                return has;
            }
        }
        false
    }
    #[cfg(not(windows))]
    {
        false
    }
}

/// Prompt the user with the native Windows Security / Windows Hello dialog
/// (Fingerprint, Face recognition, or PIN) before unlocking the Password Vault.
pub fn verify_windows_hello(reason: &str) -> WinResult<HelloStatus> {
    #[cfg(windows)]
    {
        use core::ffi::c_void;
        use windows::core::PCWSTR;
        use windows::Win32::Foundation::FreeLibrary;
        use windows::Win32::System::LibraryLoader::{GetProcAddress, LoadLibraryW};

        #[repr(C)]
        struct CredUiInfoW {
            cb_size: u32,
            hwnd_parent: isize,
            psz_message_text: *const u16,
            psz_caption_text: *const u16,
            hbm_banner: isize,
        }

        type CredUIPromptFn = unsafe extern "system" fn(
            p_ui_info: *const CredUiInfoW,
            dw_auth_error: u32,
            pul_auth_package: *mut u32,
            pv_in_auth_buffer: *const c_void,
            ul_in_auth_buffer_size: u32,
            ppv_out_auth_buffer: *mut *mut c_void,
            pul_out_auth_buffer_size: *mut u32,
            pf_save: *mut i32,
            dw_flags: u32,
        ) -> u32;

        type CoTaskMemFreeFn = unsafe extern "system" fn(pv: *mut c_void);

        // CREDUIWIN_GENERIC (0x1) | CREDUIWIN_CHECKBOX (0x2) | CREDUIWIN_AUTHPACKAGE_ONLY (0x10)
        // Using 0 invokes Windows Hello / current-user OS credential verification UI.
        const ERROR_SUCCESS: u32 = 0;
        const ERROR_CANCELLED: u32 = 1223;
        const CREDUIWIN_ENUMERATE_CURRENT_USER: u32 = 0x200;

        unsafe {
            let dll: Vec<u16> = "credui.dll\0".encode_utf16().collect();
            let ole: Vec<u16> = "ole32.dll\0".encode_utf16().collect();

            let credui_mod = match LoadLibraryW(PCWSTR(dll.as_ptr())) {
                Ok(m) => m,
                Err(_) => {
                    return Ok(HelloStatus::Unavailable(
                        "credui.dll not available".to_string(),
                    ));
                }
            };
            let ole_mod = LoadLibraryW(PCWSTR(ole.as_ptr())).ok();

            let Some(prompt_ptr) = GetProcAddress(
                credui_mod,
                windows::core::s!("CredUIPromptForWindowsCredentialsW"),
            ) else {
                let _ = FreeLibrary(credui_mod);
                if let Some(om) = ole_mod {
                    let _ = FreeLibrary(om);
                }
                return Ok(HelloStatus::Unavailable(
                    "CredUIPromptForWindowsCredentialsW not found".to_string(),
                ));
            };

            let prompt_fn: CredUIPromptFn = std::mem::transmute(prompt_ptr);

            let caption: Vec<u16> = "HyperZip Windows Hello\0".encode_utf16().collect();
            let message: Vec<u16> = reason
                .encode_utf16()
                .chain(std::iter::once(0))
                .collect();

            let ui_info = CredUiInfoW {
                cb_size: std::mem::size_of::<CredUiInfoW>() as u32,
                hwnd_parent: 0,
                psz_message_text: message.as_ptr(),
                psz_caption_text: caption.as_ptr(),
                hbm_banner: 0,
            };

            let mut auth_pkg: u32 = 0;
            let mut out_buf: *mut c_void = std::ptr::null_mut();
            let mut out_buf_size: u32 = 0;
            let mut save: i32 = 0;

            let status = prompt_fn(
                &ui_info,
                0,
                &mut auth_pkg,
                std::ptr::null(),
                0,
                &mut out_buf,
                &mut out_buf_size,
                &mut save,
                CREDUIWIN_ENUMERATE_CURRENT_USER,
            );

            // Securely wipe and free any returned credential buffer
            if !out_buf.is_null() {
                if out_buf_size > 0 {
                    std::ptr::write_bytes(out_buf as *mut u8, 0, out_buf_size as usize);
                }
                if let Some(om) = ole_mod {
                    if let Some(free_ptr) =
                        GetProcAddress(om, windows::core::s!("CoTaskMemFree"))
                    {
                        let free_fn: CoTaskMemFreeFn = std::mem::transmute(free_ptr);
                        free_fn(out_buf);
                    }
                }
            }

            let _ = FreeLibrary(credui_mod);
            if let Some(om) = ole_mod {
                let _ = FreeLibrary(om);
            }

            match status {
                ERROR_SUCCESS => Ok(HelloStatus::Verified),
                ERROR_CANCELLED => Ok(HelloStatus::Cancelled),
                code => Ok(HelloStatus::Failed(format!(
                    "Windows Hello verification returned error code {code}"
                ))),
            }
        }
    }
    #[cfg(not(windows))]
    {
        let _ = reason;
        Ok(HelloStatus::Unavailable(
            "Windows Hello is Windows-only".to_string(),
        ))
    }
}
