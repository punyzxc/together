//! Wiring of the main window: Slint callbacks, engine, discovery events.
//!
//! All state lives on the UI thread (`APP`). Worker threads (still grab, capture events,
//! window watcher, hotkey) hand results over with `Weak::upgrade_in_event_loop`, so there is no
//! polling anywhere. Window titles are never read or logged; HWNDs stay on the Rust side.

use crate::engine::{spawn_still, CardSpec, Engine, EngineError, EngineEvent, GrabHandle};
use crate::exit_hotkey::ExitHotkey;
use crate::i18n::{self, Lang};
use crate::placement::{place_cards, Rect};
use crate::regions::{self, region_from_drag, region_pixels, try_add};
use crate::still::Still;
use crate::{MainWindow, RegionItem, SourceItem, SourceState as UiState, Theme};
use slint::{ComponentHandle, Image, ModelRc, VecModel, Weak};
use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Arc;
use std::time::Instant;
use together_capture::discovery::{
    enumerate, SourceCandidate, SourceEvent, SourceKind, SourceWatcher,
};
use together_core::{ContentSize, RegionRect, SourceState};
use windows::core::BOOL;
use windows::Win32::Foundation::POINT;
use windows::Win32::Graphics::Gdi::{
    GetMonitorInfoW, MonitorFromPoint, MONITORINFO, MONITOR_DEFAULTTONEAREST,
};
use windows::Win32::UI::WindowsAndMessaging::{
    SystemParametersInfoW, SPI_GETCLIENTAREAANIMATION, SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS,
};

const NOTICE_NONE: i32 = 0;
const NOTICE_GRAB_FAILED: i32 = 1;
const NOTICE_MINIMIZED: i32 = 2;
const NOTICE_START_FAILED: i32 = 3;
const NOTICE_NEED_REGION: i32 = 4;
const NOTICE_NEED_SOURCE: i32 = 5;
const NOTICE_OVERLAY_FAILED: i32 = 6;
const NOTICE_WINDOW_GONE: i32 = 7;
const NOTICE_HOTKEY_FAILED: i32 = 8;

struct App {
    ui: Weak<MainWindow>,
    engine: Option<Engine>,
    hotkey: Option<ExitHotkey>,
    _watcher: Option<SourceWatcher>,
    sources: Vec<SourceCandidate>,
    source_model: Rc<VecModel<SourceItem>>,
    region_model: Rc<VecModel<RegionItem>>,
    selected: Option<isize>,
    content: Option<ContentSize>,
    regions: Vec<RegionRect>,
    cards_visible: bool,
    grab_seq: u64,
    grab: Option<GrabHandle>,
    lang: Lang,
}

thread_local! {
    static APP: RefCell<Option<App>> = const { RefCell::new(None) };
}

fn with_app<R>(f: impl FnOnce(&mut App, &MainWindow) -> R) -> Option<R> {
    APP.with(|a| {
        let mut a = a.borrow_mut();
        let app = a.as_mut()?;
        let ui = app.ui.upgrade()?;
        Some(f(app, &ui))
    })
}

fn kind_index(k: SourceKind) -> i32 {
    match k {
        SourceKind::Discord => 0,
        SourceKind::Telegram => 1,
        SourceKind::Browser => 2,
        SourceKind::Other => 3,
    }
}

fn system_dark() -> bool {
    use windows::core::w;
    use windows::Win32::Foundation::ERROR_SUCCESS;
    use windows::Win32::System::Registry::{RegGetValueW, HKEY_CURRENT_USER, RRF_RT_REG_DWORD};
    let mut data: u32 = 1;
    let mut size = std::mem::size_of::<u32>() as u32;
    // SAFETY: reads one DWORD into a local of the declared size.
    let r = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            w!("Software\\Microsoft\\Windows\\CurrentVersion\\Themes\\Personalize"),
            w!("AppsUseLightTheme"),
            RRF_RT_REG_DWORD,
            None,
            Some((&mut data as *mut u32).cast()),
            Some(&mut size),
        )
    };
    // Light theme flag 0 means dark; unreadable defaults to dark (the design default).
    r != ERROR_SUCCESS || data == 0
}

