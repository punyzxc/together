//! Views of a call window that are less tidy than a grid of rounded tiles.
//! Nothing is read from or written to disk.

use together_detect::{find_tiles, tile_at, FaceFinder, FrameRef, PictureFinder, RegionRect, Tile};

type Rgb = [f32; 3];
/// `(x, y, w, h)` in pixels.
type Rect = (f32, f32, f32, f32);

/// The face of the face tests (see fixtures/README.md).
const PAINTING: &[u8] = include_bytes!("fixtures/painting_160x180.bgr");
const PW: usize = 160;
const PH: usize = 180;

const W: usize = 1280;
const H: usize = 720;

/// Distance to a rounded box, negative inside.
fn boxed(x: f32, y: f32, r: Rect, rad: f32) -> f32 {
    let (qx, qy) = (
        (x - r.0 - r.2 / 2.0).abs() - r.2 / 2.0 + rad,
        (y - r.1 - r.3 / 2.0).abs() - r.3 / 2.0 + rad,
    );
    qx.max(0.0).hypot(qy.max(0.0)) + qx.max(qy).min(0.0) - rad
}

/// A picture under construction.
struct Paint(Vec<Rgb>);

impl Paint {
    fn new(bg: impl Fn(f32, f32) -> Rgb) -> Paint {
        let at = |i: usize| bg((i % W) as f32 + 0.5, (i / W) as f32 + 0.5);
        Paint((0..W * H).map(at).collect())
    }

    fn rounded(mut self, r: Rect, rad: f32, ink: impl Fn(f32, f32) -> Rgb) -> Paint {
        for (i, p) in self.0.iter_mut().enumerate() {
            let (x, y) = ((i % W) as f32 + 0.5, (i / W) as f32 + 0.5);
            let cover = (0.5 - boxed(x, y, r, rad)).clamp(0.0, 1.0);
            if cover > 0.0 {
                let c = ink(x, y);
                for k in 0..3 {
                    p[k] += (c[k] - p[k]) * cover;
                }
            }
        }
        self
    }

    /// The painted face, `width` pixels wide.
    fn face(self, x0: f32, y0: f32, width: f32) -> Paint {
        let scale = width / PW as f32;
        let r = (x0, y0, width, PH as f32 * scale);
        self.rounded(r, 0.0, move |x, y| {
            let at = |v: f32, max: usize| (v / scale).clamp(0.0, max as f32 - 1.001);
            let (u, v) = (at(x - x0, PW), at(y - y0, PH));
            let (fu, fv) = (u.fract(), v.fract());
            std::array::from_fn(|k| {
                let p = |dx: usize, dy: usize| {
                    f32::from(PAINTING[((v as usize + dy) * PW + u as usize + dx) * 3 + 2 - k])
                };
                let top = p(0, 0) * (1.0 - fu) + p(1, 0) * fu;
                let bottom = p(0, 1) * (1.0 - fu) + p(1, 1) * fu;
                top * (1.0 - fv) + bottom * fv
            })
        })
    }

    fn bgra(&self) -> Vec<u8> {
        self.0
            .iter()
            .flat_map(|c| [c[2] as u8, c[1] as u8, c[0] as u8, 255])
            .collect()
    }

    fn tiles(self) -> Vec<Tile> {
        find_tiles(frame(&self.bgra()))
    }

    fn at(&self, r: Rect) -> Option<Tile> {
        tile_at(frame(&self.bgra()), region(r))
    }
}

fn frame(bgra: &[u8]) -> FrameRef<'_> {
    FrameRef {
        width: W as u32,
        height: H as u32,
        stride: W * 4,
        bgra,
    }
}

fn region(r: Rect) -> RegionRect {
    let (w, h) = (W as f32, H as f32);
    RegionRect::new(r.0 / w, r.1 / h, r.2 / w, r.3 / h).unwrap()
}

