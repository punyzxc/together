//! How much the line to the friend carries. What was sent and has not arrived yet shows it: when
//! pictures take longer than usual, they queue somewhere on the way, and every further one would
//! only be older. Then the pictures get smaller, and the next one waits until there is room.

use std::collections::{BTreeMap, VecDeque};
use std::time::{Duration, Instant};

/// Good for 720 lines, and less than half of what a slow line at home sends.
const MOST: u32 = 2_500_000;
/// Below this a face cannot be recognised; fewer pictures are better then.
const LEAST: u32 = 200_000;
const BEGIN: u32 = 1_500_000;
/// The public servers in between carry about 350 kbit/s (measured in December 2026).
const BEGIN_SERVER: u32 = 300_000;
/// A queue of this length means too much is sent.
const LONG: Duration = Duration::from_millis(100);
/// One picture that hangs on the way is no queue; it has to stay for this long.
const STAYS: Duration = Duration::from_millis(150);
/// With this one there is room for more.
const SHORT: Duration = Duration::from_millis(40);
/// Nothing new is put on the way while something is late by this much.
const FULL: Duration = Duration::from_millis(200);
/// The usual time of the way is the shortest within this time: the way itself may change.
const USUAL: Duration = Duration::from_secs(20);
/// What arrived within this time tells the speed.
const LATELY: Duration = Duration::from_millis(1000);
const STEP: Duration = Duration::from_millis(500);
/// After it was too much, more is tried slowly for this long.
const CAREFUL: Duration = Duration::from_secs(20);
/// A queue needs this long to get shorter after less is sent.
const SETTLE: Duration = Duration::from_millis(300);
/// If it did not get shorter after this many times, it is no queue: the way became longer.
const IN_VAIN: u32 = 3;

#[derive(Debug)]
pub struct Speed {
    bits: u32,
    /// On the way: number, time, bytes.
    way: BTreeMap<u32, (Instant, usize)>,
    /// How long recent ones took; the shortest of all is the first.
    usual: VecDeque<(Instant, Duration)>,
    arrived: VecDeque<(Instant, usize)>,
    /// Since when every picture found a long queue.
    long: Option<Instant>,
    lowered: Option<Instant>,
    raised: Option<Instant>,
    /// Lowered without success: how often, the time of the way then, the bits before.
    vain: Option<(u32, Duration, u32)>,
    /// The longest queue since the last step up.
    queue: Duration,
}

impl Default for Speed {
    fn default() -> Self {
        Speed {
            bits: BEGIN,
            way: BTreeMap::new(),
            usual: VecDeque::new(),
            arrived: VecDeque::new(),
            long: None,
            lowered: None,
            raised: None,
            vain: None,
            queue: Duration::ZERO,
        }
    }
}

impl Speed {
    pub fn new(direct: bool) -> Speed {
        let bits = if direct { BEGIN } else { BEGIN_SERVER };
        Speed {
            bits,
            ..Speed::default()
        }
    }

    /// The pictures take another way from now on; what is on its way still arrives.
    pub fn other_way(&mut self, direct: bool) {
        let way = std::mem::take(&mut self.way);
        *self = Speed::new(direct);
        self.way = way;
    }

    /// Bits a second that a picture may cost now.
    pub fn bits(&self) -> u32 {
        self.bits
    }

    pub fn on_the_way(&self) -> usize {
        self.way.len()
    }

    fn usual(&self) -> Option<Duration> {
        self.usual.front().map(|u| u.1)
    }

    /// Is the line free enough for another picture?
    pub fn room(&self, now: Instant) -> bool {
        let Some((_, (oldest, _))) = self.way.first_key_value() else {
            return true;
        };
        // The first ones: nobody knows yet how long the way is.
        let usual = self.usual().unwrap_or(FULL);
        now.saturating_duration_since(*oldest) < usual + FULL
    }

    pub fn sent(&mut self, number: u32, bytes: usize, now: Instant) {
        self.way.insert(number, (now, bytes));
    }

    /// Everything of this picture is at the friend, or will never be.
    pub fn done(&mut self, number: u32, arrived: bool, now: Instant) {
        let Some((sent, bytes)) = self.way.remove(&number) else {
            return;
        };
        if !arrived {
            return;
        }
        let took = now.saturating_duration_since(sent);
        while self.usual.back().is_some_and(|u| u.1 >= took) {
            self.usual.pop_back();
        }
        self.usual.push_back((now, took));
        while self.usual.front().is_some_and(|u| now - u.0 > USUAL) {
            self.usual.pop_front();
        }
        self.arrived.push_back((now, bytes));
        while self.arrived.front().is_some_and(|a| now - a.0 > LATELY) {
            self.arrived.pop_front();
        }
        let queue = took.saturating_sub(self.usual().unwrap_or_default());
        self.queue = self.queue.max(queue);
        if queue > LONG {
            if now - *self.long.get_or_insert(now) >= STAYS {
                self.lower(now, sent, took);
            }
        } else {
            self.long = None;
            self.raise(now);
        }
    }

