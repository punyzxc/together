//! Runs the two face networks. Supports exactly the operations they contain.

use super::flat::Table;
use super::kernels;

/// A constant or a value that is computed.
struct Value {
    shape: Vec<usize>,
    fixed: Option<Vec<f32>>,
    ints: Vec<i32>,
}

impl Value {
    fn len(&self) -> usize {
        self.shape.iter().product()
    }
}

enum Op {
    Conv {
        weights: Vec<f32>,
        bias: Vec<f32>,
        window: Window,
        relu: Relu,
    },
    Depthwise {
        weights: Vec<f32>,
        bias: Vec<f32>,
        window: Window,
        relu: Relu,
    },
    MaxPool(Window),
    Prelu(Vec<f32>),
    Pad(Vec<usize>),
    Two(Pair, Relu),
    One(fn(f32) -> f32),
    /// Sum over the marked axes; `true` for the mean.
    Reduce(Vec<bool>, bool),
    Transpose(Vec<usize>),
    /// Begin and stride per axis.
    Slice(Vec<(usize, usize)>),
    Concat(usize),
    Same,
}

#[derive(Clone, Copy)]
enum Pair {
    Add,
    Sub,
    Mul,
    Div,
    SquaredDifference,
}

impl Pair {
    /// `f` in one call per operation, so that the compiler can use wide registers.
    fn each(self, y: &mut [f32], a: &[f32], b: &[f32]) {
        fn all(y: &mut [f32], a: &[f32], b: &[f32], f: impl Fn(f32, f32) -> f32) {
            for ((y, a), b) in y.iter_mut().zip(a).zip(b) {
                *y = f(*a, *b);
            }
        }
        match self {
            Pair::Add => all(y, a, b, |a, b| a + b),
            Pair::Sub => all(y, a, b, |a, b| a - b),
            Pair::Mul => all(y, a, b, |a, b| a * b),
            Pair::Div => all(y, a, b, |a, b| a / b),
            Pair::SquaredDifference => all(y, a, b, |a, b| (a - b) * (a - b)),
        }
    }
}

#[derive(Clone, Copy)]
struct Window {
    size: (usize, usize),
    stride: (usize, usize),
    /// Lines added above and left.
    pad: (usize, usize),
}

#[derive(Clone, Copy, PartialEq)]
enum Relu {
    No,
    Zero,
    Six,
}

impl Relu {
    fn new(code: u8) -> Relu {
        match code {
            0 => Relu::No,
            1 => Relu::Zero,
            3 => Relu::Six,
            c => panic!("activation {c}"),
        }
    }

    fn apply(self, y: &mut [f32]) {
        match self {
            Relu::No => {}
            Relu::Zero => y.iter_mut().for_each(|v| *v = v.max(0.0)),
            Relu::Six => y.iter_mut().for_each(|v| *v = v.clamp(0.0, 6.0)),
        }
    }
}

struct Step {
    op: Op,
    inputs: Vec<usize>,
    output: usize,
    /// Values nobody needs after this step.
    done: Vec<usize>,
}

pub struct Net {
    values: Vec<Value>,
    steps: Vec<Step>,
    input: usize,
    outputs: Vec<usize>,
    /// Computed values share buffers; who gets which is decided once, when the network is
    /// loaded, so running it never needs more memory.
    buffers: Vec<Vec<f32>>,
    buffer_of: Vec<usize>,
    scratch: Vec<f32>,
    fast: bool,
}

fn half(v: u16) -> f32 {
    let (sign, exp, frac) = (
        u32::from(v >> 15),
        u32::from(v >> 10 & 31),
        u32::from(v & 1023),
    );
    let bits = match (exp, frac) {
        (0, 0) => sign << 31,
        (0, f) => {
            let v = f as f32 / 16_777_216.0;
            return if sign == 1 { -v } else { v };
        }
        (31, f) => sign << 31 | 255 << 23 | f << 13,
        (e, f) => sign << 31 | (e + 112) << 23 | f << 13,
    };
    f32::from_bits(bits)
}

/// Lines added before the picture so that `SAME` padding is centred.
fn before(same: bool, inp: usize, out: usize, size: usize, stride: usize) -> usize {
    if same {
        ((out - 1) * stride + size).saturating_sub(inp) / 2
    } else {
        0
    }
}

