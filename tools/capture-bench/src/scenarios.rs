//! The off-screen scenarios. Every window (source, occluder, cards) is created outside the
//! virtual desktop and nothing is ever activated, minimized or moved unless this tool made it.

use crate::metrics::{GpuProbe, ProcSampler};
use crate::offscreen::{fully_offscreen, offscreen_x, virtual_screen, window_rect, KillJob};
use crate::pattern::{decode_card, region_a, region_b, STRIP_A, STRIP_B};
use crate::rig::{fmt_series, live_ok, CardSpec, Res, Rig, Source};
use std::sync::Arc;
use std::time::{Duration, Instant};
use together_capture::{CaptureEvent, GpuDevice};
use together_core::{Border, RegionRect, Shape, SourceState};
use together_overlay::{CardConfig, FpsCap, OverlayHost};
use windows::Win32::Foundation::{HWND, LPARAM, POINT, RECT, WPARAM};
use windows::Win32::UI::WindowsAndMessaging::*;

struct Report {
    failed: usize,
    unverified: Vec<String>,
}

impl Report {
    fn check(&mut self, name: &str, ok: bool, detail: impl AsRef<str>) {
        if !ok {
            self.failed += 1;
        }
        println!(
            "{} {name}: {}",
            if ok { "PASS" } else { "FAIL" },
            detail.as_ref()
        );
    }

    fn info(&self, name: &str, detail: impl AsRef<str>) {
        println!("INFO {name}: {}", detail.as_ref());
    }

    fn unverified(&mut self, what: &str) {
        println!("UNVERIFIED {what}");
        self.unverified.push(what.to_string());
    }
}

/// The region math of the S-01 spike (`effective`, policy scale): pixel regions scaled by
/// current / base, where base = `GraphicsCaptureItem.Size` at session creation.
pub fn legacy_effective(
    r: (i32, i32, i32, i32),
    base: (i32, i32),
    cur: (i32, i32),
) -> (i32, i32, i32, i32) {
    let (bw, bh, cw, ch) = (base.0.max(1), base.1.max(1), cur.0, cur.1);
    let mut e = (r.0 * cw / bw, r.1 * ch / bh, r.2 * cw / bw, r.3 * ch / bh);
    e.0 = e.0.clamp(0, cw - 1);
    e.1 = e.1.clamp(0, ch - 1);
    e.2 = e.2.clamp(1, cw - e.0);
    e.3 = e.3.clamp(1, ch - e.1);
    e
}

fn hit(hwnd: HWND, x: i32, y: i32) -> isize {
    let lp = ((y as u16 as isize) << 16) | (x as u16 as isize);
    // SAFETY: WM_NCHITTEST carries no pointers; the window belongs to this process.
    unsafe { SendMessageW(hwnd, WM_NCHITTEST, Some(WPARAM(0)), Some(LPARAM(lp))) }.0
}

fn ex_style(hwnd: HWND) -> u32 {
    // SAFETY: plain query.
    unsafe { GetWindowLongW(hwnd, GWL_EXSTYLE) as u32 }
}

fn handle_count() -> u32 {
    use windows::Win32::System::Threading::{GetCurrentProcess, GetProcessHandleCount};
    let mut n = 0u32;
    // SAFETY: pseudo handle of the current process and a valid out pointer.
    unsafe {
        let _ = GetProcessHandleCount(GetCurrentProcess(), &mut n);
    }
    n
}

fn rect_str(r: &RECT) -> String {
    format!("({},{},{},{})", r.left, r.top, r.right, r.bottom)
}

