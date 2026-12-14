//! Privacy regression tests (R-06, #36): drive the real capture-bench rig (own off-screen,
//! non-activating test source + 2 overlay cards) and prove from the outside that it
//! 1. writes no files (sandboxed cwd/TEMP/APPDATA must stay empty; real TEMP and the
//!    `Together` settings dir get no new media/own files),
//! 2. never prints the source window title (a unique marker injected into the source), and
//! 3. opens no TCP/UDP sockets (own pid and its children, polled with GetExtendedTcpTable/UdpTable).
//!
//! `cargo test -p capture-bench --test privacy` runs only the GPU-free controls (log scanner,
//! socket detector). The two bench runs (probe E0-E1 ~35 s, full) are opt-in:
//! `cargo test -p capture-bench --test privacy -- --ignored`. They need a GPU and an interactive
//! desktop session, like the bench itself. Nothing is shown on screen: the bench creates every
//! window outside the virtual screen with WS_EX_NOACTIVATE.

#![cfg(windows)]

use std::collections::{BTreeMap, HashSet};
use std::ffi::c_void;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

#[link(name = "iphlpapi")]
extern "system" {
    fn GetExtendedTcpTable(
        table: *mut c_void,
        size: *mut u32,
        order: i32,
        af: u32,
        class: i32,
        reserved: u32,
    ) -> u32;
    fn GetExtendedUdpTable(
        table: *mut c_void,
        size: *mut u32,
        order: i32,
        af: u32,
        class: i32,
        reserved: u32,
    ) -> u32;
}

#[link(name = "kernel32")]
extern "system" {
    fn CreateToolhelp32Snapshot(flags: u32, pid: u32) -> isize;
    fn Process32FirstW(snap: isize, e: *mut ProcessEntry) -> i32;
    fn Process32NextW(snap: isize, e: *mut ProcessEntry) -> i32;
    fn CloseHandle(h: isize) -> i32;
}

#[link(name = "user32")]
extern "system" {
    fn FindWindowW(class: *const u16, title: *const u16) -> isize;
}

#[repr(C)]
struct ProcessEntry {
    size: u32,
    usage: u32,
    pid: u32,
    heap: usize,
    module: u32,
    threads: u32,
    parent: u32,
    pri: i32,
    flags: u32,
    exe: [u16; 260],
}

const AF_INET: u32 = 2;
const AF_INET6: u32 = 23;
const TCP_TABLE_OWNER_PID_ALL: i32 = 5;
const UDP_TABLE_OWNER_PID: i32 = 1;

/// Owner pid of every TCP/UDP endpoint (all states, v4 + v6). Panics on API failure so a broken
/// detector can never look like "no sockets".
fn socket_owners() -> Vec<(u32, &'static str)> {
    type Fetch = unsafe extern "system" fn(*mut c_void, *mut u32, i32, u32, i32, u32) -> u32;
    let mut out = Vec::new();
    let plan: [(Fetch, u32, i32, usize, &str); 4] = [
        (
            GetExtendedTcpTable,
            AF_INET,
            TCP_TABLE_OWNER_PID_ALL,
            24,
            "tcp4",
        ),
        (
            GetExtendedTcpTable,
            AF_INET6,
            TCP_TABLE_OWNER_PID_ALL,
            56,
            "tcp6",
        ),
        (
            GetExtendedUdpTable,
            AF_INET,
            UDP_TABLE_OWNER_PID,
            12,
            "udp4",
        ),
        (
            GetExtendedUdpTable,
            AF_INET6,
            UDP_TABLE_OWNER_PID,
            28,
            "udp6",
        ),
    ];
    for (f, af, class, row, name) in plan {
        let mut buf = vec![0u8; 1 << 16];
        let mut ok = false;
        for _ in 0..8 {
            let mut size = buf.len() as u32;
            // SAFETY: buffer and size describe a valid writable region.
            let rc = unsafe { f(buf.as_mut_ptr().cast(), &mut size, 0, af, class, 0) };
            match rc {
                0 => {
                    ok = true;
                    break;
                }
                122 => buf = vec![0u8; size as usize + 4096], // ERROR_INSUFFICIENT_BUFFER
                e => panic!("{name} table query failed: {e}"),
            }
        }
        assert!(ok, "{name} table query did not converge");
        let n = u32::from_le_bytes(buf[0..4].try_into().unwrap()) as usize;
        for i in 0..n {
            let r = &buf[4 + i * row..4 + (i + 1) * row];
            let pid = u32::from_le_bytes(r[row - 4..].try_into().unwrap());
            out.push((pid, name));
        }
    }
    out
}

