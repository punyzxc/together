//! Cameras of people: first the face, then the picture around it.
//!
//! A call window is full of rectangles that are not cameras: invitations,
//! shared screens, avatars. And a camera in a dark room has no visible
//! rectangle at all. A face is there in both cases, so it decides. The picture
//! around it is, in this order, a tile with visible edges, the area that is not
//! exactly the colour of the page, or one large picture between panels.

use std::collections::HashMap;

use together_core::RegionRect;

use crate::picture::Edges;
use crate::prep::frame_valid;
use crate::{find_tiles, tile_at, FaceBox, FaceFinder, FrameRef, PictureFinder};

/// Blank lines that separate a picture from its neighbours, for 1280 pixels.
const GAP: usize = 3;
/// Width of a face in its camera picture. Smaller: somebody inside a shared
/// screen; larger: not a whole face.
const FACE: std::ops::RangeInclusive<f32> = 0.06..=0.9;
/// From this width on somebody sits in front of the camera, wherever that is in the picture.
const NEAR: f32 = 0.1;
/// Shape of camera tiles.
const WIDE: f32 = 16.0 / 9.0;
/// Smallest share of the window for a tile that shows a call without a camera.
const BLANK_SHARE: f32 = 0.03;

/// One camera.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Camera {
    /// Place in the frame, normalized.
    pub region: RegionRect,
    /// A face was seen in this look; otherwise it is there only because it was
    /// there before.
    pub face: bool,
    /// The picture changes, or it is too dark to tell. A photo does not.
    pub alive: bool,
}

/// What one look at a call window shows.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Cameras {
    /// Cameras of people, sorted top to bottom, then left to right.
    pub people: Vec<Camera>,
    /// There is a tile without a picture: a camera that is off or paused.
    pub blank: bool,
}

/// Finds cameras; keeps the face network and what is needed to see movement.
#[derive(Default)]
pub struct CameraFinder {
    faces: FaceFinder,
    pictures: PictureFinder,
    half: Vec<u8>,
    /// Every fourth pixel of the last frame in both directions.
    last: Vec<[u8; 3]>,
}

fn centre_inside(face: &FaceBox, e: &Edges) -> bool {
    let (x, y) = (face.x + face.width / 2.0, face.y + face.height / 2.0);
    (e.l as f32..e.r as f32).contains(&x) && (e.t as f32..e.b as f32).contains(&y)
}

/// Is this the picture of the camera of the person with this face? `all` are the faces of the
/// whole window.
fn fits(face: &FaceBox, e: &Edges, all: &[FaceBox]) -> bool {
    let width = (e.r - e.l).max(1) as f32;
    let share = face.width / width;
    if !centre_inside(face, e) || !FACE.contains(&share) {
        return false;
    }
    if share >= NEAR {
        return true;
    }
    // Far away: on the sofa in the middle, and not one of the small pictures of a page that
    // somebody shows on a shared screen.
    let middle = (face.x + face.width / 2.0 - e.l as f32) / width;
    (middle - 0.5).abs() <= 0.2 && all.iter().filter(|f| centre_inside(f, e)).count() == 1
}

fn edges(r: RegionRect, w: usize, h: usize) -> Edges {
    let px = |v: f32, max: usize| ((v * max as f32).round() as usize).min(max);
    Edges {
        l: px(r.x, w),
        t: px(r.y, h),
        r: px(r.x + r.w, w),
        b: px(r.y + r.h, h),
    }
}

fn region(e: &Edges, w: usize, h: usize) -> Option<RegionRect> {
    let (w, h) = (w as f32, h as f32);
    let size = ((e.r - e.l) as f32 / w, (e.b - e.t) as f32 / h);
    RegionRect::new(e.l as f32 / w, e.t as f32 / h, size.0, size.1).ok()
}

/// The page behind the tiles: everything that has not exactly its colour is lit.
struct Page<'a> {
    f: FrameRef<'a>,
    colour: [u8; 3],
}

