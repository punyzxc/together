//! Safety helpers: every window of this tool must live outside the visible desktop.

use std::process::Child;
use windows::core::PCWSTR;
use windows::Win32::Foundation::{HANDLE, HWND, RECT};
use windows::Win32::System::JobObjects::{
    AssignProcessToJobObject, CreateJobObjectW, JobObjectExtendedLimitInformation,
    SetInformationJobObject, JOBOBJECT_EXTENDED_LIMIT_INFORMATION,
    JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE,
};
use windows::Win32::UI::WindowsAndMessaging::*;

/// The bounding rectangle of all monitors in physical pixels.
pub fn virtual_screen() -> RECT {
    // SAFETY: GetSystemMetrics has no preconditions.
    unsafe {
        let (x, y) = (
            GetSystemMetrics(SM_XVIRTUALSCREEN),
            GetSystemMetrics(SM_YVIRTUALSCREEN),
        );
        RECT {
            left: x,
            top: y,
            right: x + GetSystemMetrics(SM_CXVIRTUALSCREEN),
            bottom: y + GetSystemMetrics(SM_CYVIRTUALSCREEN),
        }
    }
}

/// Left edge for off-screen windows: right of the virtual desktop plus a safety margin.
pub fn offscreen_x() -> i32 {
    virtual_screen().right + 2000
}

pub fn window_rect(hwnd: HWND) -> RECT {
    let mut r = RECT::default();
    // SAFETY: valid out pointer.
    unsafe {
        let _ = GetWindowRect(hwnd, &mut r);
    }
    r
}

/// True if `r` is a real (non-empty) rectangle that does not intersect the virtual desktop.
/// An empty rectangle (e.g. a destroyed window) is NOT accepted as proof of anything.
pub fn fully_offscreen(r: &RECT) -> bool {
    let v = virtual_screen();
    r.right > r.left
        && r.bottom > r.top
        && (r.left >= v.right || r.right <= v.left || r.top >= v.bottom || r.bottom <= v.top)
}

pub fn foreground() -> isize {
    // SAFETY: no preconditions.
    unsafe { GetForegroundWindow() }.0 as isize
}

/// A job object that kills every assigned process when the handle closes (also on our crash).
pub struct KillJob(HANDLE);

impl KillJob {
    pub fn new() -> Result<KillJob, windows::core::Error> {
        // SAFETY: creates an unnamed job and configures it with a valid, fully initialised struct.
        unsafe {
            let job = CreateJobObjectW(None, PCWSTR::null())?;
            let mut info = JOBOBJECT_EXTENDED_LIMIT_INFORMATION::default();
            info.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
            SetInformationJobObject(
                job,
                JobObjectExtendedLimitInformation,
                (&info as *const JOBOBJECT_EXTENDED_LIMIT_INFORMATION).cast(),
                std::mem::size_of::<JOBOBJECT_EXTENDED_LIMIT_INFORMATION>() as u32,
            )?;
            Ok(KillJob(job))
        }
    }

    pub fn assign(&self, child: &Child) -> Result<(), windows::core::Error> {
        use std::os::windows::io::AsRawHandle;
        // SAFETY: the child handle is valid while `child` is alive.
        unsafe { AssignProcessToJobObject(self.0, HANDLE(child.as_raw_handle())) }
    }
}

impl Drop for KillJob {
    fn drop(&mut self) {
        // SAFETY: closing our own handle once; this kills the assigned processes.
        unsafe {
            let _ = windows::Win32::Foundation::CloseHandle(self.0);
        }
    }
}