fn system_reduces_motion() -> bool {
    let mut enabled = BOOL(1);
    // SAFETY: the out pointer is a BOOL as the action requires.
    let ok = unsafe {
        SystemParametersInfoW(
            SPI_GETCLIENTAREAANIMATION,
            0,
            Some((&mut enabled as *mut BOOL).cast()),
            SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0),
        )
    };
    ok.is_ok() && !enabled.as_bool()
}

fn apply_theme(ui: &MainWindow, mode: i32) {
    let dark = match mode {
        1 => true,
        2 => false,
        _ => system_dark(),
    };
    ui.global::<Theme>().set_dark(dark);
}

fn work_area_and_main(ui: &MainWindow) -> (Rect, Rect) {
    let p = ui.window().position();
    let s = ui.window().size();
    let main = Rect {
        left: p.x,
        top: p.y,
        right: p.x + s.width as i32,
        bottom: p.y + s.height as i32,
    };
    let mut info = MONITORINFO {
        cbSize: std::mem::size_of::<MONITORINFO>() as u32,
        ..Default::default()
    };
    let center = POINT {
        x: (main.left + main.right) / 2,
        y: (main.top + main.bottom) / 2,
    };
    // SAFETY: plain queries with a valid, sized out struct.
    let ok = unsafe {
        let m = MonitorFromPoint(center, MONITOR_DEFAULTTONEAREST);
        GetMonitorInfoW(m, &mut info).as_bool()
    };
    let work = if ok {
        Rect {
            left: info.rcWork.left,
            top: info.rcWork.top,
            right: info.rcWork.right,
            bottom: info.rcWork.bottom,
        }
    } else {
        Rect {
            left: 0,
            top: 0,
            right: 1920,
            bottom: 1040,
        }
    };
    (work, main)
}

pub fn run() -> Result<(), slint::PlatformError> {
    let t0 = Instant::now();
    let ui = MainWindow::new()?;
    ui.set_version(env!("CARGO_PKG_VERSION").into());
    let lang = Lang::Ru;
    i18n::apply(&ui, lang);
    ui.set_lang(lang as i32);
    apply_theme(&ui, 0);
    let reduce = system_reduces_motion();
    ui.set_reduce_motion(reduce);
    ui.global::<Theme>().set_reduced_motion(reduce);

    let source_model = Rc::new(VecModel::<SourceItem>::default());
    let region_model = Rc::new(VecModel::<RegionItem>::default());
    ui.set_sources(ModelRc::from(source_model.clone()));
    ui.set_regions(ModelRc::from(region_model.clone()));

    let weak = ui.as_weak();
    let mut engine = Engine::new().ok();
    let mut hotkey = None;
    if let Some(e) = engine.as_mut() {
        let sink_ui = weak.clone();
        e.set_event_sink(Some(Arc::new(move |gen, ev| {
            let _ = sink_ui.upgrade_in_event_loop(move |_| on_engine_event(gen, ev));
        })));
        let host = e.host();
        let hk_ui = weak.clone();
        hotkey = ExitHotkey::register(Arc::new(move || {
            // Immediately make the cards hit-testable again, then sync the UI.
            let _ = host.exit_click_through();
            let _ = hk_ui.upgrade_in_event_loop(|_| on_click_through_released());
        }))
        .ok();
    }
    let watcher = match SourceWatcher::start() {
        Ok((w, rx)) => {
            let wk = weak.clone();
            let _ = std::thread::Builder::new()
                .name("together-source-events".into())
                .spawn(move || {
                    for ev in rx {
                        if wk
                            .upgrade_in_event_loop(move |_| on_source_event(ev))
                            .is_err()
                        {
                            break;
                        }
                    }
                });
            Some(w)
        }
        Err(_) => None,
    };
    if engine.is_none() {
        ui.set_notice(NOTICE_START_FAILED);
    }

    APP.with(|a| {
        *a.borrow_mut() = Some(App {
            ui: weak.clone(),
            engine,
            hotkey,
            _watcher: watcher,
            sources: Vec::new(),
            source_model,
            region_model,
            selected: None,
            content: None,
            regions: Vec::new(),
            cards_visible: false,
            grab_seq: 0,
            grab: None,
            lang,
        });
    });
    refresh_sources();
    with_app(|app, ui| {
        i18n::apply_with_hotkey(ui, app.lang, app.hotkey.as_ref().map(|h| h.label()));
    });

    ui.on_refresh_sources(refresh_sources);
    ui.on_select_source(select_source);
    ui.on_region_drawn(region_drawn);
    ui.on_remove_region(remove_region);
    ui.on_refresh_still(refresh_still);
    ui.on_show_cards(show_cards);
    ui.on_hide_cards(hide_cards);
    ui.on_click_through_changed(click_through_changed);
    ui.on_lang_changed(|i| {
        with_app(|app, ui| {
            app.lang = Lang::from_index(i);
            i18n::apply_with_hotkey(ui, app.lang, app.hotkey.as_ref().map(|h| h.label()));
        });
    });
    ui.on_theme_changed(|m| {
        with_app(|_, ui| apply_theme(ui, m));
    });
    ui.on_motion_changed(|v| {
        with_app(|_, ui| ui.global::<Theme>().set_reduced_motion(v));
    });
    ui.on_dismiss_notice(|| {
        with_app(|_, ui| ui.set_notice(NOTICE_NONE));
    });

    ui.show()?;
    // Startup timing for the "window visible within 1 s" measurement (no titles, no paths).
    eprintln!(
        "[together] window shown after {} ms",
        t0.elapsed().as_millis()
    );
    let _ = slint::invoke_from_event_loop(move || {
        eprintln!(
            "[together] event loop running after {} ms",
            t0.elapsed().as_millis()
        );
    });
    let r = slint::run_event_loop();
    // Drop order: cards and capture first, then the rest.
    APP.with(|a| a.borrow_mut().take());
    r
}

