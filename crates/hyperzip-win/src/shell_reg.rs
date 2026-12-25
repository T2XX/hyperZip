//! Windows 11 / Windows 10 Shell Context Menu & File Association Registration.
//!
//! Uses `HKCU\Software\Classes` so registration works without UAC elevation and
//! can be cleanly removed at any time (and skipped entirely in portable mode).
//!
//! All context menu verbs invoke the standalone `HyperZip.exe` GUI binary directly
//! (no black console window, no external `hzip.exe` required).

#[cfg(not(windows))]
use crate::WinError;
use crate::WinResult;
use std::path::Path;

/// COM CLSID for `hyperzip-shell.dll`'s Win11 `IExplorerCommand` root submenu.
pub const HYPERZIP_SHELL_CLSID: &str = "{8D4A3F12-6C9E-4B21-9A55-7E2F0C8B1D90}";

/// HKCU registry key storing shared shell-extension state (active edition executable).
pub const HYPERZIP_APP_REG_KEY: &str = "Software\\HyperZip";

/// A plain-data descriptor for one user-defined Explorer context-menu leaf.
///
/// This is intentionally a standalone struct (not referencing `hyperzip-core`) so the
/// `hyperzip-win` crate can stay dependency-free while still receiving custom menu items
/// from the GUI layer (which depends on `hyperzip-core::config`).
#[derive(Debug, Clone)]
pub struct CustomMenuItem {
    /// Stable unique verb key (registry leaf name). Lowercase alnum + underscore.
    pub verb: String,
    /// Displayed MUIVerb label shown in the context menu.
    pub label: String,
    /// Optional custom Icon path (e.g. `"C:\\path\\app.exe,0"`). Empty = default icon.
    pub icon: String,
    /// Command line template. `%1` is replaced by the selected file/folder path.
    pub command: String,
    /// If `true`, only visible on files (not folders).
    pub files_only: bool,
    /// Optional second-level submenu group name. Empty = top-level HyperZip submenu.
    pub submenu: String,
}

/// A user-controlled override for one of HyperZip's **built-in** context-menu verbs.
///
/// Sent from the GUI layer (which owns the `HyperConfig`) so the
/// registry-layer can apply per-verb enabled / order / submenu-group preferences
/// without pulling in `hyperzip-core`.
#[derive(Debug, Clone)]
pub struct BuiltinItemOverride {
    /// One of the known built-in verb keys (see `BUILTIN_VERBS`).
    pub verb: String,
    /// Whether this built-in verb should appear in the menu.
    pub enabled: bool,
    /// Display order. Lower value = earlier. 0 = use built-in default order.
    pub order: u32,
    /// Optional second-level submenu group name. Empty = top-level HyperZip submenu.
    pub submenu: String,
}

/// The 11 built-in HyperZip context-menu verbs, in their default order.
///
/// Tuple layout: `(verb_key, default_label, command_template_uses_%1, files_only)`.
/// `command_template` should contain `%1` where the selected path is substituted.
pub const BUILTIN_DEFS: &[(&str, &str, &str, bool)] = &[
    (
        "01_smart_extract",
        "智能解压到此处",
        "--smart-extract",
        true,
    ),
    (
        "02_extract_each",
        "分别解压到同名文件夹",
        "--extract-each",
        true,
    ),
    ("03_extract_to", "解压到指定文件夹...", "--extract-to", true),
    ("04_add_zip", "快速压缩为 .zip", "--add-zip", false),
    (
        "04b_add_each_zip",
        "分别压缩为独立 .zip",
        "--add-each-zip",
        false,
    ),
    ("04c_convert_7z", "批量转换为 .7z", "--convert-to-7z", true),
    (
        "04d_convert_tar_zst",
        "批量转换为 .tar.zst",
        "--convert-to-tar-zst",
        true,
    ),
    ("05_add_7z", "极限压缩为 .7z", "--add-7z", false),
    ("06_add_custom", "添加到压缩包...", "--add-dialog", false),
    ("07_hash", "校验哈希", "--hash", true),
    ("08_open_gui", "用 HyperZip 打开", "", true),
];

/// Persist the installed HyperZip executable path so the shared `hyperzip-shell.dll`
/// COM extension always launches the active installation.
pub fn set_active_exe(gui_exe: &Path) -> WinResult<()> {
    #[cfg(windows)]
    {
        win_reg::set_active_exe(gui_exe)
    }
    #[cfg(not(windows))]
    {
        let _ = gui_exe;
        Err(WinError::Unsupported)
    }
}

