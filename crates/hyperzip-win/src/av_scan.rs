//! Windows Antimalware Integration:
//! - AMSI (Antimalware Scan Interface) in-memory buffer scanning via runtime `amsi.dll` loading
//! - Windows Defender (`MpCmdRun.exe`) custom file scan

use std::path::{Path, PathBuf};

/// Outcome of an antivirus / AMSI scan.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ScanVerdict {
    /// Scanned and no threat detected.
    Clean,
    /// Threat / malicious content detected.
    Malicious { detail: String },
    /// Scanner is unavailable on this system (e.g. non-Windows or disabled).
    Unavailable { reason: String },
    /// Scanner ran but returned an unexpected error.
    Error { message: String },
}

impl ScanVerdict {
    pub fn is_malicious(&self) -> bool {
        matches!(self, ScanVerdict::Malicious { .. })
    }
}

/// Scan an in-memory buffer using Windows AMSI (`amsi.dll`).
///
/// The AMSI module, API table and context are initialized once per process and reused
/// across scans (a fresh session per buffer), avoiding repeated DLL load/init overhead
/// when scanning thousands of extracted files.
pub fn scan_buffer_amsi(content_name: &str, data: &[u8]) -> ScanVerdict {
    #[cfg(windows)]
    {
        amsi_cache::scan(content_name, data)
    }
    #[cfg(not(windows))]
    {
        let _ = (content_name, data);
        ScanVerdict::Unavailable {
            reason: "AMSI is Windows-only".to_string(),
        }
    }
}

#[cfg(windows)]
mod amsi_cache {
    use super::ScanVerdict;
    use core::ffi::c_void;
    use std::sync::OnceLock;
    use windows::core::PCWSTR;
    use windows::Win32::System::LibraryLoader::{
        GetProcAddress, LoadLibraryExW, LOAD_LIBRARY_SEARCH_SYSTEM32,
    };

    // AMSI_RESULT values per Microsoft docs:
    // 0 = CLEAN, 1 = NOT_DETECTED, >= 32768 (0x8000) = DETECTED
    const AMSI_RESULT_DETECTED: u32 = 32768;

    type AmsiInitializeFn =
        unsafe extern "system" fn(app_name: *const u16, context: *mut *mut c_void) -> i32;
    type AmsiOpenSessionFn =
        unsafe extern "system" fn(context: *mut c_void, session: *mut *mut c_void) -> i32;
    type AmsiScanBufferFn = unsafe extern "system" fn(
        context: *mut c_void,
        buffer: *const c_void,
        length: u32,
        content_name: *const u16,
        session: *mut c_void,
        result: *mut u32,
    ) -> i32;
    type AmsiCloseSessionFn = unsafe extern "system" fn(context: *mut c_void, session: *mut c_void);

    struct AmsiApi {
        context: *mut c_void,
        open_session: AmsiOpenSessionFn,
        scan_buffer: AmsiScanBufferFn,
        close_session: AmsiCloseSessionFn,
    }

    // The process-wide AMSI context is designed to be shared; each scan opens its own session.
    unsafe impl Send for AmsiApi {}
    unsafe impl Sync for AmsiApi {}

    static API: OnceLock<Result<AmsiApi, String>> = OnceLock::new();

    fn load_api() -> Result<AmsiApi, String> {
        let dll_name: Vec<u16> = "amsi.dll\0".encode_utf16().collect();
        let module = unsafe {
            LoadLibraryExW(
                PCWSTR(dll_name.as_ptr()),
                None,
                LOAD_LIBRARY_SEARCH_SYSTEM32,
            )
        }
        .map_err(|_| "amsi.dll not available".to_string())?;

        unsafe {
            let init_ptr = GetProcAddress(module, windows::core::s!("AmsiInitialize"));
            let open_ptr = GetProcAddress(module, windows::core::s!("AmsiOpenSession"));
            let scan_ptr = GetProcAddress(module, windows::core::s!("AmsiScanBuffer"));
            let close_ptr = GetProcAddress(module, windows::core::s!("AmsiCloseSession"));

            let (Some(init_p), Some(open_p), Some(scan_p), Some(close_p)) =
                (init_ptr, open_ptr, scan_ptr, close_ptr)
            else {
                return Err("AMSI exports incomplete".to_string());
            };

            let amsi_init: AmsiInitializeFn = std::mem::transmute(init_p);
            let amsi_open: AmsiOpenSessionFn = std::mem::transmute(open_p);
            let amsi_scan: AmsiScanBufferFn = std::mem::transmute(scan_p);
            let amsi_close: AmsiCloseSessionFn = std::mem::transmute(close_p);

            let app_w: Vec<u16> = "HyperZip\0".encode_utf16().collect();
            let mut ctx: *mut c_void = std::ptr::null_mut();
            let hr = amsi_init(app_w.as_ptr(), &mut ctx);
            if hr < 0 || ctx.is_null() {
                return Err(format!("AmsiInitialize failed (0x{:08x})", hr as u32));
            }

            Ok(AmsiApi {
                context: ctx,
                open_session: amsi_open,
                scan_buffer: amsi_scan,
                close_session: amsi_close,
            })
        }
    }