impl Page<'_> {
    fn lit(&self, x: usize, y: usize) -> bool {
        let i = y * self.f.stride + x * 4;
        self.f.bgra[i..i + 3] != self.colour
    }

    /// Number of lit pixels in a box.
    fn count(&self, e: &Edges) -> usize {
        (e.t..e.b)
            .map(|y| (e.l..e.r).filter(|&x| self.lit(x, y)).count())
            .sum()
    }

    /// Is there nothing but page right around the box?
    fn alone(&self, e: &Edges) -> bool {
        let (w, h) = (self.f.width as usize, self.f.height as usize);
        if e.l < GAP || e.t < GAP || e.r + GAP > w || e.b + GAP > h {
            return false;
        }
        let around = Edges {
            l: e.l - GAP,
            t: e.t - GAP,
            r: e.r + GAP,
            b: e.b + GAP,
        };
        // The outermost line of a tile may be blurred by scaling.
        let own = Edges {
            l: e.l - 1,
            t: e.t - 1,
            r: e.r + 1,
            b: e.b + 1,
        };
        let lines = 2 * (e.r - e.l + e.b - e.t);
        (self.count(&around) - self.count(&own)) * 200 <= lines
    }

    /// Grows a box over lit pixels until `GAP` blank lines surround it.
    fn grow(&self, seed: Edges) -> Option<Edges> {
        let (w, h) = (self.f.width as usize, self.f.height as usize);
        let mut e = seed;
        loop {
            let before = e;
            let column = |x: usize, e: &Edges| (e.t..e.b).any(|y| self.lit(x, y));
            let row = |y: usize, e: &Edges| (e.l..e.r).any(|x| self.lit(x, y));
            while let Some(x) = (e.l.saturating_sub(GAP)..e.l).find(|&x| column(x, &e)) {
                e.l = x;
            }
            while let Some(x) = (e.r..(e.r + GAP).min(w)).rev().find(|&x| column(x, &e)) {
                e.r = x + 1;
            }
            while let Some(y) = (e.t.saturating_sub(GAP)..e.t).find(|&y| row(y, &e)) {
                e.t = y;
            }
            while let Some(y) = (e.b..(e.b + GAP).min(h)).rev().find(|&y| row(y, &e)) {
                e.b = y + 1;
            }
            if e.l == 0 || e.t == 0 || e.r == w || e.b == h {
                return None; // not a tile on this page
            }
            if e == before {
                return Some(e);
            }
        }
    }

    /// The camera around a face. `known` are places where one was before,
    /// `peers` other tiles: all tiles of a call have one size.
    fn camera(&self, face: &FaceBox, known: &[Edges], peers: &[Edges]) -> Option<Edges> {
        let (w, h) = (self.f.width as usize, self.f.height as usize);
        let clip = |v: f32, max: usize| v.clamp(1.0, max as f32 - 1.0) as usize;
        let seed = Edges {
            l: clip(face.x, w),
            t: clip(face.y, h),
            r: clip(face.x + face.width, w),
            b: clip(face.y + face.height, h),
        };
        if seed.r <= seed.l || seed.b <= seed.t {
            return None;
        }
        let e = self.grow(seed)?;
        let holds = |k: &Edges| {
            k.l <= e.l + 2 && k.t <= e.t + 2 && k.r + 2 >= e.r && k.b + 2 >= e.b && self.alone(k)
        };
        // Dark edges come and go: a place that still fits is kept as it was.
        if let Some(k) = known.iter().find(|k| holds(k)) {
            return Some(*k);
        }
        let (ew, eh) = (e.r - e.l, e.b - e.t);
        let aspect = ew as f32 / eh as f32;
        if (WIDE - 0.08..=WIDE + 0.08).contains(&aspect) && self.alone(&e) {
            return Some(e);
        }
        // Part of the picture is as black as the page. Its other sides give the size.
        let mut guesses: Vec<Edges> = Vec::new();
        let mut guess = |l: isize, t: isize, gw: usize, gh: usize| {
            if l >= 0 && t >= 0 && l as usize + gw <= w && t as usize + gh <= h {
                let (l, t) = (l as usize, t as usize);
                guesses.push(Edges {
                    l,
                    t,
                    r: l + gw,
                    b: t + gh,
                });
            }
        };
        let (l, t) = (e.l as isize, e.t as isize);
        for p in peers {
            let (pw, ph) = (p.r - p.l, p.b - p.t);
            for gap in GAP..=GAP * 4 {
                let (dx, dy) = ((pw + gap) as isize, (ph + gap) as isize);
                for (x, y) in [(0, -dy), (0, dy), (-dx, 0), (dx, 0)] {
                    guess(p.l as isize + x, p.t as isize + y, pw, ph);
                }
            }
        }
        if aspect < WIDE {
            let gw = (eh as f32 * WIDE).round() as usize;
            let spare = (gw - ew.min(gw)) as isize;
            for x in [0, spare, spare / 2] {
                guess(l - x, t, gw, eh);
            }
        } else {
            let gh = (ew as f32 / WIDE).round() as usize;
            let spare = (gh - eh.min(gh)) as isize;
            for y in [0, spare, spare / 2] {
                guess(l, t - y, ew, gh);
            }
        }
        // The right one leaves no stray light just outside and holds the most inside.
        guesses
            .into_iter()
            .filter(holds)
            .rev()
            .max_by_key(|g| self.count(g))
    }
}

