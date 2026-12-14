#![windows_subsystem = "windows"]

use slint::winit_030::winit::raw_window_handle::{HasWindowHandle, RawWindowHandle};
use slint::winit_030::winit::window::ResizeDirection;
use slint::winit_030::{winit, EventResult, WinitWindowAccessor};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::OnceLock;
use std::time::{Instant, SystemTime, UNIX_EPOCH};

slint::include_modules!();

static T0: OnceLock<Instant> = OnceLock::new();

fn log(msg: &str) {
    let ms = T0.get().map_or(0.0, |t| t.elapsed().as_secs_f64() * 1000.0);
    let unix = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_millis());
    eprintln!("[slint] +{ms:.1}ms unix_ms={unix} {msg}");
}

/// Logs the native HWND of the winit window (raw-window-handle 0.6).
fn log_hwnd(w: &winit::window::Window) {
    match w.window_handle().map(|h| h.as_raw()) {
        Ok(RawWindowHandle::Win32(h)) => log(&format!("HWND=0x{:X}", h.hwnd.get())),
        other => log(&format!("unexpected handle: {other:?}")),
    }
}

fn direction(d: i32) -> ResizeDirection {
    match d {
        0 => ResizeDirection::North,
        1 => ResizeDirection::South,
        2 => ResizeDirection::East,
        3 => ResizeDirection::West,
        4 => ResizeDirection::NorthEast,
        5 => ResizeDirection::NorthWest,
        6 => ResizeDirection::SouthEast,
        _ => ResizeDirection::SouthWest,
    }
}

fn main() -> Result<(), slint::PlatformError> {
    T0.get_or_init(Instant::now);
    log("main start");
    let ui = App::new()?;
    let w = ui.as_weak();
    ui.on_drag_window(move || {
        if let Some(ui) = w.upgrade() {
            ui.window().with_winit_window(|win| {
                let _ = win.drag_window();
            });
        }
    });
    let w = ui.as_weak();
    ui.on_resize_window(move |d| {
        if let Some(ui) = w.upgrade() {
            ui.window().with_winit_window(|win| {
                let _ = win.drag_resize_window(direction(d));
            });
        }
    });
    let w = ui.as_weak();
    ui.on_minimize(move || {
        if let Some(ui) = w.upgrade() {
            ui.window().set_minimized(true);
        }
    });
    ui.on_close_window(|| {
        let _ = slint::quit_event_loop();
    });
    ui.on_log(|s| log(&format!("rect {s}")));

    static FIRST: AtomicBool = AtomicBool::new(true);
    ui.window().on_winit_window_event(|win, ev| {
        if matches!(ev, winit::event::WindowEvent::RedrawRequested)
            && FIRST.swap(false, Ordering::Relaxed)
        {
            log("first RedrawRequested (frame about to be rendered)");
            win.with_winit_window(log_hwnd);
        }
        EventResult::Propagate
    });
    ui.show()?;
    log("show() returned");
    slint::run_event_loop()?;
    log("event loop exited");
    Ok(())
}