/// `root` plus all its transitive child processes.
fn process_tree(root: u32) -> HashSet<u32> {
    let mut pairs = Vec::new();
    // SAFETY: documented Toolhelp enumeration; entry is zero-initialised with its size set.
    unsafe {
        let snap = CreateToolhelp32Snapshot(2, 0); // TH32CS_SNAPPROCESS
        assert!(snap != -1, "process snapshot failed");
        let mut e: ProcessEntry = std::mem::zeroed();
        e.size = std::mem::size_of::<ProcessEntry>() as u32;
        let mut more = Process32FirstW(snap, &mut e);
        while more != 0 {
            pairs.push((e.pid, e.parent));
            more = Process32NextW(snap, &mut e);
        }
        CloseHandle(snap);
    }
    let mut set = HashSet::from([root]);
    loop {
        let before = set.len();
        for &(pid, parent) in &pairs {
            if set.contains(&parent) {
                set.insert(pid);
            }
        }
        if set.len() == before {
            return set;
        }
    }
}

type Snapshot = BTreeMap<PathBuf, (u64, SystemTime)>;

fn snapshot(root: &Path, skip: Option<&Path>, cap: usize) -> Snapshot {
    let mut map = Snapshot::new();
    let mut stack = vec![root.to_path_buf()];
    while let Some(dir) = stack.pop() {
        let Ok(rd) = std::fs::read_dir(&dir) else {
            continue;
        };
        for ent in rd.flatten() {
            let p = ent.path();
            if skip.is_some_and(|s| p.starts_with(s)) {
                continue;
            }
            let Ok(md) = ent.metadata() else { continue };
            if md.is_dir() {
                stack.push(p);
            } else if map.len() < cap {
                map.insert(p, (md.len(), md.modified().unwrap_or(UNIX_EPOCH)));
            }
        }
    }
    map
}

/// Files that are new or changed in `after` compared with `before`.
fn changed(before: &Snapshot, after: &Snapshot) -> Vec<PathBuf> {
    after
        .iter()
        .filter(|(p, v)| before.get(*p) != Some(v))
        .map(|(p, _)| p.clone())
        .collect()
}

