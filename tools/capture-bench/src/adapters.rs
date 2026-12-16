//! `capture-bench adapters`: a privacy-safe report of DXGI adapters, their outputs, the adapter
//! Together's capture device lands on, and which adapters `dwm.exe` and chosen pids use.
//!
//! Per-process adapters come from the public PDH "GPU Engine" counter object: only instance
//! NAMES are read (`pid_N_luid_0xH_0xL_phys_P_eng_E_engtype_T`), never counter values.
//! The report prints LUIDs, vendor ids, VRAM, desktop rects, "dwm"/"pid N" and engine types.
//! It never prints adapter names, monitor device names, other process names or window titles.

use std::collections::{BTreeSet, HashMap};
use std::fmt::Write as _;
use std::time::Duration;
use together_capture::GpuDevice;
use windows::core::{w, Interface, PCWSTR, PWSTR};
use windows::Win32::Foundation::{CloseHandle, HANDLE, WAIT_FAILED, WAIT_OBJECT_0, WAIT_TIMEOUT};
use windows::Win32::Graphics::Dxgi::{
    CreateDXGIFactory1, IDXGIAdapter1, IDXGIDevice, IDXGIFactory1, IDXGIFactory7,
    DXGI_ADAPTER_FLAG_SOFTWARE,
};
use windows::Win32::System::Diagnostics::ToolHelp::{
    CreateToolhelp32Snapshot, Process32FirstW, Process32NextW, PROCESSENTRY32W, TH32CS_SNAPPROCESS,
};
use windows::Win32::System::Performance::{
    PdhAddEnglishCounterW, PdhCloseQuery, PdhCollectQueryData, PdhEnumObjectItemsW,
    PdhGetFormattedCounterValue, PdhOpenQueryW, PDH_FMT_COUNTERVALUE, PDH_FMT_DOUBLE, PDH_HCOUNTER,
    PDH_HQUERY, PDH_MORE_DATA, PERF_DETAIL_WIZARD,
};
use windows::Win32::System::Threading::{CreateEventW, WaitForSingleObject};

/// Summed utilization (percent) above which a process counts as busy on an adapter.
pub const BUSY_THRESHOLD: f64 = 0.5;
/// Bounds and default of `--sample-ms`.
pub const SAMPLE_MS_MIN: u64 = 200;
pub const SAMPLE_MS_MAX: u64 = 5000;
pub const SAMPLE_MS_DEFAULT: u64 = 1000;

/// Upper bound for `--watch`.
pub const WATCH_MAX_SECS: u64 = 3600;

/// An adapter LUID.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct Luid {
    pub high: i32,
    pub low: u32,
}

/// A monitor rectangle in virtual-desktop coordinates.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DesktopRect {
    pub left: i32,
    pub top: i32,
    pub right: i32,
    pub bottom: i32,
}

#[derive(Debug, Clone)]
pub struct AdapterInfo {
    pub luid: Luid,
    pub vendor_id: u32,
    pub dedicated_vram_bytes: u64,
    pub software: bool,
    pub outputs: Vec<DesktopRect>,
    /// `GetDesc1` failed for this adapter; the other fields are placeholders.
    pub unreadable: bool,
}

/// One parsed "GPU Engine" instance name.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EngineInstance {
    /// The full instance name, as the counters spell it (no process name inside).
    pub name: String,
    pub pid: u32,
    pub luid: Luid,
    pub engtype: String,
}

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct EngineUse {
    pub luid: Luid,
    pub engtype: String,
}

/// Measured utilization of one process on one adapter, summed over its engine instances.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct LuidLoad {
    pub luid: Luid,
    /// All engine types, percent.
    pub total: f64,
    /// The `3D` engines only, percent.
    pub d3: f64,
}

/// GPU usage of one process: `dwm` or a user-given pid.
#[derive(Debug, Clone)]
pub struct ProcessGpu {
    /// "dwm" or "pid N". Never a process name.
    pub label: String,
    /// `None` when the process was not found (only possible for dwm).
    pub pid: Option<u32>,
    pub engines: Vec<EngineUse>,
    /// One entry per adapter the process has engine instances on (0.0 when idle).
    pub loads: Vec<LuidLoad>,
}

#[derive(Debug, Clone)]
pub struct AdapterReport {
    pub adapters: Vec<AdapterInfo>,
    /// LUID of the adapter Together's capture device was created on, if it could be created.
    pub chosen: Option<Luid>,
    /// Whether `IDXGIFactory7` (needed for `RegisterAdaptersChangedEvent`) is available.
    pub factory7_available: bool,
    /// Set when the PDH "GPU Engine" object could not be enumerated.
    pub pdh_error: Option<String>,
    /// Interval between the two utilization samples.
    pub sample_ms: u64,
    pub processes: Vec<ProcessGpu>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Verdict {
    /// Busy only on the chosen adapter.
    Yes,
    /// Busy only on other hardware adapters.
    No,
    /// Busy on the chosen adapter and on another one.
    Mixed,
    /// Has engine instances, but nothing was busy during the sample.
    Idle,
    /// No instances, no chosen adapter, or counters unavailable.
    Unknown,
}

impl Verdict {
    fn as_str(self) -> &'static str {
        match self {
            Verdict::Yes => "yes",
            Verdict::No => "no",
            Verdict::Mixed => "mixed",
            Verdict::Idle => "idle",
            Verdict::Unknown => "unknown",
        }
    }
}

