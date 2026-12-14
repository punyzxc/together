//! Window control helpers used by the experiments (only ever applied to windows of processes we started).
use crate::util::*;
use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
use windows::Win32::UI::WindowsAndMessaging::*;

pub fn minimize(h: HWND) {
    // SAFETY: plain Win32 call on a window handle.
    unsafe {
        let _ = ShowWindow(h, SW_MINIMIZE);
    }
}
pub fn restore(h: HWND) {
    // SAFETY: as above; falls back to OpenIcon and SetWindowPlacement if SW_RESTORE had no effect.
    unsafe {
        let _ = ShowWindow(h, SW_RESTORE);
        std::thread::sleep(std::time::Duration::from_millis(150));
        if IsIconic(h).as_bool() {
            let _ = OpenIcon(h);
            std::thread::sleep(std::time::Duration::from_millis(150));
        }
        if IsIconic(h).as_bool() {
            let mut wp = WINDOWPLACEMENT { length: std::mem::size_of::<WINDOWPLACEMENT>() as u32, ..Default::default() };
            let _ = GetWindowPlacement(h, &mut wp);
            wp.showCmd = SW_SHOWNORMAL.0 as u32;
            let _ = SetWindowPlacement(h, &wp);
        }
    }
}
pub fn is_iconic(h: HWND) -> bool {
    // SAFETY: as above.
    unsafe { IsIconic(h).as_bool() }
}
pub fn move_to(h: HWND, x: i32, y: i32) {
    // SAFETY: as above.
    unsafe {
        let _ = SetWindowPos(h, None, x, y, 0, 0, SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE);
    }
}
pub fn resize(h: HWND, w: i32, hh: i32) {
    // SAFETY: as above.
    unsafe {
        let _ = SetWindowPos(h, None, 0, 0, w, hh, SWP_NOMOVE | SWP_NOZORDER | SWP_NOACTIVATE);
    }
}
pub fn place(h: HWND, x: i32, y: i32, w: i32, hh: i32, topmost: bool) {
    // SAFETY: as above.
    unsafe {
        let _ = SetWindowPos(h, if topmost { Some(HWND_TOPMOST) } else { None }, x, y, w, hh, SWP_NOACTIVATE | if topmost { SET_WINDOW_POS_FLAGS(0) } else { SWP_NOZORDER });
    }
}
pub fn close(h: HWND) {
    // SAFETY: as above.
    unsafe {
        let _ = PostMessageW(Some(h), WM_CLOSE, WPARAM(0), LPARAM(0));
    }
}

/// `s01 ctl --pid P <state|minimize|restore|move X Y|size W H|close>`
pub fn run(args: &Args) {
    let pid: u32 = args.num("pid", 0);
    let Some(h) = find_window(Some(pid), None) else {
        println!("no window for pid {pid}");
        return;
    };
    let v: Vec<String> = args.0.iter().skip(1).filter(|a| a.as_str() != "--pid" && a.parse::<u32>().map(|n| n != pid).unwrap_or(true)).cloned().collect();
    match v.first().map(String::as_str) {
        Some("minimize") => minimize(h),
        Some("restore") => restore(h),
        Some("close") => close(h),
        Some("show") => {
            let c: i32 = v[1].parse().unwrap();
            // SAFETY: plain call.
            let r = unsafe { ShowWindow(h, SHOW_WINDOW_CMD(c)) };
            println!("ShowWindow({c}) -> {}", r.as_bool());
        }
        Some("syscmd") => {
            // SAFETY: plain call.
            let r = unsafe { SendMessageW(h, WM_SYSCOMMAND, Some(WPARAM(0xF120)), Some(LPARAM(0))) };
            println!("SC_RESTORE -> {}", r.0);
        }
        Some("move") => move_to(h, v[1].parse().unwrap(), v[2].parse().unwrap()),
        Some("size") => resize(h, v[1].parse().unwrap(), v[2].parse().unwrap()),
        _ => {}
    }
    let r = window_rect(h);
    println!("iconic={} rect={},{},{},{} title={:?}", is_iconic(h), r.left, r.top, r.right, r.bottom, window_title(h));
}
