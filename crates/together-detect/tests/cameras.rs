//! People first: which pictures of a call window are cameras. The scenes copy the proportions
//! of a real Discord call (black page, 1280 x 720); nothing is read from or written to disk.

use together_detect::{CameraFinder, Cameras, FrameRef, RegionRect};

const PAINTING: &[u8] = include_bytes!("fixtures/painting_160x180.bgr");
const W: usize = 1280;
const H: usize = 720;
type Rect = (usize, usize, usize, usize);

/// The own camera and, below it, the invitation of an empty call.
const UPPER: Rect = (505, 64, 539, 303);
const LOWER: Rect = (505, 373, 539, 303);

struct Window(Vec<u8>);

impl Window {
    /// Light side panels, a black page.
    fn new() -> Window {
        let mut w = Window(vec![255; W * H * 4]);
        w.fill((0, 0, W, H), |x, y| {
            if x < 270 || y < 21 {
                [244, 243, 243]
            } else {
                [0; 3]
            }
        });
        w
    }

    fn fill(&mut self, r: Rect, ink: impl Fn(usize, usize) -> [u8; 3]) {
        for y in r.1..r.1 + r.3 {
            for x in r.0..r.0 + r.2 {
                self.0[(y * W + x) * 4..][..3].copy_from_slice(&ink(x, y));
            }
        }
    }

    /// Like `fill`, with rounded corners.
    fn tile(&mut self, r: Rect, ink: impl Fn(usize, usize) -> [u8; 3]) {
        let page = self.0.clone();
        self.fill(r, |x, y| {
            let dx = (x - r.0).min(r.0 + r.2 - 1 - x);
            let dy = (y - r.1).min(r.1 + r.3 - 1 - y);
            if dx + dy < 4 {
                let i = (y * W + x) * 4;
                [page[i], page[i + 1], page[i + 2]]
            } else {
                ink(x, y)
            }
        });
    }

    /// The painted face; `light` darkens it.
    fn face(&mut self, x0: usize, y0: usize, width: usize, light: f32) {
        let k = width as f32 / 160.0;
        self.fill((x0, y0, width, (180.0 * k) as usize), |x, y| {
            let at = |v: usize, max: usize| ((v as f32 / k) as usize).min(max);
            let i = (at(y - y0, 179) * 160 + at(x - x0, 159)) * 3;
            std::array::from_fn(|c| (f32::from(PAINTING[i + c]) * light) as u8)
        });
    }

    fn name(&mut self, r: Rect) {
        let at = (r.0 + 14, r.1 + r.3 - 24, 40, 10);
        self.fill(at, |x, y| if (x + y) % 3 == 0 { [230; 3] } else { [90; 3] });
    }

    fn invitation(&mut self, r: Rect) {
        self.tile(r, |x, y| {
            let shade = 1.0 - ((y - r.1) as f32 / 190.0).min(1.0);
            let art = (x as f32 - 770.0).hypot(y as f32 - (r.1 + 110) as f32) < 60.0;
            if art {
                [(x * 7 % 200) as u8 + 40, 90, (y * 5 % 200) as u8 + 40]
            } else {
                [44.0, 14.0, 54.0].map(|v| (v * shade) as u8)
            }
        });
    }

    fn faces(&self) -> usize {
        let mut f = together_detect::FaceFinder::new();
        f.find(&self.0, W as u32, H as u32, W * 4).len()
    }

    fn look(&self, finder: &mut CameraFinder, known: &[RegionRect]) -> Cameras {
        let view = FrameRef {
            width: W as u32,
            height: H as u32,
            stride: W * 4,
            bgra: &self.0,
        };
        finder.look(view, known)
    }
}

fn room(x: usize, y: usize) -> [u8; 3] {
    let shelf = ((x / 37 + y / 29) % 3) * 22;
    [90, 110, 130].map(|v| (v + shelf + (x * 7 + y * 13) % 6) as u8)
}

/// A room lit by the screen only: here and there a little noise, the rest is black.
fn night(x: usize, y: usize) -> [u8; 3] {
    let hash = (x * 73_856_093) ^ (y * 19_349_663);
    if hash.is_multiple_of(23) {
        [2, 1, 2]
    } else {
        [0; 3]
    }
}

fn places(c: &Cameras) -> Vec<[i32; 4]> {
    let px = |v: f32, n: usize| (v * n as f32).round() as i32;
    let one = |r: RegionRect| [px(r.x, W), px(r.y, H), px(r.w, W), px(r.h, H)];
    c.people.iter().map(|t| one(t.region)).collect()
}

fn is_at(name: &str, c: &Cameras, want: &[Rect]) {
    let got = places(c);
    assert_eq!(got.len(), want.len(), "{name}: {got:?}");
    for (g, w) in got.iter().zip(want) {
        let w = [w.0, w.1, w.2, w.3].map(|v| v as i32);
        let off = g.iter().zip(&w).map(|(a, b)| (a - b).abs()).max();
        assert!(off <= Some(3), "{name}: {g:?} is not {w:?}");
    }
}

#[test]
fn a_person_in_the_light_and_not_the_invitation() {
    let mut w = Window::new();
    w.tile(UPPER, room);
    w.face(700, 120, 130, 1.0);
    w.name(UPPER);
    w.invitation(LOWER);
    is_at("light", &w.look(&mut CameraFinder::new(), &[]), &[UPPER]);
}