/// LUID in the format of the GPU Engine counters: `0xHHHHHHHH_0xLLLLLLLL`.
pub fn format_luid(l: Luid) -> String {
    format!("0x{:08X}_0x{:08X}", l.high as u32, l.low)
}

/// Splits the busy hardware load of a process into (chosen adapter, other hardware adapters).
/// Loads on `software` adapters (WARP) are ignored; values at or below [`BUSY_THRESHOLD`] count
/// as zero.
pub fn busy_split(chosen: Luid, loads: &[(Luid, f64)], software: &[Luid]) -> (f64, f64) {
    let mut on = 0.0;
    let mut other = 0.0;
    for &(l, v) in loads {
        if software.contains(&l) || v <= BUSY_THRESHOLD {
            continue;
        }
        if l == chosen {
            on += v;
        } else {
            other += v;
        }
    }
    (on, other)
}

/// Whether a process works on the chosen adapter, decided from MEASURED utilization: an
/// engine instance that merely exists proves nothing. `loads` has one `(adapter, summed
/// percent)` entry per adapter the process has instances on.
pub fn same_gpu(chosen: Option<Luid>, loads: &[(Luid, f64)], software: &[Luid]) -> Verdict {
    let Some(c) = chosen else {
        return Verdict::Unknown;
    };
    if loads.iter().all(|(l, _)| software.contains(l)) {
        return Verdict::Unknown;
    }
    match busy_split(c, loads, software) {
        (on, other) if on > 0.0 && other > 0.0 => Verdict::Mixed,
        (on, _) if on > 0.0 => Verdict::Yes,
        (_, other) if other > 0.0 => Verdict::No,
        _ => Verdict::Idle,
    }
}

/// Parses `pid_N_luid_0xH_0xL_phys_P_eng_E_engtype_T`.
pub fn parse_engine_instance(s: &str) -> Option<EngineInstance> {
    let rest = s.strip_prefix("pid_")?;
    let (pid, rest) = rest.split_once("_luid_0x")?;
    let (hi, rest) = rest.split_once("_0x")?;
    let (lo, rest) = rest.split_once('_')?;
    let (_, engtype) = rest.split_once("engtype_")?;
    if engtype.is_empty() || pid.is_empty() || hi.is_empty() || lo.is_empty() {
        return None;
    }
    Some(EngineInstance {
        name: s.to_string(),
        pid: pid.parse().ok()?,
        luid: Luid {
            high: u32::from_str_radix(hi, 16).ok()? as i32,
            low: u32::from_str_radix(lo, 16).ok()?,
        },
        engtype: engtype.to_string(),
    })
}

/// Distinct (luid, engine type) pairs of `pid`, sorted.
pub fn engines_for_pid(instances: &[EngineInstance], pid: u32) -> Vec<EngineUse> {
    instances
        .iter()
        .filter(|i| i.pid == pid)
        .map(|i| EngineUse {
            luid: i.luid,
            engtype: i.engtype.clone(),
        })
        .collect::<BTreeSet<_>>()
        .into_iter()
        .collect()
}

/// Sums utilization of `pid`'s instances per adapter. Instances without a sample count as 0.
pub fn loads_for_pid(
    instances: &[EngineInstance],
    pid: u32,
    util: &HashMap<String, f64>,
) -> Vec<LuidLoad> {
    let mut out: Vec<LuidLoad> = Vec::new();
    for i in instances.iter().filter(|i| i.pid == pid) {
        let v = util.get(&i.name).copied().unwrap_or(0.0);
        let d3 = if i.engtype == "3D" { v } else { 0.0 };
        match out.iter_mut().find(|l| l.luid == i.luid) {
            Some(l) => {
                l.total += v;
                l.d3 += d3;
            }
            None => out.push(LuidLoad {
                luid: i.luid,
                total: v,
                d3,
            }),
        }
    }
    out.sort_by_key(|l| l.luid);
    out
}

/// Builds the per-process section (dwm first, then the given pids). Pure.
pub fn build_processes(
    dwm_pid: Option<u32>,
    pids: &[u32],
    instances: &[EngineInstance],
    util: &HashMap<String, f64>,
) -> Vec<ProcessGpu> {
    let make = |label: String, pid: Option<u32>| ProcessGpu {
        label,
        pid,
        engines: pid
            .map(|p| engines_for_pid(instances, p))
            .unwrap_or_default(),
        loads: pid
            .map(|p| loads_for_pid(instances, p, util))
            .unwrap_or_default(),
    };
    let mut v = vec![make("dwm".into(), dwm_pid)];
    for &p in pids {
        v.push(make(format!("pid {p}"), Some(p)));
    }
    v
}

