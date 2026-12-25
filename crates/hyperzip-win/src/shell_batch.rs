//! Cross-process batch coalescer for Windows Explorer multi-select context menu actions.
//!
//! When a user selects multiple files/folders in Windows Explorer and clicks a static registry
//! context menu verb (e.g. `"HyperZip.exe" --add-zip "%1"`), Explorer spawns one process per
//! selected item in rapid succession.
//!
//! This module coordinates those concurrent processes via a per-action Windows Named Mutex
//! (`Local\HyperZip_ShellBatch_<action>`) and a temporary queue file:
//! - The **first** process becomes the **Leader**, opens a short sliding debounce window (650 ms),
//!   collects all paths submitted by concurrent siblings, removes the queue file, and returns
//!   `Some(all_paths)` to compress everything together into a single archive.
//! - Every **sibling** process arriving during the window appends its path(s) to the queue and
//!   returns `None`, allowing it to exit immediately (~1–2 ms, zero UI flicker).

use std::fs::{self, OpenOptions};
use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant, SystemTime};

/// Quiet window after the most recent sibling arrival before sealing the batch.
/// 650 ms safely absorbs Windows Explorer ShellExecuteEx + Defender cold-start jitter
/// while remaining snappy for single-item clicks.
const QUIET_WINDOW: Duration = Duration::from_millis(650);
/// Poll interval while the leader waits for additional siblings.
const POLL_INTERVAL: Duration = Duration::from_millis(20);
/// Hard upper bound on total collection wait time.
const MAX_WAIT: Duration = Duration::from_millis(6000);
/// Any queue file older than this is treated as stale (e.g. from a crashed process).
const STALE_TIMEOUT: Duration = Duration::from_secs(10);

/// Coalesce paths across simultaneously spawned Explorer context-menu processes.
///
/// - If `paths.len() > 1` (e.g. already passed together by `hyperzip-shell.dll` or CLI),
///   returns `Some(paths)` immediately with zero delay.
/// - Returns `Some(merged_paths)` for the elected Leader process.
/// - Returns `None` for Follower processes (which should exit immediately).
pub fn coalesce_shell_batch(action_key: &str, paths: Vec<PathBuf>) -> Option<Vec<PathBuf>> {
    if paths.is_empty() {
        return Some(paths);
    }
    // Already received multiple paths in a single invocation (e.g., COM IExplorerCommand / CLI)
    if paths.len() > 1 {
        return Some(dedup_paths(paths));
    }

    coalesce_with_timing(action_key, paths, QUIET_WINDOW, MAX_WAIT)
}

fn coalesce_with_timing(
    action_key: &str,
    paths: Vec<PathBuf>,
    quiet_window: Duration,
    max_wait: Duration,
) -> Option<Vec<PathBuf>> {
    let safe_key: String = action_key
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '_' || c == '-' {
                c
            } else {
                '_'
            }
        })
        .collect();

    let batch_dir = std::env::temp_dir().join("HyperZipShellBatch");
    let _ = fs::create_dir_all(&batch_dir);
    let queue_path = batch_dir.join(format!("{safe_key}.queue"));

    // Step 1: Elect Leader or join as Follower under global per-action Named Mutex
    let is_leader = {
        let _guard = NamedMutexGuard::acquire(&format!("Local\\HyperZip_ShellBatch_{safe_key}"));
        let active_existing = is_queue_fresh(&queue_path);
        if active_existing {
            append_paths(&queue_path, &paths);
            false
        } else {
            write_fresh_paths(&queue_path, &paths);
            true
        }
    };

    if !is_leader {
        return None;
    }

    // Step 2: Leader waits with a sliding quiet window for sibling Explorer processes
    let start = Instant::now();
    let mut last_change = Instant::now();
    let mut last_count = paths.len();

    while start.elapsed() < max_wait && last_change.elapsed() < quiet_window {
        std::thread::sleep(POLL_INTERVAL);
        let current_count = {
            let _guard =
                NamedMutexGuard::acquire(&format!("Local\\HyperZip_ShellBatch_{safe_key}"));
            read_paths(&queue_path).len()
        };
        if current_count > last_count {
            last_count = current_count;
            last_change = Instant::now();
        }
    }

    // Step 3: Seal & consume the queue under mutex so subsequent clicks start a new batch
    let collected = {
        let _guard = NamedMutexGuard::acquire(&format!("Local\\HyperZip_ShellBatch_{safe_key}"));
        let all = read_paths(&queue_path);
        let _ = fs::remove_file(&queue_path);
        all
    };

    let merged = dedup_paths(if collected.is_empty() {
        paths
    } else {
        collected
    });
    Some(merged)
}