/// Camera-like content: soft shapes and fine noise.
fn photo(seed: f32) -> impl Fn(f32, f32) -> Rgb {
    move |x, y| {
        let wave = (x * 0.011 + seed).sin() * (y * 0.017 - seed).cos();
        let grain = ((x * 12.9898 + y * 78.233 + seed).sin() * 43_758.547).fract() * 6.0;
        let v = 120.0 + 60.0 * wave + grain;
        [v + 20.0, v, v - 15.0]
    }
}

fn flat(c: [u8; 3]) -> impl Fn(f32, f32) -> Rgb + Copy {
    move |_, _| c.map(f32::from)
}

/// The colour themes run from one corner of the window to the other.
fn gradient(a: [u8; 3], b: [u8; 3]) -> impl Fn(f32, f32) -> Rgb {
    move |x, y| {
        let t = (x / W as f32 + y / H as f32) / 2.0;
        std::array::from_fn(|k| (f32::from(a[k]) * (1.0 - t) + f32::from(b[k]) * t).round())
    }
}

fn iou(t: &Tile, r: Rect) -> f32 {
    let (w, h) = (W as f32, H as f32);
    let t = (
        t.region.x * w,
        t.region.y * h,
        t.region.w * w,
        t.region.h * h,
    );
    let i = ((t.0 + t.2).min(r.0 + r.2) - t.0.max(r.0)).max(0.0)
        * ((t.1 + t.3).min(r.1 + r.3) - t.1.max(r.1)).max(0.0);
    i / (t.2 * t.3 + r.2 * r.3 - i)
}

fn exactly(name: &str, got: &[Tile], want: &[Rect]) {
    assert_eq!(got.len(), want.len(), "{name}: {got:?}");
    for (t, r) in got.iter().zip(want) {
        assert!(iou(t, *r) >= 0.95, "{name}: {t:?} is not {r:?}");
        assert!(!t.camera_off, "{name}: {t:?}");
    }
}

const PAIR: [Rect; 2] = [(24.0, 160.0, 612.0, 344.0), (644.0, 160.0, 612.0, 344.0)];

fn pair(bg: impl Fn(f32, f32) -> Rgb) -> Paint {
    Paint::new(bg)
        .rounded(PAIR[0], 8.0, photo(1.0))
        .rounded(PAIR[1], 8.0, photo(4.0))
}

#[test]
fn tiles_on_a_gradient() {
    for (name, a, b) in [
        ("subtle", [24, 25, 28], [44, 40, 60]),
        ("dark", [20, 24, 60], [70, 20, 50]),
        ("vivid", [90, 40, 160], [230, 90, 120]),
        ("light", [250, 220, 230], [200, 225, 250]),
    ] {
        exactly(name, &pair(gradient(a, b)).tiles(), &PAIR);
    }
}

#[test]
fn a_gradient_alone_has_no_tiles() {
    let got = Paint::new(gradient([90, 40, 160], [230, 90, 120])).tiles();
    assert!(got.is_empty(), "{got:?}");
}

// ---------------------------------------------------------------- as seen in Discord

/// A dark room: what little there is, is noise of a few levels.
fn dark_room(x: f32, y: f32) -> Rgb {
    let v = ((x * 12.9898 + y * 78.233).sin() * 43_758.547)
        .fract()
        .abs();
    [1.0 + v * 3.0, 1.0 + v * 2.0, 1.0 + v * 3.0].map(f32::round)
}

const ALONE: Rect = (505.0, 64.0, 539.0, 303.0);

#[test]
fn the_invitation_under_the_own_camera_is_not_a_person() {
    // A black page; the invitation has round upper corners and fades out downward.
    let page = |x: f32, y: f32| {
        let shade = (1.0 - (y - 370.0) / 190.0).clamp(0.0, 1.0);
        let round = boxed(x, y, (505.0, 370.0, 539.0, 303.0), 6.0) < 0.0;
        let art = (x - 770.0).hypot(y - 480.0) < 60.0;
        match (round, art) {
            (true, true) => photo(2.0)(x * 3.0, y * 3.0),
            (true, false) => [54.0 * shade, 14.0 * shade, 44.0 * shade].map(f32::round),
            _ => [0.0; 3],
        }
    };
    assert!(Paint::new(page).tiles().is_empty());
    let got = Paint::new(page).rounded(ALONE, 6.0, photo(1.0)).tiles();
    exactly("own camera", &got, &[ALONE]);
}

