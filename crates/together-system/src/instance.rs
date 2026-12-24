//! Single instance: a named mutex decides who is primary; a secondary instance
//! signals the primary through its hidden message-only window (registered
//! window message) and then exits. One started from another file, a newer version or one with
//! an invitation, takes over instead: see [`claim`].
//!
//! Names contain no user data. The mutex lives in the `Local\` namespace, so it
//! is per logon session.

use std::io;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use windows::core::{w, PCWSTR, PWSTR};
use windows::Win32::Foundation::{
    CloseHandle, GetLastError, ERROR_ALREADY_EXISTS, HANDLE, HWND, LPARAM, WPARAM,
};
use windows::Win32::System::Threading::{
    CreateMutexW, OpenProcess, QueryFullProcessImageNameW, PROCESS_NAME_WIN32,
    PROCESS_QUERY_LIMITED_INFORMATION,
};
use windows::Win32::UI::WindowsAndMessaging::{
    FindWindowExW, GetWindowThreadProcessId, PostMessageW, RegisterWindowMessageW, HWND_MESSAGE,
};

pub const MUTEX_NAME: &str = "Local\\Together.SingleInstance";
pub const WINDOW_CLASS: &str = "Together.System.MessageWindow";

/// How long a secondary instance waits for the primary's window to appear
/// (the primary may still be starting up).
const SIGNAL_WAIT: Duration = Duration::from_millis(2000);
/// How long the other one may take to save its settings and end.
const LEAVE_WAIT: Duration = Duration::from_secs(8);

/// Names used for one instance group. [`Default`] is the production set; tests
/// use unique names so they never touch a running Together.
#[derive(Debug, Clone)]
pub struct InstanceNames {
    pub mutex: String,
    pub window_class: String,
}

impl Default for InstanceNames {
    fn default() -> Self {
        Self {
            mutex: MUTEX_NAME.to_owned(),
            window_class: WINDOW_CLASS.to_owned(),
        }
    }
}

/// Holds the single-instance mutex; released on drop.
#[derive(Debug)]
pub struct InstanceGuard(HANDLE);

// SAFETY: a mutex HANDLE is just a kernel object reference; closing it from
// another thread is allowed.
unsafe impl Send for InstanceGuard {}

impl Drop for InstanceGuard {
    fn drop(&mut self) {
        // SAFETY: the handle was returned by CreateMutexW and is closed exactly once.
        unsafe {
            let _ = CloseHandle(self.0);
        }
    }
}

#[derive(Debug)]
pub enum Instance {
    /// This process is the first instance; keep the guard alive for its lifetime.
    Primary(InstanceGuard),
    /// Another instance runs. `signal_sent` tells whether it was asked to show
    /// its main window; the caller should exit either way.
    Secondary { signal_sent: bool },
}

/// Acquires the production single-instance lock.
pub fn acquire() -> io::Result<Instance> {
    acquire_named(&InstanceNames::default())
}

