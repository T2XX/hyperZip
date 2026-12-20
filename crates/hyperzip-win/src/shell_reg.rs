//! Windows 11 / Windows 10 Shell Context Menu & File Association Registration.
//!
//! Uses `HKCU\Software\Classes` so registration works without UAC elevation and
//! can be cleanly removed at any time (and skipped entirely in portable mode).
//!
//! All context menu verbs invoke the standalone `HyperZip.exe` GUI binary directly
//! (no black console window, no external `hzip.exe` required).

use crate::WinResult;
#[cfg(not(windows))]
use crate::WinError;
use std::path::Path;

/// COM CLSID for `hyperzip-shell.dll`'s Win11 `IExplorerCommand` root submenu.
pub const HYPERZIP_SHELL_CLSID: &str = "{8D4A3F12-6C9E-4B21-9A55-7E2F0C8B1D90}";

/// Supported archive extensions for Windows Shell file association.
pub const ASSOCIABLE_EXTENSIONS: &[&str] = &[
    ".zip", ".7z", ".tar", ".tgz", ".gz", ".zst", ".tzst", ".xz", ".txz", ".bz2", ".tbz2",
    ".rar", ".iso", ".cab", ".wim", ".dmg", ".deb", ".rpm", ".cpio", ".lzh", ".lz4", ".vhd",
    ".vhdx",
];

/// Register HyperZip Windows context menu (cascading submenu + optional Win11 COM InprocServer32)
/// and optionally associate archive extensions with `gui_exe`.
pub fn register_shell_integration(
    gui_exe: &Path,
    _cli_exe: &Path,
    shell_dll: Option<&Path>,
    associate_extensions: bool,
) -> WinResult<()> {
    #[cfg(windows)]
    {
        win_reg::register(gui_exe, shell_dll, associate_extensions)
    }
    #[cfg(not(windows))]
    {
        let _ = (gui_exe, shell_dll, associate_extensions);
        Err(WinError::Unsupported)
    }
}

/// Remove all HyperZip HKCU registry keys cleanly.
pub fn unregister_shell_integration() -> WinResult<()> {
    #[cfg(windows)]
    {
        win_reg::unregister()
    }
    #[cfg(not(windows))]
    {
        Err(WinError::Unsupported)
    }
}

#[cfg(windows)]
mod win_reg {
    use super::{ASSOCIABLE_EXTENSIONS, HYPERZIP_SHELL_CLSID};
    use crate::{WinError, WinResult};
    use std::path::Path;
    use windows::core::PCWSTR;
    use windows::Win32::System::Registry::{
        RegCloseKey, RegCreateKeyExW, RegDeleteTreeW, RegSetValueExW, HKEY, HKEY_CURRENT_USER,
        KEY_WRITE, REG_OPTION_NON_VOLATILE, REG_SZ,
    };
    use windows::Win32::UI::Shell::{SHChangeNotify, SHCNE_ASSOCCHANGED, SHCNF_IDLIST};

    fn to_wide(s: &str) -> Vec<u16> {
        s.encode_utf16().chain(std::iter::once(0)).collect()
    }

    fn set_reg_sz(subkey: &str, name: Option<&str>, value: &str) -> WinResult<()> {
        unsafe {
            let mut hkey = HKEY::default();
            let sub_w = to_wide(subkey);
            let status = RegCreateKeyExW(
                HKEY_CURRENT_USER,
                PCWSTR(sub_w.as_ptr()),
                0,
                None,
                REG_OPTION_NON_VOLATILE,
                KEY_WRITE,
                None,
                &mut hkey,
                None,
            );
            if status.is_err() {
                return Err(WinError::Api(format!(
                    "RegCreateKeyExW failed for {subkey}: {:?}",
                    status
                )));
            }

            let val_w = to_wide(value);
            let name_w = name.map(to_wide);
            let name_ptr = match &name_w {
                Some(v) => PCWSTR(v.as_ptr()),
                None => PCWSTR::null(),
            };
            let bytes = std::slice::from_raw_parts(
                val_w.as_ptr() as *const u8,
                val_w.len() * std::mem::size_of::<u16>(),
            );
            let set_status = RegSetValueExW(hkey, name_ptr, 0, REG_SZ, Some(bytes));
            let _ = RegCloseKey(hkey);
            if set_status.is_err() {
                return Err(WinError::Api(format!(
                    "RegSetValueExW failed for {subkey}: {:?}",
                    set_status
                )));
            }
            Ok(())
        }
    }

    fn delete_tree(subkey: &str) {
        unsafe {
            let sub_w = to_wide(subkey);
            let _ = RegDeleteTreeW(HKEY_CURRENT_USER, PCWSTR(sub_w.as_ptr()));
        }
    }

    fn add_sub_verb(
        parent_shell: &str,
        key_name: &str,
        label: &str,
        icon: &str,
        command: &str,
    ) -> WinResult<()> {
        let verb_key = format!("{parent_shell}\\{key_name}");
        set_reg_sz(&verb_key, Some("MUIVerb"), label)?;
        set_reg_sz(&verb_key, Some("Icon"), icon)?;
        set_reg_sz(&format!("{verb_key}\\command"), None, command)?;
        Ok(())
    }