#[test]
fn a_paused_video_is_a_camera_that_is_off() {
    // Discord shows this once its window is covered: grey, darker at the top, with a name.
    let grey = |_, y: f32| {
        let k = ((y - 64.0) / 60.0).clamp(0.0, 1.0) * 0.4 + 0.6;
        [30.0 * k, 31.0 * k, 34.0 * k].map(f32::round)
    };
    let got = Paint::new(flat([0, 0, 0]))
        .rounded(ALONE, 6.0, grey)
        .rounded((515.0, 340.0, 60.0, 16.0), 3.0, flat([160, 160, 160]))
        .tiles();
    assert_eq!(got.len(), 1, "{got:?}");
    assert!(got[0].camera_off, "{got:?}");
}

#[test]
fn a_camera_in_a_dark_room_is_found_and_stays() {
    let black = flat([0, 0, 0]);
    let night = Paint::new(black).rounded(ALONE, 6.0, dark_room);
    assert!(night.at(ALONE).is_some_and(|t| !t.camera_off));
    exactly("dark room", &night.tiles(), &[ALONE]);
    assert_eq!(Paint::new(black).at(ALONE), None, "an empty page");
}

// ---------------------------------------------------------------- one large picture

/// The call area between the side panels, the top bar and the controls.
const AREA: Rect = (312.0, 40.0, 968.0, 545.0);

/// The application around the call.
fn app() -> Paint {
    let item = flat([64, 66, 73]);
    let mut p = Paint::new(flat([17, 17, 20]))
        .rounded((0.0, 0.0, 72.0, 720.0), 0.0, flat([30, 31, 34]))
        .rounded((72.0, 0.0, 240.0, 720.0), 0.0, flat([43, 45, 49]))
        .rounded((312.0, 0.0, 968.0, 40.0), 0.0, flat([43, 45, 49]))
        .rounded((330.0, 12.0, 160.0, 16.0), 4.0, flat([220, 220, 225]));
    for i in 0..10 {
        let y = i as f32 * 60.0 + 12.0;
        p = p
            .rounded((12.0, y, 48.0, 48.0), 16.0, item)
            .rounded((84.0, y, 200.0, 22.0), 6.0, item);
    }
    for i in 0..5 {
        p = p.rounded((640.0 + 68.0 * i as f32, 640.0, 48.0, 48.0), 24.0, item);
    }
    p
}

/// What two looks at a moving call give.
fn looks(scene: impl Fn(f32) -> Paint) -> Vec<RegionRect> {
    let (mut finder, mut faces) = (PictureFinder::new(), FaceFinder::new());
    let first = finder.find(frame(&scene(0.0).bgra()), &mut faces);
    assert!(first.is_empty(), "nothing moved yet: {first:?}");
    finder.find(frame(&scene(6.0).bgra()), &mut faces)
}

fn only(name: &str, got: &[RegionRect], want: Rect) {
    assert_eq!(got.len(), 1, "{name}: {got:?}");
    let t = Tile {
        region: got[0],
        confidence: 1.0,
        camera_off: false,
    };
    assert!(iou(&t, want) >= 0.95, "{name}: {t:?} is not {want:?}");
}

#[test]
fn one_person_fills_the_call_area() {
    let got = looks(|d| {
        app()
            .rounded(AREA, 0.0, photo(1.0))
            .face(700.0 + d, 200.0, 220.0)
    });
    only("call area", &got, AREA);
}

