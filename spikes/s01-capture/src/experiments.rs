//! Scenario driver: starts our own sources, runs `s01 wgc|dwm` as a child, manipulates the source window and
//! records numbers. Only processes started here are touched; everything is assigned to a kill-on-close job.
use crate::ctl;
use crate::edge;
use crate::util::*;
use std::collections::HashSet;
use std::io::{BufRead, BufReader, Write};
use std::os::windows::io::AsRawHandle;
use std::process::{Child, Command, Stdio};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use windows::Win32::Foundation::{HANDLE, HWND, POINT};
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::System::JobObjects::*;
use windows::Win32::UI::Input::KeyboardAndMouse::*;
use windows::Win32::UI::WindowsAndMessaging::*;

const BACKDROP: (i32, i32, i32, i32) = (0, 0, 1640, 620);
const REGIONS: &str = "100,100,360,240;400,120,300,300";
const POS: &str = "900,40;1290,40";
const CARDS: [(i32, i32, i32, i32); 2] = [(900, 40, 360, 240), (1290, 40, 300, 300)];

type Lines = Arc<Mutex<Vec<(Instant, String)>>>;

struct Proc {
    child: Child,
    lines: Lines,
}

impl Proc {
    fn pid(&self) -> u32 {
        self.child.id()
    }
    fn find(&self, needle: &str) -> Option<String> {
        self.lines.lock().unwrap().iter().find(|(_, l)| l.contains(needle)).map(|(_, l)| l.clone())
    }
    fn wait_for(&self, needle: &str, secs: u64) -> bool {
        let t = Instant::now();
        while t.elapsed() < Duration::from_secs(secs) {
            if self.find(needle).is_some() {
                return true;
            }
            std::thread::sleep(Duration::from_millis(100));
        }
        false
    }
    fn kill(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

struct Ctx {
    exe: String,
    job: HANDLE,
    my_pids: HashSet<u32>,
    out: std::fs::File,
    evidence: std::path::PathBuf,
    quick: bool,
    notes: Vec<String>,
}

impl Ctx {
    fn log(&mut self, s: &str) {
        println!("{s}");
        let _ = writeln!(self.out, "{s}");
    }
    fn spawn(&mut self, args: &[&str]) -> Proc {
        let mut child = Command::new(&self.exe).args(args).stdout(Stdio::piped()).stderr(Stdio::inherit()).spawn().expect("spawn");
        self.adopt(&child);
        let lines: Lines = Arc::new(Mutex::new(Vec::new()));
        let rd = BufReader::new(child.stdout.take().unwrap());
        let l2 = lines.clone();
        std::thread::spawn(move || {
            for l in rd.lines().map_while(Result::ok) {
                l2.lock().unwrap().push((Instant::now(), l));
            }
        });
        Proc { child, lines }
    }
    fn adopt(&mut self, child: &Child) {
        self.my_pids.insert(child.id());
        // SAFETY: handle belongs to the child we just spawned.
        unsafe {
            let _ = AssignProcessToJobObject(self.job, HANDLE(child.as_raw_handle()));
        }
    }
}

// ---------------------------------------------------------------- screen grabbing / PNG

struct Grab {
    w: i32,
    h: i32,
    screen: HDC,
    mem: HDC,
    dib: HBITMAP,
    bits: *mut u8,
}

impl Grab {
    fn new(w: i32, h: i32) -> Grab {
        // SAFETY: standard GDI setup; released in Drop.
        unsafe {
            let screen = GetDC(None);
            let mem = CreateCompatibleDC(Some(screen));
            let bmi = BITMAPINFO { bmiHeader: BITMAPINFOHEADER { biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32, biWidth: w, biHeight: -h, biPlanes: 1, biBitCount: 32, biCompression: 0, ..Default::default() }, ..Default::default() };
            let mut bits = std::ptr::null_mut();
            let dib = CreateDIBSection(Some(screen), &bmi, DIB_RGB_COLORS, &mut bits, None, 0).unwrap();
            SelectObject(mem, dib.into());
            Grab { w, h, screen, mem, dib, bits: bits as *mut u8 }
        }
    }
    fn grab(&self, x: i32, y: i32) -> &[u8] {
        // SAFETY: bits points to w*h*4 bytes owned by the DIB.
        unsafe {
            let _ = BitBlt(self.mem, 0, 0, self.w, self.h, Some(self.screen), x, y, SRCCOPY | CAPTUREBLT);
            std::slice::from_raw_parts(self.bits, (self.w * self.h * 4) as usize)
        }
    }
}

impl Drop for Grab {
    fn drop(&mut self) {
        // SAFETY: releases what new() created.
        unsafe {
            let _ = DeleteObject(self.dib.into());
            let _ = DeleteDC(self.mem);
            ReleaseDC(None, self.screen);
        }
    }
}

fn crc32(data: &[u8], mut c: u32) -> u32 {
    c = !c;
    for &b in data {
        c ^= b as u32;
        for _ in 0..8 {
            c = if c & 1 != 0 { 0xEDB88320 ^ (c >> 1) } else { c >> 1 };
        }
    }
    !c
}

fn write_png(path: &std::path::Path, w: i32, h: i32, bgra: &[u8]) {
    let mut raw = Vec::with_capacity((w * h * 3 + h) as usize);
    for y in 0..h as usize {
        raw.push(0);
        for x in 0..w as usize {
            let i = (y * w as usize + x) * 4;
            raw.extend_from_slice(&[bgra[i + 2], bgra[i + 1], bgra[i]]);
        }
    }
    let mut z = vec![0x78, 0x01];
    let mut chunks = raw.chunks(65535).peekable();
    while let Some(c) = chunks.next() {
        z.push(if chunks.peek().is_none() { 1 } else { 0 });
        z.extend_from_slice(&(c.len() as u16).to_le_bytes());
        z.extend_from_slice(&(!(c.len() as u16)).to_le_bytes());
        z.extend_from_slice(c);
    }
    let (mut a, mut b) = (1u32, 0u32);
    for &x in &raw {
        a = (a + x as u32) % 65521;
        b = (b + a) % 65521;
    }
    z.extend_from_slice(&((b << 16) | a).to_be_bytes());
    let mut out = vec![0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A];
    let mut chunk = |t: &[u8; 4], d: &[u8]| {
        out.extend_from_slice(&(d.len() as u32).to_be_bytes());
        out.extend_from_slice(t);
        out.extend_from_slice(d);
        let c = crc32(d, crc32(t, 0));
        out.extend_from_slice(&c.to_be_bytes());
    };
    let mut ihdr = Vec::new();
    ihdr.extend_from_slice(&(w as u32).to_be_bytes());
    ihdr.extend_from_slice(&(h as u32).to_be_bytes());
    ihdr.extend_from_slice(&[8, 2, 0, 0, 0]);
    chunk(b"IHDR", &ihdr);
    chunk(b"IDAT", &z);
    chunk(b"IEND", &[]);
    std::fs::write(path, out).unwrap();
}

/// Screenshot of a rect that must lie inside our own opaque backdrop window (privacy guard).
fn shot(cx: &mut Ctx, name: &str, r: (i32, i32, i32, i32)) {
    let (b, e) = (BACKDROP, (r.0 + r.2, r.1 + r.3));
    assert!(r.0 >= b.0 && r.1 >= b.1 && e.0 <= b.0 + b.2 && e.1 <= b.1 + b.3, "screenshot rect outside own backdrop");
    let g = Grab::new(r.2, r.3);
    // privacy guard: border pixels of the grab must be the backdrop colour (24,24,32), i.e. only our own windows are in the crop
    let probes = [(2, 2), (r.2 - 3, 2), (2, r.3 - 3), (r.2 - 3, r.3 - 3), (r.2 / 2, 2), (r.2 / 2, r.3 - 3), (2, r.3 / 2)];
    let mut px = Vec::new();
    let mut ok = false;
    for attempt in 0..4 {
        px = g.grab(r.0, r.1).to_vec();
        let bad: Vec<_> = probes.iter().filter(|&&(x, y)| {
            let i = ((y * r.2 + x) * 4) as usize;
            (px[i + 2], px[i + 1], px[i]) != (24, 24, 32)
        }).collect();
        if bad.is_empty() {
            ok = true;
            break;
        }
        cx.log(&format!("  shot guard attempt {attempt}: {} probe(s) not backdrop colour, e.g. {:?}", bad.len(), bad[0]));
        std::thread::sleep(Duration::from_millis(800));
    }
    if !ok {
        cx.log(&format!("SHOT {name} SKIPPED: backdrop not intact (foreign pixels could be in the crop)"));
        return;
    }
    let p = cx.evidence.join(format!("{name}.png"));
    write_png(&p, r.2, r.3, &px);
    cx.log(&format!("SHOT {}", p.display()));
}

/// Rate of visible pixel changes in a screen rect (changes/s) and the sampling rate used.
fn visual_rate(r: (i32, i32, i32, i32), secs: f64) -> (f64, f64) {
    let g = Grab::new(r.2, r.3);
    let hash = |d: &[u8]| {
        let mut h: u64 = 0xcbf29ce484222325;
        for c in d.chunks_exact(8) {
            h = (h ^ u64::from_le_bytes(c.try_into().unwrap())).wrapping_mul(0x100000001b3);
        }
        h
    };
    let t = Instant::now();
    let (mut last, mut changes, mut n) = (hash(g.grab(r.0, r.1)), 0u32, 0u32);
    while t.elapsed().as_secs_f64() < secs {
        let h = hash(g.grab(r.0, r.1));
        n += 1;
        if h != last {
            changes += 1;
            last = h;
        }
    }
    let el = t.elapsed().as_secs_f64();
    (changes as f64 / el, n as f64 / el)
}

// ---------------------------------------------------------------- sources

struct Source {
    kind: &'static str,
    pid: u32,
    hwnd: HWND,
    proc: Option<Proc>,
    edge: Option<Child>,
}

impl Source {
    fn rect(&self) -> RectT {
        let r = window_rect(self.hwnd);
        (r.left, r.top, r.right - r.left, r.bottom - r.top)
    }
    fn kill(&mut self) {
        if let Some(p) = &mut self.proc {
            p.kill();
        }
        if let Some(e) = &mut self.edge {
            let _ = Command::new("taskkill").args(["/PID", &e.id().to_string(), "/T", "/F"]).stdout(Stdio::null()).stderr(Stdio::null()).status();
            let _ = e.wait();
        }
    }
}
type RectT = (i32, i32, i32, i32);

fn start_source(cx: &mut Ctx, kind: &'static str) -> Option<Source> {
    if kind == "testsrc" {
        let p = cx.spawn(&["testsrc", "--topmost", "--x", "20", "--y", "20"]);
        if !p.wait_for("READY", 10) {
            return None;
        }
        let pid = p.pid();
        let hwnd = find_window(Some(pid), None)?;
        Some(Source { kind, pid, hwnd, proc: Some(p), edge: None })
    } else {
        let child = edge::start(20, 20, 816, 489).ok()?;
        cx.adopt(&child);
        let t = Instant::now();
        let mut hwnd = None;
        while t.elapsed() < Duration::from_secs(20) {
            if let Some(h) = find_window(None, Some("S01 edge source")) {
                hwnd = Some(h);
                break;
            }
            std::thread::sleep(Duration::from_millis(200));
        }
        let h = hwnd?;
        let wpid = window_pid(h);
        if wpid != child.id() {
            cx.log(&format!("NOTE edge window pid {wpid} != spawned pid {}: window belongs to another Edge process, aborting this source", child.id()));
            let _ = Command::new("taskkill").args(["/PID", &child.id().to_string(), "/T", "/F"]).stdout(Stdio::null()).status();
            return None;
        }
        std::thread::sleep(Duration::from_millis(1500));
        ctl::place(h, 20, 20, 816, 489, true);
        Some(Source { kind, pid: wpid, hwnd: h, proc: None, edge: Some(child) })
    }
}

fn start_backdrop(cx: &mut Ctx) -> Proc {
    let p = cx.spawn(&["testsrc", "--solid", "24,24,32", "--topmost", "--title", "S01 backdrop", "--x", &BACKDROP.0.to_string(), "--y", &BACKDROP.1.to_string(), "--w", &BACKDROP.2.to_string(), "--h", &BACKDROP.3.to_string()]);
    p.wait_for("READY", 10);
    p
}

// ---------------------------------------------------------------- measuring

#[derive(Default, Clone)]
struct Meas {
    arrived: f64,
    presented: Vec<f64>,
    vis: Vec<f64>,
    ws: f64,
    cpu: f64,
    n: usize,
    last: String,
}

fn kv(line: &str, key: &str) -> Option<String> {
    let k = format!("{key}=");
    line.split_whitespace().find_map(|t| t.strip_prefix(k.as_str()).map(str::to_string))
}

fn parse_stats(p: &Proc, from: Instant, to: Instant) -> Meas {
    let mut m = Meas::default();
    for (t, l) in p.lines.lock().unwrap().iter() {
        if *t < from || *t > to || !l.starts_with("STAT") {
            continue;
        }
        m.n += 1;
        m.arrived += kv(l, "arrived").and_then(|v| v.parse::<f64>().ok()).unwrap_or(0.0);
        if let Some(pr) = kv(l, "presented") {
            for (i, v) in pr.split(',').enumerate() {
                if m.presented.len() <= i {
                    m.presented.push(0.0);
                }
                m.presented[i] += v.parse::<f64>().unwrap_or(0.0);
            }
        }
        m.ws = m.ws.max(kv(l, "ws").and_then(|v| v.parse().ok()).unwrap_or(0.0));
        m.cpu += kv(l, "cpu_all").and_then(|v| v.parse::<f64>().ok()).unwrap_or(0.0);
        m.last = l.clone();
    }
    if m.n > 0 {
        let n = m.n as f64;
        m.arrived /= n;
        m.cpu /= n;
        for v in m.presented.iter_mut() {
            *v /= n;
        }
    }
    m
}

/// Measures `secs` seconds: child STAT lines + visible change rate of each card rect.
fn measure(cx: &mut Ctx, mode: &str, srcn: &str, scen: &str, child: &Proc, src: &Source, secs: f64, note: &str) -> Meas {
    // phase 1: counters only (no screen sampling, which itself loads DWM/GPU); phase 2: visual change rate per card
    let start = Instant::now();
    std::thread::sleep(Duration::from_secs_f64(secs));
    let mut m = parse_stats(child, start, Instant::now());
    let mut vis = Vec::new();
    for c in CARDS {
        vis.push(visual_rate(c, 2.0).0);
    }
    m.vis = vis;
    let iconic = ctl::is_iconic(src.hwnd);
    let f = |v: &[f64]| v.iter().map(|x| format!("{x:.1}")).collect::<Vec<_>>().join("/");
    cx.log(&format!("RES mode={mode} src={srcn} scen={scen} arrived/s={:.1} presented/s={} visual_changes/s={} child_ws_mb={:.1} child_cpu_all%={:.2} src_iconic_at_end={iconic} {note}", m.arrived, f(&m.presented), f(&m.vis), m.ws, m.cpu));
    m
}

fn ensure_visible(cx: &mut Ctx, src: &Source, why: &str) {
    if ctl::is_iconic(src.hwnd) {
        cx.notes.push(format!("source was minimized by an external actor ({why}); restored"));
        cx.log(&format!("NOTE source minimized externally before {why}: restoring"));
        ctl::restore(src.hwnd);
        std::thread::sleep(Duration::from_millis(1200));
    }
}

fn scenarios(cx: &mut Ctx, mode: &str, kind: &'static str) {
    cx.log(&format!("=== scenarios mode={mode} source={kind}"));
    let mut bd = start_backdrop(cx);
    let Some(mut src) = start_source(cx, kind) else {
        cx.log("FAIL could not start source");
        bd.kill();
        return;
    };
    let src_args = ["--pid".to_string(), src.pid.to_string()];
    let mut child = cx.spawn(&[mode, &src_args[0], &src_args[1], "--regions", REGIONS, "--pos", POS, "--shape", "rounded,heart", "--fps", "30", "--duration", "900"]);
    let ready = child.wait_for(if mode == "wgc" { "CAPTURE started" } else { "CARD 1" }, 15);
    cx.log(&format!("child ready={ready} pid={}", child.pid()));
    for l in child.lines.lock().unwrap().iter().filter(|(_, l)| l.starts_with("BORDER") || l.starts_with("SOURCE") || l.starts_with("THUMB") || l.starts_with("CARD") || l.starts_with("ITEM") || l.starts_with("HOTKEY")) {
        println!("  child: {}", l.1);
    }
    std::thread::sleep(Duration::from_secs(3));
    let dur = if cx.quick { 3.0 } else { 6.0 };

    // (a) normal
    ensure_visible(cx, &src, "a");
    measure(cx, mode, kind, "a_normal", &child, &src, dur, "");
    let full = (60, 0, 1580, 620); // stays clear of a foreign always-on-top strip seen at the screen edge (x<30)
    shot(cx, &format!("{mode}-{kind}-a-normal"), full);

    // (b) occluded by another of our windows
    let r = src.rect();
    let mut occ = cx.spawn(&["testsrc", "--solid", "40,40,200", "--topmost", "--title", "S01 occluder", "--x", &(r.0 - 4).to_string(), "--y", &(r.1 - 4).to_string(), "--w", &(r.2 + 8).to_string(), "--h", &(r.3 + 8).to_string()]);
    occ.wait_for("READY", 5);
    std::thread::sleep(Duration::from_secs(1));
    measure(cx, mode, kind, "b_occluded", &child, &src, dur, "(source fully covered by own opaque window)");
    shot(cx, &format!("{mode}-{kind}-b-occluded"), full);
    occ.kill();
    std::thread::sleep(Duration::from_secs(1));

    // (c) partially off-screen (most of the window right of the screen edge, regions included)
    ctl::move_to(src.hwnd, 1620, 20);
    std::thread::sleep(Duration::from_secs(1));
    measure(cx, mode, kind, "c_offscreen", &child, &src, dur, "(window moved to x=1620, only ~300px on a 1920 screen)");
    ctl::move_to(src.hwnd, 20, 20);
    std::thread::sleep(Duration::from_secs(1));

    // (d) minimize / restore
    ensure_visible(cx, &src, "d");
    ctl::minimize(src.hwnd);
    std::thread::sleep(Duration::from_millis(1500));
    measure(cx, mode, kind, "d1_minimized", &child, &src, dur, "(SW_MINIMIZE)");
    shot(cx, &format!("{mode}-{kind}-d-minimized"), full);
    ctl::restore(src.hwnd);
    std::thread::sleep(Duration::from_millis(1500));
    measure(cx, mode, kind, "d2_restored", &child, &src, dur, "(SW_RESTORE)");

    // (e) resize
    ensure_visible(cx, &src, "e");
    let mark = Instant::now();
    ctl::place(src.hwnd, 20, 20, 1000, 580, true);
    std::thread::sleep(Duration::from_secs(2));
    measure(cx, mode, kind, "e_resized", &child, &src, dur, "(816x489 -> 1000x580)");
    for (t, l) in child.lines.lock().unwrap().iter() {
        if *t >= mark && (l.starts_with("EVENT") || (mode == "dwm" && l.contains("srcsize") && l.contains("t=")))  && !l.starts_with("STAT") {
            println!("  child: {l}");
        }
    }
    let mut seen = HashSet::new();
    for (t, l) in child.lines.lock().unwrap().iter() {
        if *t >= mark && l.starts_with("STAT") && mode == "dwm" {
            if let Some(s) = kv(l, "srcsize") {
                if seen.insert(s.clone()) {
                    println!("  child: dwm srcsize after resize: {s}");
                }
            }
        }
    }
    shot(cx, &format!("{mode}-{kind}-e-resized"), full);

    // (f) source closed
    let mark = Instant::now();
    if kind == "testsrc" {
        ctl::close(src.hwnd);
    } else {
        ctl::close(src.hwnd);
        std::thread::sleep(Duration::from_secs(2));
    }
    std::thread::sleep(Duration::from_secs(4));
    let alive = unsafe { IsWindow(Some(src.hwnd)).as_bool() };
    cx.log(&format!("RES mode={mode} src={kind} scen=f_closed source_window_alive_after_close={alive}"));
    let mut closed_line = None;
    for (t, l) in child.lines.lock().unwrap().iter() {
        if *t >= mark && (l.contains("Closed") || l.starts_with("ERROR") || (l.starts_with("STAT") && (l.contains("closed=true") || l.contains("src_alive=false") || l.contains("ERR")))) && closed_line.is_none() {
            closed_line = Some((t.duration_since(mark).as_secs_f64(), l.clone()));
        }
    }
    cx.log(&format!("RES mode={mode} src={kind} scen=f_closed first_signal={:?}", closed_line));
    if mode == "dwm" {
        let mut last = child.lines.lock().unwrap().iter().filter(|(_, l)| l.starts_with("STAT")).last().map(|x| x.1.clone());
        cx.log(&format!("RES mode={mode} src={kind} scen=f_closed last_stat={:?}", last.take()));
    }
    shot(cx, &format!("{mode}-{kind}-f-closed"), full);

    child.kill();
    src.kill();
    bd.kill();
    std::thread::sleep(Duration::from_millis(500));
}

// ---------------------------------------------------------------- click-through

fn send_hotkey() {
    let k = |vk: VIRTUAL_KEY, up: bool| INPUT { r#type: INPUT_KEYBOARD, Anonymous: INPUT_0 { ki: KEYBDINPUT { wVk: vk, dwFlags: if up { KEYEVENTF_KEYUP } else { KEYBD_EVENT_FLAGS(0) }, ..Default::default() } } };
    let seq = [k(VK_CONTROL, false), k(VK_SHIFT, false), k(VIRTUAL_KEY(0x58), false), k(VIRTUAL_KEY(0x58), true), k(VK_SHIFT, true), k(VK_CONTROL, true)];
    // SAFETY: well-formed INPUT array.
    unsafe { SendInput(&seq, std::mem::size_of::<INPUT>() as i32) };
}

fn click_at(x: i32, y: i32) {
    let m = |f: MOUSE_EVENT_FLAGS| INPUT { r#type: INPUT_MOUSE, Anonymous: INPUT_0 { mi: MOUSEINPUT { dwFlags: f, ..Default::default() } } };
    // SAFETY: cursor position is moved, clicked and restored by the caller.
    unsafe {
        let _ = SetCursorPos(x, y);
        std::thread::sleep(Duration::from_millis(80));
        SendInput(&[m(MOUSEEVENTF_LEFTDOWN), m(MOUSEEVENTF_LEFTUP)], std::mem::size_of::<INPUT>() as i32);
    }
    std::thread::sleep(Duration::from_millis(300));
}

fn who_at(cx: &Ctx, x: i32, y: i32) -> (String, bool) {
    // SAFETY: plain call.
    let h = unsafe { WindowFromPoint(POINT { x, y }) };
    (format!("{}(pid {})", window_class(h), window_pid(h)), cx.my_pids.contains(&window_pid(h)))
}

fn clicks(h: HWND) -> u32 {
    window_title(h).split("clicks=").nth(1).and_then(|s| s.trim_end_matches(']').parse().ok()).unwrap_or(0)
}

fn step(cx: &mut Ctx, report: &mut Vec<String>, th: HWND, label: &str, pt: (i32, i32)) {
    let (who, mine) = who_at(cx, pt.0, pt.1);
    if !mine {
        report.push(format!("{label}: point resolves to a foreign window {who}: click skipped"));
        return;
    }
    let before = clicks(th);
    click_at(pt.0, pt.1);
    let after = clicks(th);
    report.push(format!("{label}: WindowFromPoint={who}, click reached target window: {}", after > before));
}

fn clickthrough(cx: &mut Ctx, mode: &str, ctmode: &str, ct_start: bool) {
    cx.log(&format!("=== click-through mode={mode} ct-mode={ctmode} ct-start={ct_start}"));
    let mut bd = start_backdrop(cx);
    let mut target = cx.spawn(&["testsrc", "--topmost", "--title", "S01 target", "--x", "900", "--y", "20", "--w", "500", "--h", "400"]);
    target.wait_for("READY", 5);
    let th = find_window(Some(target.pid()), None).unwrap();
    let Some(mut src) = start_source(cx, "testsrc") else {
        return;
    };
    let pidarg = src.pid.to_string();
    let mut a = vec![mode, "--pid", &pidarg, "--regions", "100,100,200,200", "--pos", "1000,100", "--shape", "rounded", "--ct-mode", ctmode, "--ct-timeout", "60", "--duration", "300"];
    if ct_start {
        a.push("--ct-start");
    }
    let mut child = cx.spawn(&a);
    child.wait_for("HOTKEY", 15);
    std::thread::sleep(Duration::from_secs(2));
    let hk_ok = child.find("HOTKEY").map(|l| l.contains("Ok")).unwrap_or(false);
    cx.log(&format!("hotkey registered: {hk_ok}"));
    if !hk_ok {
        child.kill();
        src.kill();
        target.kill();
        bd.kill();
        return;
    }
    let mut cur = POINT::default();
    // SAFETY: plain call.
    unsafe {
        let _ = GetCursorPos(&mut cur);
    }
    let centre = (1100, 200);
    let corner = (1004, 104); // outside the 48px rounded corner but inside the card window rect
    let mut report = Vec::new();
    if !ct_start {
        step(cx, &mut report, th, "1 normal, centre", centre);
        step(cx, &mut report, th, "1b normal, transparent corner of rounded card", corner);
        send_hotkey();
        std::thread::sleep(Duration::from_millis(600));
        report.push(format!("hotkey #1 -> child says: {:?}", child.lines.lock().unwrap().iter().rev().find(|(_, l)| l.starts_with("CLICKTHROUGH")).map(|x| x.1.clone())));
    } else {
        report.push(format!("start state -> child says: {:?}", child.find("CLICKTHROUGH")));
    }
    step(cx, &mut report, th, "2 click-through ON, centre", centre);
    let (v_on, _) = visual_rate((1000, 100, 200, 200), 2.0);
    report.push(format!("2b card still animates while click-through (visual changes/s): {v_on:.1} (source iconic: {})", ctl::is_iconic(src.hwnd)));
    send_hotkey();
    std::thread::sleep(Duration::from_millis(600));
    report.push(format!("hotkey #2 -> child says: {:?}", child.lines.lock().unwrap().iter().rev().find(|(_, l)| l.starts_with("CLICKTHROUGH")).map(|x| x.1.clone())));
    step(cx, &mut report, th, "3 click-through OFF again (control restored?), centre", centre);
    let (v_off, _) = visual_rate((1000, 100, 200, 200), 2.0);
    report.push(format!("3b card animates after restore (visual changes/s): {v_off:.1} (source iconic: {})", ctl::is_iconic(src.hwnd)));
    // SAFETY: restore the user's cursor position.
    unsafe {
        let _ = SetCursorPos(cur.x, cur.y);
    }
    for r in report {
        cx.log(&format!("CT mode={mode} ct-mode={ctmode} start={ct_start} | {r}"));
    }
    child.kill();
    src.kill();
    target.kill();
    bd.kill();
}

// ---------------------------------------------------------------- 60 s resource run

fn longrun(cx: &mut Ctx, mode: &str, kind: &'static str) {
    let secs = if cx.quick { 15 } else { 60 };
    cx.log(&format!("=== {secs}s resource run mode={mode} source={kind}, 2 cards @30 fps"));
    let mut bd = start_backdrop(cx);
    let Some(mut src) = start_source(cx, kind) else {
        return;
    };
    let pidarg = src.pid.to_string();
    let mut child = cx.spawn(&[mode, "--pid", &pidarg, "--regions", REGIONS, "--pos", POS, "--shape", "rounded,heart", "--fps", "30", "--duration", "900"]);
    child.wait_for(if mode == "wgc" { "CAPTURE started" } else { "CARD 1" }, 15);
    std::thread::sleep(Duration::from_secs(4));
    ensure_visible(cx, &src, "h");
    let ps = Command::new("powershell").args(["-NoProfile", "-ExecutionPolicy", "Bypass", "-File"]).arg(edge::scratch_dir().parent().unwrap().join("gpu.ps1")).args(["-Pids", &format!("{},{}", child.pid(), src.pid), "-Seconds", &secs.to_string()]).stdout(Stdio::piped()).stderr(Stdio::null()).spawn();
    let start = Instant::now();
    std::thread::sleep(Duration::from_secs(secs));
    let end = Instant::now();
    let iconic = ctl::is_iconic(src.hwnd);
    let mut ws_peak = 0f64;
    let mut priv_peak = 0f64;
    let (mut cpu_core, mut cpu_all, mut n) = (0f64, 0f64, 0f64);
    for (t, l) in child.lines.lock().unwrap().iter() {
        if *t >= start && *t <= end && l.starts_with("STAT") {
            ws_peak = ws_peak.max(kv(l, "peakws").and_then(|v| v.parse().ok()).unwrap_or(0.0));
            priv_peak = priv_peak.max(kv(l, "peakpriv").and_then(|v| v.parse().ok()).unwrap_or(0.0));
            cpu_core += kv(l, "cpu_core").and_then(|v| v.parse::<f64>().ok()).unwrap_or(0.0);
            cpu_all += kv(l, "cpu_all").and_then(|v| v.parse::<f64>().ok()).unwrap_or(0.0);
            n += 1.0;
        }
    }
    let m = parse_stats(&child, start, end);
    cx.log(&format!("LONG mode={mode} src={kind} secs={secs} samples={n} cpu_core_avg%={:.2} cpu_all_avg%={:.2} peak_ws_mb={ws_peak:.1} peak_private_mb={priv_peak:.1} arrived/s={:.1} presented/s={:?} src_iconic_at_end={iconic}", cpu_core / n.max(1.0), cpu_all / n.max(1.0), m.arrived, m.presented));
    if let Ok(mut p) = ps {
        let mut s = String::new();
        if let Some(o) = p.stdout.take() {
            for l in BufReader::new(o).lines().map_while(Result::ok) {
                s.push_str(&l);
                s.push('\n');
            }
        }
        let _ = p.wait();
        for l in s.lines() {
            cx.log(&format!("  {l}  (wgc/dwm child = pid{}, source = pid{})", child.pid(), src.pid));
        }
    }
    child.kill();
    src.kill();
    bd.kill();
}

// ---------------------------------------------------------------- yellow border evidence

fn border_shots(cx: &mut Ctx) {
    cx.log("=== capture border evidence (wgc on testsrc)");
    let mut bd = start_backdrop(cx);
    let Some(mut src) = start_source(cx, "testsrc") else {
        return;
    };
    let pidarg = src.pid.to_string();
    for (name, extra) in [("border-requested-default", Some("--no-borderless")), ("border-borderless-attempt", None)] {
        let mut a = vec!["wgc", "--pid", &pidarg, "--regions", "100,100,360,240", "--pos", "900,40", "--duration", "300"];
        if let Some(e) = extra {
            a.push(e);
        }
        let mut child = cx.spawn(&a);
        child.wait_for("CAPTURE started", 15);
        std::thread::sleep(Duration::from_secs(3));
        shot(cx, &format!("wgc-testsrc-{name}"), (0, 0, 1300, 560));
        for l in child.lines.lock().unwrap().iter().filter(|(_, l)| l.starts_with("BORDER")) {
            cx.log(&format!("  [{name}] {}", l.1));
        }
        child.kill();
        std::thread::sleep(Duration::from_secs(1));
    }
    src.kill();
    bd.kill();
}

pub fn run(args: &Args) {
    set_dpi_aware();
    let exe = args.get("exe").unwrap_or_else(|| std::env::current_exe().unwrap().to_string_lossy().to_string());
    let only = args.get("only");
    let what = args.get("what").unwrap_or_else(|| "all".into());
    let crate_dir = edge::scratch_dir().parent().unwrap().to_path_buf();
    let evidence = crate_dir.join("evidence");
    std::fs::create_dir_all(&evidence).unwrap();
    let out = std::fs::File::create(evidence.join(format!("results-{}.txt", args.get("tag").unwrap_or_else(|| "run".into())))).unwrap();
    // SAFETY: job object with kill-on-close so that nothing we start can outlive this process.
    let job = unsafe {
        let j = CreateJobObjectW(None, None).unwrap();
        let mut info = JOBOBJECT_EXTENDED_LIMIT_INFORMATION::default();
        info.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
        let _ = SetInformationJobObject(j, JobObjectExtendedLimitInformation, &info as *const _ as *const _, std::mem::size_of_val(&info) as u32);
        j
    };
    let mut cx = Ctx { exe, job, my_pids: HashSet::new(), out, evidence, quick: args.has("quick"), notes: vec![] };
    cx.my_pids.insert(std::process::id());
    let modes: Vec<&str> = match only.as_deref() {
        Some("wgc") => vec!["wgc"],
        Some("dwm") => vec!["dwm"],
        _ => vec!["wgc", "dwm"],
    };
    let srcs: Vec<&'static str> = match args.get("src").as_deref() {
        Some("testsrc") => vec!["testsrc"],
        Some("edge") => vec!["edge"],
        _ => vec!["testsrc", "edge"],
    };
    if what == "all" || what == "scen" {
        for m in &modes {
            for s in &srcs {
                scenarios(&mut cx, m, s);
            }
        }
    }
    if what == "all" || what == "ct" {
        for m in &modes {
            clickthrough(&mut cx, m, "layered", false);
            clickthrough(&mut cx, m, "transparent", false);
            clickthrough(&mut cx, m, "layered", true);
        }
    }
    if what == "all" || what == "border" {
        border_shots(&mut cx);
    }
    if what == "all" || what == "long" {
        for m in &modes {
            for s in &srcs {
                longrun(&mut cx, m, s);
            }
        }
    }
    let notes = cx.notes.clone();
    for n in notes {
        cx.log(&format!("NOTE {n}"));
    }
    cx.log("DONE");
}
