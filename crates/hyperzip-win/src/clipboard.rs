//! Windows system clipboard helpers for copying real files to the clipboard.
//!
//! Puts a `CF_HDROP` (shell file-drop) format on the clipboard so the user can
//! paste extracted archive entries into Windows Explorer / Desktop / any app
//! that accepts file drops — exactly like "Copy" in Explorer.
//!
//! Also reads back a `CF_HDROP` currently on the clipboard (e.g. the user
//! copied files in Explorer and now wants to paste them into HyperZip).

use crate::{WinError, WinResult};
use std::path::{Path, PathBuf};

/// Put the given real file/directory paths onto the Windows clipboard as
/// `CF_HDROP`. Subsequent Ctrl+V in Explorer will paste copies of these files.
///
/// Each path must exist on disk (typically extracted into a temp dir first).
pub fn set_clipboard_files(paths: &[impl AsRef<Path>]) -> WinResult<()> {
    if paths.is_empty() {
        return Ok(());
    }

    #[cfg(windows)]
    {
        win_impl::set_clipboard_files_impl(paths)
    }

    #[cfg(not(windows))]
    {
        let _ = paths;
        Err(WinError::Unsupported)
    }
}

/// Read the `CF_HDROP` paths currently on the Windows clipboard. Returns an
/// empty `Vec` when the clipboard does not contain files (e.g. plain text).
pub fn read_clipboard_files() -> WinResult<Vec<PathBuf>> {
    #[cfg(windows)]
    {
        win_impl::read_clipboard_files_impl()
    }

    #[cfg(not(windows))]
    {
        Err(WinError::Unsupported)
    }
}

#[cfg(windows)]
mod win_impl {
    use super::*;
    use std::os::windows::ffi::OsStrExt;
    use windows::core::w;
    use windows::Win32::Foundation::{GlobalFree, HANDLE, HWND};
    use windows::Win32::System::DataExchange::{
        CloseClipboard, EmptyClipboard, OpenClipboard, RegisterClipboardFormatW, SetClipboardData,
    };
    use windows::Win32::System::Memory::{GlobalAlloc, GlobalLock, GlobalUnlock, GHND};
    use windows::Win32::System::Ole::DROPEFFECT_COPY;

    /// Build a double-NUL-terminated wide string list (the `DROPFILES` body).
    fn to_multi_wide(paths: &[impl AsRef<Path>]) -> Vec<u16> {
        let mut out: Vec<u16> = Vec::new();
        for p in paths {
            let s = p.as_ref().as_os_str().encode_wide().collect::<Vec<_>>();
            out.extend(s);
            out.push(0);
        }
        out.push(0); // final terminator
        out
    }