#[test]
fn one_person_in_a_popped_out_window() {
    let whole = (0.0, 0.0, 1280.0, 720.0);
    let got = looks(|d| {
        Paint::new(flat([0, 0, 0]))
            .rounded(whole, 0.0, photo(2.0))
            .face(500.0 + d, 200.0, 260.0)
    });
    only("whole window", &got, whole);
    // An upright phone and an old camera between black bars; a title bar on top.
    for picture in [(440.0, 0.0, 405.0, 720.0), (160.0, 32.0, 917.0, 688.0)] {
        let got = looks(|d| {
            Paint::new(flat([0, 0, 0]))
                .rounded((0.0, 0.0, 1280.0, 32.0), 0.0, flat([30, 31, 34]))
                .rounded(picture, 0.0, photo(3.0))
                .face(530.0 + d, 220.0, 200.0)
        });
        only("bars", &got, picture);
    }
}

#[test]
fn the_large_picture_wins_over_the_small_own_one() {
    let whole = (0.0, 0.0, 1280.0, 720.0);
    let got = looks(|d| {
        Paint::new(flat([0, 0, 0]))
            .rounded(whole, 0.0, photo(2.0))
            .face(300.0 + d, 160.0, 260.0)
            .rounded((960.0, 500.0, 300.0, 200.0), 12.0, photo(5.0))
            .face(1060.0 + d, 530.0, 110.0)
    });
    only("own picture inside", &got, whole);
}

#[test]
fn pictures_that_are_not_a_call_give_nothing() {
    // Nothing moves.
    let still = |_| {
        app()
            .rounded(AREA, 0.0, photo(1.0))
            .face(700.0, 200.0, 220.0)
    };
    assert_eq!(looks(still), []);
    // Nobody is there: a game or a film without a face.
    let nobody = |d| app().rounded(AREA, 0.0, photo(1.0 + d));
    assert_eq!(looks(nobody), []);
    // A moving picture with a face in a chat.
    let chat = |d| {
        app()
            .rounded((400.0, 200.0, 300.0, 220.0), 0.0, photo(1.0))
            .face(490.0 + d, 220.0, 120.0)
    };
    assert_eq!(looks(chat), []);
    // A face straight on the application: no picture around it.
    assert_eq!(looks(|d| app().face(700.0 + d, 200.0, 220.0)), []);
}

// ---------------------------------------------------------------- staying put

#[test]
fn a_tile_stays_under_controls_and_menus() {
    let dark = flat([17, 17, 20]);
    let menu = flat([60, 62, 70]);
    let plain = pair(dark);
    assert!(PAIR.iter().all(|r| plain.at(*r).is_some()));
    // Controls over the lower edge of both, a menu over a corner, a tall one over a side.
    let bar = pair(dark).rounded((500.0, 480.0, 280.0, 60.0), 30.0, menu);
    let corner = pair(dark).rounded((560.0, 100.0, 220.0, 260.0), 8.0, menu);
    let side = pair(dark).rounded((600.0, 120.0, 80.0, 420.0), 8.0, menu);
    for (name, p) in [("bar", bar), ("corner", corner), ("side", side)] {
        for r in PAIR {
            let t = p.at(r).unwrap_or_else(|| panic!("{name}: {r:?} is gone"));
            assert!(!t.camera_off, "{name}: {r:?}");
        }
    }
    let themed = pair(gradient([90, 40, 160], [230, 90, 120]));
    assert!(PAIR.iter().all(|r| themed.at(*r).is_some()));
}

#[test]
fn a_tile_that_left_or_turned_dark_is_noticed() {
    let dark = flat([17, 17, 20]);
    assert_eq!(Paint::new(dark).at(PAIR[0]), None);
    let moved = Paint::new(dark).rounded((140.0, 60.0, 1000.0, 562.0), 8.0, photo(1.0));
    assert_eq!(moved.at(PAIR[0]), None);
    assert_eq!(moved.at(PAIR[1]), None);
    let off = Paint::new(dark)
        .rounded(PAIR[0], 8.0, flat([80, 60, 120]))
        .rounded((290.0, 292.0, 80.0, 80.0), 40.0, photo(1.0));
    assert!(off.at(PAIR[0]).is_some_and(|t| t.camera_off));
}
