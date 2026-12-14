//! Shared helpers: argument parsing, wide strings, window lookup, process stats.
use std::time::Instant;
use windows::core::{BOOL, PCWSTR};
use windows::Win32::Foundation::{FILETIME, HWND, LPARAM, RECT};
use windows::Win32::System::ProcessStatus::{GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS, PROCESS_MEMORY_COUNTERS_EX};
use windows::Win32::System::Threading::{GetCurrentProcess, GetProcessTimes};
use windows::Win32::UI::HiDpi::{SetProcessDpiAwarenessContext, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2};
use windows::Win32::UI::WindowsAndMessaging::*;

pub fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(Some(0)).collect()
}

pub fn pcw(v: &[u16]) -> PCWSTR {
    PCWSTR(v.as_ptr())
}

pub fn set_dpi_aware() {
    // SAFETY: plain Win32 call, no pointers.
    unsafe {
        let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
    }
}

/// Minimal `--key value` / `--flag` argument bag.
pub struct Args(pub Vec<String>);

impl Args {
    pub fn get(&self, key: &str) -> Option<String> {
        let k = format!("--{key}");
        self.0.iter().position(|a| *a == k).and_then(|i| self.0.get(i + 1).cloned())
    }
    pub fn has(&self, key: &str) -> bool {
        let k = format!("--{key}");
        self.0.iter().any(|a| *a == k)
    }
    pub fn num<T: std::str::FromStr>(&self, key: &str, default: T) -> T {
        self.get(key).and_then(|v| v.parse().ok()).unwrap_or(default)
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Region {
    pub x: i32,
    pub y: i32,
    pub w: i32,
    pub h: i32,
}

pub fn parse_regions(s: &str) -> Vec<Region> {
    s.split(';')
        .filter(|p| !p.trim().is_empty())
        .map(|p| {
            let v: Vec<i32> = p.split(',').map(|n| n.trim().parse().expect("bad region number")).collect();
            assert!(v.len() == 4, "region must be x,y,w,h");
            Region { x: v[0], y: v[1], w: v[2], h: v[3] }
        })
        .collect()
}

pub fn parse_pos(s: &str) -> Vec<(i32, i32)> {
    s.split(';')
        .filter(|p| !p.trim().is_empty())
        .map(|p| {
            let v: Vec<i32> = p.split(',').map(|n| n.trim().parse().expect("bad pos number")).collect();
            (v[0], v[1])
        })
        .collect()
}

pub fn window_title(hwnd: HWND) -> String {
    let mut buf = [0u16; 512];
    // SAFETY: buffer is valid for its length.
    let n = unsafe { GetWindowTextW(hwnd, &mut buf) };
    String::from_utf16_lossy(&buf[..n.max(0) as usize])
}

pub fn window_class(hwnd: HWND) -> String {
    let mut buf = [0u16; 256];
    // SAFETY: buffer is valid for its length.
    let n = unsafe { GetClassNameW(hwnd, &mut buf) };
    String::from_utf16_lossy(&buf[..n.max(0) as usize])
}

pub fn window_pid(hwnd: HWND) -> u32 {
    let mut pid = 0u32;
    // SAFETY: out pointer is valid.
    unsafe { GetWindowThreadProcessId(hwnd, Some(&mut pid)) };
    pid
}

pub fn window_rect(hwnd: HWND) -> RECT {
    let mut r = RECT::default();
    // SAFETY: out pointer is valid.
    unsafe {
        let _ = GetWindowRect(hwnd, &mut r);
    }
    r
}

struct FindCtx {
    pid: Option<u32>,
    title: Option<String>,
    found: Option<HWND>,
}

unsafe extern "system" fn find_cb(hwnd: HWND, lp: LPARAM) -> BOOL {
    // SAFETY: lp is a pointer to FindCtx that outlives the EnumWindows call.
    let ctx = unsafe { &mut *(lp.0 as *mut FindCtx) };
    if !unsafe { IsWindowVisible(hwnd) }.as_bool() && !unsafe { IsIconic(hwnd) }.as_bool() {
        return BOOL(1);
    }
    let ex = unsafe { GetWindowLongW(hwnd, GWL_EXSTYLE) } as u32;
    if ex & WS_EX_TOOLWINDOW.0 != 0 {
        return BOOL(1);
    }
    let title = window_title(hwnd);
    if title.is_empty() {
        return BOOL(1);
    }
    if let Some(p) = ctx.pid {
        if window_pid(hwnd) != p {
            return BOOL(1);
        }
    }
    if let Some(t) = &ctx.title {
        if !title.contains(t.as_str()) {
            return BOOL(1);
        }
    }
    ctx.found = Some(hwnd);
    BOOL(0)
}

/// First visible, titled, non-toolwindow top-level window matching pid and/or title substring.
pub fn find_window(pid: Option<u32>, title: Option<&str>) -> Option<HWND> {
    let mut ctx = FindCtx { pid, title: title.map(str::to_string), found: None };
    // SAFETY: callback receives a pointer to ctx which stays alive during the call.
    unsafe {
        let _ = EnumWindows(Some(find_cb), LPARAM(&mut ctx as *mut _ as isize));
    }
    ctx.found
}

fn ft(f: FILETIME) -> u64 {
    ((f.dwHighDateTime as u64) << 32) | f.dwLowDateTime as u64
}

pub struct Stats {
    last_cpu: u64,
    last_t: Instant,
    ncpu: f64,
}

pub struct Sample {
    pub ws_mb: f64,
    pub private_mb: f64,
    pub peak_ws_mb: f64,
    pub peak_private_mb: f64,
    pub cpu_all: f64,
    pub cpu_core: f64,
}

impl Stats {
    pub fn new() -> Self {
        Stats { last_cpu: Self::cpu_time(), last_t: Instant::now(), ncpu: std::thread::available_parallelism().map(|n| n.get() as f64).unwrap_or(1.0) }
    }
    fn cpu_time() -> u64 {
        let (mut c, mut e, mut k, mut u) = (FILETIME::default(), FILETIME::default(), FILETIME::default(), FILETIME::default());
        // SAFETY: out pointers valid; current-process pseudo handle.
        unsafe {
            let _ = GetProcessTimes(GetCurrentProcess(), &mut c, &mut e, &mut k, &mut u);
        }
        ft(k) + ft(u)
    }
    /// CPU % since the previous call: of one core (`cpu_core`) and of all logical CPUs (`cpu_all`).
    pub fn sample(&mut self) -> Sample {
        let now = Self::cpu_time();
        let dt = self.last_t.elapsed().as_secs_f64().max(1e-6);
        let core = (now - self.last_cpu) as f64 / 1e7 / dt * 100.0;
        self.last_cpu = now;
        self.last_t = Instant::now();
        let mut pmc = PROCESS_MEMORY_COUNTERS_EX::default();
        pmc.cb = std::mem::size_of::<PROCESS_MEMORY_COUNTERS_EX>() as u32;
        // SAFETY: PMC_EX starts with PROCESS_MEMORY_COUNTERS; cb gives the real size.
        unsafe {
            let _ = GetProcessMemoryInfo(GetCurrentProcess(), &mut pmc as *mut _ as *mut PROCESS_MEMORY_COUNTERS, pmc.cb);
        }
        let mb = |b: usize| b as f64 / 1048576.0;
        Sample { ws_mb: mb(pmc.WorkingSetSize), private_mb: mb(pmc.PrivateUsage), peak_ws_mb: mb(pmc.PeakWorkingSetSize), peak_private_mb: mb(pmc.PeakPagefileUsage), cpu_all: core / self.ncpu, cpu_core: core }
    }
}
