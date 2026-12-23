//! The two loops that take the time: a matrix product and a depthwise filter.
//! AVX2 with FMA where the processor has it, plain Rust otherwise.

/// Output channels computed together.
pub const WIDE: usize = 16;

/// `true` if the fast loops may be used.
pub fn fast() -> bool {
    #[cfg(target_arch = "x86_64")]
    {
        is_x86_feature_detected!("avx2") && is_x86_feature_detected!("fma")
    }
    #[cfg(not(target_arch = "x86_64"))]
    false
}

/// Weights `[out][inp]` in panels of `WIDE` outputs: `panel[inp][WIDE]`.
pub fn pack(weights: &[f32], out: usize, inp: usize) -> Vec<f32> {
    let mut packed = vec![0.0; out.div_ceil(WIDE) * WIDE * inp];
    for o in 0..out {
        for i in 0..inp {
            packed[(o / WIDE * inp + i) * WIDE + o % WIDE] = weights[o * inp + i];
        }
    }
    packed
}

/// `y[row][o] = bias[o] + sum(x[row][i] * w[o][i])` for `rows` rows.
pub fn product(fast: bool, x: &[f32], w: &[f32], bias: &[f32], y: &mut [f32], inp: usize) {
    let out = bias.len();
    let rows = x.len() / inp;
    assert!(x.len() == rows * inp && y.len() == rows * out);
    assert!(w.len() == out.div_ceil(WIDE) * WIDE * inp);
    let mut b = [0.0; WIDE];
    for p in 0..out.div_ceil(WIDE) {
        let first = p * WIDE;
        let n = WIDE.min(out - first);
        b[..n].copy_from_slice(&bias[first..first + n]);
        let panel = &w[p * WIDE * inp..][..WIDE * inp];
        let mut row = 0;
        while row < rows {
            let many = (rows - row).min(6);
            let mut acc = [[0.0f32; WIDE]; 6];
            let x = &x[row * inp..][..many * inp];
            #[cfg(target_arch = "x86_64")]
            if fast {
                // SAFETY: AVX2 and FMA were detected; the slices have the lengths used.
                unsafe {
                    match many {
                        6 => avx::block::<6>(x, panel, &b, &mut acc, inp),
                        5 => avx::block::<5>(x, panel, &b, &mut acc, inp),
                        4 => avx::block::<4>(x, panel, &b, &mut acc, inp),
                        3 => avx::block::<3>(x, panel, &b, &mut acc, inp),
                        2 => avx::block::<2>(x, panel, &b, &mut acc, inp),
                        _ => avx::block::<1>(x, panel, &b, &mut acc, inp),
                    }
                }
            } else {
                block(x, panel, &b, &mut acc, inp);
            }
            #[cfg(not(target_arch = "x86_64"))]
            {
                let _ = fast;
                block(x, panel, &b, &mut acc, inp);
            }
            for (r, acc) in acc[..many].iter().enumerate() {
                y[(row + r) * out + first..][..n].copy_from_slice(&acc[..n]);
            }
            row += many;
        }
    }
}

fn block(x: &[f32], panel: &[f32], b: &[f32; WIDE], acc: &mut [[f32; WIDE]; 6], inp: usize) {
    for (x, acc) in x.chunks_exact(inp).zip(acc) {
        *acc = *b;
        for (v, w) in x.iter().zip(panel.as_chunks::<WIDE>().0) {
            for (a, w) in acc.iter_mut().zip(w) {
                *a += v * w;
            }
        }
    }
}

/// One output row of a depthwise filter. `taps` are pairs of a start in `x`
/// and a start in `w`; pixel `i` reads `x` at `start + i * step`.
pub fn depthwise(
    fast: bool,
    x: &[f32],
    w: &[f32],
    bias: &[f32],
    y: &mut [f32],
    taps: &[(usize, usize)],
    step: usize,
) {
    let c = bias.len();
    let pixels = y.len() / c;
    // The furthest places that are read.
    let (far_x, far_w) = taps
        .iter()
        .fold((0, 0), |m, t| (m.0.max(t.0), m.1.max(t.1)));
    assert!(pixels > 0 && far_x + (pixels - 1) * step + c <= x.len() && far_w + c <= w.len());
    #[cfg(target_arch = "x86_64")]
    if fast {
        // SAFETY: AVX2 and FMA were detected; the ranges were checked above.
        return unsafe { avx::depthwise(x, w, bias, y, taps, step) };
    }
    let _ = fast;
    for (i, y) in y.chunks_exact_mut(c).enumerate() {
        y.copy_from_slice(bias);
        for &(at, wt) in taps {
            let (x, w) = (&x[at + i * step..][..c], &w[wt..][..c]);
            for ((y, x), w) in y.iter_mut().zip(x).zip(w) {
                *y += x * w;
            }
        }
    }
}