/// Parses `--sample-ms <N>`; the value is clamped to 200..=5000, default 1000.
pub fn parse_sample_ms(args: &[String]) -> Result<u64, String> {
    let vals = values_of(args, "--sample-ms")?;
    match vals.as_slice() {
        [] => Ok(SAMPLE_MS_DEFAULT),
        [v] => v
            .parse::<u64>()
            .map(|n| n.clamp(SAMPLE_MS_MIN, SAMPLE_MS_MAX))
            .map_err(|_| format!("--sample-ms: '{v}' is not a whole number of milliseconds")),
        _ => Err("--sample-ms given more than once".into()),
    }
}

/// `--watch` value after validation.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct WatchArg {
    pub requested: u64,
    pub effective: u64,
}

fn values_of<'a>(args: &'a [String], key: &str) -> Result<Vec<&'a str>, String> {
    let mut out = Vec::new();
    for (i, a) in args.iter().enumerate() {
        if a == key {
            match args.get(i + 1) {
                Some(v) if !v.starts_with("--") => out.push(v.as_str()),
                _ => return Err(format!("{key} needs a value")),
            }
        }
    }
    Ok(out)
}

/// Parses `--watch <secs>`; values above [`WATCH_MAX_SECS`] are clamped.
pub fn parse_watch(args: &[String]) -> Result<Option<WatchArg>, String> {
    let vals = values_of(args, "--watch")?;
    match vals.as_slice() {
        [] => Ok(None),
        [v] => {
            let requested: u64 = v
                .parse()
                .map_err(|_| format!("--watch: '{v}' is not a whole number of seconds"))?;
            Ok(Some(WatchArg {
                requested,
                effective: requested.min(WATCH_MAX_SECS),
            }))
        }
        _ => Err("--watch given more than once".into()),
    }
}

/// Parses every `--pid <N>`.
pub fn parse_pids(args: &[String]) -> Result<Vec<u32>, String> {
    values_of(args, "--pid")?
        .into_iter()
        .map(|v| {
            v.parse::<u32>()
                .map_err(|_| format!("--pid: '{v}' is not a valid process id"))
        })
        .collect()
}

/// One line telling what `--watch` will do (shows the effective, clamped value).
pub fn watch_header(w: WatchArg) -> String {
    if w.requested != w.effective {
        format!(
            "watch: requested {} s, clamped to {} s; waiting for an adapter change\n",
            w.requested, w.effective
        )
    } else {
        format!(
            "watch: waiting up to {} s for an adapter change\n",
            w.effective
        )
    }
}

fn engtypes(engines: &[EngineUse], luid: Luid) -> String {
    let set: BTreeSet<&str> = engines
        .iter()
        .filter(|e| e.luid == luid)
        .map(|e| e.engtype.as_str())
        .collect();
    set.into_iter().collect::<Vec<_>>().join(",")
}