/// Runs everything; returns the number of failed checks.
pub fn run(metrics_secs: u64, probe_only: bool) -> Res<usize> {
    let mut rep = Report {
        failed: 0,
        unverified: Vec::new(),
    };
    let vs = virtual_screen();
    println!(
        "ENV virtual_screen={}x{} at ({},{}) monitors={} system_dpi={} offscreen_x={}",
        vs.right - vs.left,
        vs.bottom - vs.top,
        vs.left,
        vs.top,
        // SAFETY: no preconditions for either call.
        unsafe { GetSystemMetrics(SM_CMONITORS) },
        unsafe { windows::Win32::UI::HiDpi::GetDpiForSystem() },
        offscreen_x()
    );
    let fg = crate::fgwatch::FgWatch::start();
    let job = KillJob::new()?;
    let ox = offscreen_x();
    let (sw, sh) = (640, 400);

    let gpu = Arc::new(GpuDevice::new()?);
    let host = OverlayHost::new(gpu.device().clone())?;

    // ---- E0: WGC delivers frames for an off-screen own window ------------------------------------
    let src = Source::spawn(&job, ox, 100, sw, sh, None)?;
    rep.check(
        "E0 source off-screen",
        fully_offscreen(&src.rect()),
        format!("rect={}", rect_str(&src.rect())),
    );
    if !fully_offscreen(&src.rect()) {
        return Err("source is not off-screen, stopping".into());
    }
    let (mut rig, slot) = Rig::start(&gpu, &host, &src)?;
    let t0 = Instant::now();
    while rig.session.frames_arrived() < 10 && t0.elapsed() < Duration::from_secs(3) {
        std::thread::sleep(Duration::from_millis(10));
    }
    let arrived = rig.session.frames_arrived();
    rep.check(
        "E0 WGC delivers a continuous stream (>= 10 frames) for an off-screen window",
        arrived >= 10,
        format!(
            "frames_arrived={arrived} time_to_10_frames={:?} content={:?}",
            t0.elapsed(),
            rig.session.content_size()
        ),
    );
    if arrived < 10 {
        println!(
            "STOP: no frames for an off-screen window; GUI tests halted (needs a user time slot)"
        );
        return Ok(rep.failed);
    }
    // Does the source itself draw? Read DWM's own surface of the window (independent of WGC).
    for k in 0..4 {
        std::thread::sleep(Duration::from_millis(250));
        let img = crate::rig::print_window(src.hwnd, sw as u32, sh as u32);
        let pw = img.as_ref().and_then(|img| {
            decode_card(
                img,
                RegionRect::FULL,
                together_core::ContentSize::new(sw as u32, sh as u32),
                STRIP_A,
            )
        });
        let px = img
            .as_ref()
            .map(|i| (i.pixel(5, 5), i.pixel(100, 5), i.pixel(60, 70)));
        rep.info(
            &format!("E0 PrintWindow decode #{k}"),
            format!(
                "counter={pw:?} px={px:?} wgc_frames_arrived={}",
                rig.session.frames_arrived()
            ),
        );
    }
    let b = rig.session.border_outcome();
    rep.info(
        "border",
        format!(
            "access_status={:?} set_ok={} is_border_required={:?} error={:?} (API results only; border visibility not verified)",
            b.access_status, b.set_ok, b.is_border_required, b.error
        ),
    );
    rep.info(
        "initial_item_size",
        format!(
            "{:?} (source visible at start)",
            rig.session.initial_item_size()
        ),
    );

    // cards (off-screen, right of the source)
    let cx = ox + 900;
    let white = Border {
        width: 3.0,
        rgba: [255, 255, 255, 255],
    };
    let orange = Border {
        width: 3.0,
        rgba: [255, 140, 0, 255],
    };
    rig.add_card(
        &host,
        &slot,
        CardSpec {
            pos: (cx, 100),
            size: (384, 100),
            region: region_a(),
            strip: STRIP_A,
            shape: Shape::Rounded { radius: 16.0 },
            border: white,
        },
    )?;
    rig.add_card(
        &host,
        &slot,
        CardSpec {
            pos: (cx, 300),
            size: (350, 100),
            region: region_b(),
            strip: STRIP_B,
            shape: Shape::Oval,
            border: orange,
        },
    )?;
    for (i, c) in rig.cards.iter().enumerate() {
        let r = window_rect(c.handle.hwnd());
        rep.check(
            &format!("card {i} off-screen"),
            fully_offscreen(&r),
            format!("rect={}", rect_str(&r)),
        );
        if !fully_offscreen(&r) {
            return Err("card is not off-screen, stopping".into());
        }
    }
    std::thread::sleep(Duration::from_millis(300));

    // ---- E1: DComp readback works off-screen; two cards from one source --------------------------
    let ser = rig.series(10, Duration::from_millis(200));
    for (i, s) in ser.iter().enumerate() {
        let (dec, adv) = crate::rig::progress(s);
        rep.check(
            &format!("E1 card {i} counter decodes and increases"),
            live_ok(s),
            format!(
                "decoded {dec}/{} advanced {adv}; series={}",
                s.len(),
                fmt_series(s)
            ),
        );
    }
    rep.info(
        "E1 capture frames_arrived",
        format!(
            "{} (generation of latest snapshot {:?})",
            rig.session.frames_arrived(),
            rig.session.latest().map(|f| f.generation)
        ),
    );
    if let Some(img) = rig.readback(0) {
        rep.info(
            "E1 card0 sample pixels bgra",
            format!(
                "{:?} {:?} {:?} {:?}",
                img.pixel(40, 50),
                img.pixel(100, 50),
                img.pixel(200, 50),
                img.pixel(300, 50)
            ),
        );
    }
    rep.info(
        "E1 presented so far",
        format!(
            "{:?}",
            rig.cards
                .iter()
                .map(|c| c.handle.presented())
                .collect::<Vec<_>>()
        ),
    );
    if probe_only {
        println!("SUMMARY (probe only) failed={}", rep.failed);
        return Ok(rep.failed);
    }

    // ---- E2: shapes (alpha mask + visible content, including the heart) ---------------------------
    let region_c = RegionRect {
        x: 0.0,
        y: 0.75,
        w: 0.45,
        h: 0.23,
    }; // colour bars only
    let tmp = host.create_card(CardConfig {
        position: (cx, 500),
        size: (200, 200),
        region: region_c,
        shape: Shape::Rect,
        border: Border::NONE,
        fps: FpsCap::F30,
        aspect_lock: false,
        click_through: false,
        visible: true,
        frames: slot.clone(),
    })?;
    let shapes = [
        ("rect", Shape::Rect),
        ("rounded", Shape::Rounded { radius: 20.0 }),
        ("circle", Shape::Circle),
        ("oval", Shape::Oval),
        ("heart", Shape::Heart),
    ];
    for (name, shape) in shapes {
        tmp.set_shape(shape)?;
        let img = tmp.readback()?;
        let (w, h) = (img.width, img.height);
        let corner = img.pixel(1, 1);
        let center = img.pixel(w / 2, h / 2);
        let n = (0..h)
            .step_by(2)
            .flat_map(|y| (0..w).step_by(2).map(move |x| (x, y)))
            .filter(|&(x, y)| img.pixel(x, y)[3] > 127)
            .count();
        let area = n as f32 / ((w / 2) * (h / 2)) as f32;
        let corner_ok = if matches!(shape, Shape::Rect) {
            corner[3] == 255
        } else {
            corner[3] == 0
        };
        // The centre must match one of the source's colour bars (BGRA order here), which the
        // "no frame yet" placeholder (dark grey-blue) never does.
        let near = |a: u8, b: u32| (i32::from(a) - b as i32).abs() <= 12;
        let content_ok = center[3] == 255
            && crate::pattern::BARS.iter().any(|&c| {
                near(center[2], (c >> 16) & 255)
                    && near(center[1], (c >> 8) & 255)
                    && near(center[0], c & 255)
            });
        rep.check(
            &format!("E2 shape {name}"),
            corner_ok && content_ok,
            format!(
                "corner_alpha={} center_bgra={center:?} area_fraction={area:.2}",
                corner[3]
            ),
        );
    }
    drop(tmp);

    // Heart is the shape that rendered black in S-01: a heart card must show a live, advancing
    // counter (square card; the strip row is where the heart is widest).
    rig.add_card(
        &host,
        &slot,
        CardSpec {
            pos: (cx, 800),
            size: (300, 300),
            region: region_b(),
            strip: STRIP_B,
            shape: Shape::Heart,
            border: Border::NONE,
        },
    )?;
    std::thread::sleep(Duration::from_millis(200));
    let hi = rig.cards.len() - 1;
    let mut hs = Vec::new();
    for _ in 0..8 {
        hs.push(rig.decode(hi));
        std::thread::sleep(Duration::from_millis(200));
    }
    rep.check(
        "E2 heart card decodes an advancing counter",
        live_ok(&hs),
        format!("series={}", fmt_series(&hs)),
    );
    rig.cards.pop();

    // A degenerate region must be rejected, not silently replaced by the full window.
    let bad = host.create_card(CardConfig {
        position: (cx, 1200),
        size: (200, 200),
        region: RegionRect {
            x: 0.1,
            y: 0.1,
            w: 0.0,
            h: 0.5,
        },
        shape: Shape::Rect,
        border: Border::NONE,
        fps: FpsCap::F30,
        aspect_lock: false,
        click_through: false,
        visible: true,
        frames: slot.clone(),
    });
    rep.check(
        "E2 degenerate region is rejected",
        matches!(bad, Err(together_overlay::OverlayError::InvalidRegion(_))),
        "create_card with a zero-width region",
    );

    // ---- E3: occluded by an own window --------------------------------------------------------------
    let occ = Source::spawn(&job, ox - 40, 80, sw + 80, sh + 40, Some(0x00FF_0000))?;
    rep.check(
        "E3 occluder off-screen",
        fully_offscreen(&occ.rect()),
        "own topmost solid window covering the source rect",
    );
    std::thread::sleep(Duration::from_millis(300));
    let ser = rig.series(8, Duration::from_millis(200));
    for (i, s) in ser.iter().enumerate() {
        rep.check(
            &format!("E3 occluded: card {i} still live"),
            live_ok(s),
            format!("series={}", fmt_series(s)),
        );
    }
    drop(occ);

    // ---- E4: source resize -> normalized regions follow ------------------------------------------------
    for (w, h) in [(800, 500), (320, 200), (640, 400)] {
        src.resize(w, h);
        let lat = rig.wait_event(Duration::from_secs(2), |e| matches!(e, CaptureEvent::ContentSizeChanged(c) if (c.width, c.height) == (w as u32, h as u32)));
        std::thread::sleep(Duration::from_millis(400));
        let ser = rig.series(5, Duration::from_millis(150));
        let ok = ser.iter().all(|s| live_ok(s));
        rep.check(
            &format!("E4 resize to {w}x{h}"),
            lat.is_some() && ok && fully_offscreen(&src.rect()),
            format!(
                "ContentSizeChanged after {lat:?}; content={:?}; A={} B={}",
                rig.session.content_size(),
                fmt_series(&ser[0]),
                fmt_series(&ser[1])
            ),
        );
    }

    // ---- E5: card resize / aspect lock / hit-testing / click-through ---------------------------------------
    let c0 = rig.cards[0].handle.hwnd();
    rig.cards[0].handle.resize(480, 125)?;
    std::thread::sleep(Duration::from_millis(300));
    let img = rig.readback(0).ok_or("readback failed")?;
    rep.check(
        "E5 card resize reallocates the swap chain",
        (img.width, img.height) == (480, 125),
        format!("backbuffer={}x{}", img.width, img.height),
    );
    let r = window_rect(c0);
    let (w, h) = (r.right - r.left, r.bottom - r.top);
    let codes = [
        // The card is a rounded rect (radius 16): probe inside the mask, 7 px from the corner.
        hit(c0, r.left + 7, r.top + 7),
        hit(c0, r.right - 7, r.top + 7),
        hit(c0, r.left + 7, r.bottom - 7),
        hit(c0, r.right - 7, r.bottom - 7),
        hit(c0, r.left + w / 2, r.top + h / 2),
    ];
    let expect = [
        HTTOPLEFT as isize,
        HTTOPRIGHT as isize,
        HTBOTTOMLEFT as isize,
        HTBOTTOMRIGHT as isize,
        HTCAPTION as isize,
    ];
    rep.check(
        "E5 WM_NCHITTEST: corners resize, body drags",
        codes == expect,
        format!("codes={codes:?}"),
    );
    rig.cards[0].handle.set_aspect_lock(true)?;
    std::thread::sleep(Duration::from_millis(100));
    let mut sizing = RECT {
        left: 0,
        top: 0,
        right: 600,
        bottom: 300,
    };
    // SAFETY: WM_SIZING lParam is a pointer to a RECT valid for this synchronous same-process call.
    unsafe {
        SendMessageW(
            c0,
            WM_SIZING,
            Some(WPARAM(WMSZ_BOTTOMRIGHT as usize)),
            Some(LPARAM(&mut sizing as *mut RECT as isize)),
        );
    }
    let ratio = (sizing.right - sizing.left) as f32 / (sizing.bottom - sizing.top) as f32;
    rep.check(
        "E5 aspect lock keeps the ratio on WM_SIZING",
        (ratio - 480.0 / 125.0).abs() < 0.05,
        format!(
            "adjusted={}x{} ratio={ratio:.3} expected={:.3}",
            sizing.right - sizing.left,
            sizing.bottom - sizing.top,
            480.0 / 125.0
        ),
    );
    rig.cards[0].handle.set_aspect_lock(false)?;

    let probe_pt = POINT {
        x: r.left + w / 2,
        y: r.top + h / 2,
    };
    // SAFETY: WindowFromPoint has no preconditions.
    let wfp = |p: POINT| unsafe { WindowFromPoint(p) };
    let before = wfp(probe_pt);
    rig.cards[0].handle.set_click_through(true)?;
    std::thread::sleep(Duration::from_millis(200));
    let ex_on = ex_style(c0);
    let after = wfp(probe_pt);
    let flags_ok = ex_on & WS_EX_TRANSPARENT.0 != 0 && ex_on & WS_EX_LAYERED.0 != 0;
    let rendering = rig.decode(0).is_some();
    rep.check(
        "E5 click-through ON sets LAYERED|TRANSPARENT and keeps rendering",
        flags_ok && rendering,
        format!("ex_style_has_transparent_and_layered={flags_ok} still_decodes={rendering}"),
    );
    rep.info(
        "E5 WindowFromPoint at an off-screen point",
        format!(
            "card hit before={} after click-through ON={}",
            before == c0,
            after == c0
        ),
    );
    // S-01 finding: WS_EX_TRANSPARENT alone does not make a DComp window click-through. Same probe, no LAYERED.
    // SAFETY: style change of our own card window (same process).
    unsafe {
        SetWindowLongW(
            c0,
            GWL_EXSTYLE,
            ((ex_on & !WS_EX_LAYERED.0) | WS_EX_TRANSPARENT.0) as i32,
        );
        let _ = SetWindowPos(
            c0,
            None,
            0,
            0,
            0,
            0,
            SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE | SWP_FRAMECHANGED,
        );
    }
    rep.info(
        "E5 transparent-only mode (no LAYERED)",
        format!("card still hit by WindowFromPoint={}", wfp(probe_pt) == c0),
    );
    rig.cards[0].handle.set_click_through(false)?;
    std::thread::sleep(Duration::from_millis(200));
    let clean = ex_style(c0) & (WS_EX_TRANSPARENT.0 | WS_EX_LAYERED.0) == 0;
    rep.check(
        "E5 click-through OFF clears the styles",
        clean,
        format!(
            "ex_style_clean={clean} card hit again={}",
            wfp(probe_pt) == c0
        ),
    );
    rep.unverified("real mouse clicks passing through a card (needs on-screen input; only style flags and WindowFromPoint probes are checked off-screen)");
    rep.unverified("dragging with the mouse (modal move loop needs real input); only the WM_NCHITTEST codes are checked");

    // ---- E5b (T-15): shape hit-testing, Square, hotkey exit, bounds, topmost, no activation -------------------
    {
        let mk = |shape: Shape, y: i32, ct: bool| {
            host.create_card(CardConfig {
                position: (cx, y),
                size: (200, 200),
                region: region_c,
                shape,
                border: Border {
                    width: 3.0,
                    rgba: [255, 255, 255, 255],
                },
                fps: FpsCap::F30,
                aspect_lock: false,
                click_through: ct,
                visible: true,
                frames: slot.clone(),
            })
        };
        let circle = mk(Shape::Circle, 1500, false)?;
        let heart = mk(Shape::Heart, 1750, false)?;
        std::thread::sleep(Duration::from_millis(300));
        let (hc, hh) = (circle.hwnd(), heart.hwnd());
        let (rc, rh) = (window_rect(hc), window_rect(hh));
        let corner = hit(hc, rc.left + 3, rc.top + 3);
        let centre = hit(hc, rc.left + 100, rc.top + 100);
        let rim = hit(hc, rc.left + 170, rc.top + 170);
        let notch = hit(hh, rh.left + 100, rh.top);
        let hcentre = hit(hh, rh.left + 100, rh.top + 100);
        rep.check(
            "E5b circle/heart: outside the mask passes through, inside drags, rim resizes",
            corner == HTTRANSPARENT as isize
                && centre == HTCAPTION as isize
                && rim == HTBOTTOMRIGHT as isize
                && notch == HTTRANSPARENT as isize
                && hcentre == HTCAPTION as isize,
            format!("circle corner={corner} centre={centre} rim={rim}; heart notch={notch} centre={hcentre}"),
        );
        // SAFETY: WindowFromPoint has no preconditions.
        let wfp_corner = unsafe {
            WindowFromPoint(POINT {
                x: rc.left + 3,
                y: rc.top + 3,
            })
        };
        let wfp_centre = unsafe {
            WindowFromPoint(POINT {
                x: rc.left + 100,
                y: rc.top + 100,
            })
        };
        rep.check(
            "E5b WindowFromPoint finds the card inside the circle",
            wfp_centre == hc,
            format!("centre_is_card={}", wfp_centre == hc),
        );
        rep.info(
            "E5b WindowFromPoint outside the circle",
            format!(
                "returns the card={} (measured: from another thread WindowFromPoint does not consult HTTRANSPARENT; the WM_NCHITTEST code above is what is verified)",
                wfp_corner == hc
            ),
        );
        rep.unverified("clicks outside a circle/heart reaching the window beneath (HTTRANSPARENT is returned by WM_NCHITTEST, but delivery needs real mouse input, which the bench never injects)");
        // Square: 1:1 lock regardless of the user's lock; snaps a non-square window.
        circle.set_shape(Shape::Square)?;
        std::thread::sleep(Duration::from_millis(200));
        circle.resize(300, 150)?;
        std::thread::sleep(Duration::from_millis(200));
        let mut sq = RECT {
            left: 0,
            top: 0,
            right: 500,
            bottom: 300,
        };
        // SAFETY: WM_SIZING lParam points to a RECT valid for this synchronous same-process call.
        unsafe {
            SendMessageW(
                hc,
                WM_SIZING,
                Some(WPARAM(WMSZ_BOTTOMRIGHT as usize)),
                Some(LPARAM(&mut sq as *mut RECT as isize)),
            );
        }
        rep.check(
            "E5b Square keeps 1:1 on WM_SIZING and corners hit-test as a rectangle",
            sq.right - sq.left == sq.bottom - sq.top
                && hit(hc, window_rect(hc).left + 2, window_rect(hc).top + 2) == HTTOPLEFT as isize,
            format!(
                "sizing 500x300 -> {}x{}",
                sq.right - sq.left,
                sq.bottom - sq.top
            ),
        );
        // Placement getters.
        circle.move_to(cx + 20, 1500)?;
        circle.resize(240, 240)?;
        std::thread::sleep(Duration::from_millis(250));
        let b = circle.bounds();
        rep.check(
            "E5b bounds() reports position and size for persistence",
            b.is_some_and(|b| (b.x, b.y, b.width, b.height) == (cx + 20, 1500, 240, 240)),
            format!("{b:?}"),
        );
        // No activation: WM_MOUSEACTIVATE refuses, topmost kept, foreground unchanged.
        // SAFETY: plain queries and a pointer-free message to our own window.
        let fg0 = unsafe { GetForegroundWindow() };
        let ma = unsafe { SendMessageW(hc, WM_MOUSEACTIVATE, Some(WPARAM(0)), Some(LPARAM(0))) }.0;
        circle.reassert_topmost()?;
        std::thread::sleep(Duration::from_millis(150));
        let fg1 = unsafe { GetForegroundWindow() };
        let ex = ex_style(hc);
        rep.check(
            "E5b WM_MOUSEACTIVATE=MA_NOACTIVATE, TOPMOST|NOACTIVATE kept, foreground not taken",
            ma == MA_NOACTIVATE as isize
                && ex & WS_EX_TOPMOST.0 != 0
                && ex & WS_EX_NOACTIVATE.0 != 0
                && fg1 != hc
                && fg1 == fg0,
            format!(
                "ma={ma} topmost={} noactivate={} fg_is_card={} fg_changed={}",
                ex & WS_EX_TOPMOST.0 != 0,
                ex & WS_EX_NOACTIVATE.0 != 0,
                fg1 == hc,
                fg1 != fg0
            ),
        );
        // Hotkey exit: click-through ON for both cards, then the single host call turns it off.
        let n_on = host.set_click_through_all(true)?;
        let ex_on = (ex_style(hc), ex_style(hh));
        let on_ok = [ex_on.0, ex_on.1]
            .iter()
            .all(|e| e & WS_EX_TRANSPARENT.0 != 0 && e & WS_EX_LAYERED.0 != 0)
            && circle.is_click_through()
            && heart.is_click_through();
        let pt = POINT {
            x: rh.left + 100,
            y: rh.top + 100,
        };
        // SAFETY: no preconditions.
        let through = unsafe { WindowFromPoint(pt) } != hh;
        let n_off = host.exit_click_through()?;
        let ex_off = (ex_style(hc), ex_style(hh));
        let off_ok = [ex_off.0, ex_off.1]
            .iter()
            .all(|e| e & (WS_EX_TRANSPARENT.0 | WS_EX_LAYERED.0) == 0)
            && !circle.is_click_through()
            && !heart.is_click_through();
        let back = unsafe { WindowFromPoint(pt) } == hh;
        let code = hit(hh, pt.x, pt.y);
        rep.check(
            "E5b host.exit_click_through() restores styles and hit-testing",
            n_on >= 2 && n_off >= 2 && on_ok && through && off_ok && back && code == HTCAPTION as isize,
            format!("cards_on={n_on} on_styles_ok={on_ok} point_passes_through={through} cards_off={n_off} off_styles_ok={off_ok} card_hit_again={back} nchittest={code}"),
        );
        let rendering = {
            std::thread::sleep(Duration::from_millis(200));
            heart.readback().is_ok()
        };
        rep.check(
            "E5b cards still render after the exit",
            rendering,
            "readback ok",
        );
        drop(circle);
        drop(heart);
    }

    // ---- E6: resource metrics (source live, 2 cards, 30 fps) --------------------------------------------------
    metrics_phase(&mut rep, &mut rig, &src, metrics_secs)?;

    // ---- E7: minimize -> Paused (<= 1 s) -> restore -> Live -----------------------------------------------------
    rig.pump();
    let t_min = Instant::now();
    src.minimize((ox + 3000, 3000));
    let (iconic, r) = (src.is_iconic(), src.rect());
    let parked = fully_offscreen(&r);
    rep.check(
        "E7 minimized window is parked off-screen",
        iconic && parked,
        format!("iconic={iconic} rect={}", rect_str(&r)),
    );
    if parked {
        let lat = rig.wait_event(Duration::from_secs(2), |e| {
            matches!(e, CaptureEvent::StateChanged(SourceState::Paused))
        });
        rep.check(
            "E7 Paused within 1 s of minimize",
            lat.is_some_and(|d| d <= Duration::from_secs(1)),
            format!(
                "latency={lat:?} (wait started {:?} after the minimize call)",
                t_min.elapsed() - lat.unwrap_or_default()
            ),
        );
        std::thread::sleep(Duration::from_millis(250));
        let img = rig.readback(0).ok_or("readback")?;
        let dec = decode_card(
            &img,
            rig.cards[0].region,
            rig.session.content_size(),
            STRIP_A,
        );
        let bar = img.pixel(
            img.width / 2 + (0.07 * img.height as f32) as u32,
            img.height / 2,
        );
        let glyph = bar[0] > 200 && bar[1] > 200 && bar[2] > 200;
        let img2 = rig.readback(1).ok_or("readback")?;
        let dec2 = decode_card(
            &img2,
            rig.cards[1].region,
            rig.session.content_size(),
            STRIP_B,
        );
        rep.check(
            "E7 paused card is dimmed with a pause glyph and no stale counter",
            dec.is_none() && dec2.is_none() && glyph,
            format!("decode A={dec:?} B={dec2:?} glyph_px_bgra={bar:?}"),
        );
        let t_res = Instant::now();
        src.restore();
        let lat = rig.wait_event(Duration::from_secs(2), |e| {
            matches!(e, CaptureEvent::StateChanged(SourceState::Live))
        });
        rep.check(
            "E7 auto-resume to Live",
            lat.is_some() && !src.is_iconic(),
            format!("latency={lat:?} elapsed={:?}", t_res.elapsed()),
        );
        std::thread::sleep(Duration::from_millis(400));
        let ser = rig.series(6, Duration::from_millis(200));
        for (i, s) in ser.iter().enumerate() {
            rep.check(
                &format!("E7 card {i} live again after restore"),
                live_ok(s),
                format!("series={}", fmt_series(s)),
            );
        }
        rep.check(
            "E7 restored window is still off-screen",
            fully_offscreen(&src.rect()),
            rect_str(&src.rect()),
        );
    } else {
        src.restore();
        rep.unverified("E7 minimize scenario aborted: the minimized window was not off-screen");
    }

    // ---- E8: session started while the source is minimized (the S-01 black-card trigger) -------------------------
    {
        let src2 = Source::spawn(&job, ox, 600, sw, sh, None)?;
        std::thread::sleep(Duration::from_millis(300));
        src2.minimize((ox + 3200, 3200));
        std::thread::sleep(Duration::from_millis(300));
        if fully_offscreen(&src2.rect()) && src2.is_iconic() {
            let (mut rig2, slot2) = Rig::start(&gpu, &host, &src2)?;
            let base = rig2.session.initial_item_size();
            rig2.add_card(
                &host,
                &slot2,
                CardSpec {
                    pos: (cx + 600, 100),
                    size: (384, 100),
                    region: region_a(),
                    strip: STRIP_A,
                    shape: Shape::Rounded { radius: 16.0 },
                    border: Border::NONE,
                },
            )?;
            rig2.add_card(
                &host,
                &slot2,
                CardSpec {
                    pos: (cx + 600, 300),
                    size: (350, 100),
                    region: region_b(),
                    strip: STRIP_B,
                    shape: Shape::Oval,
                    border: Border::NONE,
                },
            )?;
            std::thread::sleep(Duration::from_millis(300));
            let state_before = rig2.session.state();
            src2.restore();
            rig2.wait_event(Duration::from_secs(2), |e| {
                matches!(e, CaptureEvent::StateChanged(SourceState::Live))
            });
            std::thread::sleep(Duration::from_millis(500));
            let content = rig2.session.content_size();
            let ser = rig2.series(6, Duration::from_millis(200));
            rep.check(
                "E8 minimized-at-start: normalized regions work on both cards",
                ser.iter().all(|s| live_ok(s)),
                format!("state_before_restore={state_before:?} initial_item_size={base:?} content_after_restore={content:?} A={} B={}", fmt_series(&ser[0]), fmt_series(&ser[1])),
            );
            let (bi, ci) = (
                (base.width as i32, base.height as i32),
                (content.width as i32, content.height as i32),
            );
            rep.info(
                "E8 S-01 pixel-region math with that base",
                format!("region1 (100,100,360,240) -> {:?}; region2 (400,120,300,300) -> {:?} on content {ci:?}", legacy_effective((100, 100, 360, 240), bi, ci), legacy_effective((400, 120, 300, 300), bi, ci)),
            );
            rig2.cards.clear();
        } else {
            rep.unverified(
                "E8 minimized-at-start (could not park the minimized window off-screen)",
            );
        }
    }

    // ---- E9: source closed -> Lost --------------------------------------------------------------------------------
    src.close();
    let lat = rig.wait_event(Duration::from_secs(2), |e| {
        matches!(e, CaptureEvent::StateChanged(SourceState::Lost))
    });
    rep.check(
        "E9 Lost within 1 s of close",
        lat.is_some_and(|d| d <= Duration::from_secs(1)),
        format!("latency={lat:?} state={:?}", rig.session.state()),
    );
    std::thread::sleep(Duration::from_millis(250));
    let img = rig.readback(0).ok_or("readback")?;
    let (w, h) = (img.width, img.height);
    let cross = img.pixel(
        w / 2 + (0.1 * h as f32) as u32,
        h / 2 + (0.1 * h as f32) as u32,
    );
    rep.check(
        "E9 lost card is dark with a red cross",
        cross[2] > cross[1].saturating_add(80),
        format!("cross_px_bgra={cross:?}"),
    );
    println!(
        "EVENTS {:?}",
        rig.log.iter().map(|(_, e)| *e).collect::<Vec<_>>()
    );

    // ---- E10: start/stop cycles must not leak handles or windows ------------------------------------------------
    {
        let src3 = Source::spawn(&job, ox, 1200, sw, sh, None)?;
        let mut counts = Vec::new();
        let mut hwnds = Vec::new();
        for _ in 0..6 {
            let (mut r, sl) = Rig::start(&gpu, &host, &src3)?;
            r.add_card(
                &host,
                &sl,
                CardSpec {
                    pos: (cx + 1400, 100),
                    size: (384, 100),
                    region: region_a(),
                    strip: STRIP_A,
                    shape: Shape::Circle,
                    border: Border::NONE,
                },
            )?;
            std::thread::sleep(Duration::from_millis(250));
            let _ = r.readback(0);
            hwnds.push(r.cards[0].handle.hwnd());
            drop(r);
            drop(sl);
            std::thread::sleep(Duration::from_millis(100));
            counts.push(handle_count());
        }
        // SAFETY: IsWindow accepts any handle value.
        let alive = hwnds
            .iter()
            .filter(|h| unsafe { IsWindow(Some(**h)) }.as_bool())
            .count();
        let growth = counts[5] as i64 - counts[1] as i64;
        rep.check(
            "E10 six start/stop cycles: no window and no handle growth",
            alive == 0 && growth <= 2,
            format!(
                "windows_alive={alive} handle_counts={counts:?} growth_cycle2_to_cycle6={growth}"
            ),
        );
        drop(src3);
    }

    // ---- teardown ---------------------------------------------------------------------------------------------------
    let f = fg.finish();
    rep.check(
        "no window of ours became the foreground window",
        f.ours == 0,
        format!(
            "{} samples every 50 ms, foreground changed {} times (user activity; the bench calls no activation API), samples where the foreground belonged to a process we started: {}",
            f.samples, f.changes, f.ours
        ),
    );
    rig.cards.clear();
    drop(rig);
    drop(host);
    println!(
        "SUMMARY failed={} unverified={}",
        rep.failed,
        rep.unverified.len()
    );
    Ok(rep.failed)
}

