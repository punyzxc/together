//! Samples the foreground window every 50 ms and counts how often it belonged to a process
//! started by this tool. A foreground change by itself is user activity; "ours" must stay 0.

use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::Duration;
use windows::Win32::UI::WindowsAndMessaging::{GetForegroundWindow, GetWindowThreadProcessId};

#[derive(Debug, Clone, Copy)]
pub struct FgStats {
    pub samples: u64,
    pub changes: u64,
    pub ours: u64,
}

static PIDS: Mutex<Vec<u32>> = Mutex::new(Vec::new());

/// Registers a process started by the tool (its windows must never become foreground).
pub fn register(pid: u32) {
    if let Ok(mut p) = PIDS.lock() {
        p.push(pid);
    }
}

pub struct FgWatch {
    stop: Arc<AtomicBool>,
    samples: Arc<AtomicU64>,
    changes: Arc<AtomicU64>,
    ours: Arc<AtomicU64>,
    thread: Option<JoinHandle<()>>,
}

impl FgWatch {
    pub fn start() -> FgWatch {
        register(std::process::id());
        let stop = Arc::new(AtomicBool::new(false));
        let (samples, changes, ours) = (
            Arc::new(AtomicU64::new(0)),
            Arc::new(AtomicU64::new(0)),
            Arc::new(AtomicU64::new(0)),
        );
        let t = {
            let (stop, samples, changes, ours) =
                (stop.clone(), samples.clone(), changes.clone(), ours.clone());
            std::thread::spawn(move || {
                // SAFETY: no preconditions.
                let mut last = unsafe { GetForegroundWindow() }.0 as isize;
                while !stop.load(Ordering::Relaxed) {
                    // SAFETY: no preconditions.
                    let h = unsafe { GetForegroundWindow() };
                    let mut pid = 0u32;
                    // SAFETY: valid out pointer; a stale handle just gives pid 0.
                    unsafe { GetWindowThreadProcessId(h, Some(&mut pid)) };
                    samples.fetch_add(1, Ordering::Relaxed);
                    if h.0 as isize != last {
                        changes.fetch_add(1, Ordering::Relaxed);
                        last = h.0 as isize;
                    }
                    if pid != 0 && PIDS.lock().map(|p| p.contains(&pid)).unwrap_or(false) {
                        ours.fetch_add(1, Ordering::Relaxed);
                    }
                    std::thread::sleep(Duration::from_millis(50));
                }
            })
        };
        FgWatch {
            stop,
            samples,
            changes,
            ours,
            thread: Some(t),
        }
    }

    pub fn finish(mut self) -> FgStats {
        self.stop.store(true, Ordering::Relaxed);
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
        FgStats {
            samples: self.samples.load(Ordering::Relaxed),
            changes: self.changes.load(Ordering::Relaxed),
            ours: self.ours.load(Ordering::Relaxed),
        }
    }
}
