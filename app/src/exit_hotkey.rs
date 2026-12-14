//! The global "leave click-through" hotkey: Ctrl+Alt+C, or Ctrl+Alt+Shift+C when the first is
//! taken (settings contract defaults).
//!
//! Click-through is only ever enabled after [`ExitHotkey::register`] succeeded, so the user can
//! always get the cards back. The hotkey lives on its own tiny thread with a message loop
//! (no window needed: `RegisterHotKey` with a null window posts `WM_HOTKEY` to the thread).
//!
//! NOTE: T-16 (`crates/together-system`) will take over global hotkeys; this module is the
//! isolated stopgap and is meant to be replaced by it.

use std::sync::mpsc;
use std::sync::Arc;
use std::thread::JoinHandle;
use windows::Win32::System::Threading::GetCurrentThreadId;
use windows::Win32::UI::Input::KeyboardAndMouse::{
    RegisterHotKey, UnregisterHotKey, HOT_KEY_MODIFIERS, MOD_ALT, MOD_CONTROL, MOD_NOREPEAT,
    MOD_SHIFT,
};
use windows::Win32::UI::WindowsAndMessaging::{
    GetMessageW, PeekMessageW, PostThreadMessageW, MSG, PM_NOREMOVE, WM_HOTKEY, WM_QUIT,
};

const HOTKEY_ID: i32 = 0x7467; // arbitrary, unique within this thread
const KEY_C: u32 = b'C' as u32;

/// Combinations in order of preference, with their display label.
fn candidates() -> [(HOT_KEY_MODIFIERS, &'static str); 2] {
    [
        (MOD_CONTROL | MOD_ALT | MOD_NOREPEAT, "Ctrl+Alt+C"),
        (
            MOD_CONTROL | MOD_ALT | MOD_SHIFT | MOD_NOREPEAT,
            "Ctrl+Alt+Shift+C",
        ),
    ]
}

pub struct ExitHotkey {
    label: &'static str,
    thread_id: u32,
    join: Option<JoinHandle<()>>,
}

impl ExitHotkey {
    /// The registered combination for display, e.g. `Ctrl+Alt+C`.
    pub fn label(&self) -> &'static str {
        self.label
    }

    /// Registers the hotkey and calls `on_pressed` (on the hotkey thread) every time it fires.
    /// Fails (typically `ERROR_HOTKEY_ALREADY_REGISTERED`) when another app owns the combination.
    pub fn register(
        on_pressed: Arc<dyn Fn() + Send + Sync>,
    ) -> Result<ExitHotkey, windows::core::Error> {
        let (ready_tx, ready_rx) =
            mpsc::channel::<Result<(u32, &'static str), windows::core::Error>>();
        let join = std::thread::Builder::new()
            .name("together-exit-hotkey".into())
            .spawn(move || {
                let mut msg = MSG::default();
                // SAFETY: forces creation of this thread's message queue before the id is
                // published; RegisterHotKey/UnregisterHotKey are balanced on this thread.
                unsafe {
                    let _ = PeekMessageW(&mut msg, None, 0, 0, PM_NOREMOVE);
                    let mut registered = None;
                    let mut last_err = None;
                    for (mods, label) in candidates() {
                        match RegisterHotKey(None, HOTKEY_ID, mods, KEY_C) {
                            Ok(()) => {
                                registered = Some(label);
                                break;
                            }
                            Err(e) => last_err = Some(e),
                        }
                    }
                    let Some(label) = registered else {
                        let _ = ready_tx.send(Err(last_err.unwrap_or_else(|| {
                            windows::core::Error::from(windows::Win32::Foundation::E_FAIL)
                        })));
                        return;
                    };
                    let _ = ready_tx.send(Ok((GetCurrentThreadId(), label)));
                    while GetMessageW(&mut msg, None, 0, 0).as_bool() {
                        if msg.message == WM_HOTKEY && msg.wParam.0 as i32 == HOTKEY_ID {
                            on_pressed();
                        }
                    }
                    let _ = UnregisterHotKey(None, HOTKEY_ID);
                }
            })
            .map_err(|_| windows::core::Error::from(windows::Win32::Foundation::E_FAIL))?;
        match ready_rx.recv() {
            Ok(Ok((thread_id, label))) => Ok(ExitHotkey {
                label,
                thread_id,
                join: Some(join),
            }),
            Ok(Err(e)) => {
                let _ = join.join();
                Err(e)
            }
            Err(_) => {
                let _ = join.join();
                Err(windows::core::Error::from(
                    windows::Win32::Foundation::E_FAIL,
                ))
            }
        }
    }
}

impl Drop for ExitHotkey {
    fn drop(&mut self) {
        // SAFETY: the thread's queue exists (created before the id was published).
        unsafe {
            let _ = PostThreadMessageW(
                self.thread_id,
                WM_QUIT,
                windows::Win32::Foundation::WPARAM(0),
                windows::Win32::Foundation::LPARAM(0),
            );
        }
        if let Some(j) = self.join.take() {
            let _ = j.join();
        }
    }
}
