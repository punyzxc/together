//! `SystemHost`: one thread owning a hidden message-only window that serves
//! global hotkeys (`RegisterHotKey`), the tray icon (`Shell_NotifyIconW`) and
//! the single-instance activation message. No visible window is ever created.
//!
//! Events go out over an `mpsc` channel plus a wake callback (so a UI event
//! loop can be woken without polling). Commands go in through a channel and a
//! posted window message, so everything touching the window runs on its thread.

use std::cell::RefCell;
use std::io;
use std::sync::mpsc::{self, Receiver, Sender};
use std::thread::JoinHandle;

use windows::core::{w, PCWSTR};
use windows::Win32::Foundation::{
    GetLastError, ERROR_CLASS_ALREADY_EXISTS, ERROR_HOTKEY_ALREADY_REGISTERED, HWND, LPARAM,
    LRESULT, POINT, WPARAM,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Input::KeyboardAndMouse::{
    RegisterHotKey, UnregisterHotKey, HOT_KEY_MODIFIERS,
};
use windows::Win32::UI::Shell::{
    Shell_NotifyIconW, NIF_ICON, NIF_MESSAGE, NIF_TIP, NIM_ADD, NIM_DELETE, NOTIFYICONDATAW,
};
use windows::Win32::UI::WindowsAndMessaging::{
    AppendMenuW, CreateIconFromResourceEx, CreatePopupMenu, CreateWindowExW, DefWindowProcW,
    DestroyIcon, DestroyMenu, DispatchMessageW, GetCursorPos, GetMessageW, LoadIconW, PostMessageW,
    PostQuitMessage, RegisterClassExW, RegisterWindowMessageW, SetForegroundWindow, TrackPopupMenu,
    TranslateMessage, UnregisterClassW, HICON, HMENU, HWND_MESSAGE, IDI_APPLICATION,
    LR_DEFAULTCOLOR, MF_CHECKED, MF_SEPARATOR, MF_STRING, MSG, TPM_RETURNCMD, TPM_RIGHTBUTTON,
    WM_APP, WM_CLOSE, WM_DESTROY, WM_HOTKEY, WM_LBUTTONUP, WM_NULL, WM_RBUTTONUP, WNDCLASSEXW,
};

use crate::hotkey::{
    action_for_id, exit_unavailable, fallback_after_failed_registration, id_for_action,
    plan_registration, Hotkey,
};
use crate::instance::{activate_message, leave_message, wide, InstanceNames};
use crate::settings::Hotkeys;

const WM_COMMANDS: u32 = WM_APP + 1;
const WM_TRAY: u32 = WM_APP + 2;
const MOD_NOREPEAT: u32 = 0x4000;
const TRAY_UID: u32 = 1;
const PROBE_ID: i32 = 100;

const ID_OPEN: usize = 1;
const ID_CARDS: usize = 2;
const ID_CLICK_THROUGH: usize = 3;
const ID_EXIT: usize = 4;

const ICON_DARK_TASKBAR: &[u8] = include_bytes!("../../../assets/brand/preview/tray-dark-32.png");
const ICON_LIGHT_TASKBAR: &[u8] = include_bytes!("../../../assets/brand/preview/tray-light-32.png");

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HotkeyAction {
    ToggleClickThrough,
    ToggleCards,
    OpenWindow,
}

pub(crate) const HOTKEY_ACTIONS: [HotkeyAction; 3] = [
    HotkeyAction::ToggleClickThrough,
    HotkeyAction::ToggleCards,
    HotkeyAction::OpenWindow,
];

/// Tray menu choices (and a left click on the icon, which means `OpenWindow`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TrayAction {
    OpenWindow,
    ToggleCards,
    ToggleClickThrough,
    Exit,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SystemEvent {
    /// A registered global hotkey was pressed (works without Together focus).
    Hotkey(HotkeyAction),
    /// The user chose a tray menu entry or clicked the icon.
    Tray(TrayAction),
    /// A second instance started and asked this one to show its main window.
    ActivateRequested,
    /// A Together started from another file wants to take over: save and end.
    LeaveRequested,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HotkeyFailureKind {
    /// The settings string does not match the contract grammar.
    InvalidString,
    /// Another application owns this combination.
    Taken,
    /// Any other OS error (HRESULT).
    Other(i32),
    /// Marker, only for `ToggleClickThrough`: neither the configured key nor the
    /// fallback could be registered, so click-through has no exit hotkey and the
    /// app must refuse to enable it.
    ExitUnavailable,
}

/// A hotkey that could not be registered. The rest stay registered.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct HotkeyFailure {
    pub action: HotkeyAction,
    pub kind: HotkeyFailureKind,
}

#[derive(Debug, Clone)]
pub struct SystemConfig {
    pub names: InstanceNames,
    /// Show the tray icon at start (`settings.tray.enabled`).
    pub tray_enabled: bool,
    /// Use the dark glyph variant for a light taskbar. Default: dark taskbar.
    pub light_taskbar: bool,
}

impl Default for SystemConfig {
    fn default() -> Self {
        Self {
            names: InstanceNames::default(),
            tray_enabled: true,
            light_taskbar: false,
        }
    }
}

enum Command {
    RegisterHotkeys(Hotkeys, Sender<Vec<HotkeyFailure>>),
    SetClickThroughChecked(bool),
    SetTrayEnabled(bool),
}

struct State {
    events: Sender<SystemEvent>,
    wake: Box<dyn Fn() + Send>,
    commands: Receiver<Command>,
    registered: Vec<i32>,
    tray_enabled: bool,
    tray_added: bool,
    click_through_checked: bool,
    icon: HICON,
    activate_msg: u32,
    leave_msg: u32,
    taskbar_created_msg: u32,
}

thread_local! {
    static STATE: RefCell<Option<State>> = const { RefCell::new(None) };
}

/// Handle to the system thread. Dropping it removes the tray icon, unregisters
/// the hotkeys, destroys the window and joins the thread.
pub struct SystemHost {
    hwnd: isize,
    commands: Sender<Command>,
    events: Receiver<SystemEvent>,
    thread: Option<JoinHandle<()>>,
}

impl SystemHost {
    /// Starts the system thread. `wake` is called (from that thread) after every
    /// event is queued; keep it tiny and never call blocking `SystemHost`
    /// methods from it.
    pub fn start(config: SystemConfig, wake: impl Fn() + Send + 'static) -> io::Result<Self> {
        let (ev_tx, ev_rx) = mpsc::channel();
        let (cmd_tx, cmd_rx) = mpsc::channel();
        let (init_tx, init_rx) = mpsc::channel::<Result<isize, String>>();
        let wake: Box<dyn Fn() + Send> = Box::new(wake);
        let thread = std::thread::Builder::new()
            .name("together-system".into())
            .spawn(move || run_thread(config, ev_tx, cmd_rx, wake, init_tx))?;
        match init_rx.recv() {
            Ok(Ok(hwnd)) => Ok(Self {
                hwnd,
                commands: cmd_tx,
                events: ev_rx,
                thread: Some(thread),
            }),
            Ok(Err(msg)) => {
                let _ = thread.join();
                Err(io::Error::other(msg))
            }
            Err(_) => Err(io::Error::other("system thread exited during startup")),
        }
    }

    /// Events from hotkeys, the tray and second instances.
    pub fn events(&self) -> &Receiver<SystemEvent> {
        &self.events
    }

    /// Replaces all global hotkeys with the ones from settings. Returns the
    /// failures (hotkey taken, bad string); successful ones stay registered.
    /// Blocks briefly until the system thread has applied the change.
    pub fn register_hotkeys(&self, hotkeys: &Hotkeys) -> Vec<HotkeyFailure> {
        let (tx, rx) = mpsc::channel();
        if self.send(Command::RegisterHotkeys(hotkeys.clone(), tx)) {
            if let Ok(f) = rx.recv() {
                return f;
            }
        }
        HOTKEY_ACTIONS
            .iter()
            .map(|&action| HotkeyFailure {
                action,
                kind: HotkeyFailureKind::Other(-1),
            })
            .collect()
    }

    /// Updates the "Сквозные клики" checkbox. The app owns the real state.
    pub fn set_click_through_checked(&self, on: bool) {
        self.send(Command::SetClickThroughChecked(on));
    }

    /// Shows or hides the tray icon (`settings.tray.enabled`).
    pub fn set_tray_enabled(&self, on: bool) {
        self.send(Command::SetTrayEnabled(on));
    }

    fn send(&self, cmd: Command) -> bool {
        if self.commands.send(cmd).is_err() {
            return false;
        }
        post(self.hwnd, WM_COMMANDS)
    }

    #[cfg(test)]
    fn hwnd(&self) -> isize {
        self.hwnd
    }
}

impl Drop for SystemHost {
    fn drop(&mut self) {
        post(self.hwnd, WM_CLOSE);
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}

fn post(hwnd: isize, msg: u32) -> bool {
    post_with(hwnd, msg, 0, 0)
}

fn post_with(hwnd: isize, msg: u32, wparam: usize, lparam: isize) -> bool {
    // SAFETY: PostMessageW to a window owned by our own thread; a stale handle only fails.
    unsafe {
        PostMessageW(
            Some(HWND(hwnd as *mut _)),
            msg,
            WPARAM(wparam),
            LPARAM(lparam),
        )
    }
    .is_ok()
}

fn run_thread(
    config: SystemConfig,
    events: Sender<SystemEvent>,
    commands: Receiver<Command>,
    wake: Box<dyn Fn() + Send>,
    init: Sender<Result<isize, String>>,
) {
    let class = wide(&config.names.window_class);
    let hwnd = match create_window(&class) {
        Ok(h) => h,
        Err(e) => {
            let _ = init.send(Err(e));
            return;
        }
    };
    let icon = load_icon(if config.light_taskbar {
        ICON_LIGHT_TASKBAR
    } else {
        ICON_DARK_TASKBAR
    });
    // SAFETY: static NUL-terminated name.
    let taskbar_created_msg = unsafe { RegisterWindowMessageW(w!("TaskbarCreated")) };
    STATE.with(|s| {
        *s.borrow_mut() = Some(State {
            events,
            wake,
            commands,
            registered: Vec::new(),
            tray_enabled: config.tray_enabled,
            tray_added: false,
            click_through_checked: false,
            icon,
            activate_msg: activate_message(),
            leave_msg: leave_message(),
            taskbar_created_msg,
        });
    });
    with_state(|st| sync_tray(hwnd, st));
    let _ = init.send(Ok(hwnd.0 as isize));

    let mut msg = MSG::default();
    // SAFETY: standard message loop on the thread that owns the window; ends on WM_QUIT.
    unsafe {
        while GetMessageW(&mut msg, None, 0, 0).as_bool() {
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    }
    STATE.with(|s| *s.borrow_mut() = None);
    // SAFETY: the class was registered by this module for this module's instance.
    unsafe {
        if let Ok(h) = GetModuleHandleW(None) {
            let _ = UnregisterClassW(PCWSTR(class.as_ptr()), Some(h.into()));
        }
    }
}

fn create_window(class: &[u16]) -> Result<HWND, String> {
    // SAFETY: Win32 window creation with a NUL-terminated class name that outlives
    // the calls; the window is message-only (HWND_MESSAGE parent), never shown.
    unsafe {
        let hinst = GetModuleHandleW(None).map_err(|e| e.to_string())?;
        let wc = WNDCLASSEXW {
            cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
            lpfnWndProc: Some(wnd_proc),
            hInstance: hinst.into(),
            lpszClassName: PCWSTR(class.as_ptr()),
            ..Default::default()
        };
        if RegisterClassExW(&wc) == 0 && GetLastError() != ERROR_CLASS_ALREADY_EXISTS {
            return Err("RegisterClassExW failed".into());
        }
        CreateWindowExW(
            Default::default(),
            PCWSTR(class.as_ptr()),
            PCWSTR::null(),
            Default::default(),
            0,
            0,
            0,
            0,
            Some(HWND_MESSAGE),
            None,
            Some(hinst.into()),
            None,
        )
        .map_err(|e| e.to_string())
    }
}

/// Builds the tray icon from an embedded PNG; falls back to the stock icon.
fn load_icon(png: &[u8]) -> HICON {
    // SAFETY: `png` is a valid slice; version 0x30000 is required by the API.
    // The returned icon is destroyed in `destroy_icon` on shutdown.
    unsafe {
        CreateIconFromResourceEx(png, true, 0x0003_0000, 32, 32, LR_DEFAULTCOLOR)
            .or_else(|_| LoadIconW(None, IDI_APPLICATION))
            .unwrap_or_default()
    }
}

fn with_state<R>(f: impl FnOnce(&mut State) -> R) -> Option<R> {
    STATE.with(|s| s.try_borrow_mut().ok().and_then(|mut g| g.as_mut().map(f)))
}

fn emit(st: &State, ev: SystemEvent) {
    let _ = st.events.send(ev);
    (st.wake)();
}

fn tray_data(hwnd: HWND, icon: HICON) -> NOTIFYICONDATAW {
    let mut nid = NOTIFYICONDATAW {
        cbSize: std::mem::size_of::<NOTIFYICONDATAW>() as u32,
        hWnd: hwnd,
        uID: TRAY_UID,
        uFlags: NIF_MESSAGE | NIF_ICON | NIF_TIP,
        uCallbackMessage: WM_TRAY,
        hIcon: icon,
        ..Default::default()
    };
    for (dst, src) in nid.szTip.iter_mut().zip("Together".encode_utf16()) {
        *dst = src;
    }
    nid
}

/// Adds or removes the tray icon to match `tray_enabled`.
fn sync_tray(hwnd: HWND, st: &mut State) {
    let nid = tray_data(hwnd, st.icon);
    if st.tray_enabled && !st.tray_added {
        // SAFETY: `nid` is fully initialised and describes our own window.
        st.tray_added = unsafe { Shell_NotifyIconW(NIM_ADD, &nid) }.as_bool();
    } else if !st.tray_enabled && st.tray_added {
        // SAFETY: removes the icon added above.
        let _ = unsafe { Shell_NotifyIconW(NIM_DELETE, &nid) };
        st.tray_added = false;
    }
}

fn register_hotkeys(hwnd: HWND, st: &mut State, hk: &Hotkeys) -> Vec<HotkeyFailure> {
    unregister_all(hwnd, st);
    // Availability probe: register under a scratch id and release at once.
    let probe = |h: Hotkey| {
        // SAFETY: registers and immediately unregisters on our own window.
        unsafe {
            let ok = RegisterHotKey(
                Some(hwnd),
                PROBE_ID,
                HOT_KEY_MODIFIERS(h.modifiers | MOD_NOREPEAT),
                h.vk,
            )
            .is_ok();
            if ok {
                let _ = UnregisterHotKey(Some(hwnd), PROBE_ID);
            }
            ok
        }
    };
    let plan = plan_registration(hk, &probe);
    let mut failures = plan.failures;
    for p in plan.registrations {
        let id = id_for_action(p.action);
        let Err(kind) = register_one(hwnd, id, p.hotkey) else {
            st.registered.push(id);
            continue;
        };
        failures.push(HotkeyFailure {
            action: p.action,
            kind,
        });
        if p.action == HotkeyAction::ToggleClickThrough {
            // The probe passed but the real registration failed: keep the exit.
            let fallback = fallback_after_failed_registration(p.hotkey);
            if fallback.is_some_and(|f| register_one(hwnd, id, f).is_ok()) {
                st.registered.push(id);
            } else {
                failures.push(exit_unavailable());
            }
        }
    }
    failures.sort_by_key(|f| id_for_action(f.action));
    failures
}

fn register_one(hwnd: HWND, id: i32, h: Hotkey) -> Result<(), HotkeyFailureKind> {
    // SAFETY: registers on our own window; unregistered in `unregister_all`.
    unsafe {
        RegisterHotKey(
            Some(hwnd),
            id,
            HOT_KEY_MODIFIERS(h.modifiers | MOD_NOREPEAT),
            h.vk,
        )
    }
    .map_err(|e| {
        if e.code() == ERROR_HOTKEY_ALREADY_REGISTERED.to_hresult() {
            HotkeyFailureKind::Taken
        } else {
            HotkeyFailureKind::Other(e.code().0)
        }
    })
}

fn unregister_all(hwnd: HWND, st: &mut State) {
    for id in st.registered.drain(..) {
        // SAFETY: id was registered on this window.
        let _ = unsafe { UnregisterHotKey(Some(hwnd), id) };
    }
}

fn process_commands(hwnd: HWND, st: &mut State) {
    while let Ok(cmd) = st.commands.try_recv() {
        match cmd {
            Command::RegisterHotkeys(hk, reply) => {
                let _ = reply.send(register_hotkeys(hwnd, st, &hk));
            }
            Command::SetClickThroughChecked(on) => st.click_through_checked = on,
            Command::SetTrayEnabled(on) => {
                st.tray_enabled = on;
                sync_tray(hwnd, st);
            }
        }
    }
}

fn tray_action_for(id: usize) -> Option<TrayAction> {
    match id {
        ID_OPEN => Some(TrayAction::OpenWindow),
        ID_CARDS => Some(TrayAction::ToggleCards),
        ID_CLICK_THROUGH => Some(TrayAction::ToggleClickThrough),
        ID_EXIT => Some(TrayAction::Exit),
        _ => None,
    }
}

/// Shows the tray context menu at the cursor and returns the chosen action.
/// Runs a modal loop, so no state borrow may be held while it is open.
fn show_tray_menu(hwnd: HWND, click_through_checked: bool) -> Option<TrayAction> {
    // SAFETY: menu is created, used and destroyed within this function; string
    // buffers outlive the AppendMenuW calls. SetForegroundWindow on our own hidden
    // window is required for the menu to dismiss on outside click; it does not
    // move focus away from the user's window visibly (no window is shown).
    unsafe {
        let menu: HMENU = CreatePopupMenu().ok()?;
        let open = wide("Открыть Together");
        let cards = wide("Показать/скрыть карточки");
        let ct = wide("Сквозные клики");
        let exit = wide("Выход");
        let ct_flags = if click_through_checked {
            MF_STRING | MF_CHECKED
        } else {
            MF_STRING
        };
        let _ = AppendMenuW(menu, MF_STRING, ID_OPEN, PCWSTR(open.as_ptr()));
        let _ = AppendMenuW(menu, MF_STRING, ID_CARDS, PCWSTR(cards.as_ptr()));
        let _ = AppendMenuW(menu, ct_flags, ID_CLICK_THROUGH, PCWSTR(ct.as_ptr()));
        let _ = AppendMenuW(menu, MF_SEPARATOR, 0, PCWSTR::null());
        let _ = AppendMenuW(menu, MF_STRING, ID_EXIT, PCWSTR(exit.as_ptr()));
        let mut pt = POINT::default();
        let _ = GetCursorPos(&mut pt);
        let _ = SetForegroundWindow(hwnd);
        let chosen = TrackPopupMenu(
            menu,
            TPM_RETURNCMD | TPM_RIGHTBUTTON,
            pt.x,
            pt.y,
            None,
            hwnd,
            None,
        );
        let _ = PostMessageW(Some(hwnd), WM_NULL, WPARAM(0), LPARAM(0));
        let _ = DestroyMenu(menu);
        tray_action_for(chosen.0 as usize)
    }
}

unsafe extern "system" fn wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    match msg {
        WM_COMMANDS => {
            with_state(|st| process_commands(hwnd, st));
            return LRESULT(0);
        }
        WM_HOTKEY => {
            with_state(|st| {
                if let Some(action) = action_for_id(wparam.0 as i32) {
                    emit(st, SystemEvent::Hotkey(action));
                }
            });
            return LRESULT(0);
        }
        WM_TRAY => {
            // Legacy callback: lparam low word is the mouse message.
            match (lparam.0 as u32) & 0xFFFF {
                WM_LBUTTONUP => {
                    with_state(|st| emit(st, SystemEvent::Tray(TrayAction::OpenWindow)));
                }
                WM_RBUTTONUP => {
                    let checked = with_state(|st| st.click_through_checked).unwrap_or(false);
                    if let Some(action) = show_tray_menu(hwnd, checked) {
                        with_state(|st| emit(st, SystemEvent::Tray(action)));
                    }
                }
                _ => {}
            }
            return LRESULT(0);
        }
        WM_DESTROY => {
            with_state(|st| {
                unregister_all(hwnd, st);
                st.tray_enabled = false;
                sync_tray(hwnd, st);
                if !st.icon.is_invalid() {
                    // SAFETY: icon created by CreateIconFromResourceEx/LoadIconW;
                    // destroying a shared stock icon is a harmless no-op failure.
                    let _ = unsafe { DestroyIcon(st.icon) };
                }
            });
            // SAFETY: ends this thread's message loop.
            unsafe { PostQuitMessage(0) };
            return LRESULT(0);
        }
        _ => {}
    }
    let special = with_state(|st| (st.activate_msg, st.leave_msg, st.taskbar_created_msg));
    if let Some((activate, leave, created)) = special {
        if msg == activate {
            with_state(|st| emit(st, SystemEvent::ActivateRequested));
            return LRESULT(0);
        }
        if msg == leave {
            with_state(|st| emit(st, SystemEvent::LeaveRequested));
            return LRESULT(0);
        }
        if msg == created {
            // Explorer restarted: the icon is gone, add it again.
            with_state(|st| {
                st.tray_added = false;
                sync_tray(hwnd, st);
            });
            return LRESULT(0);
        }
    }
    // SAFETY: default handling for every message we do not own.
    unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::instance::{acquire_named, Instance};
    use std::time::Duration;

    fn test_config(tag: &str) -> SystemConfig {
        let pid = std::process::id();
        SystemConfig {
            names: InstanceNames {
                mutex: format!("Local\\Together.Test.{tag}.{pid}"),
                window_class: format!("Together.Test.{tag}.{pid}"),
            },
            // Never add a real tray icon from tests.
            tray_enabled: false,
            light_taskbar: false,
        }
    }

    fn defaults() -> Hotkeys {
        crate::settings::Settings::default().hotkeys
    }

    #[test]
    fn tray_menu_ids_map_to_actions() {
        assert_eq!(tray_action_for(ID_OPEN), Some(TrayAction::OpenWindow));
        assert_eq!(tray_action_for(ID_CARDS), Some(TrayAction::ToggleCards));
        assert_eq!(
            tray_action_for(ID_CLICK_THROUGH),
            Some(TrayAction::ToggleClickThrough)
        );
        assert_eq!(tray_action_for(ID_EXIT), Some(TrayAction::Exit));
        assert_eq!(tray_action_for(0), None);
    }

    #[test]
    fn embedded_png_icons_load() {
        for png in [ICON_DARK_TASKBAR, ICON_LIGHT_TASKBAR] {
            // SAFETY: valid PNG slice; icon destroyed right after.
            let icon = unsafe {
                CreateIconFromResourceEx(png, true, 0x0003_0000, 32, 32, LR_DEFAULTCOLOR)
            }
            .expect("PNG icon must load");
            // SAFETY: destroys the icon created above.
            unsafe {
                let _ = DestroyIcon(icon);
            }
        }
    }

    #[test]
    fn second_instance_signals_primary_window() {
        let cfg = test_config("signal");
        let host = SystemHost::start(cfg.clone(), || {}).unwrap();
        let primary = acquire_named(&cfg.names).unwrap();
        assert!(matches!(primary, Instance::Primary(_)));
        let second = acquire_named(&cfg.names).unwrap();
        assert!(matches!(second, Instance::Secondary { signal_sent: true }));
        let ev = host.events().recv_timeout(Duration::from_secs(5)).unwrap();
        assert_eq!(ev, SystemEvent::ActivateRequested);
    }

    #[test]
    fn a_start_from_another_file_takes_over() {
        use crate::instance::claim;
        let cfg = test_config("claim");
        let me = std::env::current_exe().unwrap();
        let first = claim(&cfg.names, &me)
            .unwrap()
            .expect("nobody else is there");
        let host = SystemHost::start(cfg.clone(), || {}).unwrap();
        let event = || host.events().recv_timeout(Duration::from_secs(5)).unwrap();

        // The same file again: the window of the first one comes.
        assert!(claim(&cfg.names, &me).unwrap().is_none());
        assert_eq!(event(), SystemEvent::ActivateRequested);

        // Another file: the first one ends, then the new one has the lock.
        let names = cfg.names.clone();
        let new = std::thread::spawn(move || {
            claim(&names, std::path::Path::new("C:\\other.exe"))
                .unwrap()
                .is_some()
        });
        assert_eq!(event(), SystemEvent::LeaveRequested);
        drop(first);
        assert!(new.join().unwrap());
    }

    #[test]
    fn hotkey_message_becomes_event_and_wakes() {
        let (wake_tx, wake_rx) = mpsc::channel();
        let host = SystemHost::start(test_config("hk-event"), move || {
            let _ = wake_tx.send(());
        })
        .unwrap();
        // Simulates the OS delivering WM_HOTKEY for id 1 (toggle click-through).
        assert!(post_with(host.hwnd(), WM_HOTKEY, 1, 0));
        assert_eq!(
            host.events().recv_timeout(Duration::from_secs(5)).unwrap(),
            SystemEvent::Hotkey(HotkeyAction::ToggleClickThrough)
        );
        wake_rx.recv_timeout(Duration::from_secs(5)).unwrap();
        assert!(post_with(host.hwnd(), WM_HOTKEY, 3, 0));
        assert_eq!(
            host.events().recv_timeout(Duration::from_secs(5)).unwrap(),
            SystemEvent::Hotkey(HotkeyAction::OpenWindow)
        );
    }

    #[test]
    fn tray_click_message_becomes_event() {
        let host = SystemHost::start(test_config("tray-click"), || {}).unwrap();
        assert!(post_with(host.hwnd(), WM_TRAY, 0, WM_LBUTTONUP as isize));
        assert_eq!(
            host.events().recv_timeout(Duration::from_secs(5)).unwrap(),
            SystemEvent::Tray(TrayAction::OpenWindow)
        );
    }

    #[test]
    fn invalid_hotkey_string_is_reported_not_registered() {
        let host = SystemHost::start(test_config("hk-bad"), || {}).unwrap();
        let mut hk = defaults();
        // Unlikely combination, valid grammar, registered then released below.
        hk.toggle_click_through = "Ctrl+Alt+Shift+Win+F24".into();
        hk.toggle_cards = "nonsense".into();
        hk.open_window = "also bad".into();
        let failures = host.register_hotkeys(&hk);
        assert_eq!(
            failures,
            vec![
                HotkeyFailure {
                    action: HotkeyAction::ToggleCards,
                    kind: HotkeyFailureKind::InvalidString
                },
                HotkeyFailure {
                    action: HotkeyAction::OpenWindow,
                    kind: HotkeyFailureKind::InvalidString
                },
            ]
        );
        // Dropping the host unregisters the one real hotkey.
    }

    #[test]
    fn taken_hotkey_is_reported_without_panic() {
        // Two hosts (two windows) in one process: the second registration of the
        // same unlikely combination must fail as Taken, then everything is released.
        let a = SystemHost::start(test_config("hk-a"), || {}).unwrap();
        let b = SystemHost::start(test_config("hk-b"), || {}).unwrap();
        let mut hk = defaults();
        hk.toggle_click_through = "Ctrl+Alt+Shift+Win+F23".into();
        hk.toggle_cards = "Ctrl+Alt+Shift+Win+F22".into();
        hk.open_window = "Ctrl+Alt+Shift+Win+F21".into();
        let first = a.register_hotkeys(&hk);
        if !first.is_empty() {
            // Combination owned by something else on this machine: nothing to prove here.
            return;
        }
        let mut second = b.register_hotkeys(&hk);
        // A Together that runs on this computer may own the spare combination as well.
        second.retain(|f| f.kind != HotkeyFailureKind::ExitUnavailable);
        assert_eq!(second.len(), 3);
        assert!(second.iter().all(|f| f.kind == HotkeyFailureKind::Taken));
        // Re-registering with defaults releases the old ones.
        a.register_hotkeys(&Hotkeys {
            toggle_click_through: "Ctrl+Alt+Shift+Win+F20".into(),
            toggle_cards: "Ctrl+Alt+Shift+Win+F19".into(),
            open_window: "Ctrl+Alt+Shift+Win+F18".into(),
        });
        assert!(b.register_hotkeys(&hk).is_empty());
    }

    #[test]
    fn host_shuts_down_cleanly_and_repeatedly() {
        for i in 0..3 {
            let host = SystemHost::start(test_config(&format!("cycle{i}")), || {}).unwrap();
            host.set_click_through_checked(true);
            host.set_tray_enabled(false);
            drop(host);
        }
    }
}
