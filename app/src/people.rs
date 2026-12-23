//! Follows the camera tiles of a call from one look to the next, so a person keeps the same
//! card while the call window is resized, rearranged or a camera blinks out for a moment.

use together_core::RegionRect;
use together_detect::{find_tiles, tile_at, FaceFinder, FrameRef, PictureFinder, Tile};

/// Most cards at once.
pub const MAX_PEOPLE: usize = 6;
/// Looks a tile may be missing before its card goes away.
const MISSES: u8 = 3;
/// Looks a new tile must be seen before it gets a card (filters menus and pictures).
const SIGHTINGS: u8 = 2;

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Person {
    /// Stable number: decides the look and the place of the card.
    pub slot: usize,
    pub region: RegionRect,
    print: Print,
    plain: f32,
    seen: u8,
    missed: u8,
}

/// Mean colours of a coarse grid over a tile. Rooms differ, so this tells people apart when the
/// call puts them in other places.
const COLS: usize = 6;
const ROWS: usize = 4;
pub type Print = [[u8; 3]; COLS * ROWS];

/// Difference of two prints that is certainly not noise or a person moving about.
const TELLING: f32 = 12.0;
/// Difference to the last look after which a picture is another one.
const OTHER: f32 = 25.0;
/// With less of the window covered by tiles, one large picture may be there too.
const LITTLE: f32 = 0.25;

/// The print of `region` in the picture of the call window.
pub fn print(img: &FrameRef<'_>, region: RegionRect) -> Print {
    let mut out = [[0; 3]; COLS * ROWS];
    // Edges are left out: outlines light up around whoever speaks.
    let at = |start: f32, len: f32, i: usize, n: usize, side: u32| {
        let v = (start + len * (0.08 + 0.84 * i as f32 / n as f32)) * side as f32;
        (v as usize).min(side as usize - 1)
    };
    for (i, cell) in out.iter_mut().enumerate() {
        let (c, r) = (i % COLS, i / COLS);
        let (x0, x1) = (
            at(region.x, region.w, c, COLS, img.width),
            at(region.x, region.w, c + 1, COLS, img.width),
        );
        let (y0, y1) = (
            at(region.y, region.h, r, ROWS, img.height),
            at(region.y, region.h, r + 1, ROWS, img.height),
        );
        let (mut sum, mut n) = ([0u32; 3], 0);
        for y in (y0..=y1).step_by(3) {
            for x in (x0..=x1).step_by(3) {
                let p = &img.bgra[y * img.stride + x * 4..][..3];
                for (s, v) in sum.iter_mut().zip(p) {
                    *s += u32::from(*v);
                }
                n += 1;
            }
        }
        *cell = sum.map(|s| (s / n) as u8);
    }
    out
}

/// Share of the most frequent colour in `region`: high for a chat, low for a camera.
fn plain(img: &FrameRef<'_>, region: RegionRect) -> f32 {
    let mut count = std::collections::HashMap::<[u8; 3], u32>::new();
    let to = |v: f32, side: u32| (v * side as f32) as usize;
    let mut n = 0;
    for y in (to(region.y, img.height)..to(region.y + region.h, img.height)).step_by(6) {
        for x in (to(region.x, img.width)..to(region.x + region.w, img.width)).step_by(6) {
            let p = &img.bgra[y * img.stride + x * 4..];
            *count.entry([p[0] / 8, p[1] / 8, p[2] / 8]).or_default() += 1;
            n += 1;
        }
    }
    count.values().copied().max().unwrap_or(0) as f32 / n.max(1) as f32
}

fn difference(a: &Print, b: &Print) -> f32 {
    let one = |(a, b): (&u8, &u8)| u32::from(a.abs_diff(*b));
    let sum: u32 = a.as_flattened().iter().zip(b.as_flattened()).map(one).sum();
    sum as f32 / (COLS * ROWS * 3) as f32
}

impl Person {
    fn confirmed(&self) -> bool {
        self.seen >= SIGHTINGS
    }
}

#[derive(Debug, Default)]
pub struct People {
    list: Vec<Person>,
    /// The last look showed a tile without a picture: camera off, or not drawn now.
    blank: bool,
}

fn overlap(a: RegionRect, b: RegionRect) -> f32 {
    let w = (a.x + a.w).min(b.x + b.w) - a.x.max(b.x);
    let h = (a.y + a.h).min(b.y + b.h) - a.y.max(b.y);
    if w <= 0.0 || h <= 0.0 {
        return 0.0;
    }
    w * h / (a.w * a.h + b.w * b.h - w * h)
}

