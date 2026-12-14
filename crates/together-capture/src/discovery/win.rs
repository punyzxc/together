//! Win32 side of discovery: reads window facts (never titles) and enumerates windows.

use super::{builtin_providers, select, SourceCandidate, WindowFacts};
use std::ffi::c_void;
use windows::core::{BOOL, PWSTR};
use windows::Graphics::Capture::GraphicsCaptureSession;
use windows::Win32::Foundation::{CloseHandle, HWND, LPARAM, MAX_PATH};
use windows::Win32::Graphics::Dwm::{DwmGetWindowAttribute, DWMWA_CLOAKED};
use windows::Win32::System::Threading::{
    GetCurrentProcessId, OpenProcess, QueryFullProcessImageNameW, PROCESS_NAME_WIN32,
    PROCESS_QUERY_LIMITED_INFORMATION,
};
use windows::Win32::UI::WindowsAndMessaging::{
    EnumWindows, GetClassNameW, GetWindow, GetWindowLongPtrW, GetWindowPlacement, GetWindowRect,
    GetWindowThreadProcessId, IsIconic, IsWindowVisible, GWL_EXSTYLE, GW_OWNER, SW_SHOWMINIMIZED,
    WINDOWPLACEMENT, WS_EX_TOOLWINDOW,
};

pub(crate) fn own_pid() -> u32 {
    // SAFETY: no preconditions.
    unsafe { GetCurrentProcessId() }
}

/// Executable file name (no directory) of a process, or empty on failure.
fn process_name(pid: u32) -> String {
    // SAFETY: the handle is closed below; buffer length is passed in `len`.
    unsafe {
        let Ok(h) = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) else {
            return String::new();
        };
        let mut buf = [0u16; MAX_PATH as usize * 2];
        let mut len = buf.len() as u32;
        let ok =
            QueryFullProcessImageNameW(h, PROCESS_NAME_WIN32, PWSTR(buf.as_mut_ptr()), &mut len);
        let _ = CloseHandle(h);
        if ok.is_err() {
            return String::new();
        }
        let full = String::from_utf16_lossy(&buf[..len as usize]);
        full.rsplit(['\\', '/']).next().unwrap_or("").to_string()
    }
}

fn class_name(hwnd: HWND) -> String {
    let mut buf = [0u16; 256];
    // SAFETY: buffer is valid for its length.
    let n = unsafe { GetClassNameW(hwnd, &mut buf) };
    String::from_utf16_lossy(&buf[..n.max(0) as usize])
}

fn is_cloaked(hwnd: HWND) -> bool {
    let mut v: u32 = 0;
    // SAFETY: pointer and size describe `v`.
    let r = unsafe {
        DwmGetWindowAttribute(
            hwnd,
            DWMWA_CLOAKED,
            (&mut v as *mut u32).cast::<c_void>(),
            std::mem::size_of::<u32>() as u32,
        )
    };
    r.is_ok() && v != 0
}

/// Window size; for minimized windows the restored size.
fn window_size(hwnd: HWND, minimized: bool) -> (u32, u32) {
    let mut wp = WINDOWPLACEMENT {
        length: std::mem::size_of::<WINDOWPLACEMENT>() as u32,
        ..Default::default()
    };
    // SAFETY: `wp.length` is set; `rect` is a valid out-pointer.
    unsafe {
        if minimized || wp.showCmd == SW_SHOWMINIMIZED.0 as u32 {
            if GetWindowPlacement(hwnd, &mut wp).is_ok() {
                let r = wp.rcNormalPosition;
                return (
                    (r.right - r.left).max(0) as u32,
                    (r.bottom - r.top).max(0) as u32,
                );
            }
            return (0, 0);
        }
        let mut r = Default::default();
        if GetWindowRect(hwnd, &mut r).is_ok() {
            return (
                (r.right - r.left).max(0) as u32,
                (r.bottom - r.top).max(0) as u32,
            );
        }
    }
    (0, 0)
}

/// Collects facts about a window. Never reads its title.
pub(crate) fn facts_of(hwnd: HWND) -> WindowFacts {
    let mut pid = 0u32;
    // SAFETY: valid out-pointer.
    unsafe { GetWindowThreadProcessId(hwnd, Some(&mut pid)) };
    // SAFETY: plain queries on a handle; invalid handles just return defaults.
    let (visible, minimized, ex, owner) = unsafe {
        (
            IsWindowVisible(hwnd).as_bool(),
            IsIconic(hwnd).as_bool(),
            GetWindowLongPtrW(hwnd, GWL_EXSTYLE) as u32,
            GetWindow(hwnd, GW_OWNER),
        )
    };
    WindowFacts {
        hwnd: hwnd.0 as isize,
        pid,
        process_name: if pid == 0 {
            String::new()
        } else {
            process_name(pid)
        },
        class_name: class_name(hwnd),
        size: window_size(hwnd, minimized),
        visible,
        minimized,
        tool_window: ex & WS_EX_TOOLWINDOW.0 != 0,
        cloaked: is_cloaked(hwnd),
        has_owner: owner.is_ok_and(|o| !o.0.is_null()),
    }
}

pub(crate) fn capture_supported() -> bool {
    GraphicsCaptureSession::IsSupported().unwrap_or(false)
}

unsafe extern "system" fn collect(hwnd: HWND, lparam: LPARAM) -> BOOL {
    // SAFETY: lparam is the `Vec` pointer passed by `enumerate`, alive during EnumWindows.
    let v = unsafe { &mut *(lparam.0 as *mut Vec<WindowFacts>) };
    v.push(facts_of(hwnd));
    BOOL(1)
}

/// Lists capturable top-level windows, likely call windows first.
pub fn enumerate() -> Vec<SourceCandidate> {
    if !capture_supported() {
        return Vec::new();
    }
    let mut facts: Vec<WindowFacts> = Vec::new();
    // SAFETY: the callback only runs during this call and `facts` outlives it.
    let _ = unsafe { EnumWindows(Some(collect), LPARAM((&mut facts as *mut Vec<_>) as isize)) };
    select(&facts, own_pid(), &builtin_providers())
}