fn refresh_sources() {
    with_app(|app, ui| {
        app.sources = enumerate();
        let items: Vec<SourceItem> = app
            .sources
            .iter()
            .map(|c| SourceItem {
                kind: kind_index(c.kind),
                process: c.process_name.clone().into(),
                width: c.size.0 as i32,
                height: c.size.1 as i32,
            })
            .collect();
        app.source_model.set_vec(items);
        let idx = app
            .selected
            .and_then(|h| app.sources.iter().position(|c| c.hwnd == h));
        ui.set_selected(idx.map_or(-1, |i| i as i32));
    });
}

fn on_source_event(ev: SourceEvent) {
    if let SourceEvent::Removed(h) = ev {
        with_app(|app, ui| {
            if app.selected == Some(h) {
                window_gone(app, ui);
            }
        });
    }
    refresh_sources();
}

/// The picked window is gone: hide cards and forget the source.
fn window_gone(app: &mut App, ui: &MainWindow) {
    stop_cards(app, ui);
    cancel_grab(app, ui);
    app.selected = None;
    app.content = None;
    clear_regions(app, ui);
    ui.set_selected(-1);
    ui.set_source_ready(false);
    ui.set_still(Image::default());
    ui.set_still_aspect(0.0);
    ui.set_source_state(UiState::Lost);
    ui.set_notice(NOTICE_WINDOW_GONE);
}

fn clear_regions(app: &mut App, _ui: &MainWindow) {
    app.regions.clear();
    app.region_model.set_vec(Vec::new());
}

/// Drops a grab that is no longer wanted (its session ends at once) and ignores its result.
fn cancel_grab(app: &mut App, ui: &MainWindow) {
    if let Some(g) = app.grab.take() {
        g.cancel();
    }
    app.grab_seq += 1;
    ui.set_grabbing(false);
}

fn stop_cards(app: &mut App, ui: &MainWindow) {
    // A refresh that reads the running session dies with it.
    if app.cards_visible {
        cancel_grab(app, ui);
    }
    if let Some(e) = app.engine.as_mut() {
        e.stop_cards();
    }
    app.cards_visible = false;
    ui.set_cards_visible(false);
    ui.set_source_state(UiState::None);
}

fn select_source(i: i32) {
    with_app(|app, ui| {
        let Some(c) = usize::try_from(i).ok().and_then(|i| app.sources.get(i)) else {
            return;
        };
        let hwnd = c.hwnd;
        stop_cards(app, ui);
        app.selected = Some(hwnd);
        app.content = None;
        clear_regions(app, ui);
        ui.set_selected(i);
        ui.set_still(Image::default());
        ui.set_still_aspect(0.0);
        ui.set_source_ready(false);
        start_grab(app, ui, hwnd);
    });
}

