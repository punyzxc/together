//! Per-process resource metrics: CPU, working set, private bytes (Win32) and GPU engine
//! utilization / dedicated VRAM per pid (PDH, English counter names).
//!
//! GPU counters use one query per pid with the instance filter `pid_<n>_*`; the trailing
//! underscore matters: `pid_12*` would also match pid 1234 (the S-01 script concatenated pids).

use windows::core::{HSTRING, PCWSTR};
use windows::Win32::Foundation::{CloseHandle, FILETIME, HANDLE};
use windows::Win32::System::Performance::*;
use windows::Win32::System::ProcessStatus::{
    GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS, PROCESS_MEMORY_COUNTERS_EX,
};
use windows::Win32::System::Threading::{
    GetProcessTimes, OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION,
};

pub struct ProcHandle(HANDLE);

impl ProcHandle {
    pub fn open(pid: u32) -> Option<ProcHandle> {
        // SAFETY: opens a query-only handle; closed in Drop.
        unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) }
            .ok()
            .map(ProcHandle)
    }
}

impl Drop for ProcHandle {
    fn drop(&mut self) {
        // SAFETY: the handle came from OpenProcess and is closed once.
        unsafe {
            let _ = CloseHandle(self.0);
        }
    }
}

fn ft(f: FILETIME) -> u64 {
    ((f.dwHighDateTime as u64) << 32) | f.dwLowDateTime as u64
}

#[derive(Debug, Clone, Copy, Default)]
pub struct ProcSample {
    /// CPU time since the previous sample as % of ONE core.
    pub cpu_core_pct: f64,
    pub working_set_mb: f64,
    pub private_mb: f64,
}

pub struct ProcSampler {
    handle: ProcHandle,
    last_cpu: u64,
    last_t: std::time::Instant,
}

impl ProcSampler {
    pub fn new(pid: u32) -> Option<ProcSampler> {
        let handle = ProcHandle::open(pid)?;
        let last_cpu = cpu_time(&handle)?;
        Some(ProcSampler {
            handle,
            last_cpu,
            last_t: std::time::Instant::now(),
        })
    }

    pub fn sample(&mut self) -> Option<ProcSample> {
        let now = cpu_time(&self.handle)?;
        let dt = self.last_t.elapsed().as_secs_f64().max(1e-6);
        let cpu = (now.saturating_sub(self.last_cpu)) as f64 / 1e7 / dt * 100.0;
        self.last_cpu = now;
        self.last_t = std::time::Instant::now();
        let mut pmc = PROCESS_MEMORY_COUNTERS_EX {
            cb: std::mem::size_of::<PROCESS_MEMORY_COUNTERS_EX>() as u32,
            ..Default::default()
        };
        // SAFETY: PROCESS_MEMORY_COUNTERS_EX starts with PROCESS_MEMORY_COUNTERS; `cb` is the real size.
        unsafe {
            GetProcessMemoryInfo(
                self.handle.0,
                (&mut pmc as *mut PROCESS_MEMORY_COUNTERS_EX).cast::<PROCESS_MEMORY_COUNTERS>(),
                pmc.cb,
            )
            .ok()?;
        }
        let mb = |b: usize| b as f64 / 1_048_576.0;
        Some(ProcSample {
            cpu_core_pct: cpu,
            working_set_mb: mb(pmc.WorkingSetSize),
            private_mb: mb(pmc.PrivateUsage),
        })
    }
}

fn cpu_time(h: &ProcHandle) -> Option<u64> {
    let (mut c, mut e, mut k, mut u) = (
        FILETIME::default(),
        FILETIME::default(),
        FILETIME::default(),
        FILETIME::default(),
    );
    // SAFETY: valid handle and out pointers.
    unsafe { GetProcessTimes(h.0, &mut c, &mut e, &mut k, &mut u) }.ok()?;
    Some(ft(k) + ft(u))
}

/// One PDH query with counters for a single pid.
pub struct GpuProbe {
    query: PDH_HQUERY,
    engine: PDH_HCOUNTER,
    memory: PDH_HCOUNTER,
}

