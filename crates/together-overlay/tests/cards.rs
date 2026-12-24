//! Card renderer v2 (#164). Off-screen, non-activating windows only; input is simulated by
//! messages to our own windows.

mod common;

use common::*;
use std::sync::{Arc, Mutex};
use std::time::Duration;
use together_core::{Shape, SourceState};
use together_overlay::{
    Anchor, CardHandle, CardLook, Decor, DecorLayer, FacePoint, FacePose, FpsCap, OverlayEvent,
    OverlayHost,
};
use windows::Win32::Foundation::{HWND, LPARAM, POINT, RECT, WPARAM};
use windows::Win32::UI::WindowsAndMessaging::*;

macro_rules! host_or_skip {
    () => {
        match device() {
            Some(d) => (OverlayHost::new(d.clone()).expect("host"), d),
            None => {
                eprintln!("SKIPPED: no usable GPU");
                return;
            }
        }
    };
}

fn look(shape: Shape, shadow: bool) -> CardLook {
    CardLook {
        shape,
        border: together_core::Border::NONE,
        shadow,
        opacity: 1.0,
    }
}

fn send(hwnd: HWND, msg: u32, wp: usize, lp: isize) -> isize {
    // SAFETY: a message to our own window, handled on the overlay thread; pointers in `lp`
    // live for the synchronous call.
    unsafe { SendMessageW(hwnd, msg, Some(WPARAM(wp)), Some(LPARAM(lp))) }.0
}

fn at(x: i32, y: i32) -> HWND {
    // SAFETY: no preconditions.
    unsafe { WindowFromPoint(POINT { x, y }) }
}

fn hits(card: &CardHandle, x: i32, y: i32) -> bool {
    let h = at(x, y);
    h == card.hwnd() || h == card.visual_hwnd()
}

fn drain(host: &OverlayHost) {
    while host.try_recv_event().is_some() {}
}

fn events(host: &OverlayHost) -> Vec<OverlayEvent> {
    sync(host);
    std::iter::from_fn(|| host.try_recv_event()).collect()
}

/// Width and height of the white area of the video rect, and its centre x (card pixels).
fn white_box(card: &CardHandle) -> (u32, u32, f32) {
    let img = card.readback().expect("readback").video();
    let (mut x0, mut x1, mut y0, mut y1) = (u32::MAX, 0, u32::MAX, 0);
    for y in 0..img.height {
        for x in 0..img.width {
            let p = img.pixel(x, y);
            if p[0] > 200 && p[1] > 200 && p[2] > 200 && p[3] > 200 {
                (x0, x1) = (x0.min(x), x1.max(x));
                (y0, y1) = (y0.min(y), y1.max(y));
            }
        }
    }
    assert!(x0 <= x1, "no white pixels");
    (x1 - x0 + 1, y1 - y0 + 1, (x0 + x1) as f32 * 0.5)
}

/// 320x180, dark, with a white disc of radius 40 centred at (cx, 90).
fn disc(cx: i32) -> impl Fn(u32, u32) -> [u8; 3] {
    move |x, y| {
        let (dx, dy) = (x as i32 - cx, y as i32 - 90);
        if dx * dx + dy * dy <= 40 * 40 {
            [255; 3]
        } else {
            [20, 40, 60]
        }
    }
}

#[test]
fn square_and_circle_cards_crop_instead_of_squashing() {
    let (host, dev) = host_or_skip!();
    for shape in [Shape::Circle, Shape::Square] {
        let cfg = config(&host, 0, (180, 180), shape);
        let slot = cfg.frames.clone();
        let c = card(&host, cfg);
        slot.set(frame(&dev, (320, 180), 1, disc(160)));
        let (w, h, x) = white_box(&c);
        assert!(
            (w as f32 / h as f32 - 1.0).abs() < 0.03,
            "{shape:?} {w}x{h}"
        );
        assert!((w as i32 - 80).abs() <= 3, "{shape:?} scale {w}");
        assert!((x - 89.5).abs() <= 2.0, "{shape:?} centre {x}");
    }
}