fn refresh_still() {
    with_app(|app, ui| {
        let Some(hwnd) = app.selected else {
            ui.set_notice(NOTICE_NEED_SOURCE);
            return;
        };
        start_grab(app, ui, hwnd);
    });
}

fn start_grab(app: &mut App, ui: &MainWindow, hwnd: isize) {
    cancel_grab(app, ui);
    let Some(engine) = app.engine.as_ref() else {
        ui.set_notice(NOTICE_START_FAILED);
        return;
    };
    app.grab_seq += 1;
    let seq = app.grab_seq;
    let weak = app.ui.clone();
    let done = move |r: Result<Still, EngineError>| {
        let r = r.map_err(|e| e.notice_code());
        let _ = weak.upgrade_in_event_loop(move |_| on_still(seq, r));
    };
    // With cards visible a session already runs on this window: read it, never start a second.
    let handle = if app.cards_visible {
        engine.spawn_active_still(done)
    } else {
        spawn_still(&engine.gpu(), hwnd, done)
    };
    match handle {
        Some(h) => {
            app.grab = Some(h);
            ui.set_grabbing(true);
            ui.set_notice(NOTICE_NONE);
        }
        None => ui.set_notice(NOTICE_START_FAILED),
    }
}

fn on_still(seq: u64, r: Result<Still, i32>) {
    with_app(|app, ui| {
        if seq != app.grab_seq {
            return; // a newer grab or a source change superseded this one
        }
        app.grab = None;
        ui.set_grabbing(false);
        apply_still(app, ui, r);
    });
}

fn apply_still(app: &mut App, ui: &MainWindow, r: Result<Still, i32>) {
    match r {
        Ok(s) => {
            app.content = Some(s.content);
            ui.set_still_aspect(s.aspect());
            ui.set_still(Image::from_rgba8(s.pixels));
            ui.set_source_ready(true);
            ui.set_notice(NOTICE_NONE);
        }
        Err(code) => {
            ui.set_source_ready(false);
            ui.set_notice(code);
            if code == NOTICE_WINDOW_GONE {
                window_gone(app, ui);
            }
        }
    }
}

fn region_drawn(x0: f32, y0: f32, x1: f32, y1: f32) {
    with_app(|app, ui| {
        let Some(content) = app.content else { return };
        // Too small or too many: ignored silently, the mouse gesture simply adds nothing.
        let Ok(r) = region_from_drag(x0, y0, x1, y1, content) else {
            return;
        };
        if try_add(&mut app.regions, r).is_err() {
            return;
        }
        sync_regions(app);
        if app.cards_visible {
            // Only the new card is added; running cards keep their place and size.
            let spec = card_specs(app, ui, content, app.regions.len() - 1..);
            let ok = match (app.engine.as_mut(), spec.first()) {
                (Some(e), Some(s)) => e.add_card(s),
                _ => Err(EngineError::NoSession),
            };
            if let Err(e) = ok {
                app.regions.pop();
                sync_regions(app);
                ui.set_notice(e.notice_code());
            }
        }
    });
}

/// Specs (initial size and a free position) for the regions in `range`.
fn card_specs(
    app: &App,
    ui: &MainWindow,
    content: ContentSize,
    range: std::ops::RangeFrom<usize>,
) -> Vec<CardSpec> {
    let regions = &app.regions[range];
    let sizes: Vec<(u32, u32)> = regions
        .iter()
        .map(|r| {
            let px = region_pixels(*r, content)
                .map_or((regions::MIN_REGION_PX, regions::MIN_REGION_PX), |p| {
                    (p.width, p.height)
                });
            regions::initial_card_size(px)
        })
        .collect();
    let (work, main) = work_area_and_main(ui);
    let occupied: Vec<Rect> = app.engine.as_ref().map_or_else(Vec::new, |e| {
        e.card_bounds()
            .into_iter()
            .flatten()
            .map(|b| Rect {
                left: b.x,
                top: b.y,
                right: b.x + b.width as i32,
                bottom: b.y + b.height as i32,
            })
            .collect()
    });
    let pos = place_cards(work, main, &occupied, &sizes);
    regions
        .iter()
        .zip(sizes.iter().zip(pos))
        .map(|(r, (s, p))| CardSpec {
            position: p,
            size: *s,
            region: *r,
        })
        .collect()
}