    pub fn set_clipboard_files_impl(paths: &[impl AsRef<Path>]) -> WinResult<()> {
        // DROPFILES layout:
        //   offset   (DWORD) -> bytes from start to name list
        //   pt.x     (LONG)
        //   pt.y     (LONG)
        //   fNC      (BOOL)
        //   fWide    (BOOL)  -> TRUE = wide chars
        const DROPFILES_SIZE: usize = 20;

        let names = to_multi_wide(paths);
        let total_bytes = DROPFILES_SIZE + names.len() * std::mem::size_of::<u16>();

        unsafe {
            // OpenClipboard(NULL) lets us take ownership globally. Another app
            // may hold the lock briefly; retry a few times before giving up.
            let mut opened = false;
            for _ in 0..8 {
                if OpenClipboard(HWND::default()).is_ok() {
                    opened = true;
                    break;
                }
                std::thread::sleep(std::time::Duration::from_millis(60));
            }
            if !opened {
                return Err(WinError::Api("OpenClipboard failed".into()));
            }

            if let Err(e) = EmptyClipboard() {
                let _ = CloseClipboard();
                return Err(WinError::Api(e.to_string()));
            }

            let hglob = match GlobalAlloc(GHND, total_bytes) {
                Ok(h) => h,
                Err(e) => {
                    let _ = CloseClipboard();
                    return Err(WinError::Api(e.to_string()));
                }
            };

            let ptr = GlobalLock(hglob);
            if ptr.is_null() {
                let _ = GlobalFree(hglob);
                let _ = CloseClipboard();
                return Err(WinError::Api("GlobalLock returned null".into()));
            }

            // DROPFILES is packed 1-byte-aligned: 20 bytes total.
            let base = ptr as *mut u8;
            let offset_bytes: u32 = DROPFILES_SIZE as u32;
            std::ptr::copy_nonoverlapping(&offset_bytes as *const u32 as *const u8, base, 4);
            // pt.x, pt.y (8 bytes) — write zeros
            std::ptr::write_bytes(base.add(4), 0, 8);
            // fNC (4 bytes) — write zeros
            std::ptr::write_bytes(base.add(12), 0, 4);
            // fWide = TRUE
            let f_wide: u32 = 1;
            std::ptr::copy_nonoverlapping(&f_wide as *const u32 as *const u8, base.add(16), 4);

            // Copy wide name list after header
            std::ptr::copy_nonoverlapping(
                names.as_ptr(),
                base.add(DROPFILES_SIZE) as *mut u16,
                names.len(),
            );

            let _ = GlobalUnlock(hglob);

            // CF_HDROP = 15. SetClipboardData takes HANDLE (HGLOBAL).
            if let Err(e) = SetClipboardData(15, HANDLE(hglob.0)) {
                let _ = GlobalFree(hglob);
                let _ = CloseClipboard();
                return Err(WinError::Api(format!("SetClipboardData failed: {e}")));
            }

            // Explorer also expects the shell "Preferred DropEffect" format for
            // Paste to be enabled as a copy operation; a bare CF_HDROP is ignored
            // by some Explorer versions.
            let cf_preferred = RegisterClipboardFormatW(w!("Preferred DropEffect"));
            if cf_preferred != 0 {
                if let Ok(hpref) = GlobalAlloc(GHND, std::mem::size_of::<u32>()) {
                    let pref_ptr = GlobalLock(hpref);
                    if pref_ptr.is_null() {
                        let _ = GlobalFree(hpref);
                    } else {
                        std::ptr::write(pref_ptr as *mut u32, DROPEFFECT_COPY.0);
                        let _ = GlobalUnlock(hpref);
                        if SetClipboardData(cf_preferred, HANDLE(hpref.0)).is_err() {
                            let _ = GlobalFree(hpref);
                        }
                    }
                }
            }

            let _ = CloseClipboard();
            Ok(())
        }
    }

    pub fn read_clipboard_files_impl() -> WinResult<Vec<PathBuf>> {
        use windows::Win32::Foundation::HGLOBAL;
        use windows::Win32::System::DataExchange::GetClipboardData;

        unsafe {
            // Try to open the clipboard briefly (best-effort, don't retry too hard).
            let mut opened = false;
            for _ in 0..4 {
                if OpenClipboard(HWND::default()).is_ok() {
                    opened = true;
                    break;
                }
                std::thread::sleep(std::time::Duration::from_millis(40));
            }
            if !opened {
                return Err(WinError::Api("OpenClipboard failed".into()));
            }

            let result = (|| -> WinResult<Vec<PathBuf>> {
                // CF_HDROP = 15
                let h = match GetClipboardData(15) {
                    Ok(h) => h,
                    Err(_) => return Ok(Vec::new()),
                };
                if h.is_invalid() {
                    return Ok(Vec::new());
                }
                // Convert HANDLE -> HGLOBAL (same underlying pointer)
                let hglob = HGLOBAL(h.0);

                let ptr = GlobalLock(hglob);
                if ptr.is_null() {
                    return Ok(Vec::new());
                }
                let base = ptr as *const u8;

                // DROPFILES.offset at offset 0 tells us where the name list starts
                let offset = (std::ptr::read(base as *const u32)) as usize;
                let f_wide = std::ptr::read(base.add(16) as *const u32) != 0;

                let names_ptr = base.add(offset) as *const u16;
                let mut paths = Vec::new();
                let mut cur = 0usize;
                let mut name_start = 0usize;
                loop {
                    let w = *names_ptr.add(cur);
                    if w == 0 {
                        // End of a name (or list terminator).
                        let len = cur - name_start;
                        if len == 0 {
                            // Two consecutive NULs -> end of list.
                            break;
                        }
                        let slice = std::slice::from_raw_parts(names_ptr.add(name_start), len);
                        if f_wide {
                            paths.push(PathBuf::from(String::from_utf16_lossy(slice)));
                        } else {
                            let bytes: Vec<u8> = slice.iter().map(|c| *c as u8).collect();
                            paths.push(PathBuf::from(String::from_utf8_lossy(&bytes).into_owned()));
                        }
                        name_start = cur + 1;
                    }
                    cur += 1;
                }

                let _ = GlobalUnlock(hglob);
                Ok(paths)
            })();

            let _ = CloseClipboard();
            result
        }
    }
}