/// Colours that could be the page: exact, frequent ones.
fn pages(f: &FrameRef<'_>) -> Vec<[u8; 3]> {
    let mut count: HashMap<[u8; 3], usize> = HashMap::new();
    let mut n = 0;
    for y in (0..f.height as usize).step_by(4) {
        for x in (0..f.width as usize).step_by(4) {
            let i = y * f.stride + x * 4;
            *count
                .entry([f.bgra[i], f.bgra[i + 1], f.bgra[i + 2]])
                .or_default() += 1;
            n += 1;
        }
    }
    let mut v: Vec<_> = count.into_iter().filter(|(_, c)| c * 20 >= n).collect();
    v.sort_by_key(|(colour, c)| (std::cmp::Reverse(*c), *colour));
    v.into_iter().take(3).map(|(colour, _)| colour).collect()
}

/// Does the tile carry the red "live" sign of a shared screen in an upper corner?
fn is_shared(f: &FrameRef<'_>, e: &Edges) -> bool {
    let (w, h) = (e.r - e.l, e.b - e.t);
    let (mut l, mut r, mut t, mut b, mut n) = (usize::MAX, 0, usize::MAX, 0, 0);
    for y in e.t..e.t + h / 5 {
        for x in (e.l..e.l + w / 4).chain(e.r - w / 4..e.r) {
            let i = y * f.stride + x * 4;
            let (blue, green, red) = (f.bgra[i], f.bgra[i + 1], f.bgra[i + 2]);
            // Exactly flat, unlike anything a camera sees.
            let flat = f.bgra[i..i + 3] == f.bgra[i + 4..i + 7];
            if flat && red > 200 && green < 80 && blue < 90 {
                (l, r, t, b, n) = (l.min(x), r.max(x), t.min(y), b.max(y), n + 1);
            }
        }
    }
    if n < 40 {
        return false;
    }
    let (sw, sh) = (r - l + 1, b - t + 1);
    n * 100 >= sw * sh * 35 && (1.2..=5.0).contains(&(sw as f32 / sh as f32)) && sw * 4 < w
}

impl CameraFinder {
    /// New finder; the network is built on the first use.
    pub fn new() -> Self {
        Self::default()
    }

    /// Forgets the last frame: the next one comes from another window.
    pub fn reset(&mut self) {
        self.pictures = PictureFinder::new();
        self.last.clear();
    }

    /// The network, for looking at a single tile.
    pub fn faces(&mut self) -> &mut FaceFinder {
        &mut self.faces
    }

    /// Faces of the whole window. Half the size is enough for most and four
    /// times faster; small ones get the full size.
    fn all_faces(&mut self, f: &FrameRef<'_>) -> Vec<FaceBox> {
        let (hw, hh) = (f.width as usize / 2, f.height as usize / 2);
        self.half.clear();
        self.half.reserve(hw * hh * 4);
        for y in 0..hh {
            let (a, b) = (y * 2 * f.stride, (y * 2 + 1) * f.stride);
            for x in 0..hw {
                for c in 0..4 {
                    let i = x * 8 + c;
                    let sum: u32 = [a + i, a + i + 4, b + i, b + i + 4]
                        .iter()
                        .map(|&i| u32::from(f.bgra[i]))
                        .sum();
                    self.half.push((sum / 4) as u8);
                }
            }
        }
        let half = self.faces.find(&self.half, hw as u32, hh as u32, hw * 4);
        if !half.is_empty() {
            let twice = |b: FaceBox| FaceBox {
                x: b.x * 2.0,
                y: b.y * 2.0,
                width: b.width * 2.0,
                height: b.height * 2.0,
            };
            return half.into_iter().map(|f| twice(f.bbox)).collect();
        }
        let full = self.faces.find(f.bgra, f.width, f.height, f.stride);
        full.into_iter().map(|f| f.bbox).collect()
    }

