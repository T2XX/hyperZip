use super::layout::PreparedTarget;
use crate::security::ZipBombGuard;
use crate::types::CancelToken;
use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::ffi::{c_char, c_void, CStr, CString, OsString};
use std::fs::File;
use std::io::{Read, Seek, Write};
use std::os::windows::ffi::{OsStrExt, OsStringExt};
use std::path::{Path, PathBuf};
use std::slice;
use std::sync::Arc;

const FDINT_COPY_FILE: i32 = 2;
const FDINT_CLOSE_FILE_INFO: i32 = 3;
const FDINT_NEXT_CABINET: i32 = 4;

thread_local! {
    static FDI_ERROR: RefCell<Option<String>> = const { RefCell::new(None) };
}

fn set_fdi_error(msg: String) {
    FDI_ERROR.with(|slot| {
        if slot.borrow().is_none() {
            *slot.borrow_mut() = Some(msg);
        }
    });
}

fn take_fdi_error() -> Option<String> {
    FDI_ERROR.with(|slot| slot.borrow_mut().take())
}

#[repr(C)]
struct FdiErf {
    erf_oper: i32,
    erf_type: i32,
    f_error: i32,
}

#[repr(C)]
struct FdiNotification {
    cb: i32,
    psz1: *mut c_char,
    psz2: *mut c_char,
    psz3: *mut c_char,
    pv: *mut c_void,
    hf: isize,
    date: u16,
    time: u16,
    attribs: u16,
    set_id: u16,
    i_cabinet: u16,
    i_folder: u16,
    fdie: i32,
}

#[link(name = "kernel32")]
extern "system" {
    fn GetProcessHeap() -> *mut c_void;
    fn HeapAlloc(h_heap: *mut c_void, dw_flags: u32, dw_bytes: usize) -> *mut c_void;
    fn HeapFree(h_heap: *mut c_void, dw_flags: u32, lp_mem: *mut c_void) -> i32;
    fn MultiByteToWideChar(
        cp: u32,
        flags: u32,
        src: *const i8,
        src_len: i32,
        dst: *mut u16,
        dst_len: i32,
    ) -> i32;
    fn WideCharToMultiByte(
        cp: u32,
        flags: u32,
        src: *const u16,
        src_len: i32,
        dst: *mut i8,
        dst_len: i32,
        default_char: *const i8,
        used_default: *mut i32,
    ) -> i32;
}

fn ansi_to_wide(raw: &[u8]) -> OsString {
    unsafe {
        let needed = MultiByteToWideChar(
            0,
            0,
            raw.as_ptr() as *const i8,
            raw.len() as i32,
            std::ptr::null_mut(),
            0,
        );
        if needed <= 0 {
            return OsString::from(String::from_utf8_lossy(raw).as_ref());
        }
        let mut buf = vec![0u16; needed as usize];
        let written = MultiByteToWideChar(
            0,
            0,
            raw.as_ptr() as *const i8,
            raw.len() as i32,
            buf.as_mut_ptr(),
            needed,
        );
        if written <= 0 {
            return OsString::from(String::from_utf8_lossy(raw).as_ref());
        }
        OsString::from_wide(&buf[..written as usize])
    }
}

fn wide_to_ansi(path: &Path) -> Vec<u8> {
    let wide: Vec<u16> = path.as_os_str().encode_wide().collect();
    unsafe {
        let needed = WideCharToMultiByte(
            0,
            0,
            wide.as_ptr(),
            wide.len() as i32,
            std::ptr::null_mut(),
            0,
            std::ptr::null(),
            std::ptr::null_mut(),
        );
        if needed <= 0 {
            return path.to_string_lossy().as_bytes().to_vec();
        }
        let mut buf = vec![0i8; needed as usize];
        let written = WideCharToMultiByte(
            0,
            0,
            wide.as_ptr(),
            wide.len() as i32,
            buf.as_mut_ptr(),
            needed,
            std::ptr::null(),
            std::ptr::null_mut(),
        );
        if written <= 0 {
            return path.to_string_lossy().as_bytes().to_vec();
        }
        buf[..written as usize].iter().map(|b| *b as u8).collect()
    }
}

