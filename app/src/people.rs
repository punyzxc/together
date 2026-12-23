//! Follows the camera tiles of a call from one look to the next, so a person keeps the same
//! card while the call window is resized, rearranged or a camera blinks out for a moment.

use together_core::RegionRect;
use together_detect::{FrameRef, Tile};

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
pub struct People(Vec<Person>);

fn overlap(a: RegionRect, b: RegionRect) -> f32 {
    let w = (a.x + a.w).min(b.x + b.w) - a.x.max(b.x);
    let h = (a.y + a.h).min(b.y + b.h) - a.y.max(b.y);
    if w <= 0.0 || h <= 0.0 {
        return 0.0;
    }
    w * h / (a.w * a.h + b.w * b.h - w * h)
}

impl People {
    /// The people who have a card now.
    pub fn shown(&self) -> impl Iterator<Item = &Person> {
        self.0.iter().filter(|p| p.confirmed())
    }

    pub fn is_empty(&self) -> bool {
        self.shown().next().is_none()
    }

    /// True while something is about to appear or disappear: look again soon.
    pub fn unsettled(&self) -> bool {
        self.0.iter().any(|p| !p.confirmed() || p.missed > 0)
    }

    pub fn clear(&mut self) {
        self.0.clear();
    }

    /// Regions marked by hand: taken as they are.
    pub fn set_fixed(&mut self, regions: &[RegionRect]) {
        self.0 = regions
            .iter()
            .take(MAX_PEOPLE)
            .enumerate()
            .map(|(slot, &region)| Person {
                slot,
                region,
                print: Print::default(),
                seen: SIGHTINGS,
                missed: 0,
            })
            .collect();
    }

    /// Takes the tiles of a new look with their prints; tiles come in reading order.
    pub fn update(&mut self, tiles: &[(Tile, Print)]) {
        let tiles: Vec<(RegionRect, Print)> = tiles
            .iter()
            .filter(|(t, _)| !t.camera_off)
            .map(|(t, p)| (t.region, *p))
            .take(MAX_PEOPLE)
            .collect();
        let matched = self.pair(&tiles);
        let mut used = vec![false; tiles.len()];
        for (p, tile) in self.0.iter_mut().zip(matched) {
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
        self.0
            .retain(|p| p.missed < if p.confirmed() { MISSES } else { 1 });
        for ((region, print), _) in tiles.into_iter().zip(used).filter(|(_, used)| !used) {
            let free = (0..MAX_PEOPLE).find(|s| self.0.iter().all(|p| p.slot != *s));
            if let Some(slot) = free {
                self.0.push(Person {
                    slot,
                    region,
                    print,
                    seen: 1,
                    missed: 0,
                });
            }
        }
    }

    /// Which tile belongs to which person.
    fn pair(&self, tiles: &[(RegionRect, Print)]) -> Vec<Option<usize>> {
        let over = |p: usize, t: usize| overlap(self.0[p].region, tiles[t].0);
        let far = |p: usize, t: usize| difference(&self.0[p].print, &tiles[t].1);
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
        let mut pairs: Vec<(f32, usize, usize)> = (0..self.0.len())
            .flat_map(|p| (0..tiles).map(move |t| (p, t)))
            .map(|(p, t)| (cost(p, t), p, t))
            .collect();
        pairs.sort_by(|a, b| a.0.total_cmp(&b.0).then((a.1, a.2).cmp(&(b.1, b.2))));
        let mut out = vec![None; self.0.len()];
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
