//! Formats of the camera and the conversion of its pictures.

use std::mem::ManuallyDrop;
use windows::core::GUID;
use windows::Win32::Foundation::RECT;
use windows::Win32::Graphics::Gdi::BITMAPINFOHEADER;
use windows::Win32::Media::MediaFoundation::{
    FORMAT_VideoInfo, MEDIATYPE_Video, AM_MEDIA_TYPE, MEDIASUBTYPE_I420, MEDIASUBTYPE_YUY2,
    VIDEOINFOHEADER,
};
use windows::Win32::System::Com::{CoTaskMemAlloc, CoTaskMemFree};

/// The size Together hands its pictures over in, as I420: brightness, then two quarter planes.
pub const WIDTH: usize = 1280;
pub const HEIGHT: usize = 720;
pub const PICTURE: usize = WIDTH * HEIGHT * 3 / 2;

/// 100 ns units for 30 frames a second, the rate of the camera.
pub const FRAME: i64 = 333_333;
const SLOWEST: i64 = 10_000_000;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Format {
    pub planar: bool,
    /// 1 = full size, 2 = half of it.
    pub part: usize,
}

/// What the camera offers, best first.
pub const FORMATS: [Format; 4] = [
    // What programs work with inside; the others cost a conversion here and one there.
    Format {
        planar: true,
        part: 1,
    },
    Format {
        planar: false,
        part: 1,
    },
    Format {
        planar: true,
        part: 2,
    },
    Format {
        planar: false,
        part: 2,
    },
];

impl Format {
    pub fn size(self) -> (usize, usize) {
        (WIDTH / self.part, HEIGHT / self.part)
    }

    pub fn bytes(self) -> usize {
        let (w, h) = self.size();
        w * h * if self.planar { 3 } else { 4 } / 2
    }

    fn subtype(self) -> GUID {
        if self.planar {
            MEDIASUBTYPE_I420
        } else {
            MEDIASUBTYPE_YUY2
        }
    }

    pub fn header(self, frame: i64) -> VIDEOINFOHEADER {
        let (w, h) = self.size();
        let all = RECT {
            left: 0,
            top: 0,
            right: w as i32,
            bottom: h as i32,
        };
        VIDEOINFOHEADER {
            rcSource: all,
            rcTarget: all,
            dwBitRate: (self.bytes() as i64 * 8 * 10_000_000 / frame.max(1)) as u32,
            dwBitErrorRate: 0,
            AvgTimePerFrame: frame,
            bmiHeader: BITMAPINFOHEADER {
                biSize: size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: w as i32,
                biHeight: h as i32,
                biPlanes: 1,
                biBitCount: if self.planar { 12 } else { 16 },
                biCompression: self.subtype().data1,
                biSizeImage: self.bytes() as u32,
                ..Default::default()
            },
        }
    }

    /// A media type whose memory belongs to whoever gets it ([`free`]).
    pub fn describe(self, frame: i64) -> AM_MEDIA_TYPE {
        let size = size_of::<VIDEOINFOHEADER>();
        // SAFETY: the memory is checked and large enough for the header.
        let block = unsafe {
            let p = CoTaskMemAlloc(size).cast::<VIDEOINFOHEADER>();
            if !p.is_null() {
                p.write_unaligned(self.header(frame));
            }
            p
        };
        AM_MEDIA_TYPE {
            majortype: MEDIATYPE_Video,
            subtype: self.subtype(),
            bFixedSizeSamples: true.into(),
            bTemporalCompression: false.into(),
            lSampleSize: self.bytes() as u32,
            formattype: FORMAT_VideoInfo,
            pUnk: ManuallyDrop::new(None),
            cbFormat: if block.is_null() { 0 } else { size as u32 },
            pbFormat: block.cast(),
        }
    }

    /// Which of our formats a program asks for, and its time per frame.
    ///
    /// # Safety
    /// `t` is null or a media type whose format block has the size it says.
    pub unsafe fn wanted(t: *const AM_MEDIA_TYPE) -> Option<(Format, i64)> {
        // SAFETY: as promised by the caller; the block is only read if it is large enough.
        let (kind, h) = unsafe {
            let t = t.as_ref()?;
            let fits = t.majortype == MEDIATYPE_Video
                && t.formattype == FORMAT_VideoInfo
                && t.cbFormat as usize >= size_of::<VIDEOINFOHEADER>()
                && !t.pbFormat.is_null();
            if !fits {
                return None;
            }
            let h = t.pbFormat.cast::<VIDEOINFOHEADER>().read_unaligned();
            (t.subtype, h)
        };
        let size = (h.bmiHeader.biWidth, h.bmiHeader.biHeight.abs());
        let f = FORMATS.into_iter().find(|f| {
            let (w, h) = f.size();
            f.subtype() == kind && size == (w as i32, h as i32)
        })?;
        let frame = match h.AvgTimePerFrame {
            0 => FRAME,
            t => t.clamp(FRAME, SLOWEST),
        };
        Some((f, frame))
    }