impl Net {
    pub fn load(file: &[u8]) -> Net {
        let model = Table::root(file);
        let graph = model.tables(2)[0];
        let buffers = model.tables(4);
        let codes: Vec<i32> = model
            .tables(1)
            .iter()
            .map(|c| c.int(3).max(i32::from(c.byte(0) as i8)))
            .collect();
        let mut values: Vec<Value> = graph
            .tables(0)
            .iter()
            .map(|t| {
                let raw = buffers[t.int(2) as usize].bytes(0);
                let shape = t.ints(0).iter().map(|v| *v as usize).collect();
                let (mut fixed, mut ints) = (None, Vec::new());
                if !raw.is_empty() {
                    match t.byte(1) {
                        0 => {
                            let v = raw.as_chunks::<4>().0.iter();
                            fixed = Some(v.map(|b| f32::from_le_bytes(*b)).collect());
                        }
                        1 => {
                            let v = raw.as_chunks::<2>().0.iter();
                            fixed = Some(v.map(|b| half(u16::from_le_bytes(*b))).collect());
                        }
                        2 => {
                            let v = raw.as_chunks::<4>().0.iter();
                            ints = v.map(|b| i32::from_le_bytes(*b)).collect();
                        }
                        c => panic!("type {c}"),
                    }
                }
                Value { shape, fixed, ints }
            })
            .collect();
        let mut steps = Vec::new();
        for o in graph.tables(3) {
            let code = codes[o.int(0) as usize];
            let inputs: Vec<usize> = o.ints(1).iter().map(|v| *v as usize).collect();
            let output = o.ints(2)[0] as usize;
            // Weights are stored with half precision and only unpacked.
            if code == 6 {
                values[output].fixed = values[inputs[0]].fixed.take();
                continue;
            }
            let opt = o.table(4);
            let byte = |n: usize| opt.map_or(0, |t| t.byte(n));
            let int = |n: usize| opt.map_or(0, |t| t.int(n) as usize);
            let shape = |i: usize| values[inputs[i]].shape.clone();
            let to = values[output].shape.clone();
            let window = |size: (usize, usize)| {
                let s = shape(0);
                let stride = (int(2), int(1));
                let same = byte(0) == 0;
                Window {
                    size,
                    stride,
                    pad: (
                        before(same, s[1], to[1], size.0, stride.0),
                        before(same, s[2], to[2], size.1, stride.1),
                    ),
                }
            };
            let fixed = |i: usize| values[inputs[i]].fixed.clone().expect("constant");
            let ints = |i: usize| values[inputs[i]].ints.clone();
            let bias = |n: usize| match inputs.get(2) {
                Some(&b) => values[b].fixed.clone().expect("constant"),
                None => vec![0.0; n],
            };
            let op = match code {
                0 => Op::Two(Pair::Add, Relu::new(byte(0))),
                2 => {
                    let axis = opt.map_or(0, |t| t.int(0));
                    Op::Concat(axis.rem_euclid(to.len() as i32) as usize)
                }
                3 => {
                    let w = shape(1);
                    Op::Conv {
                        weights: kernels::pack(&fixed(1), w[0], w[1] * w[2] * w[3]),
                        bias: bias(w[0]),
                        window: window((w[1], w[2])),
                        relu: Relu::new(byte(3)),
                    }
                }
                4 => {
                    let w = shape(1);
                    Op::Depthwise {
                        weights: fixed(1),
                        bias: bias(w[3]),
                        window: window((w[1], w[2])),
                        relu: Relu::new(byte(4)),
                    }
                }
                14 => Op::One(|v| 1.0 / (1.0 + (-v).exp())),
                17 => Op::MaxPool(window((int(4), int(3)))),
                18 => Op::Two(Pair::Mul, Relu::new(byte(0))),
                22 => Op::Same,
                34 => Op::Pad(ints(1).iter().map(|v| *v as usize).collect()),
                39 => Op::Transpose(ints(1).iter().map(|v| *v as usize).collect()),
                40 | 74 => {
                    let n = shape(0).len();
                    let mut axes = vec![false; n];
                    for a in ints(1) {
                        axes[a.rem_euclid(n as i32) as usize] = true;
                    }
                    Op::Reduce(axes, code == 40)
                }
                41 => Op::Two(Pair::Sub, Relu::new(byte(0))),
                42 => Op::Two(Pair::Div, Relu::new(byte(0))),
                45 => {
                    let (begin, stride) = (ints(1), ints(3));
                    let mask = int(0);
                    let from = |i: usize| {
                        let b = if mask >> i & 1 == 1 { 0 } else { begin[i] };
                        b.rem_euclid(shape(0)[i] as i32) as usize
                    };
                    Op::Slice(
                        (0..begin.len())
                            .map(|i| (from(i), stride[i] as usize))
                            .collect(),
                    )
                }
                54 => Op::Prelu(fixed(1)),
                59 => Op::One(|v| -v),
                75 => Op::One(f32::sqrt),
                76 => Op::One(|v| 1.0 / v.sqrt()),
                99 => Op::Two(Pair::SquaredDifference, Relu::No),
                c => panic!("operation {c}"),
            };
            steps.push(Step {
                op,
                inputs,
                output,
                done: Vec::new(),
            });
        }
        let outputs: Vec<usize> = graph.ints(2).iter().map(|v| *v as usize).collect();
        // Weights now live in the steps; small constants of additions stay.
        let mut used = vec![false; values.len()];
        for s in &steps {
            let n = match s.op {
                Op::Two(..) | Op::Concat(_) => s.inputs.len(),
                _ => 1,
            };
            s.inputs[..n].iter().for_each(|&i| used[i] = true);
        }
        for (v, used) in values.iter_mut().zip(used) {
            if !used {
                v.fixed = None;
            }
        }
        let mut last = vec![0; values.len()];
        for (n, s) in steps.iter().enumerate() {
            s.inputs.iter().for_each(|&i| last[i] = n);
        }
        for (i, n) in last.into_iter().enumerate() {
            if n > 0 && values[i].fixed.is_none() && !outputs.contains(&i) {
                steps[n].done.push(i);
            }
        }
        let (sizes, buffer_of) = share_buffers(&values, &steps, graph.ints(1)[0] as usize);
        Net {
            buffers: sizes.into_iter().map(|n| vec![0.0; n]).collect(),
            buffer_of,
            input: graph.ints(1)[0] as usize,
            values,
            steps,
            outputs,
            scratch: Vec::new(),
            fast: kernels::fast(),
        }
    }