    pub(super) fn scan(content_name: &str, data: &[u8]) -> ScanVerdict {
        if data.is_empty() {
            return ScanVerdict::Clean;
        }
        let api = match API.get_or_init(load_api) {
            Ok(api) => api,
            Err(reason) => {
                return ScanVerdict::Unavailable {
                    reason: reason.clone(),
                }
            }
        };

        let mut session: *mut c_void = std::ptr::null_mut();
        let hr_sess = unsafe { (api.open_session)(api.context, &mut session) };
        if hr_sess < 0 {
            return ScanVerdict::Error {
                message: format!("AmsiOpenSession failed (0x{:08x})", hr_sess as u32),
            };
        }

        let name_w: Vec<u16> = content_name
            .encode_utf16()
            .chain(std::iter::once(0))
            .collect();
        let len = data.len().min(u32::MAX as usize) as u32;
        let mut result: u32 = 0;
        let hr_scan = unsafe {
            (api.scan_buffer)(
                api.context,
                data.as_ptr() as *const c_void,
                len,
                name_w.as_ptr(),
                session,
                &mut result,
            )
        };
        unsafe { (api.close_session)(api.context, session) };

        if hr_scan < 0 {
            return ScanVerdict::Error {
                message: format!("AmsiScanBuffer failed (0x{:08x})", hr_scan as u32),
            };
        }

        if result >= AMSI_RESULT_DETECTED {
            ScanVerdict::Malicious {
                detail: format!("AMSI flagged '{}' (result={result})", content_name),
            }
        } else {
            ScanVerdict::Clean
        }
    }
}

/// Locate Windows Defender's command-line scanner (`MpCmdRun.exe`).
pub fn find_defender_cli() -> Option<PathBuf> {
    #[cfg(windows)]
    {
        // Standard path
        if let Some(pf) = std::env::var_os("ProgramFiles") {
            let candidate = PathBuf::from(pf)
                .join("Windows Defender")
                .join("MpCmdRun.exe");
            if candidate.is_file() {
                return Some(candidate);
            }
        }

        // Latest Defender Platform update folder under ProgramData
        if let Some(pd) = std::env::var_os("ProgramData") {
            let platform_root = PathBuf::from(pd)
                .join("Microsoft")
                .join("Windows Defender")
                .join("Platform");
            if let Ok(entries) = std::fs::read_dir(&platform_root) {
                let mut candidates: Vec<PathBuf> = entries
                    .filter_map(|e| e.ok())
                    .map(|e| e.path().join("MpCmdRun.exe"))
                    .filter(|p| p.is_file())
                    .collect();
                candidates.sort();
                if let Some(latest) = candidates.pop() {
                    return Some(latest);
                }
            }
        }
        None
    }
    #[cfg(not(windows))]
    {
        None
    }
}

/// Run a Windows Defender custom scan on `target_path` using `MpCmdRun.exe`.
///
/// Uses `-Scan -ScanType 3 -File <path> -DisableRemediation` so HyperZip reports
/// threats clearly without silently deleting the user's archive before confirmation.
pub fn scan_file_defender(target_path: &Path) -> ScanVerdict {
    #[cfg(windows)]
    {
        let Some(mpcmd) = find_defender_cli() else {
            return ScanVerdict::Unavailable {
                reason: "Windows Defender MpCmdRun.exe not found".to_string(),
            };
        };

        let output = std::process::Command::new(&mpcmd)
            .args([
                "-Scan",
                "-ScanType",
                "3",
                "-File",
                &target_path.to_string_lossy(),
                "-DisableRemediation",
            ])
            .output();

        match output {
            Ok(out) => {
                let code = out.status.code().unwrap_or(-1);
                let stdout = String::from_utf8_lossy(&out.stdout);
                let stderr = String::from_utf8_lossy(&out.stderr);
                let combined = format!("{stdout}\n{stderr}").trim().to_string();

                // MpCmdRun exit codes: 0 = no threat found, 2 = threat found
                match code {
                    0 => ScanVerdict::Clean,
                    2 => ScanVerdict::Malicious {
                        detail: if combined.is_empty() {
                            format!(
                                "Windows Defender detected a threat in '{}'",
                                target_path.display()
                            )
                        } else {
                            combined
                        },
                    },
                    _ => ScanVerdict::Error {
                        message: format!(
                            "MpCmdRun exited with code {code}: {}",
                            if combined.is_empty() {
                                "unknown error"
                            } else {
                                &combined
                            }
                        ),
                    },
                }
            }
            Err(e) => ScanVerdict::Error {
                message: format!("Failed to launch MpCmdRun.exe: {e}"),
            },
        }
    }
    #[cfg(not(windows))]
    {
        let _ = target_path;
        ScanVerdict::Unavailable {
            reason: "Windows Defender is Windows-only".to_string(),
        }
    }
}