fn is_queue_fresh(path: &Path) -> bool {
    let Ok(meta) = fs::metadata(path) else {
        return false;
    };
    if meta.len() == 0 {
        return false;
    }
    let Ok(modified) = meta.modified() else {
        return false;
    };
    SystemTime::now()
        .duration_since(modified)
        .map(|age| age < STALE_TIMEOUT)
        .unwrap_or(true)
}

fn write_fresh_paths(queue_path: &Path, paths: &[PathBuf]) {
    if let Ok(mut f) = OpenOptions::new()
        .create(true)
        .write(true)
        .truncate(true)
        .open(queue_path)
    {
        for p in paths {
            let _ = writeln!(f, "{}", p.to_string_lossy());
        }
        let _ = f.flush();
    }
}

fn append_paths(queue_path: &Path, paths: &[PathBuf]) {
    if let Ok(mut f) = OpenOptions::new()
        .create(true)
        .append(true)
        .open(queue_path)
    {
        for p in paths {
            let _ = writeln!(f, "{}", p.to_string_lossy());
        }
        let _ = f.flush();
    }
}

fn read_paths(queue_path: &Path) -> Vec<PathBuf> {
    let Ok(f) = fs::File::open(queue_path) else {
        return Vec::new();
    };
    let reader = BufReader::new(f);
    let mut out = Vec::new();
    for line in reader.lines().map_while(Result::ok) {
        let trimmed = line.trim();
        if !trimmed.is_empty() {
            out.push(PathBuf::from(trimmed));
        }
    }
    out
}

fn dedup_paths(paths: Vec<PathBuf>) -> Vec<PathBuf> {
    let mut seen = std::collections::HashSet::new();
    let mut out = Vec::with_capacity(paths.len());
    for p in paths {
        let key = p.to_string_lossy().to_ascii_lowercase();
        if seen.insert(key) {
            out.push(p);
        }
    }
    out
}

#[cfg(windows)]
struct NamedMutexGuard {
    handle: windows::Win32::Foundation::HANDLE,
    locked: bool,
}

#[cfg(windows)]
impl NamedMutexGuard {
    fn acquire(name: &str) -> Self {
        use windows::core::PCWSTR;
        use windows::Win32::Foundation::{HANDLE, WAIT_ABANDONED, WAIT_OBJECT_0};
        use windows::Win32::System::Threading::{CreateMutexW, WaitForSingleObject, INFINITE};

        let wide: Vec<u16> = name.encode_utf16().chain(std::iter::once(0)).collect();
        unsafe {
            match CreateMutexW(None, false, PCWSTR(wide.as_ptr())) {
                Ok(handle) if !handle.is_invalid() => {
                    let wait = WaitForSingleObject(handle, INFINITE);
                    let locked = wait == WAIT_OBJECT_0 || wait == WAIT_ABANDONED;
                    Self { handle, locked }
                }
                _ => Self {
                    handle: HANDLE::default(),
                    locked: false,
                },
            }
        }
    }
}

#[cfg(windows)]
impl Drop for NamedMutexGuard {
    fn drop(&mut self) {
        use windows::Win32::Foundation::CloseHandle;
        use windows::Win32::System::Threading::ReleaseMutex;
        unsafe {
            if !self.handle.is_invalid() {
                if self.locked {
                    let _ = ReleaseMutex(self.handle);
                }
                let _ = CloseHandle(self.handle);
            }
        }
    }
}

#[cfg(not(windows))]
struct NamedMutexGuard;

#[cfg(not(windows))]
impl NamedMutexGuard {
    fn acquire(_name: &str) -> Self {
        Self
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::{Arc, Barrier};

    #[test]
    fn test_multi_caller_batch_coalesces_into_single_leader() {
        let key = format!("unit_test_{}", std::process::id());
        let n = 5usize;
        let barrier = Arc::new(Barrier::new(n));
        let mut handles = Vec::new();

        for i in 0..n {
            let b = barrier.clone();
            let k = key.clone();
            handles.push(std::thread::spawn(move || {
                b.wait();
                std::thread::sleep(Duration::from_millis((i as u64) * 15));
                coalesce_with_timing(
                    &k,
                    vec![PathBuf::from(format!("C:\\temp\\item_{i}.txt"))],
                    Duration::from_millis(200),
                    Duration::from_millis(2000),
                )
            }));
        }

        let results: Vec<Option<Vec<PathBuf>>> =
            handles.into_iter().map(|h| h.join().unwrap()).collect();
        let leaders: Vec<Vec<PathBuf>> = results.into_iter().flatten().collect();

        assert_eq!(leaders.len(), 1, "exactly one leader should be elected");
        assert_eq!(leaders[0].len(), n, "leader must collect all 5 items");
    }
}