    /// Computes the outputs for `input`.
    pub fn run(&mut self, input: &[f32]) {
        self.buffers[self.buffer_of[self.input]][..input.len()].copy_from_slice(input);
        for s in &self.steps {
            let own = self.buffer_of[s.output];
            // Taken out while it is written; no input of this step lives in it.
            let mut buffer = std::mem::take(&mut self.buffers[own]);
            let y = &mut buffer[..self.values[s.output].len()];
            let get = |i: usize| {
                let id = s.inputs[i];
                let v = &self.values[id];
                (
                    v.fixed
                        .as_deref()
                        .unwrap_or_else(|| &self.buffers[self.buffer_of[id]][..v.len()]),
                    v.shape.as_slice(),
                )
            };
            let to = self.values[s.output].shape.as_slice();
            match &s.op {
                Op::Conv {
                    weights,
                    bias,
                    window,
                    relu,
                } => {
                    let (x, from) = get(0);
                    conv(
                        self.fast,
                        (x, from),
                        weights,
                        bias,
                        (y, to),
                        *window,
                        &mut self.scratch,
                    );
                    relu.apply(y);
                }
                Op::Depthwise {
                    weights,
                    bias,
                    window,
                    relu,
                } => {
                    let (x, from) = get(0);
                    let from = (from[1], from[2], from[3]);
                    let wide = padded(x, from, *window, (to[1], to[2]), &mut self.scratch);
                    let c = from.2;
                    let mut taps = Vec::with_capacity(window.size.0 * window.size.1);
                    for (row, y) in y.chunks_exact_mut(to[2] * c).enumerate() {
                        taps.clear();
                        for ky in 0..window.size.0 {
                            for kx in 0..window.size.1 {
                                let at = ((row * window.stride.0 + ky) * wide + kx) * c;
                                taps.push((at, (ky * window.size.1 + kx) * c));
                            }
                        }
                        let step = window.stride.1 * c;
                        kernels::depthwise(self.fast, &self.scratch, weights, bias, y, &taps, step);
                    }
                    relu.apply(y);
                }
                Op::MaxPool(window) => {
                    let (x, from) = get(0);
                    max_pool(x, from, y, to, *window);
                }
                Op::Prelu(alpha) => {
                    let (x, from) = get(0);
                    assert_eq!(alpha.len(), from[from.len() - 1]);
                    kernels::prelu(self.fast, x, alpha, y);
                }
                Op::Pad(p) => {
                    let (x, from) = get(0);
                    y.fill(0.0);
                    // Whole lines of the last axis at once.
                    let last = from.len() - 1;
                    let n = from[last];
                    for_each(&from[..last], |i, at| {
                        let row = index(&to[..last], |d| at[d] + p[d * 2]);
                        let start = row * to[last] + p[last * 2];
                        y[start..start + n].copy_from_slice(&x[i * n..][..n]);
                    });
                }
                Op::Two(pair, relu) => {
                    let ((a, sa), (b, sb)) = (get(0), get(1));
                    if sa == sb && matches!(pair, Pair::Add) {
                        kernels::add(self.fast, a, b, y);
                    } else if sa == sb {
                        pair.each(y, a, b);
                    } else {
                        // Row by row; a side with one element in the last axis is repeated.
                        // A single number has no axes at all.
                        let axes = |s| if <[usize]>::is_empty(s) { &[1][..] } else { s };
                        let (sa, sb, to) = (axes(sa), axes(sb), axes(to));
                        let n = to[to.len() - 1];
                        let rows = &to[..to.len() - 1];
                        let mut same = [vec![0.0; n], vec![0.0; n]];
                        for_each(rows, |i, at| {
                            let mut row = |v: &[f32], s: &[usize], k: usize| {
                                let skip = to.len() - s.len();
                                let last = s.len() - 1;
                                let from =
                                    index(&s[..last], |d| if s[d] == 1 { 0 } else { at[d + skip] })
                                        * s[last];
                                if s[last] == n {
                                    same[k].copy_from_slice(&v[from..from + n]);
                                } else {
                                    same[k].fill(v[from]);
                                }
                            };
                            row(a, sa, 0);
                            row(b, sb, 1);
                            pair.each(&mut y[i * n..][..n], &same[0], &same[1]);
                        });
                    }
                    relu.apply(y);
                }
                Op::One(f) => {
                    let (x, _) = get(0);
                    y.iter_mut().zip(x).for_each(|(y, x)| *y = f(*x));
                }
                Op::Reduce(axes, mean) => {
                    let (x, from) = get(0);
                    y.fill(0.0);
                    let kept: Vec<usize> = from
                        .iter()
                        .zip(axes)
                        .map(|(n, gone)| if *gone { 1 } else { *n })
                        .collect();
                    for_each(from, |i, at| {
                        y[index(&kept, |d| if axes[d] { 0 } else { at[d] })] += x[i]
                    });
                    if *mean {
                        let k = y.len() as f32 / x.len() as f32;
                        y.iter_mut().for_each(|v| *v *= k);
                    }
                }
                Op::Transpose(order) => {
                    let (x, from) = get(0);
                    let mut source = vec![0; from.len()];
                    for_each(to, |i, at| {
                        order.iter().zip(at).for_each(|(o, a)| source[*o] = *a);
                        y[i] = x[index(from, |d| source[d])];
                    });
                }
                Op::Slice(parts) => {
                    // An axis that is taken away has one element left: sizes are found by
                    // walking the axes of the result that remain.
                    let (x, from) = get(0);
                    let mut sizes = vec![1; from.len()];
                    let mut left = to.iter().rev().peekable();
                    for d in (0..from.len()).rev() {
                        let most = (from[d] - parts[d].0).div_ceil(parts[d].1);
                        if left.peek().is_some_and(|n| **n <= most) {
                            sizes[d] = *left.next().expect("peeked");
                        }
                    }
                    for_each(&sizes, |i, at| {
                        y[i] = x[index(from, |d| parts[d].0 + at[d] * parts[d].1)]
                    });
                }
                Op::Concat(axis) => {
                    let after: usize = to[axis + 1..].iter().product();
                    let mut at = 0;
                    let line = to[*axis] * after;
                    for i in 0..s.inputs.len() {
                        let (x, from) = get(i);
                        let n = from[*axis] * after;
                        for (y, x) in y.chunks_exact_mut(line).zip(x.chunks_exact(n)) {
                            y[at..at + n].copy_from_slice(x);
                        }
                        at += n;
                    }
                }
                Op::Same => y.copy_from_slice(get(0).0),
            }
            self.buffers[own] = buffer;
        }
    }

