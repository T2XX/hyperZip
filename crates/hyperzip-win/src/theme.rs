//! Windows theme (Dark/Light) and High-DPI detection.

/// Detect whether Windows is currently configured to use Dark Mode for apps.
pub fn is_system_dark_mode() -> bool {
    #[cfg(windows)]
    {
        use windows::core::w;
        use windows::Win32::System::Registry::{
            RegGetValueW, HKEY_CURRENT_USER, RRF_RT_REG_DWORD,
        };

        unsafe {
            let mut value: u32 = 1;
            let mut size = std::mem::size_of::<u32>() as u32;
            let status = RegGetValueW(
                HKEY_CURRENT_USER,
                w!("Software\\Microsoft\\Windows\\CurrentVersion\\Themes\\Personalize"),
                w!("AppsUseLightTheme"),
                RRF_RT_REG_DWORD,
                None,
                Some(&mut value as *mut u32 as *mut core::ffi::c_void),
                Some(&mut size),
            );
            if status.is_ok() {
                return value == 0;
            }
        }
        true
    }
    #[cfg(not(windows))]
    {
        true
    }
}

/// Query system DPI scale factor (e.g. `1.0` = 96 DPI, `1.5` = 144 DPI, `2.0` = 192 DPI).
pub fn system_dpi_scale() -> f32 {
    #[cfg(windows)]
    {
        use windows::Win32::UI::HiDpi::GetDpiForSystem;
        let dpi = unsafe { GetDpiForSystem() };
        if dpi > 0 {
            (dpi as f32) / 96.0
        } else {
            1.0
        }
    }
    #[cfg(not(windows))]
    {
        1.0
    }
}