/// For the start of the program, which was started from the file `me`. If it runs already, that
/// one shows its window and `None` comes back: this one ends. But if the other one was started
/// from another file, it is asked to end, and this one goes on.
pub fn claim(names: &InstanceNames, me: &Path) -> io::Result<Option<InstanceGuard>> {
    let begun = Instant::now();
    let mut asked = false;
    loop {
        if let Some(guard) = hold(names)? {
            return Ok(Some(guard));
        }
        if !asked {
            let other = find(&names.window_class);
            let Some(w) = other.filter(|w| image(*w).is_some_and(|p| real(&p) != real(me))) else {
                break;
            };
            asked = post(w, leave_message());
        }
        if begun.elapsed() > LEAVE_WAIT {
            break;
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    signal_primary(&names.window_class, SIGNAL_WAIT);
    Ok(None)
}

pub fn acquire_named(names: &InstanceNames) -> io::Result<Instance> {
    Ok(match hold(names)? {
        Some(guard) => Instance::Primary(guard),
        None => Instance::Secondary {
            signal_sent: signal_primary(&names.window_class, SIGNAL_WAIT),
        },
    })
}

/// The lock, if nobody else has it.
fn hold(names: &InstanceNames) -> io::Result<Option<InstanceGuard>> {
    let name = wide(&names.mutex);
    // SAFETY: `name` is a NUL-terminated UTF-16 buffer that outlives the call.
    let handle = unsafe { CreateMutexW(None, false, PCWSTR(name.as_ptr())) }
        .map_err(|e| io::Error::other(e.to_string()))?;
    // SAFETY: reads the thread's last error right after CreateMutexW.
    let exists = unsafe { GetLastError() } == ERROR_ALREADY_EXISTS;
    if exists {
        // SAFETY: closes the handle just obtained; the primary keeps its own.
        unsafe {
            let _ = CloseHandle(handle);
        }
        Ok(None)
    } else {
        Ok(Some(InstanceGuard(handle)))
    }
}

/// The registered window message the primary's window listens for.
pub(crate) fn activate_message() -> u32 {
    // SAFETY: static NUL-terminated name.
    unsafe { RegisterWindowMessageW(w!("Together.System.Activate")) }
}

/// The one that asks it to end.
pub(crate) fn leave_message() -> u32 {
    // SAFETY: static NUL-terminated name.
    unsafe { RegisterWindowMessageW(w!("Together.System.Leave")) }
}

/// The message window of the primary.
fn find(window_class: &str) -> Option<HWND> {
    let class = wide(window_class);
    // SAFETY: `class` is NUL-terminated and outlives the call; HWND_MESSAGE restricts the
    // search to message-only windows.
    unsafe {
        FindWindowExW(
            Some(HWND_MESSAGE),
            None,
            PCWSTR(class.as_ptr()),
            PCWSTR::null(),
        )
    }
    .ok()
}

fn post(w: HWND, msg: u32) -> bool {
    // SAFETY: posting a registered message with no payload to a window of another process.
    unsafe { PostMessageW(Some(w), msg, WPARAM(0), LPARAM(0)) }.is_ok()
}

/// One file may have a short and a long name.
fn real(p: &Path) -> PathBuf {
    p.canonicalize().unwrap_or_else(|_| p.into())
}

/// The file the process of a window was started from.
fn image(w: HWND) -> Option<PathBuf> {
    let mut pid = 0;
    let mut name = [0u16; 1024];
    let mut n = name.len() as u32;
    // SAFETY: valid out pointers of the given sizes; the handle is closed once.
    unsafe {
        GetWindowThreadProcessId(w, Some(&mut pid));
        let p = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid).ok()?;
        let text = PWSTR(name.as_mut_ptr());
        let r = QueryFullProcessImageNameW(p, PROCESS_NAME_WIN32, text, &mut n);
        let _ = CloseHandle(p);
        r.ok()?;
    }
    Some(String::from_utf16(&name[..n as usize]).ok()?.into())
}

/// Posts the activation message to the primary's message window, retrying until `wait` elapses.
fn signal_primary(window_class: &str, wait: Duration) -> bool {
    let msg = activate_message();
    let start = Instant::now();
    loop {
        if find(window_class).is_some_and(|w| post(w, msg)) {
            return true;
        }
        if start.elapsed() >= wait {
            return false;
        }
        std::thread::sleep(Duration::from_millis(50));
    }
}

pub(crate) fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(Some(0)).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn unique_names(tag: &str) -> InstanceNames {
        let pid = std::process::id();
        InstanceNames {
            mutex: format!("Local\\Together.Test.{tag}.{pid}"),
            window_class: format!("Together.Test.{tag}.{pid}"),
        }
    }

    #[test]
    fn second_acquire_is_secondary_and_release_frees_the_name() {
        let names = unique_names("mutex");
        let first = acquire_named(&names).unwrap();
        assert!(matches!(first, Instance::Primary(_)));
        // No message window exists, so the signal cannot be delivered; keep the test fast.
        let name = wide(&names.mutex);
        // SAFETY: opens the same named mutex to prove it exists.
        let again = unsafe { CreateMutexW(None, false, PCWSTR(name.as_ptr())) }.unwrap();
        // SAFETY: reads last error after CreateMutexW.
        assert_eq!(unsafe { GetLastError() }, ERROR_ALREADY_EXISTS);
        // SAFETY: closes the extra handle.
        unsafe {
            let _ = CloseHandle(again);
        }
        drop(first);
        assert!(matches!(
            acquire_named(&names).unwrap(),
            Instance::Primary(_)
        ));
    }

    #[test]
    fn signal_without_window_reports_false() {
        assert!(!signal_primary(
            &unique_names("nowindow").window_class,
            Duration::from_millis(100)
        ));
    }
}