#[test]
fn a_person_in_a_dark_room_gets_the_whole_picture() {
    let mut finder = CameraFinder::new();
    let mut w = Window::new();
    w.tile(UPPER, night);
    w.face(740, 140, 110, 0.4);
    w.name(UPPER);
    w.invitation(LOWER);
    let first = w.look(&mut finder, &[]);
    is_at("dark", &first, &[UPPER]);
    // The right part is entirely black: the height and the left side tell the rest.
    let mut w = Window::new();
    w.tile(UPPER, |x, y| if x < 860 { night(x, y) } else { [0; 3] });
    w.face(740, 140, 110, 0.4);
    w.name(UPPER);
    is_at("black on the right", &w.look(&mut finder, &[]), &[UPPER]);
    // Looking away: nothing but noise and the name.
    let known: Vec<_> = first.people.iter().map(|t| t.region).collect();
    let mut w = Window::new();
    w.tile(UPPER, night);
    w.name(UPPER);
    is_at("turned away", &w.look(&mut finder, &known), &[UPPER]);
    // Gone.
    assert_eq!(
        places(&Window::new().look(&mut finder, &known)),
        [[0; 4]; 0]
    );
}

#[test]
fn shared_screens_are_not_cameras() {
    let page = |x: usize, y: usize| {
        let text = y % 14 < 7 && !(x / 5 + y / 14).is_multiple_of(3);
        if text {
            [60; 3]
        } else {
            [245; 3]
        }
    };
    // A document; a game with a small face in the corner; a stream that says "live".
    let mut w = Window::new();
    w.tile(UPPER, page);
    w.tile(LOWER, room);
    w.face(515, 383, 30, 1.0);
    assert_eq!(places(&w.look(&mut CameraFinder::new(), &[])), [[0; 4]; 0]);
    let mut w = Window::new();
    w.tile(UPPER, room);
    w.face(700, 120, 130, 1.0);
    w.tile(LOWER, room);
    w.face(700, 430, 130, 1.0);
    w.fill((1002, 380, 32, 14), |x, _| {
        if (1008..1026).contains(&x) && x % 5 == 0 {
            [255; 3]
        } else {
            [66, 63, 242]
        }
    });
    is_at("live", &w.look(&mut CameraFinder::new(), &[]), &[UPPER]);
}

#[test]
fn two_people_one_in_the_dark() {
    let (a, b) = ((290, 200, 480, 270), (778, 200, 480, 270));
    let mut w = Window::new();
    w.tile(a, room);
    w.face(460, 250, 120, 1.0);
    w.tile(b, |x, y| {
        if x > 860 && y < 440 {
            night(x, y)
        } else {
            [0; 3]
        }
    });
    w.face(980, 260, 110, 0.4);
    is_at("both", &w.look(&mut CameraFinder::new(), &[]), &[a, b]);
}

#[test]
fn a_camera_that_is_off_is_blank_and_a_small_grey_box_is_not() {
    let mut w = Window::new();
    w.tile(UPPER, |_, _| [90, 60, 80]);
    let c = w.look(&mut CameraFinder::new(), &[]);
    assert!(c.people.is_empty() && c.blank);
    let mut w = Window::new();
    w.tile((317, 586, 144, 71), |_, _| [120; 3]);
    assert!(!w.look(&mut CameraFinder::new(), &[]).blank);
}

#[test]
fn a_photo_is_not_alive_and_a_camera_is() {
    let mut finder = CameraFinder::new();
    let scene = |x: usize| {
        let mut w = Window::new();
        w.tile(UPPER, room);
        w.face(x, 120, 130, 1.0);
        w
    };
    let alive = |c: &Cameras| c.people.iter().map(|p| p.alive).collect::<Vec<_>>();
    assert_eq!(alive(&scene(700).look(&mut finder, &[])), [false]);
    assert_eq!(alive(&scene(700).look(&mut finder, &[])), [false]);
    let c = scene(703).look(&mut finder, &[]);
    assert_eq!(alive(&c), [true]);
    // The light goes out: too dark to tell, so it counts as alive.
    let known: Vec<_> = c.people.iter().map(|p| p.region).collect();
    let mut w = Window::new();
    w.name(UPPER);
    w.look(&mut finder, &known);
    let c = w.look(&mut finder, &known);
    assert_eq!(alive(&c), [true]);
    assert!(!c.people[0].face);
}

#[test]
fn a_face_on_a_small_picture_of_a_shared_page_is_nobody() {
    const LARGE: Rect = (290, 60, 960, 540);
    let (l, t, w0, h0) = LARGE;
    // A video page: the film on the left, small pictures of other films on the right.
    let mut w = Window::new();
    w.tile(LARGE, room);
    w.face(l + w0 * 76 / 100, t + h0 / 8, w0 * 14 / 100, 1.0);
    assert_eq!(w.faces(), 1, "the network sees it");
    assert_eq!(places(&w.look(&mut CameraFinder::new(), &[])), [[0; 4]; 0]);
    // Somebody just as small, on the sofa in the middle of the picture.
    let mut w = Window::new();
    w.tile(LARGE, room);
    w.face(l + w0 * 43 / 100, t + h0 / 3, w0 * 14 / 100, 1.0);
    is_at("sofa", &w.look(&mut CameraFinder::new(), &[]), &[LARGE]);
    // Somebody near who leans out of the middle.
    let mut w = Window::new();
    w.tile(LARGE, room);
    w.face(l + w0 * 70 / 100, t + h0 / 4, w0 * 26 / 100, 1.0);
    is_at("leaning", &w.look(&mut CameraFinder::new(), &[]), &[LARGE]);
}