fn is_ours_or_media(p: &Path) -> bool {
    let name = p
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    let ext = p
        .extension()
        .and_then(|n| n.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    const MEDIA: [&str; 14] = [
        "png", "jpg", "jpeg", "bmp", "dds", "tga", "gif", "webp", "raw", "yuv", "mp4", "mkv",
        "avi", "webm",
    ];
    MEDIA.contains(&ext.as_str())
        || ["together", "capture", "frame", "bench"]
            .iter()
            .any(|k| name.contains(k))
}

/// True if `marker` occurs in `bytes` as UTF-8/ASCII, UTF-16LE or UTF-16BE (case-sensitive).
fn contains_marker(bytes: &[u8], marker: &str) -> bool {
    fn find(h: &[u8], n: &[u8]) -> bool {
        !n.is_empty() && h.windows(n.len()).any(|w| w == n)
    }
    let le: Vec<u8> = marker.encode_utf16().flat_map(u16::to_le_bytes).collect();
    let be: Vec<u8> = marker.encode_utf16().flat_map(u16::to_be_bytes).collect();
    find(bytes, marker.as_bytes()) || find(bytes, &le) || find(bytes, &be)
}

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

fn run_bench(args: &[&str]) {
    let nonce = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let marker = format!("together-privacy-marker-{nonce:x}-{}", std::process::id());
    let sandbox = std::env::temp_dir().join(format!("together-privacy-test-{nonce:x}"));
    let (cwd, tmp, appdata, local) = (
        sandbox.join("cwd"),
        sandbox.join("tmp"),
        sandbox.join("roaming"),
        sandbox.join("local"),
    );
    for d in [&cwd, &tmp, &appdata, &local] {
        std::fs::create_dir_all(d).unwrap();
    }

    // Real locations (computed at runtime, never printed beyond counts).
    let real_temp = std::env::temp_dir();
    let real_together = std::env::var_os("APPDATA").map(|a| PathBuf::from(a).join("Together"));
    let temp_before = snapshot(&real_temp, Some(&sandbox), 200_000);
    let together_before = real_together.as_deref().map(|p| snapshot(p, None, 10_000));

    // Positive control for the socket detector: our own UDP socket must be seen.
    let control = std::net::UdpSocket::bind("127.0.0.1:0").unwrap();
    assert!(
        socket_owners()
            .iter()
            .any(|(pid, _)| *pid == std::process::id()),
        "socket detector is blind: own control socket not found"
    );

    let mut child = Command::new(env!("CARGO_BIN_EXE_capture-bench"))
        .args(args)
        .current_dir(&cwd)
        .env("TOGETHER_BENCH_SOURCE_TITLE", &marker)
        .env("TEMP", &tmp)
        .env("TMP", &tmp)
        .env("APPDATA", &appdata)
        .env("LOCALAPPDATA", &local)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("spawn capture-bench");
    let root = child.id();
    let drain = |mut r: Box<dyn Read + Send>| {
        std::thread::spawn(move || {
            let mut b = Vec::new();
            let _ = r.read_to_end(&mut b);
            b
        })
    };
    let out_h = drain(Box::new(child.stdout.take().unwrap()));
    let err_h = drain(Box::new(child.stderr.take().unwrap()));

    let wmarker = wide(&marker);
    let wclass = wide("TogetherBenchSource");
    let (mut polls, mut marker_window_seen, mut max_tree) = (0u32, false, 1usize);
    let mut sockets: Vec<(u32, &str)> = Vec::new();
    let started = Instant::now();
    let status = loop {
        if let Some(st) = child.try_wait().unwrap() {
            break st;
        }
        if started.elapsed() > Duration::from_secs(90) {
            let _ = child.kill(); // own pid only; the source is in the bench's kill-on-close job
            panic!("capture-bench exceeded the test budget");
        }
        let tree = process_tree(root);
        max_tree = max_tree.max(tree.len());
        sockets.extend(
            socket_owners()
                .into_iter()
                .filter(|(p, _)| tree.contains(p)),
        );
        // SAFETY: both strings are NUL-terminated and outlive the call.
        if unsafe { FindWindowW(wclass.as_ptr(), wmarker.as_ptr()) } != 0 {
            marker_window_seen = true;
        }
        polls += 1;
        std::thread::sleep(Duration::from_millis(50));
    };
    let stdout_bytes = out_h.join().unwrap();
    let stderr_bytes = err_h.join().unwrap();
    let stdout = String::from_utf8_lossy(&stdout_bytes).into_owned();
    let stderr = String::from_utf8_lossy(&stderr_bytes).into_owned();
    drop(control);

    let temp_after = snapshot(&real_temp, Some(&sandbox), 200_000);
    let real_temp_new: Vec<_> = changed(&temp_before, &temp_after)
        .into_iter()
        .filter(|p| is_ours_or_media(p))
        .collect();
    let real_together_new: Vec<_> = match (&real_together, &together_before) {
        (Some(dir), Some(b)) => changed(b, &snapshot(dir, None, 10_000))
            .into_iter()
            .filter(|p| p.file_name().and_then(|n| n.to_str()) != Some("settings.json"))
            .collect(),
        _ => Vec::new(),
    };
    let mut sandbox_files = Vec::new();
    for d in [&cwd, &tmp, &appdata, &local] {
        sandbox_files.extend(snapshot(d, None, 10_000).into_keys());
    }
    let marker_in_logs =
        contains_marker(&stdout_bytes, &marker) || contains_marker(&stderr_bytes, &marker);
    let sandbox_rel: Vec<String> = sandbox_files
        .iter()
        .map(|p| p.strip_prefix(&sandbox).unwrap_or(p).display().to_string())
        .collect();

    println!(
        "privacy: exit={status} polls={polls} max_process_tree={max_tree} marker_window_seen={marker_window_seen} \
         log_bytes={} sockets={} sandbox_files={} real_temp_flagged={} real_together_new={}",
        stdout.len() + stderr.len(),
        sockets.len(),
        sandbox_files.len(),
        real_temp_new.len(),
        real_together_new.len()
    );
    let _ = std::fs::remove_dir_all(&sandbox);

    assert!(
        status.success(),
        "capture-bench failed (exit {status}); privacy checks not meaningful"
    );
    assert!(
        stdout.contains("failed=0") || stdout.contains("SUMMARY"),
        "bench produced no summary"
    );
    assert!(
        polls >= 20,
        "too few socket polls ({polls}) to be meaningful"
    );
    assert!(
        max_tree >= 2,
        "never saw the source child process in the process tree"
    );
    assert!(
        marker_window_seen,
        "marker title never reached the test source window: injection broken"
    );
    assert!(
        !marker_in_logs,
        "window title marker found in stdout/stderr"
    );
    assert!(
        sockets.is_empty(),
        "network sockets opened by the bench: {sockets:?}"
    );
    assert!(
        sandbox_files.is_empty(),
        "files written under sandboxed cwd/TEMP/APPDATA: {sandbox_rel:?}"
    );
    assert!(
        real_temp_new.is_empty(),
        "{} suspicious new files in real TEMP",
        real_temp_new.len()
    );
    assert!(
        real_together_new.is_empty(),
        "{} unexpected files in the Together settings dir",
        real_together_new.len()
    );
}

#[test]
fn scanner_flags_marker_in_every_encoding_and_ignores_clean_output() {
    let m = "together-privacy-marker-abc123";
    assert!(contains_marker(m.as_bytes(), m));
    assert!(contains_marker(
        format!("E0 ok title={m} rect=1\n").as_bytes(),
        m
    ));
    let le: Vec<u8> = format!("x {m} y")
        .encode_utf16()
        .flat_map(u16::to_le_bytes)
        .collect();
    let be: Vec<u8> = format!("x {m} y")
        .encode_utf16()
        .flat_map(u16::to_be_bytes)
        .collect();
    assert!(contains_marker(&le, m));
    assert!(contains_marker(&be, m));
    assert!(!contains_marker(b"together-privacy-marker-abc12 ENV ok", m));
    assert!(!contains_marker(b"", m));
    assert!(!contains_marker(m.as_bytes(), ""));
}

#[test]
fn socket_detector_sees_own_udp_and_tcp_sockets() {
    let udp = std::net::UdpSocket::bind("127.0.0.1:0").unwrap();
    let tcp = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let me = std::process::id();
    let owners = socket_owners();
    assert!(owners.iter().any(|(p, k)| *p == me && *k == "udp4"));
    assert!(owners.iter().any(|(p, k)| *p == me && *k == "tcp4"));
    drop((udp, tcp));
    assert!(process_tree(me).contains(&me));
}

/// Probe scenarios only (E0 + E1: one source, two cards sharing one session).
#[test]
#[ignore = "needs GPU and interactive session; run: cargo test -p capture-bench --test privacy -- --ignored"]
fn probe_two_cards_writes_nothing_logs_no_title_opens_no_socket() {
    run_bench(&["run", "--probe"]);
}

/// Full variant: all scenarios plus a 20 s metrics phase with two cards (~55 s).
#[test]
#[ignore = "needs GPU and interactive session; run: cargo test -p capture-bench --test privacy -- --ignored"]
fn full_run_two_cards_writes_nothing_logs_no_title_opens_no_socket() {
    run_bench(&["run", "--metrics-secs", "20"]);
}