enum FdiHandle {
    Input(File),
    Output {
        file: Option<File>,
        path: PathBuf,
        label: String,
        entry_written: u64,
        guard: Arc<ZipBombGuard>,
        committed: bool,
    },
}

impl Drop for FdiHandle {
    fn drop(&mut self) {
        if let FdiHandle::Output {
            file,
            path,
            committed,
            ..
        } = self
        {
            if !*committed {
                drop(file.take());
                let _ = std::fs::remove_file(path);
            }
        }
    }
}

unsafe extern "C" fn pfn_alloc(cb: u32) -> *mut c_void {
    HeapAlloc(GetProcessHeap(), 0, (cb.max(1)) as usize)
}

unsafe extern "C" fn pfn_free(p: *mut c_void) {
    if !p.is_null() {
        let _ = HeapFree(GetProcessHeap(), 0, p);
    }
}

unsafe extern "C" fn pfn_open(psz_file: *const c_char, _oflag: i32, _pmode: i32) -> isize {
    if psz_file.is_null() {
        return -1;
    }
    let bytes = CStr::from_ptr(psz_file).to_bytes();
    if bytes == b"*" {
        return match tempfile::tempfile() {
            Ok(f) => Box::into_raw(Box::new(FdiHandle::Input(f))) as isize,
            Err(e) => {
                set_fdi_error(format!("FDI temp spill file error: {e}"));
                -1
            }
        };
    }
    let path = PathBuf::from(ansi_to_wide(bytes));
    match File::open(&path) {
        Ok(f) => Box::into_raw(Box::new(FdiHandle::Input(f))) as isize,
        Err(e) => {
            set_fdi_error(format!("Open CAB '{}' failed: {e}", path.display()));
            -1
        }
    }
}

unsafe extern "C" fn pfn_read(hf: isize, pv: *mut c_void, cb: u32) -> u32 {
    if hf <= 0 || pv.is_null() || cb == 0 {
        return 0;
    }
    let handle = &mut *(hf as *mut FdiHandle);
    let FdiHandle::Input(file) = handle else {
        return 0;
    };
    file.read(slice::from_raw_parts_mut(pv as *mut u8, cb as usize))
        .unwrap_or(0) as u32
}

unsafe extern "C" fn pfn_write(hf: isize, pv: *const c_void, cb: u32) -> u32 {
    if hf <= 0 || pv.is_null() || cb == 0 {
        return 0;
    }
    let handle = &mut *(hf as *mut FdiHandle);
    let FdiHandle::Output {
        file,
        label,
        entry_written,
        guard,
        ..
    } = handle
    else {
        return 0;
    };
    let Some(file) = file.as_mut() else {
        return 0;
    };
    let n = match file.write(slice::from_raw_parts(pv as *const u8, cb as usize)) {
        Ok(n) => n,
        Err(e) => {
            set_fdi_error(format!("Write '{label}' failed: {e}"));
            return 0;
        }
    };
    if n > 0 {
        if guard
            .record_written_bytes(label, n as u64, entry_written.saturating_add(n as u64), 0)
            .is_err()
        {
            set_fdi_error(format!(
                "Security limit exceeded while extracting '{label}'"
            ));
            return 0;
        }
        *entry_written += n as u64;
    }
    n as u32
}

unsafe extern "C" fn pfn_close(hf: isize) -> i32 {
    if hf <= 0 {
        return 0;
    }
    drop(Box::from_raw(hf as *mut FdiHandle));
    0
}

unsafe extern "C" fn pfn_seek(hf: isize, dist: i32, seektype: i32) -> i32 {
    if hf <= 0 {
        return -1;
    }
    let handle = &mut *(hf as *mut FdiHandle);
    let file = match handle {
        FdiHandle::Input(f) => f,
        FdiHandle::Output { file: Some(f), .. } => f,
        _ => return -1,
    };
    let from = match seektype {
        0 => std::io::SeekFrom::Start(dist as u32 as u64),
        1 => std::io::SeekFrom::Current(dist as i64),
        2 => std::io::SeekFrom::End(dist as i64),
        _ => return -1,
    };
    match file.seek(from) {
        Ok(pos) if pos <= i32::MAX as u64 => pos as i32,
        _ => -1,
    }
}

type FdiNotifyFn = unsafe extern "C" fn(i32, *mut FdiNotification) -> isize;