#[test]
fn crop_follows_the_focus_and_is_clamped() {
    let (host, dev) = host_or_skip!();
    for (focus, disc_x, expect) in [
        ((0.3, 0.5), 96, 89.5),
        // Clamped: the crop stays inside the region, so the disc sits left of centre.
        ((0.0, 0.5), 60, 59.5),
        ((1.0, 0.5), 260, 119.5),
    ] {
        let cfg = config(&host, 0, (180, 180), Shape::Square);
        let slot = cfg.frames.clone();
        let c = card(&host, cfg);
        c.set_focus(focus).expect("focus");
        slot.set(frame(&dev, (320, 180), 1, disc(disc_x)));
        let (w, h, x) = white_box(&c);
        assert!((w as f32 / h as f32 - 1.0).abs() < 0.03, "{w}x{h}");
        assert!((x - expect).abs() <= 2.0, "focus {focus:?}: {x}");
    }
}

#[test]
fn a_later_focus_eases_while_frames_arrive() {
    let (host, dev) = host_or_skip!();
    let cfg = config(&host, 0, (180, 180), Shape::Square);
    let slot = cfg.frames.clone();
    let c = card(&host, cfg);
    slot.set(frame(&dev, (320, 180), 1, disc(96)));
    white_box(&c);
    c.set_focus((0.3, 0.5)).expect("focus");
    for g in 2..30 {
        slot.set(frame(&dev, (320, 180), g, disc(96)));
        std::thread::sleep(Duration::from_millis(20));
    }
    let x = white_box(&c).2;
    assert!((x - 89.5).abs() <= 2.0, "{x}");
}

#[test]
fn circle_is_one_to_one_and_the_ratio_comes_back() {
    let (host, dev) = host_or_skip!();
    let cfg = config(&host, 0, (320, 180), Shape::Rect);
    let slot = cfg.frames.clone();
    let c = card(&host, cfg);
    slot.set(frame(&dev, (320, 180), 1, disc(160)));
    c.set_shape(Shape::Circle).expect("circle");
    sync(&host);
    let b = c.bounds().expect("bounds");
    assert_eq!((b.width, b.height), (240, 240));
    c.set_shape(Shape::Rounded { radius: 20.0 })
        .expect("rounded");
    sync(&host);
    let b = c.bounds().expect("bounds");
    assert_eq!((b.width, b.height), (320, 180));
}

#[test]
fn shadow_extends_beyond_the_video_rect_only_visually() {
    let (host, dev) = host_or_skip!();
    let cfg = config(&host, 0, (200, 120), Shape::Rounded { radius: 16.0 });
    let slot = cfg.frames.clone();
    let c = card(&host, cfg);
    slot.set(frame(&dev, (200, 120), 1, |_, _| [200, 100, 50]));
    let before = c.bounds().expect("bounds");
    assert_eq!(c.readback().expect("readback").margin, [0; 4]);
    c.set_look(look(Shape::Rounded { radius: 16.0 }, true))
        .expect("look");
    let img = c.readback().expect("readback");
    let [l, t, r, b] = img.margin;
    assert!(l > 0 && b > t, "{:?}", img.margin);
    assert_eq!((img.width, img.height), (200 + l + r, 120 + t + b));
    assert_eq!(c.bounds(), Some(before), "video rect moved");
    let v = window_rect(c.visual_hwnd());
    assert_eq!(
        (v.left, v.top, v.right - v.left, v.bottom - v.top),
        (
            before.x - l as i32,
            before.y - t as i32,
            img.width as i32,
            img.height as i32
        )
    );
    // Soft neutral shadow below the video, nothing coloured, fading out at the edge.
    let below = img.pixel(l + 100, t + 120 + 4);
    assert!(
        below[3] > 30 && below[3] < 100 && below[..3] == [0, 0, 0],
        "{below:?}"
    );
    assert!(img.pixel(l + 100, img.height - 1)[3] < 4);
    assert_eq!(img.pixel(l + 100, t + 60)[3], 255);
    // Move and resize keep meaning the video rect.
    c.move_to(before.x + 10, before.y + 5).expect("move");
    c.resize(240, 150).expect("resize");
    sync(&host);
    let n = c.bounds().expect("bounds");
    assert_eq!(
        (n.x, n.y, n.width, n.height),
        (before.x + 10, before.y + 5, 240, 150)
    );
    let v = window_rect(c.visual_hwnd());
    assert_eq!((v.left, v.top), (n.x - l as i32, n.y - t as i32));
}