fn metrics_phase(rep: &mut Report, rig: &mut Rig, src: &Source, secs: u64) -> Res<()> {
    let me = std::process::id();
    let mut mp = ProcSampler::new(me).ok_or("proc sampler (self)")?;
    let mut mc = ProcSampler::new(src.pid).ok_or("proc sampler (source)")?;
    let (gp, gc) = (GpuProbe::new(me), GpuProbe::new(src.pid));
    std::thread::sleep(Duration::from_millis(1000));
    let (mut cpu_p, mut cpu_c) = (Vec::new(), Vec::new());
    let (mut gp3, mut gpa, mut gpm, mut gc3, mut gcm) =
        (Vec::new(), Vec::new(), Vec::new(), Vec::new(), Vec::new());
    let (mut ws, mut pv, mut gpn) = (0.0f64, 0.0f64, 0usize);
    let pres0: Vec<u64> = rig.cards.iter().map(|c| c.handle.presented()).collect();
    let arr0 = rig.session.frames_arrived();
    let t_m = Instant::now();
    // PDH collection starts after 3 s so the first seconds show the cost without the probes.
    for i in 0..secs {
        std::thread::sleep(Duration::from_millis(1000));
        rig.pump();
        if let Some(s) = mp.sample() {
            cpu_p.push(s.cpu_core_pct);
            ws = ws.max(s.working_set_mb);
            pv = pv.max(s.private_mb);
        }
        if let Some(s) = mc.sample() {
            cpu_c.push(s.cpu_core_pct);
        }
        if i < 3 {
            continue;
        }
        if let Some(g) = &gp {
            let s = g.sample();
            gp3.push(s.engine_3d_pct);
            gpa.push(s.all_engines_pct);
            gpm.push(s.dedicated_mb);
            gpn = gpn.max(s.engine_instances);
        }
        if let Some(g) = &gc {
            let s = g.sample();
            gc3.push(s.engine_3d_pct);
            gcm.push(s.dedicated_mb);
        }
    }
    let el = t_m.elapsed().as_secs_f64();
    let avg = |v: &[f64]| {
        if v.is_empty() {
            f64::NAN
        } else {
            v.iter().sum::<f64>() / v.len() as f64
        }
    };
    let max = |v: &[f64]| v.iter().copied().fold(f64::NAN, f64::max);
    let pres: Vec<f64> = rig
        .cards
        .iter()
        .zip(&pres0)
        .map(|(c, p0)| (c.handle.presented() - p0) as f64 / el)
        .collect();
    let cap_fps = (rig.session.frames_arrived() - arr0) as f64 / el;
    let ncpu = std::thread::available_parallelism().map_or(0, |n| n.get());
    println!("METRIC window={el:.1}s cards=2 fps_cap=30 content={:?} capture_frames_per_s={cap_fps:.1} presented_per_s={pres:.1?}", rig.session.content_size());
    println!("METRIC bench_process cpu_pct_of_one_core avg={:.2} max={:.2} (logical_cpus={ncpu}) working_set_peak_mb={ws:.1} private_peak_mb={pv:.1}", avg(&cpu_p), max(&cpu_p));
    println!(
        "METRIC bench_process per-second cpu_pct_of_one_core series={:.1?}; avg of seconds 4.. = {:.2}",
        cpu_p,
        avg(&cpu_p[cpu_p.len().min(3)..])
    );
    println!(
        "METRIC source_process cpu_pct_of_one_core avg={:.2} max={:.2}",
        avg(&cpu_c),
        max(&cpu_c)
    );
    println!("METRIC gpu bench engine_instances_max={gpn} 3D_pct avg={:.2} max={:.2}; all_engines_pct avg={:.2}; dedicated_vram_mb avg={:.1} max={:.1}", avg(&gp3), max(&gp3), avg(&gpa), avg(&gpm), max(&gpm));
    println!(
        "METRIC gpu source 3D_pct avg={:.2} max={:.2}; dedicated_vram_mb avg={:.1}",
        avg(&gc3),
        max(&gc3),
        avg(&gcm)
    );
    rep.check(
        "E6 metrics collected",
        !cpu_p.is_empty() && gp.is_some(),
        format!("pdh_available={} samples={}", gp.is_some(), cpu_p.len()),
    );
    rep.check(
        "E6 cards presented at the 30 fps cap",
        pres.iter().all(|p| (5.0..=31.0).contains(p)),
        format!("{pres:.1?}"),
    );
    // The throttle is only proven if a LOWER cap actually lowers the rate (source and capture run at 30).
    for c in &rig.cards {
        c.handle.set_fps(FpsCap::F15)?;
    }
    std::thread::sleep(Duration::from_millis(300));
    let p0: Vec<u64> = rig.cards.iter().map(|c| c.handle.presented()).collect();
    let t15 = Instant::now();
    std::thread::sleep(Duration::from_secs(3));
    let el15 = t15.elapsed().as_secs_f64();
    let p15: Vec<f64> = rig
        .cards
        .iter()
        .zip(&p0)
        .map(|(c, a)| (c.handle.presented() - a) as f64 / el15)
        .collect();
    for c in &rig.cards {
        c.handle.set_fps(FpsCap::F30)?;
    }
    println!("METRIC fps_cap=15 presented_per_s={p15:.1?} (source and capture at 30/s)");
    rep.check(
        "E6 F15 cap lowers the rate to about 15/s",
        p15.iter().all(|p| (12.0..=16.5).contains(p)),
        format!("{p15:.1?}"),
    );
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn legacy_math_degenerates_on_minimized_base() {
        // A minimized window reports ~160x28; restored content is 816x489.
        let a = legacy_effective((100, 100, 360, 240), (160, 28), (816, 489));
        let b = legacy_effective((400, 120, 300, 300), (160, 28), (816, 489));
        assert_eq!((a.2, a.3), (306, 1));
        assert_eq!((b.2, b.3), (1, 1));
    }
}