    /// People in this frame. `known` are the pictures of the last look: they
    /// stay while they are there, also when somebody turns away.
    pub fn look(&mut self, f: FrameRef<'_>, known: &[RegionRect]) -> Cameras {
        if f.width < 64 || f.height < 64 || !frame_valid(&f) {
            return Cameras::default();
        }
        let (w, h) = (f.width as usize, f.height as usize);
        let tiles = find_tiles(f);
        let blank = tiles
            .iter()
            .any(|t| t.camera_off && t.region.w * t.region.h >= BLANK_SHARE);
        let boxes: Vec<Edges> = tiles.iter().map(|t| edges(t.region, w, h)).collect();
        let before: Vec<Edges> = known.iter().map(|r| edges(*r, w, h)).collect();
        let faces = self.all_faces(&f);
        let pages: Vec<Page> = pages(&f)
            .into_iter()
            .map(|colour| Page { f, colour })
            .collect();
        let mut found: Vec<Edges> = Vec::new();
        let mut open: Vec<FaceBox> = Vec::new();
        for face in &faces {
            if found.iter().any(|e| centre_inside(face, e)) {
                continue;
            }
            // Edges that can be seen are more exact than those that are worked out.
            let tile = tiles.iter().zip(&boxes);
            let tile = tile.filter(|(t, e)| !t.camera_off && centre_inside(face, e));
            if let Some((_, e)) = tile.min_by_key(|(_, e)| (e.r - e.l) * (e.b - e.t)) {
                if fits(face, e, &faces) && !is_shared(&f, e) {
                    found.push(*e);
                }
                continue;
            }
            let dark = pages
                .iter()
                .filter_map(|p| p.camera(face, &before, &boxes))
                .min_by_key(|e| (e.r - e.l) * (e.b - e.t));
            match dark {
                Some(e) if fits(face, &e, &faces) && !is_shared(&f, &e) => found.push(e),
                Some(_) => {}
                None => open.push(*face),
            }
        }
        for r in self.pictures.around_faces(f, &open) {
            let e = edges(r, w, h);
            if open.iter().any(|face| fits(face, &e, &faces)) && !is_shared(&f, &e) {
                found.push(e);
            }
        }
        let step = 4;
        let columns = w.div_ceil(step);
        let now: Vec<[u8; 3]> = (0..h)
            .step_by(step)
            .flat_map(|y| (0..w).step_by(step).map(move |x| y * f.stride + x * 4))
            .map(|i| [f.bgra[i], f.bgra[i + 1], f.bgra[i + 2]])
            .collect();
        let old = std::mem::replace(&mut self.last, now);
        let alive = |e: &Edges| -> bool {
            if old.len() != self.last.len() {
                return false; // nothing to compare with
            }
            let (mut changed, mut black, mut n) = (0, 0, 0);
            for y in e.t.div_ceil(step)..e.b.div_ceil(step) {
                for x in e.l.div_ceil(step)..e.r.div_ceil(step) {
                    let i = y * columns + x;
                    changed += usize::from(old[i] != self.last[i]);
                    black += usize::from(self.last[i].iter().all(|v| *v <= 2));
                    n += 1;
                }
            }
            changed >= 8 || black * 100 >= n * 95
        };
        let mut people: Vec<Camera> = Vec::new();
        for e in &found {
            // Exactly the old place, unless it really moved.
            let near = |k: &&Edges| {
                k.l.abs_diff(e.l).max(k.t.abs_diff(e.t)) <= 2
                    && k.r.abs_diff(e.r).max(k.b.abs_diff(e.b)) <= 2
            };
            let old = before.iter().position(|k| near(&k)).map(|i| known[i]);
            if let Some(region) = old.or_else(|| region(e, w, h)) {
                people.push(Camera {
                    region,
                    face: true,
                    alive: alive(e),
                });
            }
        }
        // Whoever was there and looks away or is half covered by a menu.
        for (r, k) in known.iter().zip(&before) {
            let taken = |e: &Edges| e.l < k.r && k.l < e.r && e.t < k.b && k.t < e.b;
            if found.iter().any(taken) || k.r < k.l + 30 || k.b < k.t + 30 {
                continue;
            }
            let still = |p: &Page| p.alone(k) && p.count(k) > 0;
            let there = match tile_at(f, *r) {
                Some(t) => !t.camera_off,
                None => pages.iter().any(still),
            };
            // Another tile in its place: the call was rearranged.
            let inner = |e: &Edges| {
                let inside = e.l + 4 >= k.l && e.t + 4 >= k.t && e.r <= k.r + 4 && e.b <= k.b + 4;
                let same = e.l.abs_diff(k.l) <= 4 && e.r.abs_diff(k.r) <= 4;
                inside && !same
            };
            if there && !boxes.iter().any(inner) {
                people.push(Camera {
                    region: *r,
                    face: false,
                    alive: alive(k),
                });
            }
        }
        people.sort_by(|a, b| {
            let row = |t: &Camera| ((t.region.y + t.region.h / 2.0) * 8.0) as i32;
            (row(a), a.region.x)
                .partial_cmp(&(row(b), b.region.x))
                .unwrap_or(std::cmp::Ordering::Equal)
        });
        Cameras { people, blank }
    }
}
