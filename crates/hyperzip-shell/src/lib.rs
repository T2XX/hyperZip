//! Windows 11 Modern Context Menu Shell Extension (`hyperzip-shell.dll`) (PRD Section 4.4.1).
//!
//! Implements `IExplorerCommand`, `IEnumExplorerCommand`, and `IClassFactory` in pure Rust
//! using `windows-rs` so HyperZip appears natively in the Windows 11 top-level right-click menu
//! without requiring "Show more options".

#![cfg(windows)]

use std::ffi::c_void;
use std::path::PathBuf;
use std::process::Command;
use std::sync::atomic::{AtomicUsize, Ordering};
use windows::core::{implement, Error, Interface, GUID, HRESULT, PWSTR};
use windows::Win32::Foundation::{
    BOOL, CLASS_E_CLASSNOTAVAILABLE, E_NOINTERFACE, E_POINTER, HMODULE, S_FALSE, S_OK,
};
use windows::Win32::System::Com::{CoTaskMemAlloc, IBindCtx, IClassFactory, IClassFactory_Impl};
use windows::Win32::System::LibraryLoader::{
    GetModuleFileNameW, GetModuleHandleExW, GET_MODULE_HANDLE_EX_FLAG_FROM_ADDRESS,
    GET_MODULE_HANDLE_EX_FLAG_UNCHANGED_REFCOUNT,
};
use windows::Win32::UI::Shell::{
    IEnumExplorerCommand, IEnumExplorerCommand_Impl, IExplorerCommand, IExplorerCommand_Impl,
    IShellItemArray, ECF_DEFAULT, ECF_HASSUBCOMMANDS, ECS_ENABLED, SIGDN_FILESYSPATH,
};

/// COM CLSID matching `hyperzip_win::shell_reg::HYPERZIP_SHELL_CLSID`:
/// `{8D4A3F12-6C9E-4B21-9A55-7E2F0C8B1D90}`
const CLSID_HYPERZIP_COMMAND: GUID = GUID::from_u128(0x8D4A3F12_6C9E_4B21_9A55_7E2F0C8B1D90);

static DLL_REF_COUNT: AtomicUsize = AtomicUsize::new(0);

fn alloc_co_pwstr(text: &str) -> windows::core::Result<PWSTR> {
    let utf16: Vec<u16> = text.encode_utf16().chain(std::iter::once(0)).collect();
    let byte_len = utf16.len() * std::mem::size_of::<u16>();
    unsafe {
        let mem = CoTaskMemAlloc(byte_len) as *mut u16;
        if mem.is_null() {
            return Err(Error::from_win32());
        }
        std::ptr::copy_nonoverlapping(utf16.as_ptr(), mem, utf16.len());
        Ok(PWSTR(mem))
    }
}

fn dll_directory() -> PathBuf {
    unsafe {
        let mut hmod = HMODULE::default();
        let ok = GetModuleHandleExW(
            GET_MODULE_HANDLE_EX_FLAG_FROM_ADDRESS | GET_MODULE_HANDLE_EX_FLAG_UNCHANGED_REFCOUNT,
            windows::core::PCWSTR(dll_directory as *const u16),
            &mut hmod,
        );
        if ok.is_ok() {
            let mut buf = [0u16; 1024];
            let len = GetModuleFileNameW(hmod, &mut buf) as usize;
            if len > 0 {
                let path = PathBuf::from(String::from_utf16_lossy(&buf[..len]));
                if let Some(dir) = path.parent() {
                    return dir.to_path_buf();
                }
            }
        }
    }
    PathBuf::from(".")
}

fn gui_exe_path() -> PathBuf {
    // 1. Prefer the executable registered by the GUI's shell-integration installer.
    if let Some(registered) = hyperzip_win::shell_reg::query_active_exe() {
        if registered.exists() {
            return registered;
        }
    }
    // 2. Fallback to sibling executables next to hyperzip_shell.dll.
    let dir = dll_directory();
    for name in ["HyperZip.exe", "hyperzip.exe"] {
        let candidate = dir.join(name);
        if candidate.exists() {
            return candidate;
        }
    }
    dir.join("HyperZip.exe")
}