    /// Output `n` of the last run.
    pub fn output(&self, n: usize) -> &[f32] {
        let id = self.outputs[n];
        &self.buffers[self.buffer_of[id]][..self.values[id].len()]
    }

    /// Without the wide registers, as on an old processor.
    #[cfg(test)]
    pub fn plain(&mut self) {
        self.fast = false;
    }

    /// Bytes held for weights and buffers.
    #[cfg(test)]
    pub fn memory(&self) -> usize {
        let buffers = self.buffers.iter().map(Vec::capacity);
        let weights = self.steps.iter().map(|s| match &s.op {
            Op::Conv { weights, .. } | Op::Depthwise { weights, .. } => weights.len(),
            _ => 0,
        });
        (buffers.sum::<usize>() + weights.sum::<usize>() + self.scratch.capacity()) * 4
    }
}

/// Sizes of the buffers, and the buffer of every value. A buffer is used again once nobody
/// needs what is in it.
fn share_buffers(values: &[Value], steps: &[Step], input: usize) -> (Vec<usize>, Vec<usize>) {
    let mut sizes = vec![values[input].len()];
    let mut buffer_of = vec![0; values.len()];
    let mut free: Vec<usize> = Vec::new();
    // Inputs that only hold sizes or axes are never computed and have no buffer.
    let mut computed = vec![false; values.len()];
    for s in steps {
        let len = values[s.output].len();
        // The smallest that is large enough, else the largest, which grows.
        let best = (0..free.len()).min_by_key(|&i| {
            let size = sizes[free[i]];
            (size < len, size.abs_diff(len))
        });
        let b = best.map_or_else(
            || {
                sizes.push(0);
                sizes.len() - 1
            },
            |i| free.swap_remove(i),
        );
        sizes[b] = sizes[b].max(len);
        buffer_of[s.output] = b;
        computed[s.output] = true;
        let done = s.done.iter().filter(|&&i| computed[i]);
        free.extend(done.map(|&i| buffer_of[i]));
    }
    (sizes, buffer_of)
}

