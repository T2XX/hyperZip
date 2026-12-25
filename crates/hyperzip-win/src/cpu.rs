//! CPU SIMD capability probing and Windows P/E hybrid core scheduling.

use serde::{Deserialize, Serialize};

/// Execution core affinity scheduling mode.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "kebab-case")]
pub enum CoreMode {
    /// Use all available logical processors (maximum throughput).
    #[default]
    All,
    /// Prefer Performance (P) cores only.
    POnly,
    /// Bind worker threads to Efficiency (E) cores for silent background execution.
    EOnly,
}

impl CoreMode {
    pub fn as_str(&self) -> &'static str {
        match self {
            CoreMode::All => "all",
            CoreMode::POnly => "p-only",
            CoreMode::EOnly => "e-only",
        }
    }
}

/// Detected CPU SIMD instruction set features.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SimdCapabilities {
    pub arch: String,
    pub avx512f: bool,
    pub avx2: bool,
    pub sse42: bool,
    pub aes_ni: bool,
    pub pclmulqdq: bool,
    pub neon: bool,
    pub best_path: String,
}

/// Hybrid CPU topology information (P-cores vs E-cores).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CpuTopology {
    pub logical_cores: usize,
    pub is_hybrid: bool,
    pub p_core_cpu_set_ids: Vec<u32>,
    pub e_core_cpu_set_ids: Vec<u32>,
    pub all_cpu_set_ids: Vec<u32>,
    pub max_efficiency_class: u8,
    pub min_efficiency_class: u8,
}

/// Probe runtime SIMD features on x86_64 or aarch64.
pub fn detect_simd() -> SimdCapabilities {
    #[cfg(any(target_arch = "x86", target_arch = "x86_64"))]
    {
        let avx512f = std::arch::is_x86_feature_detected!("avx512f");
        let avx2 = std::arch::is_x86_feature_detected!("avx2");
        let sse42 = std::arch::is_x86_feature_detected!("sse4.2");
        let aes_ni = std::arch::is_x86_feature_detected!("aes");
        let pclmulqdq = std::arch::is_x86_feature_detected!("pclmulqdq");

        let best_path = if avx512f {
            "AVX-512"
        } else if avx2 {
            "AVX2"
        } else if sse42 {
            "SSE4.2"
        } else {
            "Scalar-x86"
        };

        SimdCapabilities {
            arch: std::env::consts::ARCH.to_string(),
            avx512f,
            avx2,
            sse42,
            aes_ni,
            pclmulqdq,
            neon: false,
            best_path: best_path.to_string(),
        }
    }
    #[cfg(target_arch = "aarch64")]
    {
        let neon = std::arch::is_aarch64_feature_detected!("neon");
        let aes_ni = std::arch::is_aarch64_feature_detected!("aes");
        SimdCapabilities {
            arch: "aarch64".to_string(),
            avx512f: false,
            avx2: false,
            sse42: false,
            aes_ni,
            pclmulqdq: false,
            neon,
            best_path: if neon { "NEON" } else { "Scalar-ARM64" }.to_string(),
        }
    }
    #[cfg(not(any(target_arch = "x86", target_arch = "x86_64", target_arch = "aarch64")))]
    {
        SimdCapabilities {
            arch: std::env::consts::ARCH.to_string(),
            avx512f: false,
            avx2: false,
            sse42: false,
            aes_ni: false,
            pclmulqdq: false,
            neon: false,
            best_path: "Scalar".to_string(),
        }
    }
}

/// Detect Windows P-core / E-core topology using `GetSystemCpuSetInformation`.
pub fn detect_cpu_topology() -> CpuTopology {
    let logical_cores = std::thread::available_parallelism()
        .map(|n| n.get())
        .unwrap_or(1);

    #[cfg(windows)]
    {
        if let Some(topo) = detect_windows_cpu_sets(logical_cores) {
            return topo;
        }
    }

    CpuTopology {
        logical_cores,
        is_hybrid: false,
        p_core_cpu_set_ids: Vec::new(),
        e_core_cpu_set_ids: Vec::new(),
        all_cpu_set_ids: Vec::new(),
        max_efficiency_class: 0,
        min_efficiency_class: 0,
    }
}