/// Pure formatter: no GPU access, no names.
pub fn format_report(r: &AdapterReport) -> String {
    let mut s = String::new();
    let _ = writeln!(s, "DXGI adapters: {}", r.adapters.len());
    for (i, a) in r.adapters.iter().enumerate() {
        if a.unreadable {
            let _ = writeln!(s, "adapter {i}: unreadable (GetDesc1 failed)");
            continue;
        }
        let mut tags = String::new();
        if a.software {
            tags.push_str(" [software]");
        }
        if r.chosen == Some(a.luid) {
            tags.push_str(" [CHOSEN: capture-bench default device]");
        }
        let _ = writeln!(
            s,
            "adapter {i}: luid={} vendor=0x{:04x} vram={} MiB{tags}",
            format_luid(a.luid),
            a.vendor_id,
            a.dedicated_vram_bytes / (1024 * 1024)
        );
        if a.outputs.is_empty() {
            let _ = writeln!(s, "  outputs: none");
        }
        for (j, o) in a.outputs.iter().enumerate() {
            let _ = writeln!(
                s,
                "  output {j}: rect=({}, {})-({}, {}) size={}x{}",
                o.left,
                o.top,
                o.right,
                o.bottom,
                o.right - o.left,
                o.bottom - o.top
            );
        }
    }
    match r.chosen {
        Some(l) => {
            let _ = writeln!(s, "Together capture device: luid={}", format_luid(l));
        }
        None => {
            let _ = writeln!(s, "Together capture device: could not be created");
        }
    }
    if let Some(e) = &r.pdh_error {
        let _ = writeln!(
            s,
            "GPU Engine counters unavailable ({e}): per-process adapters are unknown."
        );
    }
    let software: Vec<Luid> = r
        .adapters
        .iter()
        .filter(|a| a.software && !a.unreadable)
        .map(|a| a.luid)
        .collect();
    for p in &r.processes {
        if r.pdh_error.is_some() {
            let _ = writeln!(s, "{}: unknown (counters unavailable)", p.label);
        } else if p.pid.is_none() {
            let _ = writeln!(s, "{}: process not found", p.label);
        } else if p.engines.is_empty() {
            let _ = writeln!(
                s,
                "no GPU engine activity seen for {} (it may not be rendering right now)",
                p.label
            );
        } else {
            for l in &p.loads {
                let _ = writeln!(
                    s,
                    "{}: luid={} busy={:.1}% (3D {:.1}%) engines={}{}",
                    p.label,
                    format_luid(l.luid),
                    l.total,
                    l.d3,
                    engtypes(&p.engines, l.luid),
                    if software.contains(&l.luid) {
                        " [software, ignored]"
                    } else {
                        ""
                    }
                );
            }
        }
    }
    if !r.processes.is_empty() {
        let parts: Vec<String> = r
            .processes
            .iter()
            .map(|p| {
                let loads: Vec<(Luid, f64)> = p.loads.iter().map(|l| (l.luid, l.total)).collect();
                let v = if r.pdh_error.is_some() {
                    Verdict::Unknown
                } else {
                    same_gpu(r.chosen, &loads, &software)
                };
                let mut t = format!("{}={}", p.label, v.as_str());
                if let (Verdict::Mixed, Some(c)) = (v, r.chosen) {
                    let (on, other) = busy_split(c, &loads, &software);
                    let _ = write!(t, "(chosen {on:.1}% other {other:.1}%)");
                }
                t
            })
            .collect();
        let _ = writeln!(s, "same GPU: {}", parts.join(" "));
        if r.processes
            .iter()
            .any(|p| p.pid.is_some() && !p.engines.is_empty())
            && r.processes.iter().any(|p| {
                p.pid.is_some()
                    && !p.engines.is_empty()
                    && p.loads.iter().all(|l| l.total <= BUSY_THRESHOLD)
            })
        {
            let _ = writeln!(
                s,
                "idle = instances exist but nothing was busy during the {} ms sample; retry while \
                 the call shows video.",
                r.sample_ms
            );
        }
    }
    if r.factory7_available {
        let _ = writeln!(
            s,
            "RegisterAdaptersChangedEvent: IDXGIFactory7 available. An adapter change cannot be \
             simulated here; use --watch <secs> to wait for a real one."
        );
    } else {
        let _ = writeln!(
            s,
            "RegisterAdaptersChangedEvent: IDXGIFactory7 unavailable on this system, so adapter \
             change notifications cannot be checked. An adapter change cannot be simulated."
        );
    }
    let _ = writeln!(
        s,
        "Note: per-process adapters come from the public GPU Engine perf counters (instance \
         names only, no injection). \"same GPU\" compares them with the adapter marked CHOSEN, which \
         is capture-bench's default device; together.exe may get another one via Windows \
         per-app GPU preference. DWM composes each monitor on the adapter that owns its output."
    );
    s
}

/// Enumerates adapters, creates the default capture device to learn its LUID, and reads
/// per-process GPU Engine instances for dwm and `pids`.
pub fn collect(pids: &[u32], sample_ms: u64) -> Result<AdapterReport, String> {
    // SAFETY: DXGI factory creation and enumeration; every COM object used below is owned by
    // this scope and the out-parameters are written by DXGI before being read.
    let (adapters, factory7_available) = unsafe {
        let factory: IDXGIFactory1 = CreateDXGIFactory1().map_err(|e| e.to_string())?;
        let factory7_available = factory.cast::<IDXGIFactory7>().is_ok();
        let mut adapters = Vec::new();
        let mut i = 0;
        while let Ok(adapter) = factory.EnumAdapters1(i) {
            i += 1;
            let Ok(desc) = adapter.GetDesc1() else {
                adapters.push(AdapterInfo {
                    luid: Luid { high: 0, low: 0 },
                    vendor_id: 0,
                    dedicated_vram_bytes: 0,
                    software: false,
                    outputs: Vec::new(),
                    unreadable: true,
                });
                continue;
            };
            let mut outputs = Vec::new();
            let mut j = 0;
            while let Ok(out) = adapter.EnumOutputs(j) {
                j += 1;
                if let Ok(od) = out.GetDesc() {
                    let r = od.DesktopCoordinates;
                    outputs.push(DesktopRect {
                        left: r.left,
                        top: r.top,
                        right: r.right,
                        bottom: r.bottom,
                    });
                }
            }
            adapters.push(AdapterInfo {
                luid: Luid {
                    high: desc.AdapterLuid.HighPart,
                    low: desc.AdapterLuid.LowPart,
                },
                vendor_id: desc.VendorId,
                dedicated_vram_bytes: desc.DedicatedVideoMemory as u64,
                software: desc.Flags & DXGI_ADAPTER_FLAG_SOFTWARE.0 as u32 != 0,
                outputs,
                unreadable: false,
            });
        }
        (adapters, factory7_available)
    };
    let chosen = chosen_luid();
    let (instances, pdh_error) = match enumerate_engine_instances() {
        Ok(names) => (
            names
                .iter()
                .filter_map(|n| parse_engine_instance(n))
                .collect::<Vec<_>>(),
            None,
        ),
        Err(e) => (Vec::new(), Some(e)),
    };
    let dwm_pid = find_pid_by_exe("dwm.exe");
    let wanted: Vec<String> = instances
        .iter()
        .filter(|i| Some(i.pid) == dwm_pid || pids.contains(&i.pid))
        .map(|i| i.name.clone())
        .collect();
    let util = if wanted.is_empty() || pdh_error.is_some() {
        HashMap::new()
    } else {
        sample_utilization(&wanted, sample_ms).unwrap_or_default()
    };
    let processes = build_processes(dwm_pid, pids, &instances, &util);
    Ok(AdapterReport {
        adapters,
        chosen,
        factory7_available,
        pdh_error,
        sample_ms,
        processes,
    })
}