#[test]
fn opacity_and_border() {
    let (host, dev) = host_or_skip!();
    let cfg = config(&host, 0, (100, 100), Shape::Rect);
    let slot = cfg.frames.clone();
    let c = card(&host, cfg);
    slot.set(frame(&dev, (100, 100), 1, |_, _| [200, 0, 0]));
    // No border: a faint light hairline on the inner edge.
    let img = c.readback().expect("readback");
    assert!(img.pixel(0, 50)[1] > 40 && img.pixel(2, 50)[1] == 0);
    c.set_look(CardLook {
        opacity: 0.5,
        ..look(Shape::Rect, false)
    })
    .expect("look");
    let p = c.readback().expect("readback").pixel(50, 50);
    assert!(
        (i32::from(p[3]) - 128).abs() <= 2 && (i32::from(p[2]) - 100).abs() <= 2,
        "{p:?}"
    );
}

fn face_layer(rgba: [u8; 4], point: FacePoint, width: f32) -> DecorLayer {
    DecorLayer {
        image: solid(8, 4, rgba),
        anchor: Anchor::Face { point },
        offset: (0.0, 0.0),
        width,
        rotation_deg: 0.0,
        behind: false,
        clip: false,
    }
}

fn pose(cx: f32, cy: f32, dx: f32, dy: f32) -> FacePose {
    FacePose {
        left_eye: (cx - dx, cy - dy),
        right_eye: (cx + dx, cy + dy),
        nose: (cx, cy + 0.1),
        mouth: (cx, cy + 0.25),
    }
}

/// Bounding box of green pixels in video coordinates.
fn green(c: &CardHandle) -> Option<(f32, f32, u32, u32)> {
    let img = c.readback().expect("readback");
    let [l, t, ..] = img.margin;
    let (mut x0, mut x1, mut y0, mut y1) = (u32::MAX, 0, u32::MAX, 0);
    for y in 0..img.height {
        for x in 0..img.width {
            let p = img.pixel(x, y);
            if p[1] > 200 && p[2] < 60 && p[0] < 60 {
                (x0, x1) = (x0.min(x), x1.max(x));
                (y0, y1) = (y0.min(y), y1.max(y));
            }
        }
    }
    (x0 <= x1).then(|| {
        (
            (x0 + x1 + 1) as f32 * 0.5 - l as f32,
            (y0 + y1 + 1) as f32 * 0.5 - t as f32,
            x1 - x0 + 1,
            y1 - y0 + 1,
        )
    })
}

