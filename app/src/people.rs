//! Follows the camera tiles of a call from one look to the next, so a person keeps the same
//! card while the call window is resized, rearranged or a camera blinks out for a moment.

use together_core::RegionRect;
use together_detect::Tile;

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
    seen: u8,
    missed: u8,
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
                seen: SIGHTINGS,
                missed: 0,
            })
            .collect();
    }

    /// Takes the tiles of a new look; tiles come in reading order.
    pub fn update(&mut self, tiles: &[Tile]) {
        let mut tiles: Vec<RegionRect> = tiles
            .iter()
            .filter(|t| !t.camera_off)
            .map(|t| t.region)
            .collect();
        tiles.truncate(MAX_PEOPLE);
        let mut tile_of: Vec<Option<RegionRect>> = vec![None; self.0.len()];
        // The same place first, best overlap first.
        let mut pairs: Vec<(f32, usize, usize)> = Vec::new();
        for (p, person) in self.0.iter().enumerate() {
            for (t, tile) in tiles.iter().enumerate() {
                let o = overlap(person.region, *tile);
                if o > 0.3 {
                    pairs.push((o, p, t));
                }
            }
        }
        pairs.sort_by(|a, b| b.0.total_cmp(&a.0));
        let mut used = vec![false; tiles.len()];
        for (_, p, t) in pairs {
            if tile_of[p].is_none() && !used[t] {
                tile_of[p] = Some(tiles[t]);
                used[t] = true;
            }
        }
        // The rest moved: the call was rearranged, reading order stays.
        let mut rest: std::collections::VecDeque<RegionRect> = tiles
            .iter()
            .zip(&used)
            .filter(|(_, u)| !**u)
            .map(|(t, _)| *t)
            .collect();
        for slot in tile_of.iter_mut().filter(|t| t.is_none()) {
            *slot = rest.pop_front();
        }
        for (p, tile) in self.0.iter_mut().zip(tile_of) {
            match tile {
                Some(region) => {
                    p.region = region;
                    p.seen = p.seen.saturating_add(1);
                    p.missed = 0;
                }
                None => p.missed += 1,
            }
        }
        self.0
            .retain(|p| p.missed < if p.confirmed() { MISSES } else { 1 });
        for region in rest {
            let free = (0..MAX_PEOPLE).find(|s| self.0.iter().all(|p| p.slot != *s));
            if let Some(slot) = free {
                self.0.push(Person {
                    slot,
                    region,
                    seen: 1,
                    missed: 0,
                });
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tile(x: f32, y: f32, w: f32, off: bool) -> Tile {
        Tile {
            region: RegionRect::new(x, y, w, w).unwrap(),
            confidence: 0.9,
            camera_off: off,
        }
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
}
