//! High-performance NTFS file preallocation (`SetEndOfFile`) to avoid fragmentation.

use std::fs::{File, OpenOptions};
use std::io;
use std::path::Path;

/// Preallocate exact file size on NTFS via `SetFilePointerEx` + `SetEndOfFile`
/// and rewind file pointer to offset 0.
pub fn preallocate_file(file: &File, size: u64) -> io::Result<()> {
    if size == 0 {
        return Ok(());
    }

    #[cfg(windows)]
    {
        use std::os::windows::io::AsRawHandle;
        use windows::Win32::Foundation::HANDLE;
        use windows::Win32::Storage::FileSystem::{
            SetEndOfFile, SetFilePointerEx, FILE_BEGIN,
        };

        let handle = HANDLE(file.as_raw_handle() as *mut core::ffi::c_void);
        unsafe {
            let mut new_pos = 0i64;
            if SetFilePointerEx(handle, size as i64, Some(&mut new_pos), FILE_BEGIN).is_ok() {
                let _ = SetEndOfFile(handle);
                let _ = SetFilePointerEx(handle, 0, Some(&mut new_pos), FILE_BEGIN);
            }
        }
        Ok(())
    }

    #[cfg(not(windows))]
    {
        file.set_len(size)
    }
}

/// Create (or truncate) a file at `path` and preallocate `size` bytes on disk.
pub fn create_preallocated_file(path: &Path, size: u64) -> io::Result<File> {
    if let Some(parent) = path.parent() {
        if !parent.as_os_str().is_empty() {
            std::fs::create_dir_all(parent)?;
        }
    }
    let file = OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(true)
        .open(path)?;
    // Best-effort preallocation; don't fail on virtual filesystems that disallow it.
    let _ = preallocate_file(&file, size);
    Ok(file)
}
