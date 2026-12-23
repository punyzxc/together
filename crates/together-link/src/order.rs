//! Puts the pictures of a friend in order. Every picture travels by itself, so a late one does
//! not hold the others up; but each is only readable after the one before it.

use std::collections::BTreeMap;
use std::time::{Duration, Instant};

/// How long to wait for a picture that others have overtaken.
const LATE: Duration = Duration::from_millis(120);
/// More than this many waiting pictures are not waited for either.
const MANY: usize = 12;

/// A picture with its number.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Item<T> {
    pub number: u32,
    /// Readable without the ones before it.
    pub whole: bool,
    pub it: T,
}

/// What can be shown now.
#[derive(Debug, PartialEq, Eq)]
pub enum Out<T> {
    Ready(T),
    /// Something is missing for good: ask for a whole picture.
    Broken,
}

pub struct Order<T> {
    /// The number that comes next; `None`: a whole picture is needed first.
    next: Option<u32>,
    waiting: BTreeMap<u32, (Item<T>, Instant)>,
}

impl<T> Default for Order<T> {
    fn default() -> Self {
        Order {
            next: None,
            waiting: BTreeMap::new(),
        }
    }
}

impl<T> Order<T> {
    /// A picture came in at `now`.
    pub fn add(&mut self, item: Item<T>, now: Instant) -> Vec<Out<T>> {
        // Older than what was shown: too late.
        if self.next.is_none_or(|n| item.number >= n) {
            self.waiting.insert(item.number, (item, now));
        }
        self.ready(now)
    }

    /// When to call [`Order::ready`] again although nothing came.
    pub fn due(&self) -> Option<Instant> {
        self.waiting.values().map(|w| w.1 + LATE).min()
    }

    pub fn ready(&mut self, now: Instant) -> Vec<Out<T>> {
        let mut out = Vec::new();
        loop {
            if let Some(n) = self.next {
                while let Some((item, _)) = self.next.and_then(|n| self.waiting.remove(&n)) {
                    self.next = Some(item.number.wrapping_add(1));
                    out.push(Out::Ready(item.it));
                }
                if self.next != Some(n) {
                    continue;
                }
            }
            // The newest whole picture makes everything before it unnecessary.
            let whole = self.waiting.values().rev().find(|w| w.0.whole);
            let whole = whole.map(|w| w.0.number);
            let over = self.waiting.len() > MANY || self.due().is_some_and(|t| t <= now);
            match (self.next, whole) {
                (None, Some(w)) => self.jump(w),
                (Some(_), Some(w)) if over => self.jump(w),
                (Some(_), None) if over => {
                    self.next = None;
                    self.waiting.clear();
                    out.push(Out::Broken);
                    return out;
                }
                (None, None) if over => {
                    // Still nothing to begin with: remind the friend.
                    self.waiting.clear();
                    out.push(Out::Broken);
                    return out;
                }
                _ => return out,
            }
        }
    }

    fn jump(&mut self, to: u32) {
        self.waiting = self.waiting.split_off(&to);
        self.next = Some(to);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn p(number: u32) -> Item<u32> {
        Item {
            number,
            whole: number.is_multiple_of(10),
            it: number,
        }
    }

    fn numbers(out: Vec<Out<u32>>) -> Vec<i64> {
        let one = |o| match o {
            Out::Ready(n) => i64::from(n),
            Out::Broken => -1,
        };
        out.into_iter().map(one).collect()
    }

    #[test]
    fn overtaken_pictures_are_put_back() {
        let (t, mut o) = (Instant::now(), Order::default());
        assert_eq!(numbers(o.add(p(0), t)), [0]);
        assert_eq!(numbers(o.add(p(2), t)), []);
        assert_eq!(numbers(o.add(p(3), t)), []);
        assert_eq!(numbers(o.add(p(1), t)), [1, 2, 3]);
        assert_eq!(numbers(o.add(p(1), t)), [], "twice");
        assert_eq!(o.due(), None);
    }

    #[test]
    fn a_lost_picture_is_not_waited_for_long() {
        let (t, mut o) = (Instant::now(), Order::default());
        o.add(p(0), t);
        assert_eq!(numbers(o.add(p(2), t)), []);
        let due = o.due().unwrap();
        assert!(due - t <= Duration::from_millis(150));
        assert_eq!(numbers(o.ready(due)), [-1]);
        // Unreadable ones are left out until a whole one comes.
        assert_eq!(numbers(o.add(p(5), due)), []);
        assert_eq!(numbers(o.add(p(10), due)), [10]);
        assert_eq!(numbers(o.add(p(11), due)), [11]);
        // A whole one is there already: go on with it.
        o.add(p(13), due);
        o.add(p(20), due);
        o.add(p(21), due);
        assert_eq!(numbers(o.ready(o.due().unwrap())), [20, 21]);
    }

    #[test]
    fn it_starts_with_a_whole_picture() {
        let (t, mut o) = (Instant::now(), Order::default());
        assert_eq!(numbers(o.add(p(7), t)), []);
        assert_eq!(numbers(o.ready(t + LATE)), [-1], "asks again");
        assert_eq!(numbers(o.add(p(30), t)), [30]);
    }
}
