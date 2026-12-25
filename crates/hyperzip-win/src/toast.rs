//! Native Windows notification helper using `Shell_NotifyIconW` balloon tips.
//!
//! Zero subprocesses (no `powershell.exe` spawn), zero console flash, and
//! minimal binary footprint compared with pulling in full WinRT XML/Toast trees.

use crate::WinResult;
use std::path::Path;

/// Show a native Windows system notification with the given title and body text.
///
/// On non-Windows platforms this is a no-op that returns `Ok(())`.
pub fn show_toast(title: &str, body: &str) -> WinResult<()> {
    #[cfg(windows)]
    {
        use windows::core::w;
        use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
        use windows::Win32::UI::Shell::{
            Shell_NotifyIconW, NIF_ICON, NIF_INFO, NIF_TIP, NIIF_INFO, NIM_ADD, NIM_DELETE,
            NOTIFYICONDATAW,
        };
        use windows::Win32::UI::WindowsAndMessaging::{
            CreateWindowExW, DefWindowProcW, DestroyWindow, LoadIconW, RegisterClassW,
            IDI_APPLICATION, WINDOW_EX_STYLE, WNDCLASSW, WS_OVERLAPPED,
        };

        let title = title.to_string();
        let body = body.to_string();

        // Run on a short-lived detached thread so showing/cleaning up the
        // temporary tray icon never blocks the caller or worker thread.
        let _ = std::thread::Builder::new()
            .name("hz-notify".into())
            .spawn(move || unsafe {
                unsafe extern "system" fn notify_wnd_proc(
                    hwnd: HWND,
                    msg: u32,
                    wparam: WPARAM,
                    lparam: LPARAM,
                ) -> LRESULT {
                    DefWindowProcW(hwnd, msg, wparam, lparam)
                }

                let class_name = w!("HyperZipNotifyHost");
                let wc = WNDCLASSW {
                    lpfnWndProc: Some(notify_wnd_proc),
                    lpszClassName: class_name,
                    ..Default::default()
                };
                let _ = RegisterClassW(&wc);

                let hwnd: HWND = match CreateWindowExW(
                    WINDOW_EX_STYLE(0),
                    class_name,
                    w!("HyperZip"),
                    WS_OVERLAPPED,
                    0,
                    0,
                    0,
                    0,
                    None,
                    None,
                    None,
                    None,
                ) {
                    Ok(h) if !h.0.is_null() => h,
                    _ => return,
                };

                let mut nid = NOTIFYICONDATAW {
                    cbSize: std::mem::size_of::<NOTIFYICONDATAW>() as u32,
                    hWnd: hwnd,
                    uID: 1,
                    uFlags: NIF_ICON | NIF_TIP | NIF_INFO,
                    dwInfoFlags: NIIF_INFO,
                    hIcon: LoadIconW(None, IDI_APPLICATION).unwrap_or_default(),
                    ..Default::default()
                };

                copy_utf16(&mut nid.szTip, "HyperZip");
                copy_utf16(&mut nid.szInfoTitle, &title);
                copy_utf16(&mut nid.szInfo, &body);

                if Shell_NotifyIconW(NIM_ADD, &nid).as_bool() {
                    // Keep the icon alive briefly so Windows displays the balloon/toast.
                    std::thread::sleep(std::time::Duration::from_secs(5));
                    let _ = Shell_NotifyIconW(NIM_DELETE, &nid);
                }
                let _ = DestroyWindow(hwnd);
            });

        Ok(())
    }
    #[cfg(not(windows))]
    {
        let _ = (title, body);
        Ok(())
    }
}

#[cfg(windows)]
fn copy_utf16(dst: &mut [u16], text: &str) {
    if dst.is_empty() {
        return;
    }
    let max_len = dst.len() - 1;
    let mut i = 0;
    for unit in text.encode_utf16() {
        if i >= max_len {
            break;
        }
        dst[i] = unit;
        i += 1;
    }
    dst[i] = 0;
}

/// Helper used by tests and callers to know whether a given path exists.
pub fn _path_exists(p: &Path) -> bool {
    p.exists()
}