/// Share of `a` covered by `b`.
fn inside(a: RegionRect, b: RegionRect) -> f32 {
    let w = (a.x + a.w).min(b.x + b.w) - a.x.max(b.x);
    let h = (a.y + a.h).min(b.y + b.h) - a.y.max(b.y);
    w.max(0.0) * h.max(0.0) / (a.w * a.h)
}

impl People {
    /// The people who have a card now.
    pub fn shown(&self) -> impl Iterator<Item = &Person> {
        self.list.iter().filter(|p| p.confirmed())
    }

    pub fn is_empty(&self) -> bool {
        self.shown().next().is_none()
    }

    /// Is there a call in the window, as far as can be seen?
    pub fn in_call(&self) -> bool {
        !self.list.is_empty() || self.blank
    }

    /// True while something is about to appear or disappear: look again soon.
    pub fn unsettled(&self) -> bool {
        self.list.iter().any(|p| !p.confirmed() || p.missed > 0)
    }

    pub fn clear(&mut self) {
        self.list.clear();
        self.blank = false;
    }

    /// Regions marked by hand: taken as they are.
    pub fn set_fixed(&mut self, regions: &[RegionRect]) {
        self.list = regions
            .iter()
            .take(MAX_PEOPLE)
            .enumerate()
            .map(|(slot, &region)| Person {
                slot,
                region,
                print: Print::default(),
                plain: 0.0,
                seen: SIGHTINGS,
                missed: 0,
            })
            .collect();
    }

    /// Looks at a new picture of the call window.
    pub fn look(
        &mut self,
        view: &FrameRef<'_>,
        pictures: &mut PictureFinder,
        faces: &mut FaceFinder,
    ) {
        let mut tiles = find_tiles(*view);
        // Controls or a menu may cover the edge of a tile: whoever was there stays.
        for p in self.list.iter().filter(|p| p.confirmed()) {
            let taken = tiles
                .iter()
                .any(|t| overlap(t.region, p.region) > 0.3 || inside(t.region, p.region) > 0.5);
            if taken {
                continue;
            }
            let Some(t) = tile_at(*view, p.region) else {
                continue;
            };
            // Something else may have opened in the same place, a chat for example.
            if difference(&print(view, p.region), &p.print) < OTHER
                && plain(view, p.region) < (p.plain + 0.15).max(0.5)
            {
                tiles.push(t);
            }
        }
        self.blank = tiles.iter().any(|t| t.camera_off);
        let covered: f32 = tiles.iter().map(|t| t.region.w * t.region.h).sum();
        if covered < LITTLE {
            for region in pictures.find(*view, faces) {
                tiles.retain(|t| inside(t.region, region) < 0.5);
                tiles.push(Tile {
                    region,
                    confidence: 0.5,
                    camera_off: false,
                });
            }
        }
        let tiles: Vec<_> = tiles
            .into_iter()
            .map(|t| (t, print(view, t.region)))
            .collect();
        self.update(&tiles);
        for p in self.list.iter_mut().filter(|p| p.missed == 0) {
            p.plain = plain(view, p.region);
        }
    }

    /// Takes the tiles of a new look with their prints; tiles come in reading order.
    fn update(&mut self, tiles: &[(Tile, Print)]) {
        let tiles: Vec<(RegionRect, Print)> = tiles
            .iter()
            .filter(|(t, _)| !t.camera_off)
            .map(|(t, p)| (t.region, *p))
            .take(MAX_PEOPLE)
            .collect();
        let matched = self.pair(&tiles);
        let mut used = vec![false; tiles.len()];
        for (p, tile) in self.list.iter_mut().zip(matched) {
            match tile {
                Some(t) => {
                    used[t] = true;
                    (p.region, p.print) = tiles[t];
                    p.seen = p.seen.saturating_add(1);
                    p.missed = 0;
                }
                None => p.missed += 1,
            }
        }
        self.list
            .retain(|p| p.missed < if p.confirmed() { MISSES } else { 1 });
        for ((region, print), _) in tiles.into_iter().zip(used).filter(|(_, used)| !used) {
            let free = (0..MAX_PEOPLE).find(|s| self.list.iter().all(|p| p.slot != *s));
            if let Some(slot) = free {
                self.list.push(Person {
                    slot,
                    region,
                    print,
                    plain: 0.0,
                    seen: 1,
                    missed: 0,
                });
            }
        }
    }

