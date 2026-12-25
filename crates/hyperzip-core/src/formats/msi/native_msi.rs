use super::tables::MsiTableRows;
use std::os::windows::ffi::OsStrExt;
use std::path::Path;

type Handle = u32;
const ERROR_SUCCESS: u32 = 0;
const ERROR_NO_MORE_ITEMS: u32 = 259;
const ERROR_MORE_DATA: u32 = 234;

#[link(name = "msi")]
extern "system" {
    fn MsiOpenDatabaseW(path: *const u16, persist: *const u16, db: *mut Handle) -> u32;
    fn MsiDatabaseOpenViewW(db: Handle, query: *const u16, view: *mut Handle) -> u32;
    fn MsiViewExecute(view: Handle, record: Handle) -> u32;
    fn MsiViewFetch(view: Handle, record: *mut Handle) -> u32;
    fn MsiRecordGetStringW(record: Handle, field: u32, buf: *mut u16, len: *mut u32) -> u32;
    fn MsiCloseHandle(handle: Handle) -> u32;
}

struct MsiHandle(Handle);
impl Drop for MsiHandle {
    fn drop(&mut self) {
        unsafe {
            MsiCloseHandle(self.0);
        }
    }
}

fn wide(s: &str) -> Vec<u16> {
    std::ffi::OsStr::new(s)
        .encode_wide()
        .chain(std::iter::once(0))
        .collect()
}

fn field_string(record: Handle, field: u32) -> Option<String> {
    let mut buf = vec![0u16; 1024];
    let mut len = (buf.len() - 1) as u32;
    let mut rc = unsafe { MsiRecordGetStringW(record, field, buf.as_mut_ptr(), &mut len) };
    if rc == ERROR_MORE_DATA {
        buf.resize(len as usize + 1, 0);
        len = (buf.len() - 1) as u32;
        rc = unsafe { MsiRecordGetStringW(record, field, buf.as_mut_ptr(), &mut len) };
    }
    if rc != ERROR_SUCCESS {
        return None;
    }
    Some(String::from_utf16_lossy(
        &buf[..(len as usize).min(buf.len())],
    ))
}

fn query(db: Handle, sql: &str, cols: usize) -> Option<Vec<Vec<String>>> {
    let sql_w = wide(sql);
    let mut view = 0u32;
    if unsafe { MsiDatabaseOpenViewW(db, sql_w.as_ptr(), &mut view) } != ERROR_SUCCESS {
        return None;
    }
    let view_guard = MsiHandle(view);
    if unsafe { MsiViewExecute(view_guard.0, 0) } != ERROR_SUCCESS {
        return None;
    }
    let mut rows = Vec::new();
    loop {
        let mut record = 0u32;
        let rc = unsafe { MsiViewFetch(view_guard.0, &mut record) };
        if rc == ERROR_NO_MORE_ITEMS {
            break;
        }
        if rc != ERROR_SUCCESS || record == 0 {
            return None;
        }
        let record_guard = MsiHandle(record);
        let mut row = Vec::with_capacity(cols);
        for c in 1..=cols {
            row.push(field_string(record_guard.0, c as u32)?);
        }
        rows.push(row);
    }
    Some(rows)
}

pub fn read_tables(path: &Path) -> Option<MsiTableRows> {
    let path_w: Vec<u16> = std::ffi::OsStr::new(path)
        .encode_wide()
        .chain(std::iter::once(0))
        .collect();
    let mut db = 0u32;
    // MSIDBOPEN_READONLY = (LPCWSTR)0
    if unsafe { MsiOpenDatabaseW(path_w.as_ptr(), std::ptr::null(), &mut db) } != ERROR_SUCCESS {
        return None;
    }
    let db_guard = MsiHandle(db);
    let files = query(
        db_guard.0,
        "SELECT `File`, `Component_`, `FileName`, `FileSize`, `Sequence` FROM `File`",
        5,
    )?;
    let directories = query(
        db_guard.0,
        "SELECT `Directory`, `Directory_Parent`, `DefaultDir` FROM `Directory`",
        3,
    )?;
    let components = query(
        db_guard.0,
        "SELECT `Component`, `Directory_` FROM `Component`",
        2,
    )?;
    let media_rows = query(
        db_guard.0,
        "SELECT `DiskId`, `LastSequence`, `Cabinet` FROM `Media`",
        3,
    )
    .unwrap_or_default();
    let media = media_rows
        .into_iter()
        .map(|r| {
            (
                r[0].parse::<u64>().unwrap_or(1),
                r[1].parse::<u64>().unwrap_or(0),
                r[2].clone(),
            )
        })
        .collect();

    Some(MsiTableRows {
        files,
        directories,
        components,
        media,
    })
}
