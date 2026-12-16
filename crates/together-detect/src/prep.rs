//! Frame preparation: luma conversion and fit into the 320x180 analysis box.

use crate::FrameRef;

/// Analysis box width.
pub(crate) const FIT_W: usize = 320;
/// Analysis box height.
pub(crate) const FIT_H: usize = 180;

/// `Y=(77R+150G+29B)>>8`, range 0..=255.
pub(crate) fn luma(b: u8, g: u8, r: u8) -> u8 {
    ((77 * u32::from(r) + 150 * u32::from(g) + 29 * u32::from(b)) >> 8) as u8
}

/// True when the buffer really holds `height` rows of `width` BGRA pixels.
pub(crate) fn frame_valid(f: &FrameRef<'_>) -> bool {
    let (w, h) = (f.width as usize, f.height as usize);
    if w == 0 || h == 0 {
        return false;
    }
    let row = match w.checked_mul(4) {
        Some(v) => v,
        None => return false,
    };
    if f.stride < row {
        return false;
    }
    match (h - 1)
        .checked_mul(f.stride)
        .and_then(|v| v.checked_add(row))
    {
        Some(need) => f.bgra.len() >= need,
        None => false,
    }
}

/// Size of the frame fitted into 320x180 keeping the aspect ratio.
pub(crate) fn fit_size(w: u32, h: u32) -> (usize, usize) {
    let scale = (FIT_W as f64 / f64::from(w)).min(FIT_H as f64 / f64::from(h));
    let fw = ((f64::from(w) * scale).round() as usize).clamp(1, FIT_W);
    let fh = ((f64::from(h) * scale).round() as usize).clamp(1, FIT_H);
    (fw, fh)
}

/// Luma image of the frame fitted to `fw` x `fh` by box averaging.
/// Letterbox margins are not materialized: the result is the content only.
pub(crate) fn downscale(f: &FrameRef<'_>, fw: usize, fh: usize) -> Vec<u8> {
    let (w, h) = (f.width as usize, f.height as usize);
    let px = |x: usize, y: usize| -> u32 {
        let i = y * f.stride + x * 4;
        u32::from(luma(f.bgra[i], f.bgra[i + 1], f.bgra[i + 2]))
    };
    let mut out = vec![0u8; fw * fh];
    if w == fw && h == fh {
        for y in 0..h {
            for x in 0..w {
                out[y * fw + x] = px(x, y) as u8;
            }
        }
        return out;
    }
    let xr: Vec<(usize, usize)> = (0..fw)
        .map(|i| {
            let a = i * w / fw;
            (a, ((i + 1) * w / fw).max(a + 1).min(w))
        })
        .collect();
    for j in 0..fh {
        let y0 = j * h / fh;
        let y1 = ((j + 1) * h / fh).max(y0 + 1).min(h);
        for (i, &(x0, x1)) in xr.iter().enumerate() {
            let mut sum = 0u32;
            for y in y0..y1 {
                for x in x0..x1 {
                    sum += px(x, y);
                }
            }
            let n = ((y1 - y0) * (x1 - x0)) as u32;
            out[j * fw + i] = ((sum + n / 2) / n) as u8;
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn luma_matches_formula() {
        assert_eq!(luma(0, 0, 0), 0);
        assert_eq!(luma(255, 255, 255), 255);
        // bgr order: b=26, g=22, r=20 -> (1540+3300+754)>>8 = 21
        assert_eq!(luma(26, 22, 20), 21);
        assert_eq!(luma(0, 0, 255), ((77u32 * 255) >> 8) as u8);
    }

    #[test]
    fn fit_keeps_aspect_and_rounds() {
        assert_eq!(fit_size(320, 180), (320, 180));
        assert_eq!(fit_size(640, 360), (320, 180));
        assert_eq!(fit_size(1920, 1080), (320, 180));
        assert_eq!(fit_size(1000, 1000), (180, 180));
        assert_eq!(fit_size(400, 100), (320, 80));
    }

    #[test]
    fn downscale_averages_blocks() {
        // 4x2 frame, left half white, right half black, fitted to 2x1.
        let mut data = vec![0u8; 4 * 2 * 4];
        for y in 0..2 {
            for x in 0..2 {
                let i = (y * 4 + x) * 4;
                data[i..i + 4].copy_from_slice(&[255, 255, 255, 255]);
            }
        }
        let f = FrameRef {
            width: 4,
            height: 2,
            stride: 16,
            bgra: &data,
        };
        let out = downscale(&f, 2, 1);
        assert_eq!(out, vec![255, 0]);
    }

    #[test]
    fn invalid_buffers_are_rejected() {
        let data = [0u8; 16];
        assert!(!frame_valid(&FrameRef {
            width: 0,
            height: 0,
            stride: 0,
            bgra: &[]
        }));
        assert!(!frame_valid(&FrameRef {
            width: 2,
            height: 2,
            stride: 4,
            bgra: &data
        }));
        assert!(!frame_valid(&FrameRef {
            width: 2,
            height: 3,
            stride: 8,
            bgra: &data
        }));
        assert!(frame_valid(&FrameRef {
            width: 2,
            height: 2,
            stride: 8,
            bgra: &data
        }));
    }
}
