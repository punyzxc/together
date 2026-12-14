//! Known test pattern: a 16-cell binary strip that encodes a frame counter, drawn at
//! fixed *normalized* positions so it survives source resizes.
//!
//! Cell layout (MSB first): `1, 0, c11..c0 (12-bit counter), parity, 1`. The fixed markers and
//! the parity bit make random content (black, dimmed, wrong crop) fail to decode.

use together_core::{ContentSize, RegionRect};
use together_overlay::Readback;

pub const CELLS: usize = 16;

/// Background colour bars, 0xRRGGBB.
pub const BARS: [u32; 8] = [
    0xFFFFFF, 0xFFFF00, 0x00FFFF, 0x00FF00, 0xFF00FF, 0xFF0000, 0x0000FF, 0x808080,
];

/// Normalized rectangle of a strip inside the source content.
#[derive(Clone, Copy)]
pub struct Strip {
    pub x0: f32,
    pub x1: f32,
    pub y0: f32,
    pub y1: f32,
}

pub const STRIP_A: Strip = Strip {
    x0: 0.06,
    x1: 0.46,
    y0: 0.16,
    y1: 0.24,
};
pub const STRIP_B: Strip = Strip {
    x0: 0.54,
    x1: 0.94,
    y0: 0.56,
    y1: 0.66,
};

/// Regions the cards show; each contains one strip centred in it.
pub fn region_a() -> RegionRect {
    RegionRect {
        x: 0.02,
        y: 0.10,
        w: 0.48,
        h: 0.20,
    }
}

pub fn region_b() -> RegionRect {
    RegionRect {
        x: 0.50,
        y: 0.50,
        w: 0.48,
        h: 0.22,
    }
}

pub fn encode(counter: u32) -> [bool; CELLS] {
    let c = counter & 0xFFF;
    let mut bits = [false; CELLS];
    bits[0] = true;
    bits[1] = false;
    for i in 0..12 {
        bits[2 + i] = (c >> (11 - i)) & 1 == 1;
    }
    bits[14] = c.count_ones() % 2 == 1;
    bits[15] = true;
    bits
}

pub fn decode_bits(bits: &[bool; CELLS]) -> Option<u32> {
    if !bits[0] || bits[1] || !bits[15] {
        return None;
    }
    let mut c = 0u32;
    for b in &bits[2..14] {
        c = (c << 1) | u32::from(*b);
    }
    (bits[14] == (c.count_ones() % 2 == 1)).then_some(c)
}

/// Decodes the counter shown on a card from its back-buffer readback.
///
/// `region` is the card's region and `content` the current source content size (the same
/// inputs the renderer used), so the mapping is exact including pixel rounding.
pub fn decode_card(
    img: &Readback,
    region: RegionRect,
    content: ContentSize,
    strip: Strip,
) -> Option<u32> {
    let crop = region.to_pixels(content)?;
    let (cw, ch) = (content.width as f32, content.height as f32);
    let yc = (strip.y0 + strip.y1) * 0.5 * ch;
    let v = (yc - crop.y as f32) / crop.height as f32;
    let mut bits = [false; CELLS];
    for (i, bit) in bits.iter_mut().enumerate() {
        let xc = (strip.x0 + (strip.x1 - strip.x0) * (i as f32 + 0.5) / CELLS as f32) * cw;
        let u = (xc - crop.x as f32) / crop.width as f32;
        if !(0.0..1.0).contains(&u) || !(0.0..1.0).contains(&v) {
            return None;
        }
        let px = img.pixel(
            (u * img.width as f32) as u32,
            (v * img.height as f32) as u32,
        );
        if px[3] < 250 {
            return None; // outside the shape mask
        }
        *bit = px[1] > 128;
    }
    decode_bits(&bits)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trip() {
        for c in 0..4096u32 {
            assert_eq!(decode_bits(&encode(c)), Some(c));
        }
    }

    #[test]
    fn rejects_garbage() {
        assert_eq!(decode_bits(&[false; CELLS]), None);
        let mut b = encode(77);
        b[14] = !b[14];
        assert_eq!(decode_bits(&b), None);
    }

    #[test]
    fn strips_inside_regions() {
        for (s, r) in [(STRIP_A, region_a()), (STRIP_B, region_b())] {
            assert!(s.x0 >= r.x && s.x1 <= r.x + r.w && s.y0 >= r.y && s.y1 <= r.y + r.h);
        }
    }
}
