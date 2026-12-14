//! Event-driven window watcher built on `SetWinEventHook`; no polling.

use super::win::{capture_supported, facts_of, own_pid};
use super::{builtin_providers, evaluate, SourceCandidate, SourceProvider};
use std::cell::RefCell;
use std::collections::HashSet;
use std::sync::mpsc::{self, Receiver, Sender};
use std::thread::JoinHandle;
use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
use windows::Win32::System::Threading::GetCurrentThreadId;
use windows::Win32::UI::Accessibility::{SetWinEventHook, UnhookWinEvent, HWINEVENTHOOK};
use windows::Win32::UI::WindowsAndMessaging::{
    DispatchMessageW, GetMessageW, IsWindow, KillTimer, PeekMessageW, PostThreadMessageW, SetTimer,
    TranslateMessage, CHILDID_SELF, EVENT_OBJECT_CREATE, EVENT_OBJECT_HIDE, MSG, OBJID_WINDOW,
    PM_NOREMOVE, WINEVENT_OUTOFCONTEXT, WINEVENT_SKIPOWNPROCESS, WM_QUIT, WM_TIMER,
};

/// Debounce window: bursts of events for one window collapse into one update.
const DEBOUNCE_MS: u32 = 150;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SourceEvent {
    Added(SourceCandidate),
    /// Raw `HWND` of a window that is gone, hidden, or no longer qualifies.
    Removed(isize),
}

struct State {
    tx: Sender<SourceEvent>,
    providers: Vec<Box<dyn SourceProvider>>,
    pending: HashSet<isize>,
    known: HashSet<isize>,
    timer: usize,
}

thread_local! {
    static STATE: RefCell<Option<State>> = const { RefCell::new(None) };
}

unsafe extern "system" fn on_event(
    _hook: HWINEVENTHOOK,
    _event: u32,
    hwnd: HWND,
    id_object: i32,
    id_child: i32,
    _thread: u32,
    _time: u32,
) {
    if hwnd.0.is_null() || id_object != OBJID_WINDOW.0 || id_child != CHILDID_SELF as i32 {
        return;
    }
    STATE.with(|s| {
        if let Some(st) = s.borrow_mut().as_mut() {
            st.pending.insert(hwnd.0 as isize);
            if st.timer == 0 {
                // SAFETY: thread timer (no window); delivered as WM_TIMER to this thread's loop.
                st.timer = unsafe { SetTimer(None, 0, DEBOUNCE_MS, None) };
            }
        }
    });
}

fn flush() {
    STATE.with(|s| {
        let mut guard = s.borrow_mut();
        let Some(st) = guard.as_mut() else { return };
        if st.timer != 0 {
            // SAFETY: id returned by SetTimer on this thread.
            let _ = unsafe { KillTimer(None, st.timer) };
            st.timer = 0;
        }
        let own = own_pid();
        for h in std::mem::take(&mut st.pending) {
            let hwnd = HWND(h as *mut _);
            // SAFETY: plain query.
            let alive = unsafe { IsWindow(Some(hwnd)).as_bool() };
            let cand = alive
                .then(|| evaluate(&facts_of(hwnd), own, &st.providers))
                .flatten();
            let ev = match cand {
                Some(c) if st.known.insert(h) => Some(SourceEvent::Added(c)),
                None if st.known.remove(&h) => Some(SourceEvent::Removed(h)),
                _ => None,
            };
            if let Some(ev) = ev {
                let _ = st.tx.send(ev);
            }
        }
    });
}

/// Watches window creation/destruction/visibility. Dropping it stops the thread.
pub struct SourceWatcher {
    thread_id: u32,
    join: Option<JoinHandle<()>>,
}

impl SourceWatcher {
    /// Starts the watcher thread. Currently existing windows are not reported;
    /// call [`super::enumerate`] for the initial list.
    pub fn start() -> crate::Result<(Self, Receiver<SourceEvent>)> {
        if !capture_supported() {
            return Err(crate::CaptureError::Unsupported);
        }
        let (tx, rx) = mpsc::channel();
        let (ready_tx, ready_rx) = mpsc::channel::<Option<u32>>();
        let join = std::thread::Builder::new()
            .name("together-source-watcher".into())
            .spawn(move || run(tx, ready_tx))
            .map_err(|_| crate::CaptureError::WorkerGone)?;
        match ready_rx.recv() {
            Ok(Some(thread_id)) => Ok((
                Self {
                    thread_id,
                    join: Some(join),
                },
                rx,
            )),
            _ => {
                let _ = join.join();
                Err(crate::CaptureError::WorkerGone)
            }
        }
    }
}

fn run(tx: Sender<SourceEvent>, ready: Sender<Option<u32>>) {
    // Seed `known` so that Removed is only emitted for windows that were offered.
    let providers = builtin_providers();
    let known: HashSet<isize> = super::enumerate().into_iter().map(|c| c.hwnd).collect();
    STATE.with(|s| {
        *s.borrow_mut() = Some(State {
            tx,
            providers,
            pending: HashSet::new(),
            known,
            timer: 0,
        })
    });
    let mut msg = MSG::default();
    // SAFETY: PeekMessage forces creation of this thread's message queue before the id is published.
    unsafe {
        let _ = PeekMessageW(&mut msg, None, WM_QUIT, WM_QUIT, PM_NOREMOVE);
    }
    // SAFETY: callback is `on_event`; out-of-context hooks are delivered to this thread's loop.
    let hook = unsafe {
        SetWinEventHook(
            EVENT_OBJECT_CREATE,
            EVENT_OBJECT_HIDE,
            None,
            Some(on_event),
            0,
            0,
            WINEVENT_OUTOFCONTEXT | WINEVENT_SKIPOWNPROCESS,
        )
    };
    if hook.is_invalid() {
        let _ = ready.send(None);
        return;
    }
    // SAFETY: no preconditions.
    let _ = ready.send(Some(unsafe { GetCurrentThreadId() }));
    // SAFETY: standard message loop; exits on WM_QUIT (GetMessageW returns 0).
    unsafe {
        while GetMessageW(&mut msg, None, 0, 0).0 > 0 {
            if msg.message == WM_TIMER && msg.hwnd.0.is_null() {
                flush();
            } else {
                let _ = TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
        }
        let _ = UnhookWinEvent(hook);
    }
    STATE.with(|s| {
        if let Some(st) = s.borrow_mut().take() {
            if st.timer != 0 {
                // SAFETY: id from SetTimer on this thread.
                let _ = unsafe { KillTimer(None, st.timer) };
            }
        }
    });
}

impl Drop for SourceWatcher {
    fn drop(&mut self) {
        // SAFETY: the thread's queue exists (created before the id was published).
        let _ = unsafe { PostThreadMessageW(self.thread_id, WM_QUIT, WPARAM(0), LPARAM(0)) };
        if let Some(j) = self.join.take() {
            let _ = j.join();
        }
    }
}