#[test]
fn face_layers_follow_the_pose_and_disappear() {
    let (host, dev) = host_or_skip!();
    let cfg = config(&host, 0, (200, 200), Shape::Rect);
    let slot = cfg.frames.clone();
    let c = card(&host, cfg);
    slot.set(frame(&dev, (200, 200), 1, |_, _| [40, 40, 40]));
    let mask = Arc::new(Decor {
        layers: vec![face_layer([0, 255, 0, 255], FacePoint::EyesCenter, 1.0)],
    });
    c.set_mask(Some(mask)).expect("mask");
    assert_eq!(green(&c), None, "no pose, no face layer");

    // Eyes 40 px apart: a 40 x 20 patch between them.
    c.set_face(Some(pose(0.4, 0.4, 0.1, 0.0))).expect("face");
    assert!(
        wait_until(|| {
            green(&c).is_some_and(|(x, y, w, h)| {
                (x - 80.0).abs() <= 1.5
                    && (y - 80.0).abs() <= 1.5
                    && w.abs_diff(40) <= 1
                    && h.abs_diff(20) <= 1
            })
        }),
        "{:?}",
        green(&c)
    );

    // Moved, twice as large and rolled 90 degrees.
    c.set_face(Some(pose(0.6, 0.5, 0.0, 0.2))).expect("face");
    assert!(
        wait_until(|| {
            green(&c).is_some_and(|(x, y, w, h)| {
                (x - 120.0).abs() <= 1.5
                    && (y - 100.0).abs() <= 1.5
                    && w.abs_diff(40) <= 1
                    && h.abs_diff(80) <= 1
            })
        }),
        "{:?}",
        green(&c)
    );

    c.set_face(None).expect("clear");
    assert!(wait_until(|| green(&c).is_none()), "mask stayed");
}

#[test]
fn card_layers_extend_margins_and_textures_are_shared_and_freed() {
    let (host, _dev) = host_or_skip!();
    let a = card(&host, config(&host, 0, (100, 100), Shape::Rect));
    let b = card(&host, config(&host, 600, (100, 100), Shape::Rect));
    let mut layer = face_layer([0, 255, 0, 255], FacePoint::Nose, 0.4);
    layer.anchor = Anchor::Card { u: 0.0, v: 0.0 };
    let frame = Arc::new(Decor {
        layers: vec![layer],
    });
    a.set_frame(Some(frame.clone())).expect("a");
    b.set_frame(Some(frame.clone())).expect("b");
    let img = a.readback().expect("readback");
    assert_eq!(img.margin, [20, 10, 0, 0]);
    assert!(img.pixel(5, 5)[1] > 200, "layer outside the video rect");
    b.readback().expect("readback");
    assert_eq!(host.stats().sprite_textures, 1);
    assert_eq!(a.bounds().map(|b| b.width), Some(100));
    a.set_frame(None).expect("a off");
    sync(&host);
    assert_eq!(a.readback().expect("readback").margin, [0; 4]);
    drop(b);
    sync(&host);
    a.readback().expect("readback");
    assert_eq!(host.stats().sprite_textures, 0);

    let mut bad = Decor {
        layers: frame.layers.clone(),
    };
    bad.layers[0].width = f32::NAN;
    assert!(a.set_mask(Some(Arc::new(bad))).is_err());
}

#[test]
fn only_the_visible_shape_is_hit() {
    let (host, _dev) = host_or_skip!();
    let c = card(&host, config(&host, 0, (200, 200), Shape::Circle));
    c.set_look(look(Shape::Circle, true)).expect("shadow");
    sync(&host);
    let r = window_rect(c.hwnd());
    let (l, t) = (r.left, r.top);
    assert_eq!(at(l + 100, t + 100), c.hwnd(), "inside the circle");
    assert_eq!(at(l + 100, t + 5), c.hwnd());
    for (x, y) in [
        (5, 5),
        (194, 5),
        (5, 194),
        (194, 194),
        (100, 210),
        (-10, 100),
    ] {
        assert!(!hits(&c, l + x, t + y), "({x},{y}) hits a card window");
    }
    c.set_shape(Shape::Heart).expect("heart");
    sync(&host);
    assert!(!hits(&c, l + 100, t + 3), "heart notch");
    assert!(!hits(&c, l + 3, t + 196), "below the heart");
    assert_eq!(at(l + 100, t + 100), c.hwnd());
    // The region follows a resize.
    c.set_shape(Shape::Circle).expect("circle");
    c.resize(300, 300).expect("resize");
    sync(&host);
    assert_eq!(at(l + 270, t + 150), c.hwnd());
    assert!(!hits(&c, l + 290, t + 290));
}

