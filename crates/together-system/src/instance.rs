//! Single instance: a named mutex decides who is primary; a secondary instance
//! signals the primary through its hidden message-only window (registered
//! window message) and then exits.
//!
//! Names contain no user data. The mutex lives in the `Local\` namespace, so it
//! is per logon session.

use std::io;
use std::time::{Duration, Instant};

use windows::core::{w, PCWSTR};
use windows::Win32::Foundation::{
    CloseHandle, GetLastError, ERROR_ALREADY_EXISTS, HANDLE, LPARAM, WPARAM,
};
use windows::Win32::System::Threading::CreateMutexW;
use windows::Win32::UI::WindowsAndMessaging::{
    FindWindowExW, PostMessageW, RegisterWindowMessageW, HWND_MESSAGE,
};

pub const MUTEX_NAME: &str = "Local\\Together.SingleInstance";
pub const WINDOW_CLASS: &str = "Together.System.MessageWindow";

/// How long a secondary instance waits for the primary's window to appear
/// (the primary may still be starting up).
const SIGNAL_WAIT: Duration = Duration::from_millis(2000);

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

pub fn acquire_named(names: &InstanceNames) -> io::Result<Instance> {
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
        Ok(Instance::Secondary {
            signal_sent: signal_primary(&names.window_class, SIGNAL_WAIT),
        })
    } else {
        Ok(Instance::Primary(InstanceGuard(handle)))
    }
}

/// The registered window message the primary's window listens for.
pub(crate) fn activate_message() -> u32 {
    // SAFETY: static NUL-terminated name.
    unsafe { RegisterWindowMessageW(w!("Together.System.Activate")) }
}

/// Posts the activation message to the primary's message window, retrying until `wait` elapses.
fn signal_primary(window_class: &str, wait: Duration) -> bool {
    let class = wide(window_class);
    let msg = activate_message();
    let start = Instant::now();
    loop {
        // SAFETY: `class` is NUL-terminated and outlives the call; HWND_MESSAGE
        // restricts the search to message-only windows.
        let found = unsafe {
            FindWindowExW(
                Some(HWND_MESSAGE),
                None,
                PCWSTR(class.as_ptr()),
                PCWSTR::null(),
            )
        };
        if let Ok(hwnd) = found {
            // SAFETY: posting a registered message with no payload to a window of another process.
            if unsafe { PostMessageW(Some(hwnd), msg, WPARAM(0), LPARAM(0)) }.is_ok() {
                return true;
            }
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