fn remove_region(i: i32) {
    with_app(|app, ui| {
        let Ok(i) = usize::try_from(i) else { return };
        if i >= app.regions.len() {
            return;
        }
        app.regions.remove(i);
        sync_regions(app);
        if app.cards_visible {
            if app.regions.is_empty() {
                stop_cards(app, ui);
            } else if let Some(e) = app.engine.as_mut() {
                e.remove_card(i); // the other cards keep their place and size
            }
        }
    });
}

fn sync_regions(app: &App) {
    app.region_model.set_vec(
        app.regions
            .iter()
            .map(|r| RegionItem {
                x: r.x,
                y: r.y,
                w: r.w,
                h: r.h,
            })
            .collect::<Vec<_>>(),
    );
}

fn show_cards() {
    with_app(show_cards_inner);
}

fn show_cards_inner(app: &mut App, ui: &MainWindow) {
    let Some(hwnd) = app.selected else {
        ui.set_notice(NOTICE_NEED_SOURCE);
        return;
    };
    // A snapshot grab owns the only session on this window: wait for it, never start a second.
    if ui.get_grabbing() {
        return;
    }
    if app.regions.is_empty() {
        ui.set_notice(NOTICE_NEED_REGION);
        return;
    }
    if app.engine.is_none() {
        ui.set_notice(NOTICE_START_FAILED);
        return;
    }
    let Some(content) = app.content else {
        ui.set_notice(NOTICE_GRAB_FAILED); // no snapshot yet and none in progress
        return;
    };
    let specs = card_specs(app, ui, content, 0..);
    let Some(engine) = app.engine.as_mut() else {
        return;
    };
    match engine.start_cards(hwnd, &specs) {
        Ok(()) => {
            app.cards_visible = true;
            ui.set_cards_visible(true);
            ui.set_source_state(UiState::Live);
            ui.set_notice(NOTICE_NONE);
        }
        Err(e) => {
            let code = e.notice_code();
            app.cards_visible = false;
            ui.set_cards_visible(false);
            if matches!(e, EngineError::WindowGone) {
                window_gone(app, ui);
            } else {
                ui.set_notice(if code == 0 {
                    NOTICE_OVERLAY_FAILED
                } else {
                    code
                });
            }
        }
    }
}

fn hide_cards() {
    with_app(stop_cards);
}

fn on_engine_event(gen: u64, ev: EngineEvent) {
    with_app(|app, ui| {
        let current = app.engine.as_ref().and_then(|e| e.session_id());
        if !app.cards_visible || current != Some(gen) {
            return; // late event of a session that was stopped or replaced
        }
        match ev {
            EngineEvent::State(SourceState::Live) => {
                ui.set_source_state(UiState::Live);
                if ui.get_notice() == NOTICE_MINIMIZED {
                    ui.set_notice(NOTICE_NONE);
                }
            }
            EngineEvent::State(SourceState::Paused) => {
                ui.set_source_state(UiState::Paused);
                ui.set_notice(NOTICE_MINIMIZED);
            }
            EngineEvent::State(SourceState::Lost) => window_gone(app, ui),
            EngineEvent::ContentSize(_) => {} // regions are normalized: nothing to do
        }
    });
}

fn click_through_changed(on: bool) {
    with_app(|app, ui| {
        if !on {
            if let Some(e) = app.engine.as_mut() {
                let _ = e.set_click_through(false);
            }
            return;
        }
        // Never enable click-through without a working exit.
        if app.hotkey.is_none() {
            ui.set_click_through(false);
            ui.set_notice(NOTICE_HOTKEY_FAILED);
            return;
        }
        let ok = app
            .engine
            .as_mut()
            .is_some_and(|e| e.set_click_through(true).is_ok());
        if !ok {
            ui.set_click_through(false);
            ui.set_notice(NOTICE_OVERLAY_FAILED);
        }
    });
}

/// The exit hotkey fired: bring the UI and the engine flag in line with the cards.
fn on_click_through_released() {
    with_app(|app, ui| {
        if let Some(e) = app.engine.as_mut() {
            let _ = e.set_click_through(false);
        }
        ui.set_click_through(false);
    });
}