#[test]
fn click_through_hides_the_whole_card_from_input() {
    let (host, _dev) = host_or_skip!();
    let c = card(&host, config(&host, 0, (160, 120), Shape::Rect));
    let r = window_rect(c.hwnd());
    let points = || {
        (0..=8).flat_map(move |i| {
            (0..=6).map(move |j| (r.left + (i * 20).min(159), r.top + (j * 20).min(119)))
        })
    };
    assert!(points().all(|(x, y)| at(x, y) == c.hwnd()));
    c.set_click_through(true).expect("on");
    sync(&host);
    assert!(points().all(|(x, y)| !hits(&c, x, y)));
    // SAFETY: plain queries on our windows.
    unsafe {
        assert!(IsWindowVisible(c.visual_hwnd()).as_bool(), "still shown");
        assert!(!IsWindowVisible(c.hwnd()).as_bool());
    }
    host.exit_click_through().expect("off");
    assert!(points().all(|(x, y)| at(x, y) == c.hwnd()));
}

#[test]
fn drag_wheel_double_and_right_click_are_reported() {
    let (host, _dev) = host_or_skip!();
    let seen = Arc::new(Mutex::new(Vec::new()));
    let sink = seen.clone();
    host.set_event_callback(Some(Arc::new(move |e| sink.lock().unwrap().push(e))));
    let c = card(&host, config(&host, 0, (200, 100), Shape::Rect));
    let id = c.id();
    let grip = c.hwnd();
    drain(&host);

    // A drag: enter the loop, the system moves the window, leave the loop.
    send(grip, WM_ENTERSIZEMOVE, 0, 0);
    let r = window_rect(grip);
    for step in 1..=3 {
        // SAFETY: moves our own off-screen window without activation.
        unsafe {
            SetWindowPos(
                grip,
                None,
                r.left + 10 * step,
                r.top + 7 * step,
                0,
                0,
                SWP_NOSIZE | SWP_NOACTIVATE | SWP_NOZORDER,
            )
            .expect("move");
        }
        let v = window_rect(c.visual_hwnd());
        assert_eq!((v.left, v.top), (r.left + 10 * step, r.top + 7 * step));
    }
    send(grip, WM_EXITSIZEMOVE, 0, 0);
    let got = events(&host);
    assert_eq!(got.len(), 1, "{got:?}");
    assert!(
        matches!(got[0], OverlayEvent::Moved { card, bounds } if card == id && Some(bounds) == c.bounds()),
        "{got:?}"
    );

    // A click without movement reports nothing.
    send(grip, WM_ENTERSIZEMOVE, 0, 0);
    send(grip, WM_EXITSIZEMOVE, 0, 0);
    assert_eq!(events(&host), []);

    // Three wheel notches: one event, after the quiet time, size about the centre.
    let before = c.bounds().expect("bounds");
    for _ in 0..3 {
        send(grip, WM_MOUSEWHEEL, 120 << 16, 0);
        std::thread::sleep(Duration::from_millis(30));
    }
    assert_eq!(events(&host), [], "debounced");
    let mut got = Vec::new();
    assert!(wait_until(|| {
        got.extend(host.try_recv_event());
        !got.is_empty()
    }));
    std::thread::sleep(Duration::from_millis(400));
    got.extend(events(&host));
    let after = c.bounds().expect("bounds");
    assert_eq!(
        got,
        [OverlayEvent::Moved {
            card: id,
            bounds: after
        }]
    );
    assert!((after.width as f32 / before.width as f32 - 1.06f32.powi(3)).abs() < 0.02);
    assert!((after.width as f32 / after.height as f32 - 2.0).abs() < 0.03);
    let centre =
        |b: together_overlay::CardBounds| (b.x + b.width as i32 / 2, b.y + b.height as i32 / 2);
    let (a, b) = (centre(before), centre(after));
    assert!(
        (a.0 - b.0).abs() <= 3 && (a.1 - b.1).abs() <= 3,
        "{a:?} {b:?}"
    );
    // The wheel never shrinks below the minimum.
    send(grip, WM_MOUSEWHEEL, (((-6000i16) as u16) as usize) << 16, 0);
    assert_eq!(c.bounds().map(|b| b.height), Some(64));

    drain(&host);
    send(grip, WM_NCLBUTTONDBLCLK, HTCAPTION as usize, 0);
    send(grip, WM_NCRBUTTONUP, HTCAPTION as usize, (40 << 16) | 30);
    let got = events(&host);
    assert!(
        got.contains(&OverlayEvent::Activated { card: id }),
        "{got:?}"
    );
    assert!(
        got.contains(&OverlayEvent::ContextMenu {
            card: id,
            x: 30,
            y: 40
        }),
        "{got:?}"
    );
    // SAFETY: plain query.
    assert!(
        !unsafe { IsZoomed(grip) }.as_bool(),
        "double click maximized"
    );
    assert!(seen
        .lock()
        .unwrap()
        .contains(&OverlayEvent::Activated { card: id }));
}