fn extract_selected_paths(psiitemarray: Option<&IShellItemArray>) -> Vec<PathBuf> {
    let mut paths = Vec::new();
    let Some(arr) = psiitemarray else {
        return paths;
    };
    unsafe {
        let count = arr.GetCount().unwrap_or(0);
        for i in 0..count {
            if let Ok(item) = arr.GetItemAt(i) {
                if let Ok(pwstr) = item.GetDisplayName(SIGDN_FILESYSPATH) {
                    if let Ok(s) = pwstr.to_string() {
                        paths.push(PathBuf::from(s));
                    }
                    windows::Win32::System::Com::CoTaskMemFree(Some(pwstr.0 as *const c_void));
                }
            }
        }
    }
    paths
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum ShellLang {
    ZhCn,
    EnUs,
    JaJp,
}

/// Extract the `"language"` value from `hyperzip.json` without pulling in `serde_json`
/// (keeps `hyperzip_shell.dll` minimal).
fn parse_language_from_json(text: &str) -> Option<ShellLang> {
    let key_idx = text.find("\"language\"")?;
    let after_key = &text[key_idx + "\"language\"".len()..];
    let colon_idx = after_key.find(':')?;
    let after_colon = after_key[colon_idx + 1..].trim_start();
    let rest = after_colon.strip_prefix('"')?;
    let end_quote = rest.find('"')?;
    let val = rest[..end_quote].trim().to_ascii_lowercase();
    match val.as_str() {
        "zh-cn" | "zh_cn" | "zh" => Some(ShellLang::ZhCn),
        "en-us" | "en_us" | "en" => Some(ShellLang::EnUs),
        "ja-jp" | "ja_jp" | "ja" => Some(ShellLang::JaJp),
        _ => None,
    }
}

fn detect_shell_language() -> ShellLang {
    let mut candidates = Vec::with_capacity(3);
    let gui_path = gui_exe_path();
    if let Some(dir) = gui_path.parent() {
        candidates.push(dir.join("hyperzip.json"));
    }
    let dll_dir = dll_directory();
    candidates.push(dll_dir.join("hyperzip.json"));
    if let Ok(appdata) = std::env::var("APPDATA") {
        candidates.push(
            PathBuf::from(appdata)
                .join("HyperZip")
                .join("hyperzip.json"),
        );
    }
    for path in candidates {
        if let Ok(text) = std::fs::read_to_string(&path) {
            if let Some(lang) = parse_language_from_json(&text) {
                return lang;
            }
        }
    }
    ShellLang::ZhCn
}

#[derive(Clone, Copy)]
enum SubAction {
    SmartExtract,
    ExtractEach,
    Convert7z,
    ConvertTarZst,
    AddZip,
    AddEachZip,
    Add7z,
    VerifyHash,
    OpenGui,
}

impl SubAction {
    fn title(&self, paths: &[PathBuf]) -> String {
        let lang = detect_shell_language();
        let label_name = if paths.len() > 1 {
            paths
                .first()
                .and_then(|p| p.parent())
                .and_then(|p| p.file_name())
                .and_then(|s| s.to_str())
                .filter(|s| !s.is_empty())
                .unwrap_or("archive")
        } else {
            paths
                .first()
                .and_then(|p| {
                    if p.is_dir() {
                        p.file_name()
                    } else {
                        p.file_stem().or_else(|| p.file_name())
                    }
                })
                .and_then(|s| s.to_str())
                .filter(|s| !s.is_empty())
                .unwrap_or("archive")
        };
        match (self, lang) {
            (Self::SmartExtract, ShellLang::ZhCn) => "智能解压到此处 (Smart Extract)".to_string(),
            (Self::SmartExtract, ShellLang::EnUs) => "Smart Extract Here".to_string(),
            (Self::SmartExtract, ShellLang::JaJp) => "ここにスマート展開".to_string(),

            (Self::ExtractEach, ShellLang::ZhCn) => "分别解压到同名文件夹".to_string(),
            (Self::ExtractEach, ShellLang::EnUs) => "Extract Each to Folder".to_string(),
            (Self::ExtractEach, ShellLang::JaJp) => "それぞれ同名フォルダに展開".to_string(),

            (Self::Convert7z, ShellLang::ZhCn) => "批量转换为 .7z".to_string(),
            (Self::Convert7z, ShellLang::EnUs) => "Convert to .7z (Batch)".to_string(),
            (Self::Convert7z, ShellLang::JaJp) => ".7z に一括変換".to_string(),

            (Self::ConvertTarZst, ShellLang::ZhCn) => "批量转换为 .tar.zst".to_string(),
            (Self::ConvertTarZst, ShellLang::EnUs) => "Convert to .tar.zst (Batch)".to_string(),
            (Self::ConvertTarZst, ShellLang::JaJp) => ".tar.zst に一括変換".to_string(),

            (Self::AddZip, ShellLang::ZhCn) => format!("添加到 \"{label_name}.zip\""),
            (Self::AddZip, ShellLang::EnUs) => format!("Add to \"{label_name}.zip\""),
            (Self::AddZip, ShellLang::JaJp) => format!("\"{label_name}.zip\" に追加"),

            (Self::AddEachZip, ShellLang::ZhCn) => "分别压缩为独立 .zip".to_string(),
            (Self::AddEachZip, ShellLang::EnUs) => "Compress Each to Separate .zip".to_string(),
            (Self::AddEachZip, ShellLang::JaJp) => "それぞれ個別の .zip に圧縮".to_string(),

            (Self::Add7z, ShellLang::ZhCn) => format!("添加到 \"{label_name}.7z\" (极限压缩)"),
            (Self::Add7z, ShellLang::EnUs) => format!("Add to \"{label_name}.7z\" (Ultra)"),
            (Self::Add7z, ShellLang::JaJp) => format!("\"{label_name}.7z\" に追加 (最高圧縮)"),

            (Self::VerifyHash, ShellLang::ZhCn) => "校验哈希 (BLAKE3 / SHA-256)".to_string(),
            (Self::VerifyHash, ShellLang::EnUs) => "Verify Hash (BLAKE3 / SHA-256)".to_string(),
            (Self::VerifyHash, ShellLang::JaJp) => "ハッシュ検証 (BLAKE3 / SHA-256)".to_string(),

            (Self::OpenGui, ShellLang::ZhCn) => "用 HyperZip 打开".to_string(),
            (Self::OpenGui, ShellLang::EnUs) => "Open with HyperZip".to_string(),
            (Self::OpenGui, ShellLang::JaJp) => "HyperZip で開く".to_string(),
        }
    }

    fn guid(&self) -> GUID {
        match self {
            Self::SmartExtract => GUID::from_u128(0x8D4A3F12_6C9E_4B21_9A55_7E2F0C8B1D91),
            Self::ExtractEach => GUID::from_u128(0x8D4A3F12_6C9E_4B21_9A55_7E2F0C8B1D97),
            Self::Convert7z => GUID::from_u128(0x8D4A3F12_6C9E_4B21_9A55_7E2F0C8B1D9A),
            Self::ConvertTarZst => GUID::from_u128(0x8D4A3F12_6C9E_4B21_9A55_7E2F0C8B1D9B),
            Self::AddZip => GUID::from_u128(0x8D4A3F12_6C9E_4B21_9A55_7E2F0C8B1D93),
            Self::AddEachZip => GUID::from_u128(0x8D4A3F12_6C9E_4B21_9A55_7E2F0C8B1D98),
            Self::Add7z => GUID::from_u128(0x8D4A3F12_6C9E_4B21_9A55_7E2F0C8B1D94),
            Self::VerifyHash => GUID::from_u128(0x8D4A3F12_6C9E_4B21_9A55_7E2F0C8B1D95),
            Self::OpenGui => GUID::from_u128(0x8D4A3F12_6C9E_4B21_9A55_7E2F0C8B1D96),
        }
    }

    fn execute(&self, paths: &[PathBuf]) {
        if paths.is_empty() {
            return;
        }
        // Prefer standalone GUI executable (zero console black box); fallback to lowercase name
        let gui = gui_exe_path();
        let mut cmd = Command::new(&gui);

        match self {
            Self::SmartExtract => {
                // Pass all selected archives in a single process so GUI queues/batches them
                // cleanly instead of spawning N separate windows.
                cmd.arg("--smart-extract").args(paths);
            }
            Self::ExtractEach => {
                cmd.arg("--extract-each").args(paths);
            }
            Self::Convert7z => {
                cmd.arg("--convert-to-7z").args(paths);
            }
            Self::ConvertTarZst => {
                cmd.arg("--convert-to-tar-zst").args(paths);
            }
            Self::AddZip => {
                cmd.arg("--add-zip").args(paths);
            }
            Self::AddEachZip => {
                cmd.arg("--add-each-zip").args(paths);
            }
            Self::Add7z => {
                cmd.arg("--add-7z").args(paths);
            }
            Self::VerifyHash => {
                cmd.arg("--hash").args(paths);
            }
            Self::OpenGui => {
                cmd.args(paths);
            }
        }
        let _ = cmd.spawn();
    }
}

#[implement(IExplorerCommand)]
struct HyperZipLeafCommand {
    action: SubAction,
}

impl IExplorerCommand_Impl for HyperZipLeafCommand_Impl {
    fn GetTitle(&self, psiitemarray: Option<&IShellItemArray>) -> windows::core::Result<PWSTR> {
        let paths = extract_selected_paths(psiitemarray);
        alloc_co_pwstr(&self.action.title(&paths))
    }

    fn GetIcon(&self, _psiitemarray: Option<&IShellItemArray>) -> windows::core::Result<PWSTR> {
        let gui = gui_exe_path();
        alloc_co_pwstr(&format!("{},0", gui.display()))
    }

    fn GetToolTip(&self, _psiitemarray: Option<&IShellItemArray>) -> windows::core::Result<PWSTR> {
        alloc_co_pwstr("HyperZip Native Archiver")
    }

    fn GetCanonicalName(&self) -> windows::core::Result<GUID> {
        Ok(self.action.guid())
    }

    fn GetState(
        &self,
        _psiitemarray: Option<&IShellItemArray>,
        _foktobeslow: BOOL,
    ) -> windows::core::Result<u32> {
        Ok(ECS_ENABLED.0 as u32)
    }

    fn Invoke(
        &self,
        psiitemarray: Option<&IShellItemArray>,
        _pbc: Option<&IBindCtx>,
    ) -> windows::core::Result<()> {
        let paths = extract_selected_paths(psiitemarray);
        self.action.execute(&paths);
        Ok(())
    }

    fn GetFlags(&self) -> windows::core::Result<u32> {
        Ok(ECF_DEFAULT.0 as u32)
    }

    fn EnumSubCommands(&self) -> windows::core::Result<IEnumExplorerCommand> {
        Err(Error::from(E_NOINTERFACE))
    }
}

#[implement(IEnumExplorerCommand)]
struct HyperZipSubCommandEnum {
    commands: Vec<IExplorerCommand>,
    pos: AtomicUsize,
}

impl IEnumExplorerCommand_Impl for HyperZipSubCommandEnum_Impl {
    fn Next(
        &self,
        celt: u32,
        puiexplorercommand: *mut Option<IExplorerCommand>,
        pceltfetched: *mut u32,
    ) -> HRESULT {
        if puiexplorercommand.is_null() {
            return E_POINTER;
        }
        let mut fetched = 0u32;
        for i in 0..celt {
            let idx = self.pos.fetch_add(1, Ordering::SeqCst);
            if idx >= self.commands.len() {
                break;
            }
            unsafe {
                *puiexplorercommand.add(i as usize) = Some(self.commands[idx].clone());
            }
            fetched += 1;
        }
        if !pceltfetched.is_null() {
            unsafe {
                *pceltfetched = fetched;
            }
        }
        if fetched == celt {
            S_OK
        } else {
            S_FALSE
        }
    }

    fn Skip(&self, celt: u32) -> windows::core::Result<()> {
        let prev = self.pos.fetch_add(celt as usize, Ordering::SeqCst);
        if prev + (celt as usize) <= self.commands.len() {
            Ok(())
        } else {
            Err(Error::from(S_FALSE))
        }
    }

    fn Reset(&self) -> windows::core::Result<()> {
        self.pos.store(0, Ordering::SeqCst);
        Ok(())
    }

    fn Clone(&self) -> windows::core::Result<IEnumExplorerCommand> {
        let cloned = HyperZipSubCommandEnum {
            commands: self.commands.clone(),
            pos: AtomicUsize::new(self.pos.load(Ordering::SeqCst)),
        };
        Ok(cloned.into())
    }
}

#[implement(IExplorerCommand)]
struct HyperZipRootCommand;

impl IExplorerCommand_Impl for HyperZipRootCommand_Impl {
    fn GetTitle(&self, _psiitemarray: Option<&IShellItemArray>) -> windows::core::Result<PWSTR> {
        alloc_co_pwstr("HyperZip")
    }

    fn GetIcon(&self, _psiitemarray: Option<&IShellItemArray>) -> windows::core::Result<PWSTR> {
        let gui = gui_exe_path();
        alloc_co_pwstr(&format!("{},0", gui.display()))
    }

    fn GetToolTip(&self, _psiitemarray: Option<&IShellItemArray>) -> windows::core::Result<PWSTR> {
        alloc_co_pwstr("HyperZip - High-Performance Multi-Format Archiver")
    }

    fn GetCanonicalName(&self) -> windows::core::Result<GUID> {
        Ok(CLSID_HYPERZIP_COMMAND)
    }

    fn GetState(
        &self,
        _psiitemarray: Option<&IShellItemArray>,
        _foktobeslow: BOOL,
    ) -> windows::core::Result<u32> {
        Ok(ECS_ENABLED.0 as u32)
    }

    fn Invoke(
        &self,
        _psiitemarray: Option<&IShellItemArray>,
        _pbc: Option<&IBindCtx>,
    ) -> windows::core::Result<()> {
        Ok(())
    }

    fn GetFlags(&self) -> windows::core::Result<u32> {
        Ok(ECF_HASSUBCOMMANDS.0 as u32)
    }

    fn EnumSubCommands(&self) -> windows::core::Result<IEnumExplorerCommand> {
        let commands: Vec<IExplorerCommand> = [
            SubAction::SmartExtract,
            SubAction::ExtractEach,
            SubAction::Convert7z,
            SubAction::ConvertTarZst,
            SubAction::AddZip,
            SubAction::AddEachZip,
            SubAction::Add7z,
            SubAction::VerifyHash,
            SubAction::OpenGui,
        ]
        .into_iter()
        .map(|action| HyperZipLeafCommand { action }.into())
        .collect();

        Ok(HyperZipSubCommandEnum {
            commands,
            pos: AtomicUsize::new(0),
        }
        .into())
    }
}

#[implement(IClassFactory)]
struct HyperZipClassFactory;

impl IClassFactory_Impl for HyperZipClassFactory_Impl {
    fn CreateInstance(
        &self,
        punkouter: Option<&windows::core::IUnknown>,
        riid: *const GUID,
        ppvobject: *mut *mut c_void,
    ) -> windows::core::Result<()> {
        if ppvobject.is_null() {
            return Err(Error::from(E_POINTER));
        }
        if punkouter.is_some() {
            return Err(Error::from(E_NOINTERFACE));
        }
        let cmd: IExplorerCommand = HyperZipRootCommand.into();
        unsafe { cmd.query(riid, ppvobject).ok() }
    }

    fn LockServer(&self, flock: BOOL) -> windows::core::Result<()> {
        if flock.as_bool() {
            DLL_REF_COUNT.fetch_add(1, Ordering::SeqCst);
        } else {
            DLL_REF_COUNT.fetch_sub(1, Ordering::SeqCst);
        }
        Ok(())
    }
}

/// # Safety
/// Must be called by the Windows COM runtime with valid (or null-checked) `rclsid`, `riid`, and `ppv` pointers.
#[no_mangle]
pub unsafe extern "system" fn DllGetClassObject(
    rclsid: *const GUID,
    riid: *const GUID,
    ppv: *mut *mut c_void,
) -> HRESULT {
    if ppv.is_null() || rclsid.is_null() || riid.is_null() {
        return E_POINTER;
    }
    *ppv = std::ptr::null_mut();
    if *rclsid != CLSID_HYPERZIP_COMMAND {
        return CLASS_E_CLASSNOTAVAILABLE;
    }
    let factory: IClassFactory = HyperZipClassFactory.into();
    factory.query(riid, ppv)
}

/// # Safety
/// Must be called by the Windows COM runtime to query whether the DLL can be unloaded.
#[no_mangle]
pub unsafe extern "system" fn DllCanUnloadNow() -> HRESULT {
    if DLL_REF_COUNT.load(Ordering::SeqCst) == 0 {
        S_OK
    } else {
        S_FALSE
    }
}

/// # Safety
/// Must be called by `regsvr32` or the Windows COM registration host.
#[no_mangle]
pub unsafe extern "system" fn DllRegisterServer() -> HRESULT {
    let dir = dll_directory();
    let gui = gui_exe_path();
    let cli = dir.join("hzip.exe");
    let dll = dir.join("hyperzip_shell.dll");
    match hyperzip_win::shell_reg::register_shell_integration(
        &gui,
        &cli,
        Some(&dll),
        false,
        &[],
        &[],
    ) {
        Ok(()) => S_OK,
        Err(_) => windows::Win32::Foundation::E_FAIL,
    }
}

/// # Safety
/// Must be called by `regsvr32` or the Windows COM registration host.
#[no_mangle]
pub unsafe extern "system" fn DllUnregisterServer() -> HRESULT {
    match hyperzip_win::shell_reg::unregister_shell_integration() {
        Ok(()) => S_OK,
        Err(_) => windows::Win32::Foundation::E_FAIL,
    }
}