#[cfg(windows)]
fn detect_windows_cpu_sets(logical_cores: usize) -> Option<CpuTopology> {
    use windows::Win32::System::SystemInformation::{
        CpuSetInformation, GetSystemCpuSetInformation, SYSTEM_CPU_SET_INFORMATION,
    };

    unsafe {
        let mut required_len: u32 = 0;
        let _ = GetSystemCpuSetInformation(None, 0, &mut required_len, None, 0);
        if required_len == 0 {
            return None;
        }

        let mut buffer = vec![0u8; required_len as usize];
        let ok = GetSystemCpuSetInformation(
            Some(buffer.as_mut_ptr() as *mut SYSTEM_CPU_SET_INFORMATION),
            required_len,
            &mut required_len,
            None,
            0,
        );
        if !ok.as_bool() {
            return None;
        }

        let mut entries: Vec<(u32, u8)> = Vec::new();
        let mut offset: usize = 0;
        while offset + std::mem::size_of::<SYSTEM_CPU_SET_INFORMATION>() <= required_len as usize {
            let info = &*(buffer.as_ptr().add(offset) as *const SYSTEM_CPU_SET_INFORMATION);
            if info.Size == 0 {
                break;
            }
            if info.Type == CpuSetInformation {
                let cpu_set = info.Anonymous.CpuSet;
                entries.push((cpu_set.Id, cpu_set.EfficiencyClass));
            }
            offset += info.Size as usize;
        }

        if entries.is_empty() {
            return None;
        }

        let max_eff = entries.iter().map(|(_, e)| *e).max().unwrap_or(0);
        let min_eff = entries.iter().map(|(_, e)| *e).min().unwrap_or(0);
        let is_hybrid = max_eff > min_eff;

        let all_cpu_set_ids: Vec<u32> = entries.iter().map(|(id, _)| *id).collect();
        let (p_core_cpu_set_ids, e_core_cpu_set_ids) = if is_hybrid {
            let p: Vec<u32> = entries
                .iter()
                .filter(|(_, e)| *e == max_eff)
                .map(|(id, _)| *id)
                .collect();
            let e: Vec<u32> = entries
                .iter()
                .filter(|(_, e)| *e < max_eff)
                .map(|(id, _)| *id)
                .collect();
            (p, e)
        } else {
            // Homogeneous CPU: all cores treated as performance cores;
            // for E-only silent mode, reserve the upper half of logical processors with low priority.
            let half = (all_cpu_set_ids.len() / 2).max(1);
            let e_fallback = all_cpu_set_ids[all_cpu_set_ids.len() - half..].to_vec();
            (all_cpu_set_ids.clone(), e_fallback)
        };

        Some(CpuTopology {
            logical_cores,
            is_hybrid,
            p_core_cpu_set_ids,
            e_core_cpu_set_ids,
            all_cpu_set_ids,
            max_efficiency_class: max_eff,
            min_efficiency_class: min_eff,
        })
    }
}

/// Bind the current OS thread to the requested core class (P-cores, E-cores, or All).
pub fn apply_current_thread_core_mode(mode: CoreMode, topo: &CpuTopology) -> bool {
    #[cfg(windows)]
    {
        use windows::Win32::System::Threading::{
            GetCurrentThread, SetThreadPriority, SetThreadSelectedCpuSets,
            THREAD_PRIORITY_BELOW_NORMAL, THREAD_PRIORITY_NORMAL,
        };

        unsafe {
            let thread = GetCurrentThread();
            let ids: &[u32] = match mode {
                CoreMode::All => &[],
                CoreMode::POnly => &topo.p_core_cpu_set_ids,
                CoreMode::EOnly => &topo.e_core_cpu_set_ids,
            };

            let priority = match mode {
                CoreMode::EOnly => THREAD_PRIORITY_BELOW_NORMAL,
                _ => THREAD_PRIORITY_NORMAL,
            };
            let _ = SetThreadPriority(thread, priority);

            if ids.is_empty() {
                // Reset affinity to unrestricted
                SetThreadSelectedCpuSets(thread, &[]).as_bool()
            } else {
                SetThreadSelectedCpuSets(thread, ids).as_bool()
            }
        }
    }
    #[cfg(not(windows))]
    {
        let _ = (mode, topo);
        false
    }
}

/// Recommended thread count for a given core mode and optional user override.
pub fn effective_thread_count(
    requested: Option<usize>,
    mode: CoreMode,
    topo: &CpuTopology,
) -> usize {
    if let Some(n) = requested {
        if n > 0 {
            return n;
        }
    }
    match mode {
        CoreMode::All => topo.logical_cores.max(1),
        CoreMode::POnly => topo.p_core_cpu_set_ids.len().max(1),
        CoreMode::EOnly => topo.e_core_cpu_set_ids.len().max(1),
    }
}
