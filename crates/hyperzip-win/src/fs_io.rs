//! High-performance NTFS file preallocation (`SetEndOfFile`) to avoid fragmentation,
//! sequential-read cache hints, and batched directory pre-creation.

use std::collections::HashSet;
use std::fs::{File, OpenOptions};
use std::io;
use std::path::{Path, PathBuf};

/// Open a file for sequential reading, hinting the Windows cache manager to read ahead
/// aggressively (`FILE_FLAG_SEQUENTIAL_SCAN`).
pub fn open_sequential_read(path: &Path) -> io::Result<File> {
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        use windows::Win32::Storage::FileSystem::FILE_FLAG_SEQUENTIAL_SCAN;

        let mut opts = OpenOptions::new();
        opts.read(true);
        opts.custom_flags(FILE_FLAG_SEQUENTIAL_SCAN.0);
        opts.open(path)
    }

    #[cfg(not(windows))]
    {
        File::open(path)
    }
}

/// Pre-create a batch of directories once, deduplicated and parent-first, so per-file
/// extraction paths avoid repeated NTFS metadata lookups and lock contention.
pub fn precreate_directories<I, P>(dirs: I) -> io::Result<()>
where
    I: IntoIterator<Item = P>,
    P: AsRef<Path>,
{
    let mut unique: HashSet<PathBuf> = HashSet::new();
    for dir in dirs {
        let p = dir.as_ref();
        if !p.as_os_str().is_empty() {
            unique.insert(p.to_path_buf());
        }
    }
    let mut ordered: Vec<PathBuf> = unique.into_iter().collect();
    ordered.sort_by_key(|p| p.components().count());
    for dir in ordered {
        std::fs::create_dir_all(dir)?;
    }
    Ok(())
}

/// Minimum file size that benefits from NTFS space preallocation. Below 64 KiB,
/// files are typically resident in the NTFS MFT (or fit in a single run), so
/// `SetFilePointerEx` + `SetEndOfFile` + rewind costs three extra syscalls per
/// file and can defeat NTFS's resident-file optimization.
pub const PREALLOCATE_MIN_BYTES: u64 = 64 * 1024;

/// Preallocate exact file size on NTFS via `SetFilePointerEx` + `SetEndOfFile`
/// and rewind file pointer to offset 0 (only for files >= 64 KiB).
pub fn preallocate_file(file: &File, size: u64) -> io::Result<()> {
    if size < PREALLOCATE_MIN_BYTES {
        return Ok(());
    }

    #[cfg(windows)]
    {
        use std::os::windows::io::AsRawHandle;
        use windows::Win32::Foundation::HANDLE;
        use windows::Win32::Storage::FileSystem::{SetEndOfFile, SetFilePointerEx, FILE_BEGIN};

        let handle = HANDLE(file.as_raw_handle());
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
///
/// Tries the open directly first (cheap when directories were pre-created) and only
/// falls back to `create_dir_all` when the parent directory is actually missing.
pub fn create_preallocated_file(path: &Path, size: u64) -> io::Result<File> {
    let open = || {
        OpenOptions::new()
            .write(true)
            .create(true)
            .truncate(true)
            .open(path)
    };
    let file = match open() {
        Ok(file) => file,
        Err(e) if e.kind() == io::ErrorKind::NotFound => {
            if let Some(parent) = path.parent() {
                if !parent.as_os_str().is_empty() {
                    std::fs::create_dir_all(parent)?;
                }
            }
            open()?
        }
        Err(e) => return Err(e),
    };
    // Best-effort preallocation; don't fail on virtual filesystems that disallow it.
    let _ = preallocate_file(&file, size);
    Ok(file)
}

/// Best-effort asynchronous kernel prefetch for a memory-mapped archive range via
/// Windows `PrefetchVirtualMemory`. Warms pages into the standby list ahead of Rayon
/// parallel decompression so threads avoid hard page-fault disk stalls.
/// Failures are intentionally ignored (prefetch is purely a performance hint).
pub fn prefetch_mmap_slice(slice: &[u8]) {
    #[cfg(windows)]
    {
        use windows::Win32::System::Memory::{PrefetchVirtualMemory, WIN32_MEMORY_RANGE_ENTRY};
        use windows::Win32::System::Threading::GetCurrentProcess;

        if slice.len() < 1024 * 1024 {
            return;
        }
        // Split into 64 MiB ranges to bound per-request memory-manager work items.
        const CHUNK: usize = 64 * 1024 * 1024;
        let entries: Vec<WIN32_MEMORY_RANGE_ENTRY> = slice
            .chunks(CHUNK)
            .map(|c| WIN32_MEMORY_RANGE_ENTRY {
                VirtualAddress: c.as_ptr() as *mut core::ffi::c_void,
                NumberOfBytes: c.len(),
            })
            .collect();
        unsafe {
            let _ = PrefetchVirtualMemory(GetCurrentProcess(), &entries, 0);
        }
    }

    #[cfg(not(windows))]
    {
        let _ = slice;
    }
}