/// Place in a flat array.
fn index(shape: &[usize], at: impl Fn(usize) -> usize) -> usize {
    shape
        .iter()
        .enumerate()
        .fold(0, |sum, (d, n)| sum * n + at(d))
}

/// Calls `f` with the flat index and the place of every element.
fn for_each(shape: &[usize], mut f: impl FnMut(usize, &[usize])) {
    let mut at = vec![0; shape.len()];
    for i in 0..shape.iter().product() {
        f(i, &at);
        for d in (0..shape.len()).rev() {
            at[d] += 1;
            if at[d] < shape[d] {
                break;
            }
            at[d] = 0;
        }
    }
}

/// Copies a picture into `out` with the empty lines its window needs. Returns
/// the new width.
fn padded(
    x: &[f32],
    (h, w, c): (usize, usize, usize),
    win: Window,
    (rows, cols): (usize, usize),
    out: &mut Vec<f32>,
) -> usize {
    let tall = ((rows - 1) * win.stride.0 + win.size.0).max(h + win.pad.0);
    let wide = ((cols - 1) * win.stride.1 + win.size.1).max(w + win.pad.1);
    out.clear();
    out.resize(tall * wide * c, 0.0);
    for (row, line) in x.chunks_exact(w * c).enumerate() {
        let at = ((row + win.pad.0) * wide + win.pad.1) * c;
        out[at..at + w * c].copy_from_slice(line);
    }
    wide
}

fn conv(
    fast: bool,
    (x, from): (&[f32], &[usize]),
    weights: &[f32],
    bias: &[f32],
    (y, to): (&mut [f32], &[usize]),
    win: Window,
    scratch: &mut Vec<f32>,
) {
    let c = from[3];
    if win.size == (1, 1) && win.stride == (1, 1) {
        return kernels::product(fast, x, weights, bias, y, c);
    }
    let shape = (from[1], from[2], c);
    let wide = padded(x, shape, win, (to[1], to[2]), scratch);
    let patch = win.size.0 * win.size.1 * c;
    let start = scratch.len();
    scratch.resize(start + to[2] * patch, 0.0);
    let (picture, patches) = scratch.split_at_mut(start);
    for (row, y) in y.chunks_exact_mut(to[2] * bias.len()).enumerate() {
        for (col, p) in patches.chunks_exact_mut(patch).enumerate() {
            for (ky, p) in p.chunks_exact_mut(win.size.1 * c).enumerate() {
                let at = ((row * win.stride.0 + ky) * wide + col * win.stride.1) * c;
                p.copy_from_slice(&picture[at..at + win.size.1 * c]);
            }
        }
        kernels::product(fast, patches, weights, bias, y, patch);
    }
}

fn max_pool(x: &[f32], from: &[usize], y: &mut [f32], to: &[usize], win: Window) {
    let (h, w, c) = (from[1], from[2], from[3]);
    y.fill(f32::MIN);
    for row in 0..to[1] {
        for col in 0..to[2] {
            let y = &mut y[(row * to[2] + col) * c..][..c];
            for ky in 0..win.size.0 {
                for kx in 0..win.size.1 {
                    let (sy, sx) = (row * win.stride.0 + ky, col * win.stride.1 + kx);
                    if sy < win.pad.0 || sx < win.pad.1 {
                        continue;
                    }
                    let (sy, sx) = (sy - win.pad.0, sx - win.pad.1);
                    if sy < h && sx < w {
                        let x = &x[(sy * w + sx) * c..][..c];
                        y.iter_mut().zip(x).for_each(|(y, x)| *y = y.max(*x));
                    }
                }
            }
        }
    }
}