/// Two-sample `\GPU Engine(<instance>)\Utilization Percentage` for the given instance names.
/// Rate counters need two collections, `sample_ms` apart. Instances that vanish or fail to
/// format are left out. Only instance names and numbers are handled.
pub fn sample_utilization(
    names: &[String],
    sample_ms: u64,
) -> Result<HashMap<String, f64>, String> {
    // SAFETY: the query handle is opened, used and closed here; every counter handle belongs
    // to that query and is only read before the query is closed.
    unsafe {
        let mut q = PDH_HQUERY::default();
        let st = PdhOpenQueryW(PCWSTR::null(), 0, &mut q);
        if st != 0 {
            return Err(format!("PDH error 0x{st:08X}"));
        }
        let mut counters: Vec<(&String, PDH_HCOUNTER)> = Vec::new();
        for n in names {
            let path: Vec<u16> = format!("\\GPU Engine({n})\\Utilization Percentage\0")
                .encode_utf16()
                .collect();
            let mut c = PDH_HCOUNTER::default();
            if PdhAddEnglishCounterW(q, PCWSTR(path.as_ptr()), 0, &mut c) == 0 {
                counters.push((n, c));
            }
        }
        let mut out = HashMap::new();
        let st1 = PdhCollectQueryData(q);
        std::thread::sleep(Duration::from_millis(sample_ms));
        let st2 = PdhCollectQueryData(q);
        if st1 == 0 && st2 == 0 {
            for (n, c) in counters {
                let mut v = PDH_FMT_COUNTERVALUE::default();
                if PdhGetFormattedCounterValue(c, PDH_FMT_DOUBLE, None, &mut v) == 0
                    && v.CStatus == 0
                {
                    out.insert(n.clone(), v.Anonymous.doubleValue);
                }
            }
        }
        let _ = PdhCloseQuery(q);
        if st1 != 0 || st2 != 0 {
            return Err("PDH sample failed".into());
        }
        Ok(out)
    }
}

fn chosen_luid() -> Option<Luid> {
    let gpu = GpuDevice::new().ok()?;
    let dxgi: IDXGIDevice = gpu.device().cast().ok()?;
    // SAFETY: `dxgi` is a live device; GetAdapter returns an owned adapter interface.
    unsafe {
        let adapter: IDXGIAdapter1 = dxgi.GetAdapter().ok()?.cast().ok()?;
        let d = adapter.GetDesc1().ok()?;
        Some(Luid {
            high: d.AdapterLuid.HighPart,
            low: d.AdapterLuid.LowPart,
        })
    }
}

/// Lists the instance names of the PDH "GPU Engine" object (names only, no counter values).
pub fn enumerate_engine_instances() -> Result<Vec<String>, String> {
    let mut counters_len = 0u32;
    let mut inst_len = 0u32;
    // SAFETY: PdhEnumObjectItemsW is called with either null/zero-length buffers (size query)
    // or buffers whose lengths are passed alongside them; the buffers outlive each call.
    unsafe {
        let st = PdhEnumObjectItemsW(
            PCWSTR::null(),
            PCWSTR::null(),
            w!("GPU Engine"),
            None,
            &mut counters_len,
            None,
            &mut inst_len,
            PERF_DETAIL_WIZARD,
            0,
        );
        if st != PDH_MORE_DATA && st != 0 {
            return Err(format!("PDH error 0x{st:08X}"));
        }
        for _ in 0..5 {
            let mut counters = vec![0u16; counters_len as usize + 16];
            let mut insts = vec![0u16; inst_len as usize + 4096];
            let mut cl = counters.len() as u32;
            let mut il = insts.len() as u32;
            let st = PdhEnumObjectItemsW(
                PCWSTR::null(),
                PCWSTR::null(),
                w!("GPU Engine"),
                Some(PWSTR(counters.as_mut_ptr())),
                &mut cl,
                Some(PWSTR(insts.as_mut_ptr())),
                &mut il,
                PERF_DETAIL_WIZARD,
                0,
            );
            if st == 0 {
                let used = (il as usize).min(insts.len());
                return Ok(insts[..used]
                    .split(|&c| c == 0)
                    .filter(|p| !p.is_empty())
                    .map(String::from_utf16_lossy)
                    .collect());
            }
            if st != PDH_MORE_DATA {
                return Err(format!("PDH error 0x{st:08X}"));
            }
            // The instance set grew between calls: retry with the new size.
            counters_len = cl;
            inst_len = il.saturating_add(il / 4);
        }
    }
    Err("PDH instance list kept changing".into())
}