    pub fn register(
        gui_exe: &Path,
        shell_dll: Option<&Path>,
        associate_extensions: bool,
    ) -> WinResult<()> {
        let gui = gui_exe.to_string_lossy();
        let icon_val = format!("{gui},0");

        // Clean any stale previous subkeys first so old verbs never linger
        delete_tree("Software\\Classes\\*\\shell\\HyperZip");
        delete_tree("Software\\Classes\\Directory\\shell\\HyperZip");

        // 1. Register COM InprocServer32 for Win11 IExplorerCommand shell DLL if present
        if let Some(dll) = shell_dll {
            let clsid_key = format!("Software\\Classes\\CLSID\\{HYPERZIP_SHELL_CLSID}");
            set_reg_sz(&clsid_key, None, "HyperZip V2 Shell Command")?;
            let inproc = format!("{clsid_key}\\InprocServer32");
            set_reg_sz(&inproc, None, &dll.to_string_lossy())?;
            set_reg_sz(&inproc, Some("ThreadingModel"), "Apartment")?;
        }

        // 2a. Cascading context menu for Files (`*`)
        let file_base = "Software\\Classes\\*\\shell\\HyperZip";
        set_reg_sz(file_base, Some("MUIVerb"), "HyperZip")?;
        set_reg_sz(file_base, Some("SubCommands"), "")?;
        set_reg_sz(file_base, Some("Icon"), &icon_val)?;

        let file_sub = format!("{file_base}\\shell");
        add_sub_verb(
            &file_sub,
            "01_smart_extract",
            "智能解压到此处 (Smart Extract)",
            &icon_val,
            &format!("\"{gui}\" --smart-extract \"%1\""),
        )?;
        add_sub_verb(
            &file_sub,
            "02_extract_here",
            "解压到当前文件夹",
            &icon_val,
            &format!("\"{gui}\" --extract-here \"%1\""),
        )?;
        add_sub_verb(
            &file_sub,
            "03_extract_to",
            "解压到指定文件夹...",
            &icon_val,
            &format!("\"{gui}\" --extract-to \"%1\""),
        )?;
        add_sub_verb(
            &file_sub,
            "04_add_zip",
            "快速压缩为 .zip (Smart Store)",
            &icon_val,
            &format!("\"{gui}\" --add-zip \"%1\""),
        )?;
        add_sub_verb(
            &file_sub,
            "05_add_7z",
            "极限压缩为 .7z (Ultra)",
            &icon_val,
            &format!("\"{gui}\" --add-7z \"%1\""),
        )?;
        add_sub_verb(
            &file_sub,
            "06_add_custom",
            "添加到压缩包... (自定义/加密/分卷)",
            &icon_val,
            &format!("\"{gui}\" --add-dialog \"%1\""),
        )?;
        add_sub_verb(
            &file_sub,
            "07_hash",
            "校验哈希 (BLAKE3 / SHA-256 / CRC32)",
            &icon_val,
            &format!("\"{gui}\" --hash \"%1\""),
        )?;
        add_sub_verb(
            &file_sub,
            "08_open_gui",
            "用 HyperZip 打开",
            &icon_val,
            &format!("\"{gui}\" \"%1\""),
        )?;

        // 2b. Cascading context menu for Directories (`Directory`)
        let dir_base = "Software\\Classes\\Directory\\shell\\HyperZip";
        set_reg_sz(dir_base, Some("MUIVerb"), "HyperZip")?;
        set_reg_sz(dir_base, Some("SubCommands"), "")?;
        set_reg_sz(dir_base, Some("Icon"), &icon_val)?;

        let dir_sub = format!("{dir_base}\\shell");
        add_sub_verb(
            &dir_sub,
            "01_add_zip",
            "快速压缩为 .zip (Smart Store)",
            &icon_val,
            &format!("\"{gui}\" --add-zip \"%1\""),
        )?;
        add_sub_verb(
            &dir_sub,
            "02_add_7z",
            "极限压缩为 .7z (Ultra)",
            &icon_val,
            &format!("\"{gui}\" --add-7z \"%1\""),
        )?;
        add_sub_verb(
            &dir_sub,
            "03_add_custom",
            "添加到压缩包... (自定义/加密/分卷)",
            &icon_val,
            &format!("\"{gui}\" --add-dialog \"%1\""),
        )?;

        // 3. ProgID & optional file associations
        set_reg_sz(
            "Software\\Classes\\HyperZip.Archive",
            None,
            "HyperZip Archive",
        )?;
        set_reg_sz(
            "Software\\Classes\\HyperZip.Archive\\DefaultIcon",
            None,
            &icon_val,
        )?;
        set_reg_sz(
            "Software\\Classes\\HyperZip.Archive\\shell\\open\\command",
            None,
            &format!("\"{gui}\" \"%1\""),
        )?;

        if associate_extensions {
            for ext in ASSOCIABLE_EXTENSIONS {
                let key = format!("Software\\Classes\\{ext}\\OpenWithProgids");
                set_reg_sz(&key, Some("HyperZip.Archive"), "")?;
            }
        }

        unsafe {
            SHChangeNotify(SHCNE_ASSOCCHANGED, SHCNF_IDLIST, None, None);
        }
        Ok(())
    }

    pub fn unregister() -> WinResult<()> {
        delete_tree(&format!(
            "Software\\Classes\\CLSID\\{HYPERZIP_SHELL_CLSID}"
        ));
        delete_tree("Software\\Classes\\*\\shell\\HyperZip");
        delete_tree("Software\\Classes\\Directory\\shell\\HyperZip");
        delete_tree("Software\\Classes\\HyperZip.Archive");
        unsafe {
            SHChangeNotify(SHCNE_ASSOCCHANGED, SHCNF_IDLIST, None, None);
        }
        Ok(())
    }
}