    /// `picture` as this format; `out` has [`Format::bytes`] bytes.
    pub fn convert(self, picture: &[u8], out: &mut [u8]) {
        let (w, h) = self.size();
        let (light, colour) = picture.split_at(WIDTH * HEIGHT);
        let (blue, red) = colour.split_at(WIDTH * HEIGHT / 4);
        let k = self.part;
        // The average of the k x k points a point of the smaller picture stands for.
        let mean = |plane: &[u8], width: usize, x: usize, y: usize| -> u8 {
            if k == 1 {
                return plane[y * width + x];
            }
            let at = |i: usize, j: usize| u32::from(plane[(y * k + j) * width + x * k + i]);
            ((at(0, 0) + at(1, 0) + at(0, 1) + at(1, 1) + 2) / 4) as u8
        };
        if self.planar {
            if k == 1 {
                return out.copy_from_slice(picture);
            }
            let (ol, oc) = out.split_at_mut(w * h);
            let (ob, or) = oc.split_at_mut(w * h / 4);
            for (i, o) in ol.iter_mut().enumerate() {
                *o = mean(light, WIDTH, i % w, i / w);
            }
            for (i, (b, r)) in ob.iter_mut().zip(or).enumerate() {
                let (x, y) = (i % (w / 2), i / (w / 2));
                (*b, *r) = (mean(blue, WIDTH / 2, x, y), mean(red, WIDTH / 2, x, y));
            }
            return;
        }
        if k == 1 {
            for (y, row) in out.chunks_exact_mut(w * 2).enumerate().take(h) {
                let half = y / 2 * w / 2;
                let light = light[y * w..][..w].as_chunks::<2>().0;
                let colour = blue[half..][..w / 2].iter().zip(&red[half..][..w / 2]);
                let points = light.iter().zip(colour);
                for (p, (l, (b, r))) in row.as_chunks_mut::<4>().0.iter_mut().zip(points) {
                    *p = [l[0], *b, l[1], *r];
                }
            }
            return;
        }
        for (y, row) in out.chunks_exact_mut(w * 2).enumerate().take(h) {
            for (x, p) in row.as_chunks_mut::<4>().0.iter_mut().enumerate() {
                *p = [
                    mean(light, WIDTH, x * 2, y),
                    mean(blue, WIDTH / 2, x, y / 2),
                    mean(light, WIDTH, x * 2 + 1, y),
                    mean(red, WIDTH / 2, x, y / 2),
                ];
            }
        }
    }
}

/// What a program allocated or got from us with [`Format::describe`].
///
/// # Safety
/// `t` was filled by [`Format::describe`] and is not used any more.
pub unsafe fn free(t: &mut AM_MEDIA_TYPE) {
    // SAFETY: as promised by the caller.
    unsafe {
        CoTaskMemFree(Some(t.pbFormat.cast()));
        ManuallyDrop::drop(&mut t.pUnk);
    }
    t.pUnk = ManuallyDrop::new(None);
    t.pbFormat = std::ptr::null_mut();
    t.cbFormat = 0;
}

/// Shown while Together does not run: two empty cards on a dark ground.
pub fn placeholder() -> Vec<u8> {
    let mut p = vec![128u8; PICTURE];
    p[..WIDTH * HEIGHT].fill(30);
    for (left, top) in [(380usize, 270usize), (680, 330)] {
        let (w, h, r) = (220i32, 130i32, 26i32);
        for y in 0..h {
            for x in 0..w {
                let (dx, dy) = (x - x.clamp(r, w - 1 - r), y - y.clamp(r, h - 1 - r));
                if dx * dx + dy * dy <= r * r {
                    p[(top + y as usize) * WIDTH + left + x as usize] = 96;
                }
            }
        }
    }
    p
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Brightness grows to the right, blue downwards, red is constant.
    fn picture() -> Vec<u8> {
        let mut p = Vec::with_capacity(PICTURE);
        p.extend((0..WIDTH * HEIGHT).map(|i| (i % WIDTH / 8) as u8));
        p.extend((0..WIDTH * HEIGHT / 4).map(|i| (i / (WIDTH / 2) / 2) as u8));
        p.resize(PICTURE, 200);
        p
    }

    #[test]
    fn every_format_shows_the_same_picture() {
        for f in FORMATS {
            let mut out = vec![0; f.bytes()];
            f.convert(&picture(), &mut out);
            let (w, h) = f.size();
            let (x, y) = (w / 2, h / 2);
            let (light, blue, red) = if f.planar {
                let c = w * h + y / 2 * w / 2 + x / 2;
                (out[y * w + x], out[c], out[c + w * h / 4])
            } else {
                let p = &out[(y * w + x) * 2..][..4];
                (p[0], p[1], p[3])
            };
            assert!(light.abs_diff(80) <= 1, "{f:?} {light}");
            assert!(blue.abs_diff(90) <= 1, "{f:?} {blue}");
            assert_eq!(red, 200);
        }
    }

    #[test]
    #[ignore = "a measurement; run in release"]
    fn time_of_a_picture() {
        let p = picture();
        for f in FORMATS {
            let mut out = vec![0; f.bytes()];
            let t = std::time::Instant::now();
            (0..100).for_each(|_| f.convert(&p, &mut out));
            eprintln!("{f:?}: {:.2} ms", t.elapsed().as_secs_f64() * 10.0);
        }
    }

    #[test]
    fn a_description_is_understood_again() {
        for f in FORMATS {
            let mut t = f.describe(FRAME * 2);
            // SAFETY: our own media type.
            unsafe {
                assert_eq!(Format::wanted(&t), Some((f, FRAME * 2)));
                t.cbFormat = 10;
                assert_eq!(Format::wanted(&t), None);
                free(&mut t);
                assert_eq!(Format::wanted(&t), None);
                assert_eq!(Format::wanted(std::ptr::null()), None);
            }
        }
        assert_eq!(placeholder().len(), PICTURE);
    }
}