#[derive(Debug, Clone, Copy, Default)]
pub struct GpuSample {
    /// Sum over all engines of this pid (%).
    pub all_engines_pct: f64,
    /// Sum over `engtype_3D` engines (%).
    pub engine_3d_pct: f64,
    /// Dedicated VRAM usage in MB.
    pub dedicated_mb: f64,
    /// Number of engine counter instances found (0 = the pid has no GPU engine instance yet).
    pub engine_instances: usize,
}

impl GpuProbe {
    /// Adds the counters for `pid`. Returns `None` if PDH is unavailable.
    pub fn new(pid: u32) -> Option<GpuProbe> {
        let mut query = PDH_HQUERY::default();
        // SAFETY: valid out pointer.
        if unsafe { PdhOpenQueryW(PCWSTR::null(), 0, &mut query) } != 0 {
            return None;
        }
        let add = |path: String| -> Option<PDH_HCOUNTER> {
            let mut h = PDH_HCOUNTER::default();
            let p = HSTRING::from(path);
            // SAFETY: `p` outlives the call; out pointer valid.
            (unsafe { PdhAddEnglishCounterW(query, PCWSTR(p.as_ptr()), 0, &mut h) } == 0)
                .then_some(h)
        };
        let engine = add(format!("\\GPU Engine(pid_{pid}_*)\\Utilization Percentage"));
        let memory = add(format!(
            "\\GPU Process Memory(pid_{pid}_*)\\Dedicated Usage"
        ));
        match (engine, memory) {
            (Some(engine), Some(memory)) => {
                let probe = GpuProbe {
                    query,
                    engine,
                    memory,
                };
                // First collect establishes the baseline for rate counters.
                // SAFETY: valid query handle.
                unsafe { PdhCollectQueryData(query) };
                Some(probe)
            }
            _ => {
                // SAFETY: closing the query we opened.
                unsafe { PdhCloseQuery(query) };
                None
            }
        }
    }

    pub fn sample(&self) -> GpuSample {
        // SAFETY: valid query handle.
        unsafe { PdhCollectQueryData(self.query) };
        let engines = read_array(self.engine);
        let mem = read_array(self.memory);
        let mut s = GpuSample {
            engine_instances: engines.len(),
            ..Default::default()
        };
        for (name, v) in &engines {
            s.all_engines_pct += v;
            if name.contains("engtype_3D") {
                s.engine_3d_pct += v;
            }
        }
        s.dedicated_mb = mem.iter().map(|(_, v)| v).sum::<f64>() / 1_048_576.0;
        s
    }
}

impl Drop for GpuProbe {
    fn drop(&mut self) {
        // SAFETY: closes the query (and its counters) opened in `new`.
        unsafe { PdhCloseQuery(self.query) };
    }
}

/// Reads a wildcard counter as (instance name, value) pairs; empty if there is no instance.
fn read_array(counter: PDH_HCOUNTER) -> Vec<(String, f64)> {
    let (mut size, mut count) = (0u32, 0u32);
    // SAFETY: the first call only reports the required buffer size.
    let st = unsafe {
        PdhGetFormattedCounterArrayW(counter, PDH_FMT_DOUBLE, &mut size, &mut count, None)
    };
    if st != PDH_MORE_DATA || size == 0 {
        return Vec::new();
    }
    // u64 elements guarantee 8-byte alignment for PDH_FMT_COUNTERVALUE_ITEM_W.
    let mut buf = vec![0u64; (size as usize).div_ceil(8)];
    let items = buf.as_mut_ptr().cast::<PDH_FMT_COUNTERVALUE_ITEM_W>();
    // SAFETY: `buf` is at least `size` bytes as PDH requested.
    let st = unsafe {
        PdhGetFormattedCounterArrayW(counter, PDH_FMT_DOUBLE, &mut size, &mut count, Some(items))
    };
    if st != 0 {
        return Vec::new();
    }
    let mut out = Vec::new();
    for i in 0..count as usize {
        // SAFETY: PDH filled `count` items; names point into `buf`, which is still alive.
        unsafe {
            let it = &*items.add(i);
            if it.FmtValue.CStatus != 0 {
                continue;
            }
            let name = it.szName.to_string().unwrap_or_default();
            out.push((name, it.FmtValue.Anonymous.doubleValue));
        }
    }
    out
}