#[link(name = "cabinet")]
extern "C" {
    fn FDICreate(
        alloc: unsafe extern "C" fn(u32) -> *mut c_void,
        free: unsafe extern "C" fn(*mut c_void),
        open: unsafe extern "C" fn(*const c_char, i32, i32) -> isize,
        read: unsafe extern "C" fn(isize, *mut c_void, u32) -> u32,
        write: unsafe extern "C" fn(isize, *const c_void, u32) -> u32,
        close: unsafe extern "C" fn(isize) -> i32,
        seek: unsafe extern "C" fn(isize, i32, i32) -> i32,
        cpu_type: i32,
        erf: *mut FdiErf,
    ) -> *mut c_void;
    fn FDICopy(
        hfdi: *mut c_void,
        cab_name: *const c_char,
        cab_path: *const c_char,
        flags: i32,
        notify: FdiNotifyFn,
        decrypt: *const c_void,
        user: *mut c_void,
    ) -> i32;
    fn FDIDestroy(hfdi: *mut c_void) -> i32;
}

pub struct OutTarget {
    pub cab_key: String,
    pub out_path: PathBuf,
    pub label: String,
}

pub struct NotifyContext {
    pub by_cab: HashMap<String, usize>,
    pub targets: Vec<OutTarget>,
    pub completed: Vec<bool>,
    pub active_target: Option<usize>,
    pub chain_dir: PathBuf,
    pub guard: Arc<ZipBombGuard>,
    pub cancel: CancelToken,
    pub error: Option<String>,
}

unsafe extern "C" fn notify_cb(kind: i32, pfdin: *mut FdiNotification) -> isize {
    if pfdin.is_null() {
        return -1;
    }
    let n = &mut *pfdin;
    let ctx = &mut *(n.pv as *mut NotifyContext);
    match kind {
        FDINT_COPY_FILE => {
            if ctx.cancel.is_cancelled() {
                ctx.error = Some("Operation cancelled".to_string());
                return -1;
            }
            if n.psz1.is_null() {
                return 0;
            }
            let cab_name = String::from_utf8_lossy(CStr::from_ptr(n.psz1).to_bytes()).to_string();
            let Some(&idx) = ctx.by_cab.get(&cab_name.to_ascii_lowercase()) else {
                return 0;
            };
            if ctx.completed[idx] || ctx.active_target.is_some() {
                return 0;
            }
            let target = &ctx.targets[idx];
            if let Some(parent) = target.out_path.parent() {
                if let Err(e) = std::fs::create_dir_all(parent) {
                    set_fdi_error(format!(
                        "Create directory '{}' failed: {e}",
                        parent.display()
                    ));
                    ctx.error = Some(format!(
                        "Create output directory for '{}' failed: {e}",
                        target.label
                    ));
                    return -1;
                }
            }
            match File::create(&target.out_path) {
                Ok(file) => {
                    let handle = Box::new(FdiHandle::Output {
                        file: Some(file),
                        path: target.out_path.clone(),
                        label: target.label.clone(),
                        entry_written: 0,
                        guard: ctx.guard.clone(),
                        committed: false,
                    });
                    ctx.active_target = Some(idx);
                    Box::into_raw(handle) as isize
                }
                Err(e) => {
                    ctx.error = Some(format!("Create '{}' failed: {e}", target.label));
                    -1
                }
            }
        }
        FDINT_CLOSE_FILE_INFO => {
            let hf = n.hf;
            if hf > 0 {
                let mut boxed = Box::from_raw(hf as *mut FdiHandle);
                if let FdiHandle::Output {
                    file, committed, ..
                } = &mut *boxed
                {
                    if let Some(f) = file.as_mut() {
                        if let Err(e) = f.flush() {
                            set_fdi_error(format!("Flush output failed: {e}"));
                            return -1;
                        }
                    }
                    *committed = true;
                }
                drop(boxed);
            }
            if let Some(idx) = ctx.active_target.take() {
                ctx.completed[idx] = true;
            }
            1
        }
        FDINT_NEXT_CABINET => {
            if n.psz3.is_null() {
                return -1;
            }
            let mut dir = wide_to_ansi(&ctx.chain_dir);
            if !dir.ends_with(b"\\") {
                dir.push(b'\\');
            }
            if dir.len() > 255 {
                ctx.error = Some("Continuation CAB directory path is too long".to_string());
                return -1;
            }
            let buf = slice::from_raw_parts_mut(n.psz3 as *mut u8, 256);
            buf.fill(0);
            buf[..dir.len()].copy_from_slice(&dir);
            0
        }
        _ => 0,
    }
}