/// Pid of the first process whose executable FILE NAME equals `exe` (case-insensitive).
/// No other process name is kept or printed.
pub fn find_pid_by_exe(exe: &str) -> Option<u32> {
    // SAFETY: snapshot handle is created, iterated with a correctly sized entry and closed here.
    unsafe {
        let snap = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0).ok()?;
        let mut e = PROCESSENTRY32W {
            dwSize: std::mem::size_of::<PROCESSENTRY32W>() as u32,
            ..Default::default()
        };
        let mut found = None;
        if Process32FirstW(snap, &mut e).is_ok() {
            loop {
                let n = e.szExeFile.iter().position(|&c| c == 0).unwrap_or(260);
                if String::from_utf16_lossy(&e.szExeFile[..n]).eq_ignore_ascii_case(exe) {
                    found = Some(e.th32ProcessID);
                    break;
                }
                if Process32NextW(snap, &mut e).is_err() {
                    break;
                }
            }
        }
        let _ = CloseHandle(snap);
        found
    }
}

/// Registers `RegisterAdaptersChangedEvent` and waits (event handle, no polling) up to `secs`.
/// Returns the result line, or an error when the wait itself failed.
pub fn watch(secs: u64) -> Result<String, String> {
    // SAFETY: event handle and factory are created, used and released in this function.
    unsafe {
        let factory: IDXGIFactory1 =
            CreateDXGIFactory1().map_err(|e| format!("watch: cannot create DXGI factory: {e}"))?;
        let Ok(f7) = factory.cast::<IDXGIFactory7>() else {
            return Ok("watch: IDXGIFactory7 unavailable, nothing to register\n".into());
        };
        let event: HANDLE = CreateEventW(None, false, false, None)
            .map_err(|e| format!("watch: cannot create event: {e}"))?;
        let cookie = match f7.RegisterAdaptersChangedEvent(event) {
            Ok(c) => c,
            Err(e) => {
                let _ = CloseHandle(event);
                return Err(format!("watch: RegisterAdaptersChangedEvent failed: {e}"));
            }
        };
        let secs = secs.min(WATCH_MAX_SECS);
        let ms = Duration::from_secs(secs).as_millis() as u32;
        let res = WaitForSingleObject(event, ms);
        let _ = f7.UnregisterAdaptersChangedEvent(cookie);
        let _ = CloseHandle(event);
        if res == WAIT_OBJECT_0 {
            Ok("watch: adapter change observed\n".into())
        } else if res == WAIT_TIMEOUT {
            Ok(format!("watch: no change observed in {secs} s\n"))
        } else if res == WAIT_FAILED {
            Err("watch: wait failed (WAIT_FAILED)".into())
        } else {
            Err(format!("watch: unexpected wait result {}", res.0))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn lu(high: i32, low: u32) -> Luid {
        Luid { high, low }
    }

    fn fake(chosen: Option<Luid>, f7: bool) -> AdapterReport {
        AdapterReport {
            adapters: vec![
                AdapterInfo {
                    luid: lu(0, 0xabcd),
                    vendor_id: 0x10de,
                    dedicated_vram_bytes: 8 * 1024 * 1024 * 1024,
                    software: false,
                    outputs: vec![DesktopRect {
                        left: 0,
                        top: 0,
                        right: 1920,
                        bottom: 1080,
                    }],
                    unreadable: false,
                },
                AdapterInfo {
                    luid: lu(1, 0x1f),
                    vendor_id: 0x1414,
                    dedicated_vram_bytes: 0,
                    software: true,
                    outputs: vec![],
                    unreadable: false,
                },
                AdapterInfo {
                    luid: lu(0, 0),
                    vendor_id: 0,
                    dedicated_vram_bytes: 0,
                    software: false,
                    outputs: vec![],
                    unreadable: true,
                },
            ],
            chosen,
            factory7_available: f7,
            pdh_error: None,
            sample_ms: 1000,
            processes: vec![],
        }
    }

    fn args(v: &[&str]) -> Vec<String> {
        v.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn formats_luid_like_the_counters() {
        assert_eq!(format_luid(lu(0, 0xabcd)), "0x00000000_0x0000ABCD");
        assert_eq!(format_luid(lu(-1, 0x1f)), "0xFFFFFFFF_0x0000001F");
        let out = format_report(&fake(None, true));
        assert!(out.contains("luid=0x00000000_0x0000ABCD"));
        assert!(out.contains("vendor=0x10de"));
        assert!(out.contains("vram=8192 MiB"));
        assert!(out.contains("rect=(0, 0)-(1920, 1080)"));
    }

    #[test]
    fn marks_software_and_unreadable_adapters() {
        let out = format_report(&fake(None, true));
        let l1 = out.lines().find(|l| l.starts_with("adapter 1")).unwrap();
        assert!(l1.contains("[software]"));
        let l0 = out.lines().find(|l| l.starts_with("adapter 0")).unwrap();
        assert!(!l0.contains("[software]"));
        let l2 = out.lines().find(|l| l.starts_with("adapter 2")).unwrap();
        assert!(l2.contains("unreadable"));
    }

    #[test]
    fn marks_chosen_adapter_once() {
        let out = format_report(&fake(Some(lu(0, 0xabcd)), true));
        assert_eq!(out.matches("[CHOSEN").count(), 1);
        let l0 = out.lines().find(|l| l.starts_with("adapter 0")).unwrap();
        assert!(l0.contains("[CHOSEN"));
    }

    #[test]
    fn reports_factory7_state() {
        assert!(format_report(&fake(None, false)).contains("IDXGIFactory7 unavailable"));
        let ok = format_report(&fake(None, true));
        assert!(ok.contains("IDXGIFactory7 available"));
        assert!(ok.contains("cannot be simulated"));
    }

    #[test]
    fn parses_valid_instance_names() {
        let i = parse_engine_instance(
            "pid_1234_luid_0x00000000_0x0000F6F6_phys_0_eng_3_engtype_VideoDecode",
        )
        .unwrap();
        assert_eq!(i.pid, 1234);
        assert_eq!(i.luid, lu(0, 0xF6F6));
        assert_eq!(i.engtype, "VideoDecode");
        let j = parse_engine_instance("pid_4_luid_0xFFFFFFFF_0x00012350_phys_0_eng_0_engtype_3D")
            .unwrap();
        assert_eq!(j.luid, lu(-1, 0x12350));
        assert_eq!(j.engtype, "3D");
    }

    #[test]
    fn rejects_malformed_instance_names() {
        for bad in [
            "",
            "pid_x_luid_0x0_0x1_phys_0_eng_0_engtype_3D",
            "pid_1_luid_0xZZ_0x1_phys_0_eng_0_engtype_3D",
            "pid_1_luid_0x0_0x1_phys_0_eng_0",
            "pid_1_luid_0x0_0x1_phys_0_eng_0_engtype_",
            "pid_1_luid_0x0_phys_0_eng_0_engtype_3D",
            "pid_99999999999_luid_0x0_0x1_phys_0_eng_0_engtype_3D",
            "total",
        ] {
            assert!(parse_engine_instance(bad).is_none(), "{bad}");
        }
    }

    #[test]
    fn groups_engines_and_sums_utilization_per_pid() {
        let names = [
            "pid_7_luid_0x00000000_0x0000000A_phys_0_eng_0_engtype_3D",
            "pid_7_luid_0x00000000_0x0000000A_phys_0_eng_1_engtype_3D",
            "pid_7_luid_0x00000000_0x0000000A_phys_0_eng_2_engtype_Copy",
            "pid_7_luid_0x00000000_0x0000000B_phys_0_eng_0_engtype_Copy",
            "pid_8_luid_0x00000000_0x0000000A_phys_0_eng_0_engtype_3D",
        ];
        let inst: Vec<_> = names
            .iter()
            .filter_map(|n| parse_engine_instance(n))
            .collect();
        assert_eq!(engines_for_pid(&inst, 7).len(), 3);
        let mut util = HashMap::new();
        util.insert(names[0].to_string(), 10.0);
        util.insert(names[1].to_string(), 1.0);
        util.insert(names[2].to_string(), 1.4);
        util.insert(names[4].to_string(), 5.0);
        let loads = loads_for_pid(&inst, 7, &util);
        assert_eq!(loads.len(), 2);
        assert!((loads[0].total - 12.4).abs() < 1e-9);
        assert!((loads[0].d3 - 11.0).abs() < 1e-9);
        assert_eq!(loads[1].total, 0.0);

        let mut r = fake(Some(lu(0, 0xA)), true);
        r.processes = build_processes(Some(8), &[7, 99], &inst, &util);
        let out = format_report(&r);
        assert!(
            out.contains("pid 7: luid=0x00000000_0x0000000A busy=12.4% (3D 11.0%) engines=3D,Copy")
        );
        assert!(out.contains("pid 7: luid=0x00000000_0x0000000B busy=0.0% (3D 0.0%) engines=Copy"));
        assert!(out.contains(
            "no GPU engine activity seen for pid 99 (it may not be rendering right now)"
        ));
        assert!(out.contains("same GPU: dwm=yes pid 7=yes pid 99=unknown"));
    }

    #[test]
    fn same_gpu_decision_from_measured_load() {
        let c = lu(0, 1);
        let other = lu(0, 2);
        let warp = lu(1, 9);
        assert_eq!(same_gpu(Some(c), &[(c, 12.0)], &[]), Verdict::Yes);
        assert_eq!(same_gpu(Some(c), &[(other, 12.0)], &[]), Verdict::No);
        assert_eq!(
            same_gpu(Some(c), &[(c, 12.0), (other, 3.0)], &[]),
            Verdict::Mixed
        );
        assert_eq!(
            same_gpu(Some(c), &[(c, 0.0), (other, 0.2)], &[]),
            Verdict::Idle
        );
        assert_eq!(same_gpu(Some(c), &[(c, 0.5)], &[]), Verdict::Idle);
        assert_eq!(same_gpu(Some(c), &[], &[]), Verdict::Unknown);
        assert_eq!(same_gpu(None, &[(c, 50.0)], &[]), Verdict::Unknown);
        // Hybrid: instances on both hardware adapters, load on only one of them.
        assert_eq!(
            same_gpu(Some(c), &[(c, 8.0), (other, 0.0)], &[]),
            Verdict::Yes
        );
        assert_eq!(
            same_gpu(Some(c), &[(c, 0.0), (other, 8.0)], &[]),
            Verdict::No
        );
        // Software (WARP) load is ignored; only-software means unknown.
        assert_eq!(
            same_gpu(Some(c), &[(c, 3.0), (warp, 90.0)], &[warp]),
            Verdict::Yes
        );
        assert_eq!(
            same_gpu(Some(c), &[(warp, 90.0)], &[warp]),
            Verdict::Unknown
        );
        let (on, off) = busy_split(c, &[(c, 3.0), (other, 4.0), (warp, 9.0)], &[warp]);
        assert_eq!((on, off), (3.0, 4.0));
    }

    #[test]
    fn mixed_verdict_prints_both_percentages() {
        let names = [
            "pid_7_luid_0x00000000_0x0000000A_phys_0_eng_0_engtype_3D",
            "pid_7_luid_0x00000000_0x0000000B_phys_0_eng_0_engtype_3D",
        ];
        let inst: Vec<_> = names
            .iter()
            .filter_map(|n| parse_engine_instance(n))
            .collect();
        let mut util = HashMap::new();
        util.insert(names[0].to_string(), 12.0);
        util.insert(names[1].to_string(), 3.0);
        let mut r = fake(Some(lu(0, 0xA)), true);
        r.processes = build_processes(None, &[7], &inst, &util);
        let out = format_report(&r);
        assert!(
            out.contains("pid 7=mixed(chosen 12.0% other 3.0%)"),
            "{out}"
        );
    }

    #[test]
    fn idle_verdict_asks_for_a_retry() {
        let names = ["pid_7_luid_0x00000000_0x0000000A_phys_0_eng_0_engtype_3D"];
        let inst: Vec<_> = names
            .iter()
            .filter_map(|n| parse_engine_instance(n))
            .collect();
        let mut r = fake(Some(lu(0, 0xA)), true);
        r.processes = build_processes(None, &[7], &inst, &HashMap::new());
        let out = format_report(&r);
        assert!(out.contains("pid 7=idle"));
        assert!(out.contains("retry while the call shows video"));
    }

    #[test]
    fn parses_sample_ms_argument() {
        assert_eq!(parse_sample_ms(&args(&["adapters"])).unwrap(), 1000);
        assert_eq!(
            parse_sample_ms(&args(&["--sample-ms", "500"])).unwrap(),
            500
        );
        assert_eq!(parse_sample_ms(&args(&["--sample-ms", "1"])).unwrap(), 200);
        assert_eq!(
            parse_sample_ms(&args(&["--sample-ms", "999999"])).unwrap(),
            5000
        );
        assert!(parse_sample_ms(&args(&["--sample-ms"])).is_err());
        assert!(parse_sample_ms(&args(&["--sample-ms", "x"])).is_err());
        assert!(parse_sample_ms(&args(&["--sample-ms", "-5"])).is_err());
    }

    #[test]
    fn missing_dwm_and_unavailable_counters_are_reported() {
        let mut r = fake(Some(lu(0, 1)), true);
        r.processes = build_processes(None, &[], &[], &HashMap::new());
        let out = format_report(&r);
        assert!(out.contains("dwm: process not found"));
        assert!(out.contains("same GPU: dwm=unknown"));
        r.pdh_error = Some("PDH error 0x1".into());
        let out = format_report(&r);
        assert!(out.contains("GPU Engine counters unavailable"));
        assert!(out.contains("dwm: unknown (counters unavailable)"));
    }

    #[test]
    fn parses_watch_argument() {
        assert_eq!(parse_watch(&args(&["adapters"])).unwrap(), None);
        let w = parse_watch(&args(&["adapters", "--watch", "30"]))
            .unwrap()
            .unwrap();
        assert_eq!((w.requested, w.effective), (30, 30));
        let w = parse_watch(&args(&["--watch", "99999"])).unwrap().unwrap();
        assert_eq!((w.requested, w.effective), (99999, WATCH_MAX_SECS));
        assert!(watch_header(w).contains("clamped to 3600"));
        for bad in [
            &["--watch"][..],
            &["--watch", "abc"],
            &["--watch", "-1"],
            &["--watch", "99999999999999999999999"],
            &["--watch", "--pid", "1"],
            &["--watch", "1", "--watch", "2"],
        ] {
            assert!(parse_watch(&args(bad)).is_err(), "{bad:?}");
        }
    }

    #[test]
    fn parses_pid_arguments() {
        assert_eq!(parse_pids(&args(&["adapters"])).unwrap(), Vec::<u32>::new());
        assert_eq!(
            parse_pids(&args(&["--pid", "12", "--watch", "1", "--pid", "34"])).unwrap(),
            vec![12, 34]
        );
        assert!(parse_pids(&args(&["--pid"])).is_err());
        assert!(parse_pids(&args(&["--pid", "x"])).is_err());
        assert!(parse_pids(&args(&["--pid", "-3"])).is_err());
    }
}
