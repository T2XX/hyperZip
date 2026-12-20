//! Windows `ITaskbarList3` taskbar progress bar integration.

/// Progress state displayed on the Windows taskbar icon.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TaskbarState {
    NoProgress,
    Indeterminate,
    Normal,
    Error,
    Paused,
}

/// Safe wrapper around `ITaskbarList3` for a window handle.
pub struct TaskbarProgress {
    hwnd: isize,
    #[cfg(windows)]
    taskbar: Option<windows::Win32::UI::Shell::ITaskbarList3>,
}

impl TaskbarProgress {
    /// Initialize `ITaskbarList3` for the given Win32 `HWND` (or 0 to auto-discover).
    pub fn new(hwnd: isize) -> Self {
        #[cfg(windows)]
        {
            use windows::Win32::System::Com::{
                CoCreateInstance, CoInitializeEx, CLSCTX_ALL, COINIT_APARTMENTTHREADED,
            };
            use windows::Win32::UI::Shell::{ITaskbarList3, TaskbarList};

            let resolved_hwnd = if hwnd != 0 {
                hwnd
            } else {
                find_current_process_hwnd()
            };

            let taskbar = unsafe {
                let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
                let obj: Result<ITaskbarList3, _> =
                    CoCreateInstance(&TaskbarList, None, CLSCTX_ALL);
                if let Ok(tb) = obj {
                    let _ = tb.HrInit();
                    Some(tb)
                } else {
                    None
                }
            };

            Self {
                hwnd: resolved_hwnd,
                taskbar,
            }
        }
        #[cfg(not(windows))]
        {
            Self { hwnd }
        }
    }

    pub fn set_hwnd(&mut self, hwnd: isize) {
        self.hwnd = hwnd;
    }

    /// Update progress fraction (`completed / total`).
    pub fn set_progress(&mut self, completed: u64, total: u64) {
        #[cfg(windows)]
        {
            if self.hwnd == 0 {
                self.hwnd = find_current_process_hwnd();
            }
            if let Some(ref tb) = self.taskbar {
                if self.hwnd != 0 {
                    use windows::Win32::Foundation::HWND;
                    let hwnd = HWND(self.hwnd as *mut core::ffi::c_void);
                    unsafe {
                        let _ = tb.SetProgressValue(hwnd, completed, total.max(1));
                    }
                }
            }
        }
        #[cfg(not(windows))]
        {
            let _ = (completed, total);
        }
    }

    /// Update visual taskbar state (Normal / Paused / Error / Indeterminate / NoProgress).
    pub fn set_state(&mut self, state: TaskbarState) {
        #[cfg(windows)]
        {
            if self.hwnd == 0 {
                self.hwnd = find_current_process_hwnd();
            }
            if let Some(ref tb) = self.taskbar {
                if self.hwnd != 0 {
                    use windows::Win32::Foundation::HWND;
                    use windows::Win32::UI::Shell::{
                        TBPF_ERROR, TBPF_INDETERMINATE, TBPF_NOPROGRESS, TBPF_NORMAL, TBPF_PAUSED,
                    };
                    let flags = match state {
                        TaskbarState::NoProgress => TBPF_NOPROGRESS,
                        TaskbarState::Indeterminate => TBPF_INDETERMINATE,
                        TaskbarState::Normal => TBPF_NORMAL,
                        TaskbarState::Error => TBPF_ERROR,
                        TaskbarState::Paused => TBPF_PAUSED,
                    };
                    let hwnd = HWND(self.hwnd as *mut core::ffi::c_void);
                    unsafe {
                        let _ = tb.SetProgressState(hwnd, flags);
                    }
                }
            }
        }
        #[cfg(not(windows))]
        {
            let _ = state;
        }
    }
}

#[cfg(windows)]
pub fn find_current_process_hwnd() -> isize {
    use windows::Win32::Foundation::{BOOL, HWND, LPARAM};
    use windows::Win32::System::Threading::GetCurrentProcessId;
    use windows::Win32::UI::WindowsAndMessaging::{
        EnumWindows, GetWindowThreadProcessId, IsWindowVisible,
    };

    struct SearchCtx {
        pid: u32,
        found: isize,
    }

    unsafe extern "system" fn enum_proc(hwnd: HWND, lparam: LPARAM) -> BOOL {
        let ctx = &mut *(lparam.0 as *mut SearchCtx);
        let mut window_pid = 0u32;
        GetWindowThreadProcessId(hwnd, Some(&mut window_pid));
        if window_pid == ctx.pid && IsWindowVisible(hwnd).as_bool() {
            ctx.found = hwnd.0 as isize;
            return BOOL(0);
        }
        BOOL(1)
    }

    unsafe {
        let mut ctx = SearchCtx {
            pid: GetCurrentProcessId(),
            found: 0,
        };
        let _ = EnumWindows(Some(enum_proc), LPARAM(&mut ctx as *mut SearchCtx as isize));
        ctx.found
    }
}
