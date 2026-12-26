//! Keeps the cards in front of full-screen windows. Many games and players put themselves among
//! the topmost windows when they fill the screen, and the last one placed there is in front.
//! The cards follow a few times and then give way: two programs that fight for the first place
//! would flicker and keep the computer busy.

use std::time::{Duration, Instant};

/// Pauses between the looks after a window came to the front: some take a while to settle.
const LOOKS: [Duration; 4] = [
    Duration::from_millis(150),
    Duration::from_millis(450),
    Duration::from_millis(900),
    Duration::from_millis(1300),
];
/// How often the cards go in front of the same window before they let it be.
pub const TRIES: u32 = 6;

#[derive(Debug, Default)]
pub struct Climb {
    window: isize,
    tries: u32,
    looks: usize,
    at: Option<Instant>,
}

impl Climb {
    /// The user turned to this window, or it fills the screen now.
    pub fn begin(&mut self, window: isize, now: Instant) {
        if self.window != window {
            (self.window, self.tries) = (window, 0);
        }
        self.looks = 0;
        self.at = Some(now + LOOKS[0]);
    }

    /// When to look next; `None`: nothing to do until something changes.
    pub fn at(&self) -> Option<Instant> {
        self.at
    }

    /// It is time to look. The next time follows by itself, a few times only.
    pub fn looked(&mut self, now: Instant) {
        self.looks += 1;
        self.at = LOOKS.get(self.looks).map(|d| now + *d);
    }

    /// Something is in front of the cards: may they go there once more?
    pub fn may_rise(&mut self) -> bool {
        self.tries += 1;
        self.tries <= TRIES
    }

    pub fn stop(&mut self) {
        self.at = None;
    }
}

/// Does an application have the screen for itself? Windows shows nobody else's windows then.
/// It says the same about some games that only fill the screen, so this is a hint, not a fact.
pub fn screen_taken() -> bool {
    use windows::Win32::UI::Shell::{SHQueryUserNotificationState, QUNS_RUNNING_D3D_FULL_SCREEN};
    // SAFETY: a query without arguments.
    unsafe { SHQueryUserNotificationState() }.is_ok_and(|s| s == QUNS_RUNNING_D3D_FULL_SCREEN)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_looks_end_within_three_seconds() {
        let start = Instant::now();
        let mut c = Climb::default();
        assert_eq!(c.at(), None, "nothing happens by itself");
        c.begin(1, start);
        let (mut last, mut n) = (start, 0);
        while let Some(at) = c.at() {
            (last, n) = (at, n + 1);
            c.looked(at);
        }
        assert_eq!(n, LOOKS.len());
        assert!(last - start <= Duration::from_secs(3));
    }

    #[test]
    fn a_window_that_insists_wins_until_the_user_turns_away() {
        let now = Instant::now();
        let mut c = Climb::default();
        let mut rises = 0;
        for _ in 0..50 {
            c.begin(1, now);
            rises += u32::from(c.may_rise());
        }
        assert_eq!(rises, TRIES);
        c.begin(2, now);
        assert!(c.may_rise(), "another window");
        c.begin(1, now);
        assert!(c.may_rise(), "the user came back");
        c.stop();
        assert_eq!(c.at(), None);
    }
}