/// Query the currently registered HyperZip executable path from `HKCU\Software\HyperZip`.
pub fn query_active_exe() -> Option<std::path::PathBuf> {
    #[cfg(windows)]
    {
        win_reg::query_active_exe()
    }
    #[cfg(not(windows))]
    {
        None
    }
}

/// Supported archive extensions for Windows Shell file association.
pub const ASSOCIABLE_EXTENSIONS: &[&str] = &[
    ".zip", ".7z", ".tar", ".tgz", ".gz", ".zst", ".tzst", ".xz", ".txz", ".bz2", ".tbz2", ".rar",
    ".iso", ".cab", ".wim", ".dmg", ".deb", ".rpm", ".cpio", ".lzh", ".lz4", ".vhd", ".vhdx",
];

/// Register HyperZip Windows context menu (cascading submenu + optional Win11 COM InprocServer32)
/// and optionally associate archive extensions with `gui_exe`.
///
/// `builtin_overrides` controls which of the 11 built-in verbs appear, their order, and whether
/// they are nested under a second-level submenu group. `custom_items` are extra user-defined
/// leaf verbs appended on top.
pub fn register_shell_integration(
    gui_exe: &Path,
    _cli_exe: &Path,
    shell_dll: Option<&Path>,
    associate_extensions: bool,
    builtin_overrides: &[BuiltinItemOverride],
    custom_items: &[CustomMenuItem],
) -> WinResult<()> {
    #[cfg(windows)]
    {
        win_reg::register(
            gui_exe,
            shell_dll,
            associate_extensions,
            builtin_overrides,
            custom_items,
        )
    }
    #[cfg(not(windows))]
    {
        let _ = (
            gui_exe,
            shell_dll,
            associate_extensions,
            builtin_overrides,
            custom_items,
        );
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

/// Aggregate state of "HyperZip is the default archive application".
#[derive(Debug, Clone, Copy, Default)]
pub struct DefaultAssocStats {
    /// Supported extensions whose per-user default ProgID is `HyperZip.Archive`.
    pub owned: usize,
    /// Supported extensions shadowed by an explicit Windows "default app" choice.
    pub overridden: usize,
    /// Total number of supported extensions.
    pub total: usize,
}

/// Query how many supported archive extensions currently open with HyperZip.
///
/// `overridden` counts extensions whose `FileExts\<ext>\UserChoice` points at another
/// application — Windows then ignores the per-user ProgID we write, and the user has
/// to confirm the change under Windows 设置 → 默认应用.
pub fn default_assoc_stats() -> DefaultAssocStats {
    #[cfg(windows)]
    {
        win_reg::default_assoc_stats()
    }
    #[cfg(not(windows))]
    {
        DefaultAssocStats {
            owned: 0,
            overridden: 0,
            total: ASSOCIABLE_EXTENSIONS.len(),
        }
    }
}

/// Make HyperZip the default application for every supported archive extension.
///
/// Writes `HKCU\Software\Classes\<ext>` (default value = `HyperZip.Archive`) so plain
/// double-click opens archives in HyperZip without UAC elevation.
pub fn set_default_archive_app(gui_exe: &Path) -> WinResult<()> {
    #[cfg(windows)]
    {
        win_reg::set_default_archive_app(gui_exe)
    }
    #[cfg(not(windows))]
    {
        let _ = gui_exe;
        Err(WinError::Unsupported)
    }
}

/// Release the default associations HyperZip currently owns (other handlers untouched).
pub fn clear_default_archive_app() -> WinResult<()> {
    #[cfg(windows)]
    {
        win_reg::clear_default_archive_app()
    }
    #[cfg(not(windows))]
    {
        Err(WinError::Unsupported)
    }
}

/// Per-extension file-association state shown in the "文件关联" settings tab.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ExtAssocState {
    /// ProgID registered for the extension under `HKCU\Software\Classes\<ext>`.
    pub progid: Option<String>,
    /// `FileExts\<ext>\UserChoice\ProgId` when the user picked a Windows default app,
    /// which takes precedence over `progid`.
    pub user_choice: Option<String>,
}

impl ExtAssocState {
    /// Whether HyperZip registered itself (`HyperZip.Archive`) for this extension.
    pub fn is_registered(&self) -> bool {
        self.progid.as_deref() == Some("HyperZip.Archive")
    }

    /// Whether a Windows "default apps" choice currently blocks HyperZip.
    pub fn is_blocked(&self) -> bool {
        self.user_choice
            .as_deref()
            .is_some_and(|p| p != "HyperZip.Archive")
    }

    /// ProgID Windows actually uses when the file is double-clicked.
    pub fn effective_progid(&self) -> Option<&str> {
        match &self.user_choice {
            Some(p) => Some(p.as_str()),
            None => self.progid.as_deref(),
        }
    }
}

/// Read the association state of one archive extension (e.g. `".zip"`).
pub fn extension_assoc_state(ext: &str) -> ExtAssocState {
    #[cfg(windows)]
    {
        win_reg::extension_assoc_state(ext)
    }
    #[cfg(not(windows))]
    {
        let _ = ext;
        ExtAssocState::default()
    }
}

/// Make HyperZip the default handler for a single extension.
pub fn set_default_for_extension(ext: &str, gui_exe: &Path) -> WinResult<()> {
    #[cfg(windows)]
    {
        win_reg::set_default_for_extension(ext, gui_exe)
    }
    #[cfg(not(windows))]
    {
        let _ = (ext, gui_exe);
        Err(WinError::Unsupported)
    }
}

/// Release the default handler of a single extension if HyperZip owns it.
pub fn clear_default_for_extension(ext: &str) -> WinResult<()> {
    #[cfg(windows)]
    {
        win_reg::clear_default_for_extension(ext)
    }
    #[cfg(not(windows))]
    {
        let _ = ext;
        Err(WinError::Unsupported)
    }
}

#[cfg(windows)]
mod win_reg {
    use super::{ASSOCIABLE_EXTENSIONS, HYPERZIP_APP_REG_KEY, HYPERZIP_SHELL_CLSID};
    use crate::{WinError, WinResult};
    use std::collections::HashMap;
    use std::path::{Path, PathBuf};
    use windows::core::PCWSTR;
    use windows::Win32::System::Registry::{
        RegCloseKey, RegCreateKeyExW, RegDeleteTreeW, RegDeleteValueW, RegGetValueW, RegOpenKeyExW,
        RegSetValueExW, HKEY, HKEY_CURRENT_USER, KEY_WRITE, REG_OPTION_NON_VOLATILE, REG_SZ,
        RRF_RT_REG_SZ,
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

    fn get_reg_sz(subkey: &str, name: Option<&str>) -> Option<String> {
        unsafe {
            let sub_w = to_wide(subkey);
            let name_w = name.map(to_wide);
            let name_ptr = match &name_w {
                Some(v) => PCWSTR(v.as_ptr()),
                None => PCWSTR::null(),
            };
            let mut size: u32 = 0;
            let status = RegGetValueW(
                HKEY_CURRENT_USER,
                PCWSTR(sub_w.as_ptr()),
                name_ptr,
                RRF_RT_REG_SZ,
                None,
                None,
                Some(&mut size),
            );
            if status.is_err() || size < 2 {
                return None;
            }
            let mut buf = vec![0u16; (size as usize / 2) + 1];
            let status2 = RegGetValueW(
                HKEY_CURRENT_USER,
                PCWSTR(sub_w.as_ptr()),
                name_ptr,
                RRF_RT_REG_SZ,
                None,
                Some(buf.as_mut_ptr() as *mut core::ffi::c_void),
                Some(&mut size),
            );
            if status2.is_err() {
                return None;
            }
            let len = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
            let s = String::from_utf16_lossy(&buf[..len]);
            if s.is_empty() {
                None
            } else {
                Some(s)
            }
        }
    }

    /// Delete a single value (or the key's default value) without touching siblings.
    fn delete_reg_value(subkey: &str, name: Option<&str>) {
        unsafe {
            let mut hkey = HKEY::default();
            let sub_w = to_wide(subkey);
            if RegOpenKeyExW(
                HKEY_CURRENT_USER,
                PCWSTR(sub_w.as_ptr()),
                0,
                KEY_WRITE,
                &mut hkey,
            )
            .is_err()
            {
                return;
            }
            let name_w = name.map(to_wide);
            let name_ptr = match &name_w {
                Some(v) => PCWSTR(v.as_ptr()),
                None => PCWSTR::null(),
            };
            let _ = RegDeleteValueW(hkey, name_ptr);
            let _ = RegCloseKey(hkey);
        }
    }

    /// Write the `HyperZip.Archive` ProgID (friendly name, icon, open command).
    fn write_progid(gui_exe: &Path) -> WinResult<()> {
        let gui = gui_exe.to_string_lossy();
        let icon_val = format!("{gui},0");
        let progid = "Software\\Classes\\HyperZip.Archive";
        set_reg_sz(progid, None, "HyperZip Archive")?;
        set_reg_sz(&format!("{progid}\\DefaultIcon"), None, &icon_val)?;
        set_reg_sz(
            &format!("{progid}\\shell\\open\\command"),
            None,
            &format!("\"{gui}\" \"%1\""),
        )?;
        Ok(())
    }

    fn notify_assoc_changed() {
        unsafe {
            SHChangeNotify(SHCNE_ASSOCCHANGED, SHCNF_IDLIST, None, None);
        }
    }

    /// Point one extension's per-user default at the HyperZip ProgID.
    fn write_ext_default(ext: &str) -> WinResult<()> {
        let key = format!("Software\\Classes\\{ext}");
        set_reg_sz(&key, None, "HyperZip.Archive")?;
        set_reg_sz(
            &format!("{key}\\OpenWithProgids"),
            Some("HyperZip.Archive"),
            "",
        )
    }

    pub fn set_default_archive_app(gui_exe: &Path) -> WinResult<()> {
        let _ = set_active_exe(gui_exe);
        write_progid(gui_exe)?;
        for ext in ASSOCIABLE_EXTENSIONS {
            write_ext_default(ext)?;
        }
        notify_assoc_changed();
        Ok(())
    }

    pub fn set_default_for_extension(ext: &str, gui_exe: &Path) -> WinResult<()> {
        let _ = set_active_exe(gui_exe);
        write_progid(gui_exe)?;
        write_ext_default(ext)?;
        notify_assoc_changed();
        Ok(())
    }

    pub fn clear_default_for_extension(ext: &str) -> WinResult<()> {
        let key = format!("Software\\Classes\\{ext}");
        if get_reg_sz(&key, None).as_deref() == Some("HyperZip.Archive") {
            delete_reg_value(&key, None);
        }
        notify_assoc_changed();
        Ok(())
    }

    pub fn clear_default_archive_app() -> WinResult<()> {
        for ext in ASSOCIABLE_EXTENSIONS {
            let key = format!("Software\\Classes\\{ext}");
            if get_reg_sz(&key, None).as_deref() == Some("HyperZip.Archive") {
                delete_reg_value(&key, None);
            }
        }
        notify_assoc_changed();
        Ok(())
    }

    pub fn extension_assoc_state(ext: &str) -> super::ExtAssocState {
        super::ExtAssocState {
            progid: get_reg_sz(&format!("Software\\Classes\\{ext}"), None),
            user_choice: get_reg_sz(
                &format!(
                    "Software\\Microsoft\\Windows\\CurrentVersion\\Explorer\\FileExts\\{ext}\\UserChoice"
                ),
                Some("ProgId"),
            ),
        }
    }

    pub fn default_assoc_stats() -> super::DefaultAssocStats {
        let mut stats = super::DefaultAssocStats {
            owned: 0,
            overridden: 0,
            total: ASSOCIABLE_EXTENSIONS.len(),
        };
        for ext in ASSOCIABLE_EXTENSIONS {
            let state = extension_assoc_state(ext);
            if state.is_registered() {
                stats.owned += 1;
            }
            if state.is_blocked() {
                stats.overridden += 1;
            }
        }
        stats
    }

    fn add_sub_verb(
        parent_shell: &str,
        key_name: &str,
        label: &str,
        icon: &str,
        command: &str,
        applies_to: Option<&str>,
    ) -> WinResult<()> {
        let verb_key = format!("{parent_shell}\\{key_name}");
        set_reg_sz(&verb_key, Some("MUIVerb"), label)?;
        set_reg_sz(&verb_key, Some("Icon"), icon)?;
        if let Some(aqs) = applies_to {
            set_reg_sz(&verb_key, Some("AppliesTo"), aqs)?;
        }
        set_reg_sz(&format!("{verb_key}\\command"), None, command)?;
        Ok(())
    }

    /// Convert an arbitrary submenu group name into a safe, collision-resistant registry leaf verb key.
    /// Non-ASCII names (e.g. Chinese "解压" vs "压缩") get a deterministic FNV-1a hex suffix so they
    /// never collapse into the same `grp_group` key and overwrite each other.
    fn sanitize_verb(raw: &str) -> String {
        let mut out = String::with_capacity(raw.len());
        let mut has_non_ascii = false;
        for ch in raw.chars() {
            if ch.is_ascii_alphanumeric() {
                out.push(ch.to_ascii_lowercase());
            } else {
                if !ch.is_ascii() {
                    has_non_ascii = true;
                }
                out.push('_');
            }
        }
        // Collapse runs of underscores and trim leading/trailing underscores.
        let collapsed: String = out
            .split('_')
            .filter(|s| !s.is_empty())
            .collect::<Vec<_>>()
            .join("_");
        if collapsed.is_empty() || has_non_ascii {
            let mut hash: u32 = 0x811c_9dc5;
            for b in raw.as_bytes() {
                hash ^= *b as u32;
                hash = hash.wrapping_mul(0x0100_0193);
            }
            if collapsed.is_empty() {
                format!("group_{hash:08x}")
            } else {
                format!("{collapsed}_{hash:08x}")
            }
        } else {
            collapsed
        }
    }

    pub fn set_active_exe(gui_exe: &Path) -> WinResult<()> {
        set_reg_sz(
            HYPERZIP_APP_REG_KEY,
            Some("ActiveGuiExe"),
            &gui_exe.to_string_lossy(),
        )
    }

    pub fn query_active_exe() -> Option<PathBuf> {
        unsafe {
            let sub_w = to_wide(HYPERZIP_APP_REG_KEY);
            let name_w = to_wide("ActiveGuiExe");
            let mut size: u32 = 0;
            let status = RegGetValueW(
                HKEY_CURRENT_USER,
                PCWSTR(sub_w.as_ptr()),
                PCWSTR(name_w.as_ptr()),
                RRF_RT_REG_SZ,
                None,
                None,
                Some(&mut size),
            );
            if status.is_err() || size < 2 {
                return None;
            }
            let mut buf = vec![0u16; (size as usize / 2) + 1];
            let status2 = RegGetValueW(
                HKEY_CURRENT_USER,
                PCWSTR(sub_w.as_ptr()),
                PCWSTR(name_w.as_ptr()),
                RRF_RT_REG_SZ,
                None,
                Some(buf.as_mut_ptr() as *mut core::ffi::c_void),
                Some(&mut size),
            );
            if status2.is_err() {
                return None;
            }
            let len = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
            let s = String::from_utf16_lossy(&buf[..len]);
            if s.is_empty() {
                None
            } else {
                Some(PathBuf::from(s))
            }
        }
    }

    pub fn register(
        gui_exe: &Path,
        shell_dll: Option<&Path>,
        associate_extensions: bool,
        builtin_overrides: &[super::BuiltinItemOverride],
        custom_items: &[super::CustomMenuItem],
    ) -> WinResult<()> {
        let gui = gui_exe.to_string_lossy();
        let icon_val = format!("{gui},0");

        // Record the active GUI executable so the shared Win11 COM DLL launches this build
        let _ = set_active_exe(gui_exe);

        // Clean any stale previous subkeys first so old verbs never linger or duplicate
        delete_tree("Software\\Classes\\*\\shell\\HyperZip");
        delete_tree("Software\\Classes\\Directory\\shell\\HyperZip");
        delete_tree("Software\\Classes\\AllFilesystemObjects\\shell\\HyperZip");

        // 1. Register COM InprocServer32 for Win11 IExplorerCommand shell DLL if present
        if let Some(dll) = shell_dll {
            let clsid_key = format!("Software\\Classes\\CLSID\\{HYPERZIP_SHELL_CLSID}");
            set_reg_sz(&clsid_key, None, "HyperZip Shell Command")?;
            let inproc = format!("{clsid_key}\\InprocServer32");
            set_reg_sz(&inproc, None, &dll.to_string_lossy())?;
            set_reg_sz(&inproc, Some("ThreadingModel"), "Apartment")?;
        }

        // 2. Unified cascading context menu on `AllFilesystemObjects` so single files,
        //    multiple files, folders, and mixed file+folder selections all work seamlessly!
        //    File-only verbs use `AppliesTo = System.ItemType:<>"Directory"` to stay hidden on folders.
        let base = "Software\\Classes\\AllFilesystemObjects\\shell\\HyperZip";
        set_reg_sz(base, Some("MUIVerb"), "HyperZip")?;
        set_reg_sz(base, Some("SubCommands"), "")?;
        set_reg_sz(base, Some("Icon"), &icon_val)?;

        let sub = format!("{base}\\shell");
        let files_only_expr = "System.ItemType:<>\"Directory\"";
        let files_only = Some(files_only_expr);

        // 2a. Built-in verbs, ordered by user override (or default 01..08 order).
        //     Each verb can be disabled, reordered, and/or nested under a second-level submenu.
        struct ResolvedBuiltin<'a> {
            verb: &'a str,
            label: &'a str,
            flag: &'a str,
            files_only: bool,
            order: u32,
            submenu: &'a str,
        }
        let mut resolved: Vec<ResolvedBuiltin> = Vec::new();
        for (idx, (verb, label, flag, fo)) in super::BUILTIN_DEFS.iter().enumerate() {
            let ov = builtin_overrides.iter().find(|o| o.verb == *verb);
            let enabled = ov.map(|o| o.enabled).unwrap_or(true);
            if !enabled {
                continue;
            }
            // order = 0 means "use default position"; otherwise use user-assigned value.
            let order = ov
                .map(|o| o.order)
                .filter(|o| *o > 0)
                .unwrap_or((idx + 1) as u32);
            let submenu = ov.map(|o| o.submenu.as_str()).unwrap_or("");
            resolved.push(ResolvedBuiltin {
                verb,
                label,
                flag,
                files_only: *fo,
                order,
                submenu,
            });
        }
        // Stable sort by order, then keep original index for ties.
        resolved.sort_by_key(|r| r.order);

        let mut enabled_custom: Vec<&super::CustomMenuItem> = custom_items
            .iter()
            .filter(|it| !it.verb.is_empty() && !it.command.is_empty())
            .collect();
        enabled_custom.sort_by(|a, b| a.verb.cmp(&b.verb));

        // Explorer sorts cascading-submenu entries alphabetically by registry key name,
        // so the user-configured order is encoded as a zero-padded ordinal prefix on each
        // key. Layout mirrors the settings preview: top-level items first (built-ins in
        // configured order, then custom items), then second-level groups in order of
        // first appearance.
        fn take_slot(counter: &mut u32) -> u32 {
            *counter += 1;
            *counter
        }
        let mut slot = 0u32;

        let mut top_builtins: Vec<(String, &ResolvedBuiltin)> = Vec::new();
        for r in resolved.iter().filter(|r| r.submenu.is_empty()) {
            let s = take_slot(&mut slot);
            top_builtins.push((format!("{s:04}_{}", r.verb), r));
        }
        let mut top_customs: Vec<(String, &super::CustomMenuItem)> = Vec::new();
        for it in enabled_custom
            .iter()
            .filter(|it| it.submenu.trim().is_empty())
        {
            let s = take_slot(&mut slot);
            top_customs.push((format!("{s:04}_{}", it.verb), it));
        }

        // Group order: built-in groups in first-appearance order, then custom-only groups
        // alphabetically.
        let mut group_names: Vec<String> = Vec::new();
        for r in &resolved {
            if !r.submenu.is_empty() && !group_names.iter().any(|n| n == r.submenu) {
                group_names.push(r.submenu.to_string());
            }
        }
        let mut custom_groups: Vec<String> = Vec::new();
        for it in &enabled_custom {
            let sub = it.submenu.trim();
            if !sub.is_empty()
                && !group_names.iter().any(|n| n == sub)
                && !custom_groups.iter().any(|n| n == sub)
            {
                custom_groups.push(sub.to_string());
            }
        }
        custom_groups.sort();
        group_names.extend(custom_groups);

        let mut group_slots: HashMap<String, u32> = HashMap::new();
        for name in &group_names {
            group_slots.insert(name.clone(), take_slot(&mut slot));
        }

        // A group is hidden on folders only when every member is files-only.
        let mut group_all_files_only: HashMap<String, bool> = HashMap::new();
        for r in &resolved {
            if !r.submenu.is_empty() {
                group_all_files_only
                    .entry(r.submenu.to_string())
                    .and_modify(|all| *all &= r.files_only)
                    .or_insert(r.files_only);
            }
        }
        for it in &enabled_custom {
            let sub = it.submenu.trim();
            if !sub.is_empty() {
                group_all_files_only
                    .entry(sub.to_string())
                    .and_modify(|all| *all &= it.files_only)
                    .or_insert(it.files_only);
            }
        }

        // 2b. Top-level leaves.
        for (leaf_key, r) in top_builtins {
            let applies_to = if r.files_only { files_only } else { None };
            let command = if r.flag.is_empty() {
                format!("\"{gui}\" \"%1\"")
            } else {
                format!("\"{gui}\" {} \"%1\"", r.flag)
            };
            add_sub_verb(&sub, &leaf_key, r.label, &icon_val, &command, applies_to)?;
        }
        for (leaf_key, item) in top_customs {
            let leaf_icon = if item.icon.trim().is_empty() {
                icon_val.clone()
            } else {
                item.icon.clone()
            };
            let applies_to = if item.files_only { files_only } else { None };
            add_sub_verb(
                &sub,
                &leaf_key,
                &item.label,
                &leaf_icon,
                &item.command,
                applies_to,
            )?;
        }

        // 2c. Second-level cascading groups with ordered leaf keys.
        for name in &group_names {
            let group_key = format!(
                "{sub}\\{:04}_grp_{}",
                group_slots[name],
                sanitize_verb(name)
            );
            let group_icon = enabled_custom
                .iter()
                .find(|it| it.submenu.trim() == name.as_str() && !it.icon.trim().is_empty())
                .map(|it| it.icon.clone())
                .unwrap_or_else(|| icon_val.clone());
            set_reg_sz(&group_key, Some("MUIVerb"), name)?;
            set_reg_sz(&group_key, Some("Icon"), &group_icon)?;
            // Empty SubCommands marks this key as a cascading container.
            set_reg_sz(&group_key, Some("SubCommands"), "")?;
            if group_all_files_only
                .get(name.as_str())
                .copied()
                .unwrap_or(false)
            {
                set_reg_sz(&group_key, Some("AppliesTo"), files_only_expr)?;
            }

            let group_shell = format!("{group_key}\\shell");
            let mut leaf_slot = 0u32;
            for r in resolved.iter().filter(|r| r.submenu == name.as_str()) {
                let ls = take_slot(&mut leaf_slot);
                let applies_to = if r.files_only { files_only } else { None };
                let command = if r.flag.is_empty() {
                    format!("\"{gui}\" \"%1\"")
                } else {
                    format!("\"{gui}\" {} \"%1\"", r.flag)
                };
                add_sub_verb(
                    &group_shell,
                    &format!("{ls:04}_{}", r.verb),
                    r.label,
                    &icon_val,
                    &command,
                    applies_to,
                )?;
            }
            for item in enabled_custom
                .iter()
                .filter(|it| it.submenu.trim() == name.as_str())
            {
                let ls = take_slot(&mut leaf_slot);
                let leaf_icon = if item.icon.trim().is_empty() {
                    icon_val.clone()
                } else {
                    item.icon.clone()
                };
                let applies_to = if item.files_only { files_only } else { None };
                add_sub_verb(
                    &group_shell,
                    &format!("{ls:04}_{}", item.verb),
                    &item.label,
                    &leaf_icon,
                    &item.command,
                    applies_to,
                )?;
            }
        }

        // 3. ProgID & optional file associations
        write_progid(gui_exe)?;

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
        // Release default associations first so no extension is left pointing at the
        // ProgID we are about to delete.
        let _ = clear_default_archive_app();
        delete_tree(&format!("Software\\Classes\\CLSID\\{HYPERZIP_SHELL_CLSID}"));
        delete_tree("Software\\Classes\\*\\shell\\HyperZip");
        delete_tree("Software\\Classes\\Directory\\shell\\HyperZip");
        delete_tree("Software\\Classes\\AllFilesystemObjects\\shell\\HyperZip");
        delete_tree("Software\\Classes\\HyperZip.Archive");
        delete_tree(HYPERZIP_APP_REG_KEY);
        unsafe {
            SHChangeNotify(SHCNE_ASSOCCHANGED, SHCNF_IDLIST, None, None);
        }
        Ok(())
    }
}