pub fn extract_cab_fdi(
    cab_disk_path: &Path,
    primaries: &[OutTarget],
    guard: Arc<ZipBombGuard>,
    cancel: CancelToken,
    chain_dir: &Path,
) -> (Vec<bool>, Option<String>) {
    take_fdi_error();
    let mut erf = FdiErf {
        erf_oper: 0,
        erf_type: 0,
        f_error: 0,
    };
    unsafe {
        let hfdi = FDICreate(
            pfn_alloc, pfn_free, pfn_open, pfn_read, pfn_write, pfn_close, pfn_seek, -1, &mut erf,
        );
        if hfdi.is_null() {
            let err = take_fdi_error()
                .unwrap_or_else(|| format!("FDICreate failed (code {})", erf.erf_oper));
            return (vec![false; primaries.len()], Some(err));
        }

        let mut by_cab = HashMap::new();
        for (i, t) in primaries.iter().enumerate() {
            by_cab.entry(t.cab_key.clone()).or_insert(i);
        }
        let mut ctx = NotifyContext {
            by_cab,
            targets: primaries
                .iter()
                .map(|t| OutTarget {
                    cab_key: t.cab_key.clone(),
                    out_path: t.out_path.clone(),
                    label: t.label.clone(),
                })
                .collect(),
            completed: vec![false; primaries.len()],
            active_target: None,
            chain_dir: chain_dir.to_path_buf(),
            guard,
            cancel,
            error: None,
        };

        let cab_name = cab_disk_path.file_name().unwrap_or_default();
        let cab_path = cab_disk_path.parent().unwrap_or_else(|| Path::new("."));
        let name_bytes = wide_to_ansi(Path::new(cab_name));
        let mut path_bytes = wide_to_ansi(cab_path);
        if !path_bytes.ends_with(b"\\") {
            path_bytes.push(b'\\');
        }
        let name_c = CString::new(name_bytes).ok();
        let path_c = CString::new(path_bytes).ok();

        let ok = match (&name_c, &path_c) {
            (Some(name_c), Some(path_c)) => FDICopy(
                hfdi,
                name_c.as_ptr(),
                path_c.as_ptr(),
                0,
                notify_cb,
                std::ptr::null(),
                &mut ctx as *mut NotifyContext as *mut c_void,
            ),
            _ => 0,
        };
        FDIDestroy(hfdi);

        let mut err = ctx.error.or_else(take_fdi_error);
        if ok == 0 && err.is_none() {
            err = Some(format!("FDICopy failed (error code {})", erf.erf_oper));
        }
        if ctx.cancel.is_cancelled() {
            err = Some("Operation cancelled".to_string());
        }
        (ctx.completed, err)
    }
}

#[cfg(windows)]
pub(super) fn run_fdi_pass(
    cab_disk_path: &Path,
    prepared: &[PreparedTarget],
    guard: &Arc<ZipBombGuard>,
    cancel: &CancelToken,
    completed: &mut [bool],
) {
    let mut primary_indices = Vec::new();
    let mut primaries = Vec::new();
    let mut seen = HashSet::new();
    for (idx, item) in prepared.iter().enumerate() {
        let key = item.cab_entry_name.to_ascii_lowercase();
        if seen.insert(key.clone()) {
            primary_indices.push(idx);
            primaries.push(OutTarget {
                cab_key: key,
                out_path: item.out_path.clone(),
                label: item.label.clone(),
            });
        }
    }
    let chain_dir = cab_disk_path.parent().unwrap_or_else(|| Path::new("."));
    let (prim_completed, _fdi_err) = extract_cab_fdi(
        cab_disk_path,
        &primaries,
        guard.clone(),
        cancel.clone(),
        chain_dir,
    );
    for (pidx, &target_idx) in primary_indices.iter().enumerate() {
        if prim_completed.get(pidx).copied().unwrap_or(false) {
            completed[target_idx] = true;
        }
    }
}