    /// Which tile belongs to which person.
    fn pair(&self, tiles: &[(RegionRect, Print)]) -> Vec<Option<usize>> {
        let over = |p: usize, t: usize| overlap(self.list[p].region, tiles[t].0);
        let far = |p: usize, t: usize| difference(&self.list[p].print, &tiles[t].1);
        // By place: the best overlap first, whoever moved keeps the reading order.
        let by_place = self.greedy(tiles.len(), |p, t| {
            let o = over(p, t);
            if o > 0.3 {
                -o
            } else {
                0.0
            }
        });
        // By picture; people who look the same are told apart by place.
        let by_print = self.greedy(tiles.len(), |p, t| {
            (far(p, t) / 4.0).round() - over(p, t) * 0.5
        });
        let total = |m: &[Option<usize>]| -> f32 {
            let one = |(p, t): (usize, &Option<usize>)| t.map_or(0.0, |t| far(p, t));
            m.iter().enumerate().map(one).sum()
        };
        if total(&by_place) > total(&by_print) + TELLING {
            by_print
        } else {
            by_place
        }
    }

    /// Pairs people and tiles, the cheapest pair first.
    fn greedy(&self, tiles: usize, cost: impl Fn(usize, usize) -> f32) -> Vec<Option<usize>> {
        let mut pairs: Vec<(f32, usize, usize)> = (0..self.list.len())
            .flat_map(|p| (0..tiles).map(move |t| (p, t)))
            .map(|(p, t)| (cost(p, t), p, t))
            .collect();
        pairs.sort_by(|a, b| a.0.total_cmp(&b.0).then((a.1, a.2).cmp(&(b.1, b.2))));
        let mut out = vec![None; self.list.len()];
        let mut used = vec![false; tiles];
        for (_, p, t) in pairs {
            if out[p].is_none() && !used[t] {
                out[p] = Some(t);
                used[t] = true;
            }
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tile(x: f32, y: f32, w: f32, off: bool) -> (Tile, Print) {
        let tile = Tile {
            region: RegionRect::new(x, y, w, w).unwrap(),
            confidence: 0.9,
            camera_off: off,
        };
        (tile, Print::default())
    }
    /// A tile showing a room of this brightness.
    fn room(x: f32, y: f32, w: f32, light: u8) -> (Tile, Print) {
        (tile(x, y, w, false).0, [[light; 3]; COLS * ROWS])
    }
    fn shown(p: &People) -> Vec<(usize, f32)> {
        p.shown().map(|p| (p.slot, p.region.x)).collect()
    }

    #[test]
    fn a_tile_needs_two_looks_and_survives_two_misses() {
        let mut p = People::default();
        let two = [tile(0.0, 0.2, 0.4, false), tile(0.5, 0.2, 0.4, false)];
        p.update(&two);
        assert!(p.is_empty() && p.unsettled());
        p.update(&two);
        assert_eq!(shown(&p), [(0, 0.0), (1, 0.5)]);
        assert!(!p.unsettled());
        p.update(&two[1..]);
        p.update(&two[1..]);
        assert_eq!(shown(&p).len(), 2);
        p.update(&two[1..]);
        assert_eq!(shown(&p), [(1, 0.5)]);
        // Back again: the same slot, so the same look and place.
        p.update(&two);
        p.update(&two);
        let mut s = shown(&p);
        s.sort_by_key(|p| p.0);
        assert_eq!(s, [(0, 0.0), (1, 0.5)]);
    }

    #[test]
    fn a_rearranged_call_keeps_the_people() {
        let mut p = People::default();
        for _ in 0..2 {
            p.update(&[tile(0.0, 0.0, 0.3, false), tile(0.35, 0.0, 0.3, false)]);
        }
        p.update(&[tile(0.2, 0.5, 0.2, false), tile(0.75, 0.5, 0.2, false)]);
        assert_eq!(shown(&p), [(0, 0.2), (1, 0.75)]);
    }

    #[test]
    fn a_camera_turned_off_and_a_single_flash_get_no_card() {
        let mut p = People::default();
        for _ in 0..3 {
            p.update(&[tile(0.0, 0.0, 0.3, true)]);
        }
        p.update(&[tile(0.5, 0.0, 0.3, false)]);
        p.update(&[]);
        assert!(p.is_empty() && !p.unsettled());
    }

    #[test]
    fn whoever_stays_keeps_the_card_when_the_other_leaves() {
        let mut p = People::default();
        for _ in 0..2 {
            p.update(&[room(0.0, 0.2, 0.45, 80), room(0.5, 0.2, 0.45, 150)]);
        }
        // The first one left; the second now fills the window, over both old places.
        for _ in 0..3 {
            p.update(&[room(0.1, 0.05, 0.8, 145)]);
        }
        assert_eq!(shown(&p), [(1, 0.1)]);
    }

    #[test]
    fn people_who_swap_places_keep_their_cards() {
        let mut p = People::default();
        for _ in 0..2 {
            p.update(&[room(0.0, 0.2, 0.45, 80), room(0.5, 0.2, 0.45, 150)]);
        }
        p.update(&[room(0.0, 0.2, 0.45, 152), room(0.5, 0.2, 0.45, 77)]);
        assert_eq!(shown(&p), [(0, 0.5), (1, 0.0)]);
    }

    const W: usize = 640;
    const H: usize = 360;

    /// Looks at a window drawn by `ink`.
    fn look(p: &mut People, ink: impl Fn(usize, usize) -> [u8; 3]) {
        let bgra: Vec<u8> = (0..W * H)
            .flat_map(|i| {
                let [b, g, r] = ink(i % W, i / W);
                [b, g, r, 255]
            })
            .collect();
        let view = FrameRef {
            width: W as u32,
            height: H as u32,
            stride: W * 4,
            bgra: &bgra,
        };
        let (mut pictures, mut faces) = (PictureFinder::new(), FaceFinder::new());
        p.look(&view, &mut pictures, &mut faces);
    }

    fn camera(x: usize, y: usize) -> [u8; 3] {
        [
            60 + (x % 90) as u8,
            70 + (y % 80) as u8,
            120 + ((x + y) % 50) as u8,
        ]
    }

    /// Two cameras on a plain background, 300 x 168 each.
    fn call(x: usize, y: usize) -> [u8; 3] {
        let (u, v) = (x % 320, y.wrapping_sub(96));
        let corner =
            u.wrapping_sub(10).min(309usize.wrapping_sub(u)) + v.min(167usize.wrapping_sub(v));
        if (10..310).contains(&u) && v < 168 && corner >= 6 {
            camera(x, y)
        } else {
            [20, 17, 17]
        }
    }

    #[test]
    fn controls_over_a_tile_do_not_take_the_card_away() {
        let mut p = People::default();
        look(&mut p, call);
        look(&mut p, call);
        assert_eq!(shown(&p).len(), 2);
        for _ in 0..6 {
            // A bar over the lower edge of both.
            look(&mut p, |x, y| {
                if (200..440).contains(&x) && (240..290).contains(&y) {
                    [70, 62, 60]
                } else {
                    call(x, y)
                }
            });
            assert_eq!(shown(&p).len(), 2);
            assert!(!p.unsettled());
        }
        // The camera under the bar is turned off.
        for _ in 0..3 {
            look(&mut p, |x, y| match call(x, y) {
                [20, 17, 17] => [20, 17, 17],
                _ if x < 320 => [90, 60, 80],
                c => c,
            });
        }
        assert_eq!(shown(&p).len(), 1);
    }

    #[test]
    fn a_chat_in_the_place_of_a_picture_gets_no_card() {
        let panel = |x: usize, y: usize| x < 160 || y < 24;
        let mut p = People::default();
        p.set_fixed(&[RegionRect::new(0.25, 24.0 / 360.0, 0.75, 336.0 / 360.0).unwrap()]);
        // Mean colours of `camera`, as if it had been looked at before.
        p.list[0].print = [[104, 109, 144]; COLS * ROWS];
        let picture = |x, y| {
            if panel(x, y) {
                [49, 45, 43]
            } else {
                camera(x, y)
            }
        };
        for _ in 0..5 {
            look(&mut p, picture);
        }
        assert_eq!(shown(&p).len(), 1, "a picture between panels stays");
        for _ in 0..3 {
            look(&mut p, |x, y| match (panel(x, y), y % 40 < 8 && x < 500) {
                (true, _) => [49, 45, 43],
                (_, true) => [220, 220, 220],
                _ => [62, 56, 54],
            });
        }
        assert!(p.is_empty());
    }

    #[test]
    fn the_print_reads_the_right_part_of_the_picture() {
        let (w, h) = (120u32, 60u32);
        let bgra: Vec<u8> = (0..w * h)
            .flat_map(|i| {
                if i % w < 60 {
                    [10, 20, 30, 255]
                } else {
                    [200, 100, 50, 255]
                }
            })
            .collect();
        let img = FrameRef {
            width: w,
            height: h,
            stride: w as usize * 4,
            bgra: &bgra,
        };
        let at = |x| print(&img, RegionRect::new(x, 0.0, 0.5, 1.0).unwrap());
        assert_eq!(at(0.0), [[10, 20, 30]; COLS * ROWS]);
        assert_eq!(at(0.5), [[200, 100, 50]; COLS * ROWS]);
        assert!(difference(&at(0.0), &at(0.5)) > TELLING);
    }
}