#[inline(always)]
fn prelu_loop(x: &[f32], alpha: &[f32], y: &mut [f32]) {
    let c = alpha.len();
    for (y, x) in y.chunks_exact_mut(c).zip(x.chunks_exact(c)) {
        for ((y, x), a) in y.iter_mut().zip(x).zip(alpha) {
            *y = x.max(0.0) + a * x.min(0.0);
        }
    }
}

#[inline(always)]
fn add_loop(a: &[f32], b: &[f32], y: &mut [f32]) {
    for ((y, a), b) in y.iter_mut().zip(a).zip(b) {
        *y = a + b;
    }
}

/// Negative values are multiplied by `alpha`, one per channel.
pub fn prelu(fast: bool, x: &[f32], alpha: &[f32], y: &mut [f32]) {
    #[cfg(target_arch = "x86_64")]
    if fast {
        // SAFETY: AVX2 and FMA were detected.
        return unsafe { avx::prelu(x, alpha, y) };
    }
    let _ = fast;
    prelu_loop(x, alpha, y);
}

/// `y = a + b`.
pub fn add(fast: bool, a: &[f32], b: &[f32], y: &mut [f32]) {
    #[cfg(target_arch = "x86_64")]
    if fast {
        // SAFETY: AVX2 and FMA were detected.
        return unsafe { avx::add(a, b, y) };
    }
    let _ = fast;
    add_loop(a, b, y);
}

#[cfg(target_arch = "x86_64")]
mod avx {
    use super::WIDE;
    use std::arch::x86_64::*;

    /// # Safety
    /// AVX2 and FMA. The same loop, compiled for wide registers.
    #[target_feature(enable = "avx2,fma")]
    pub unsafe fn prelu(x: &[f32], alpha: &[f32], y: &mut [f32]) {
        super::prelu_loop(x, alpha, y);
    }

    /// # Safety
    /// AVX2 and FMA.
    #[target_feature(enable = "avx2,fma")]
    pub unsafe fn add(a: &[f32], b: &[f32], y: &mut [f32]) {
        super::add_loop(a, b, y);
    }

    /// # Safety
    /// AVX2 and FMA; `x` holds `R * inp` and `panel` `WIDE * inp` values.
    #[target_feature(enable = "avx2,fma")]
    pub unsafe fn block<const R: usize>(
        x: &[f32],
        panel: &[f32],
        b: &[f32; WIDE],
        acc: &mut [[f32; WIDE]; 6],
        inp: usize,
    ) {
        debug_assert!(x.len() == R * inp && panel.len() == WIDE * inp && R <= 6);
        // SAFETY: all offsets stay below the lengths above.
        unsafe {
            let (x, w) = (x.as_ptr(), panel.as_ptr());
            let mut lo = [_mm256_loadu_ps(b.as_ptr()); R];
            let mut hi = [_mm256_loadu_ps(b.as_ptr().add(8)); R];
            for i in 0..inp {
                let (w0, w1) = (
                    _mm256_loadu_ps(w.add(i * WIDE)),
                    _mm256_loadu_ps(w.add(i * WIDE + 8)),
                );
                for r in 0..R {
                    let v = _mm256_broadcast_ss(&*x.add(r * inp + i));
                    lo[r] = _mm256_fmadd_ps(v, w0, lo[r]);
                    hi[r] = _mm256_fmadd_ps(v, w1, hi[r]);
                }
            }
            for r in 0..R {
                _mm256_storeu_ps(acc[r].as_mut_ptr(), lo[r]);
                _mm256_storeu_ps(acc[r].as_mut_ptr().add(8), hi[r]);
            }
        }
    }

    /// # Safety
    /// AVX2 and FMA; every tap may be read for every pixel and channel.
    #[target_feature(enable = "avx2,fma")]
    pub unsafe fn depthwise(
        x: &[f32],
        w: &[f32],
        bias: &[f32],
        y: &mut [f32],
        taps: &[(usize, usize)],
        step: usize,
    ) {
        let c = bias.len();
        for (i, y) in y.chunks_exact_mut(c).enumerate() {
            let mut k = 0;
            // SAFETY: `k + 8 <= c`, and the caller checked the taps.
            unsafe {
                while k + 8 <= c {
                    let mut sum = _mm256_loadu_ps(bias.as_ptr().add(k));
                    for &(at, wt) in taps {
                        sum = _mm256_fmadd_ps(
                            _mm256_loadu_ps(x.as_ptr().add(at + i * step + k)),
                            _mm256_loadu_ps(w.as_ptr().add(wt + k)),
                            sum,
                        );
                    }
                    _mm256_storeu_ps(y.as_mut_ptr().add(k), sum);
                    k += 8;
                }
            }
            for k in k..c {
                y[k] = taps
                    .iter()
                    .fold(bias[k], |sum, t| sum + x[t.0 + i * step + k] * w[t.1 + k]);
            }
        }
    }
}