    fn lower(&mut self, now: Instant, sent: Instant, took: Duration) {
        // Pictures from before the last change do not say anything about it.
        if self.lowered.is_some_and(|t| sent <= t + SETTLE) {
            return;
        }
        let same = self.vain.filter(|v| took + SHORT > v.1);
        let (times, then, before) = same.unwrap_or((0, took, self.bits));
        if times == IN_VAIN {
            self.usual = VecDeque::from([(now, took)]);
            (self.bits, self.vain, self.lowered) = (before, None, None);
            self.long = None;
            return;
        }
        self.vain = Some((times + 1, then, before));
        let bytes: usize = self.arrived.iter().map(|a| a.1).sum();
        let carried = (bytes as f64 * 8.0 / LATELY.as_secs_f64()) as u32;
        // A little less than the line carries, so that the queue gets shorter.
        let fits = carried.saturating_mul(4) / 5;
        self.bits = fits.clamp(self.bits / 2, self.bits / 5 * 4).max(LEAST);
        (self.lowered, self.raised) = (Some(now), Some(now));
        self.queue = Duration::ZERO;
    }

    fn raise(&mut self, now: Instant) {
        self.vain = None;
        if self.raised.is_some_and(|t| now - t < STEP) {
            return;
        }
        let careful = self.lowered.is_some_and(|t| now - t < CAREFUL);
        if self.queue < SHORT {
            self.bits = (self.bits / 100 * if careful { 103 } else { 110 }).min(MOST);
        }
        self.raised = Some(now);
        self.queue = Duration::ZERO;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A line that carries `line(second)` bits a second, with a way of `way` milliseconds.
    /// Tells how old each picture was when it arrived: (when it was taken, age) in milliseconds.
    fn drive(seconds: u64, way: u64, line: impl Fn(u64) -> u32) -> (Vec<(u64, u64)>, Vec<u32>) {
        let begin = Instant::now();
        let at = |ms: u64| begin + Duration::from_millis(ms);
        let mut speed = Speed::default();
        let (mut free, mut back, mut out, mut bits) = (0f64, VecDeque::new(), vec![], vec![]);
        let mut seed = 7u32;
        for ms in 0..seconds * 1000 {
            while back.front().is_some_and(|(t, _)| *t <= ms) {
                let (_, n) = back.pop_front().unwrap();
                speed.done(n, true, at(ms));
            }
            if ms % 1000 == 0 {
                bits.push(speed.bits());
            }
            if ms % 33 != 0 || !speed.room(at(ms)) {
                continue;
            }
            seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            let even = f64::from(speed.bits()) / 30.0;
            // Pictures differ in size, and the first is a whole one.
            let size = even * (0.6 + f64::from(seed >> 24) / 320.0);
            let size = if ms == 0 { even * 5.0 } else { size };
            speed.sent(ms as u32, (size / 8.0) as usize, at(ms));
            free = free.max(ms as f64) + size / f64::from(line(ms / 1000)) * 1000.0;
            let there = free as u64 + way;
            out.push((ms, there - ms));
            back.push_back((there + way, ms as u32));
        }
        (out, bits)
    }

    fn check(out: &[(u64, u64)], from: u64, to: u64) {
        let part: Vec<_> = out
            .iter()
            .filter(|o| (from * 1000..to * 1000).contains(&o.0))
            .collect();
        let oldest = part.iter().map(|o| o.1).max().unwrap_or(9999);
        let rate = part.len() as u64 / (to - from);
        assert!(oldest < 500, "{oldest} ms old");
        assert!(rate >= 10, "{rate} pictures a second");
    }

    #[test]
    fn pictures_stay_fresh_on_every_line() {
        for line in [600_000, 1_000_000, 5_000_000] {
            for way in [5, 40, 120] {
                let (out, bits) = drive(60, way, |_| line);
                check(&out, 3, 60);
                let mean = bits[20..].iter().sum::<u32>() / 40;
                eprintln!(
                    "{line} bit/s, {way} ms: {mean} used, {} pictures",
                    out.len()
                );
                assert!(mean > line.min(MOST) / 2, "{mean} of {line}");
            }
        }
    }

    #[test]
    fn it_follows_a_line_that_changes() {
        let line = |s| {
            if (20..40).contains(&s) {
                700_000
            } else {
                5_000_000
            }
        };
        let (out, bits) = drive(80, 30, line);
        check(&out, 3, 20);
        check(&out, 23, 80);
        assert!(bits[19] == MOST && bits[30] < 750_000, "{bits:?}");
        assert!(bits[79] > 2_000_000, "{bits:?}");
        // A longer way is not a slower line.
        let mut s = Speed::default();
        let t = Instant::now();
        for n in 0..1500u32 {
            let ms = |ms: u32| t + Duration::from_millis(u64::from(n * 33 + ms));
            s.sent(n, 5000, ms(0));
            s.done(n, true, ms(if n < 300 { 20 } else { 180 }));
        }
        assert_eq!(s.bits(), MOST);
    }

    #[test]
    fn nothing_is_put_on_a_line_that_stands_still() {
        let (mut s, t) = (Speed::default(), Instant::now());
        let ms = |n| t + Duration::from_millis(n);
        s.sent(0, 5000, ms(0));
        s.done(0, true, ms(30));
        s.sent(1, 5000, ms(33));
        assert!(s.room(ms(66)) && !s.room(ms(400)));
        s.done(1, false, ms(500)); // it will never arrive
        assert!(s.room(ms(500)));
        // One late picture is no queue; several are.
        let bits = s.bits();
        s.sent(2, 5000, ms(500));
        s.done(2, true, ms(900));
        assert_eq!(s.bits(), bits);
        s.sent(3, 5000, ms(700));
        s.done(3, true, ms(1100));
        assert!(s.bits() < bits);
    }
}
