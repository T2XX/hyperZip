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

/// Read the Windows DWM accent color as `(R, G, B)` when available.
///
/// Prefers `HKCU\Software\Microsoft\Windows\DWM\AccentColor` (AABBGGRR format),
/// falling back to `ColorizationColor` (AARRGGBB format).
pub fn system_accent_color() -> Option<(u8, u8, u8)> {
    #[cfg(windows)]
    {
        use windows::core::w;
        use windows::Win32::System::Registry::{
            RegGetValueW, HKEY_CURRENT_USER, RRF_RT_REG_DWORD,
        };

        unsafe {
            let mut value: u32 = 0;
            let mut size = std::mem::size_of::<u32>() as u32;
            let status = RegGetValueW(
                HKEY_CURRENT_USER,
                w!("Software\\Microsoft\\Windows\\DWM"),
                w!("AccentColor"),
                RRF_RT_REG_DWORD,
                None,
                Some(&mut value as *mut u32 as *mut core::ffi::c_void),
                Some(&mut size),
            );
            if status.is_ok() {
                // AccentColor is stored as 0xAABBGGRR
                let r = (value & 0xFF) as u8;
                let g = ((value >> 8) & 0xFF) as u8;
                let b = ((value >> 16) & 0xFF) as u8;
                return Some((r, g, b));
            }

            let mut colorization: u32 = 0;
            let mut csize = std::mem::size_of::<u32>() as u32;
            let status2 = RegGetValueW(
                HKEY_CURRENT_USER,
                w!("Software\\Microsoft\\Windows\\DWM"),
                w!("ColorizationColor"),
                RRF_RT_REG_DWORD,
                None,
                Some(&mut colorization as *mut u32 as *mut core::ffi::c_void),
                Some(&mut csize),
            );
            if status2.is_ok() {
                // ColorizationColor is stored as 0xAARRGGBB
                let r = ((colorization >> 16) & 0xFF) as u8;
                let g = ((colorization >> 8) & 0xFF) as u8;
                let b = (colorization & 0xFF) as u8;
                return Some((r, g, b));
            }
        }
        None
    }
    #[cfg(not(windows))]
    {
        None
    }
}

/// Apply Windows 11 native title-bar dark mode to a raw HWND.
pub fn apply_dark_titlebar(hwnd: isize, dark: bool) {
    #[cfg(windows)]
    {
        use windows::Win32::Foundation::HWND;
        use windows::Win32::Graphics::Dwm::{DwmSetWindowAttribute, DWMWA_USE_IMMERSIVE_DARK_MODE};
        unsafe {
            let hwnd = HWND(hwnd as _);
            let dark_flag: u32 = u32::from(dark);
            let _ = DwmSetWindowAttribute(
                hwnd,
                DWMWA_USE_IMMERSIVE_DARK_MODE,
                &dark_flag as *const _ as *const _,
                4,
            );
        }
    }
    #[cfg(not(windows))]
    {
        let _ = (hwnd, dark);
    }
}

/// Snapshot of system appearance settings for both GUI shells.
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct SystemThemeInfo {
    pub dark_mode: bool,
    pub dpi_scale: f32,
    pub accent_rgb: [u8; 3],
    pub accent_hex: String,
}

impl SystemThemeInfo {
    pub fn detect() -> Self {
        let dark_mode = is_system_dark_mode();
        let dpi_scale = system_dpi_scale();
        let (r, g, b) = system_accent_color().unwrap_or((0x00, 0x78, 0xD4)); // Fluent default blue
        Self {
            dark_mode,
            dpi_scale,
            accent_rgb: [r, g, b],
            accent_hex: format!("#{r:02x}{g:02x}{b:02x}"),
        }
    }
}