#[test]
fn dragging_snaps_to_another_card_unless_disabled() {
    let (host, _dev) = host_or_skip!();
    let a = card(&host, config(&host, 0, (200, 100), Shape::Rect));
    let b = card(&host, config(&host, 500, (200, 100), Shape::Rect));
    let ra = window_rect(a.hwnd());
    let moving = |dx: i32| {
        let mut r = RECT {
            left: ra.right + dx,
            top: ra.top + 4,
            right: ra.right + dx + 200,
            bottom: ra.top + 104,
        };
        send(b.hwnd(), WM_MOVING, 0, &mut r as *mut RECT as isize);
        (r.left - ra.right, r.top - ra.top)
    };
    assert_eq!(moving(6), (0, 0));
    assert_eq!(moving(80), (80, 4));
    host.set_snap(false).expect("off");
    sync(&host);
    assert_eq!(moving(6), (6, 4));
}

#[test]
fn a_shrunk_video_is_averaged_instead_of_skipping_pixels() {
    let (host, dev) = host_or_skip!();
    let cfg = config(&host, 0, (64, 64), Shape::Rect);
    let slot = cfg.frames.clone();
    let c = card(&host, cfg);
    // One white column in four, shown four times smaller: an even quarter grey.
    slot.set(frame(&dev, (256, 256), 1, |x, _| {
        [if x % 4 == 0 { 255 } else { 0 }; 3]
    }));
    assert!(wait_until(|| c.presented() > 1));
    let img = c.readback().expect("readback").video();
    for x in 8..56 {
        let i = ((32 * img.width + x) * 4) as usize;
        assert!((56..=72).contains(&img.bgra[i]), "x {x}: {}", img.bgra[i]);
    }
}

#[test]
fn an_idle_overlay_does_not_wake_and_holds_the_timer_only_while_pacing() {
    let (host, dev) = host_or_skip!();
    let mut cfg = config(&host, 0, (96, 64), Shape::Rect);
    cfg.fps = FpsCap::F15;
    let slot = cfg.frames.clone();
    let c = card(&host, cfg);
    slot.set(frame(&dev, (64, 64), 1, |_, _| [9, 9, 9]));
    let quiet = || {
        std::thread::sleep(Duration::from_millis(400));
        let (s, p) = (host.stats(), c.presented());
        std::thread::sleep(Duration::from_millis(500));
        assert_eq!(c.presented(), p, "rendered while idle");
        assert!(host.stats().wakeups - s.wakeups <= 1, "woke while idle");
        assert!(!host.stats().timer_resolution_held);
    };
    quiet();
    let mut held = false;
    for g in 2..60 {
        slot.set(frame(&dev, (64, 64), g, |_, _| [9, 9, 9]));
        std::thread::sleep(Duration::from_millis(10));
        held |= host.stats().timer_resolution_held;
    }
    assert!(held, "no 1 ms timer while pacing");
    quiet();
    // Hidden: frames neither wake the thread nor render.
    c.set_visible(false).expect("hide");
    sync(&host);
    std::thread::sleep(Duration::from_millis(100));
    let (s, p) = (host.stats(), c.presented());
    for g in 100..120 {
        slot.set(frame(&dev, (64, 64), g, |_, _| [9, 9, 9]));
        std::thread::sleep(Duration::from_millis(10));
    }
    assert_eq!(c.presented(), p);
    assert!(
        host.stats().wakeups - s.wakeups <= 1,
        "woke for a hidden card"
    );
    // Shown again, it draws the latest frame.
    c.set_visible(true).expect("show");
    assert!(wait_until(|| c.presented() > p));
    // A paused source hides the mask and settles.
    c.set_mask(Some(Arc::new(Decor {
        layers: vec![face_layer([0, 255, 0, 255], FacePoint::Mouth, 1.0)],
    })))
    .expect("mask");
    c.set_face(Some(pose(0.5, 0.3, 0.2, 0.0))).expect("face");
    assert!(wait_until(|| green(&c).is_some()));
    c.set_state(SourceState::Paused).expect("paused");
    assert_eq!(green(&c), None);
    quiet();
}

#[test]
fn a_finished_resize_reports_the_final_video_rect() {
    let (host, dev) = host_or_skip!();
    let cfg = config(&host, 0, (200, 100), Shape::Rect);
    let slot = cfg.frames.clone();
    let c = card(&host, cfg);
    slot.set(frame(&dev, (200, 100), 1, |_, _| [9, 9, 9]));
    c.set_look(look(Shape::Rect, true)).expect("shadow");
    sync(&host);
    drain(&host);
    let grip = c.hwnd();
    send(grip, WM_ENTERSIZEMOVE, 0, 0);
    // SAFETY: resizes our own off-screen window without activation.
    unsafe {
        SetWindowPos(
            grip,
            None,
            0,
            0,
            300,
            150,
            SWP_NOMOVE | SWP_NOACTIVATE | SWP_NOZORDER,
        )
        .expect("resize");
    }
    send(grip, WM_EXITSIZEMOVE, 0, 0);
    let bounds = c.bounds().expect("bounds");
    assert_eq!((bounds.width, bounds.height), (300, 150));
    assert_eq!(
        events(&host),
        [OverlayEvent::Moved {
            card: c.id(),
            bounds
        }]
    );
    let img = c.readback().expect("readback");
    let [l, t, r, b] = img.margin;
    assert_eq!((img.width - l - r, img.height - t - b), (300, 150));
}

#[test]
fn a_circle_stays_one_to_one_while_resizing() {
    let (host, _dev) = host_or_skip!();
    let c = card(&host, config(&host, 0, (200, 200), Shape::Circle));
    let mut r = RECT {
        left: 0,
        top: 0,
        right: 500,
        bottom: 300,
    };
    send(
        c.hwnd(),
        WM_SIZING,
        WMSZ_BOTTOMRIGHT as usize,
        &mut r as *mut RECT as isize,
    );
    assert_eq!((r.right - r.left, r.bottom - r.top), (500, 500));
    c.resize(300, 150).expect("resize");
    sync(&host);
    assert_eq!(c.bounds().map(|b| (b.width, b.height)), Some((150, 150)));
}

#[test]
fn dropping_a_card_destroys_both_windows() {
    let (host, _dev) = host_or_skip!();
    let c = card(&host, config(&host, 0, (100, 100), Shape::Rect));
    let (grip, visual) = (c.hwnd(), c.visual_hwnd());
    // SAFETY: IsWindow accepts any handle value.
    let alive = |h| unsafe { IsWindow(Some(h)) }.as_bool();
    assert!(alive(grip) && alive(visual));
    drop(c);
    sync(&host);
    assert!(!alive(grip) && !alive(visual));
}
