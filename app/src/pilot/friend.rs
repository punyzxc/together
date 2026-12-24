//! The friend (ADR-0009, stage 3): the own picture goes to them as it comes from the camera,
//! with the place of the head beside it; theirs becomes a card here. What they wear is drawn on
//! this side, so that ears may stand out of the card.

use super::*;
use std::sync::{Mutex, PoisonError};
use together_link::codec::{Decoder, Encoder};
use together_link::{Frame, Friend, Key, Link, News, Outbox};
use together_overlay::{Feed, FeedInput, Planes, Screen};

/// The slot of the card of the friend.
pub const FRIEND: usize = ME + 1;
const SIZE: (u32, u32) = (1280, 720);
/// On a line that carries less than [`TIGHT`] a small picture is clearer than a large one.
const SMALL: (u32, u32) = (640, 360);
const TIGHT: u32 = 550_000;
const WIDE: u32 = 900_000;
/// The line has to be like this for some seconds before the size changes.
const SURE: u32 = 4;
const FPS: u32 = 30;
/// Before a coder that failed is tried again.
const REST: Duration = Duration::from_secs(5);
/// Without a picture for this long the card goes.
const GONE: Duration = Duration::from_secs(4);

/// The own key and the friend, if there is one.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LinkPrefs {
    pub key: Key,
    pub friend: Option<Friend>,
    /// An invitation that is still open, sent or received.
    pub invitation: Option<String>,
}

/// Decoration and mask as numbers of the wardrobe, `0` for none.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Dress {
    pub frame: u8,
    pub mask: u8,
}

type Target = Arc<Mutex<Option<std::sync::mpsc::Sender<Frame>>>>;
/// Where the frames of the own camera go besides the call.
pub(super) type Extra = Arc<Mutex<Option<FeedInput>>>;

#[derive(Default)]
pub(super) struct Buddy {
    link: Option<Link>,
    prefs: Option<LinkPrefs>,
    up: bool,
    /// The way of the own picture, while the friend is there and the camera runs.
    out: Option<Feed>,
    small: bool,
    /// How many seconds in a row the other size would have been better.
    other: u32,
    pub extra: Extra,
    whole: Arc<AtomicBool>,
    dress: Arc<Mutex<Dress>>,
    /// The way of their picture.
    target: Target,
    tv: Option<Tv>,
    card: Option<Card>,
    theirs: Dress,
    seen: Option<Instant>,
    wardrobe: crate::decor::Wardrobe,
}

/// Makes frames of what comes in; ends when its sender is gone.
struct Tv {
    slot: FrameSlot,
    thread: std::thread::JoinHandle<()>,
}

fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

impl Buddy {
    pub fn card(&self) -> Option<&Card> {
        self.card.as_ref()
    }

    pub fn card_mut(&mut self) -> Option<&mut Card> {
        self.card.as_mut()
    }

    pub fn is_up(&self) -> bool {
        self.up
    }

    pub fn known(&self) -> bool {
        self.link.is_some()
    }

    /// Where the own head is in the frame taken at `at`.
    pub fn set_head(&self, pose: Option<HeadPose>, at: Instant) {
        if let Some(f) = &self.out {
            f.set_head(pose, at);
        }
    }

    /// Nothing of this may use a graphics card that is gone.
    fn dim(&mut self) {
        *lock(&self.extra) = None;
        *lock(&self.target) = None;
        (self.out, self.tv, self.card) = (None, None, None);
        self.seen = None;
    }
}

impl Worker {
    /// Follows the settings: link on, off, or with another key.
    pub(super) fn friend_apply(&mut self) {
        *lock(&self.buddy.dress) = self.prefs.dress;
        let new = self.prefs.link.clone();
        if self.buddy.prefs == new {
            return;
        }
        let same_key = match (&self.buddy.prefs, &new) {
            (Some(a), Some(b)) => a.key == b.key,
            _ => false,
        };
        self.buddy.prefs = new.clone();
        if same_key && self.buddy.link.is_some() {
            return; // the link itself said who the friend is
        }
        self.friend_down();
        self.buddy.link = None;
        let Some(p) = new else { return };
        let tx = Mutex::new(self.tx.clone());
        let target = self.buddy.target.clone();
        let hear = Arc::new(move |n| match n {
            News::Frame(f) => {
                if let Some(t) = &*lock(&target) {
                    let _ = t.send(f);
                }
            }
            n => drop(lock(&tx).send(Cmd::Link(n))),
        });
        let reach = self.world.reach.clone();
        self.buddy.link = Link::start(p.key, p.friend, p.invitation.as_deref(), reach, hear);
    }

    pub(super) fn friend_do(&mut self, what: impl FnOnce(&Link)) {
        if let Some(l) = &self.buddy.link {
            what(l);
        }
    }

    pub(super) fn friend_news(&mut self, n: News) {
        match n {
            News::Up { .. } => {
                self.buddy.up = true;
                self.friend_tick();
            }
            News::Down => self.friend_down(),
            News::Dark => self.friend_dark(),
            News::Whole => {
                self.buddy.whole.store(true, Ordering::SeqCst);
                return; // nothing to tell
            }
            News::Met(f) => {
                if let Some(p) = &mut self.buddy.prefs {
                    p.friend = Some(f);
                }
                self.prefs.link = self.buddy.prefs.clone();
            }
            News::Way { .. } | News::Invite(_) | News::NotMet | News::NotThere | News::Frame(_) => {
            }
        }
        (self.sink)(Update::Link(n));
    }

    fn friend_down(&mut self) {
        self.buddy.up = false;
        self.friend_dark();
        *lock(&self.buddy.extra) = None;
        self.buddy.out = None;
    }

    /// Their camera is off: the card goes.
    fn friend_dark(&mut self) {
        self.buddy.seen = None;
        if self.buddy.card.take().is_some() {
            self.report();
            self.state_again();
        }
    }

    /// Before the graphics card is given back or built anew.
    pub(super) fn friend_dim(&mut self) {
        let had = self.buddy.card.is_some();
        self.buddy.dim();
        if had {
            self.report();
        }
    }

    /// Once a second and when something changed: who gets pictures from whom.
    pub(super) fn friend_tick(&mut self) {
        if self.buddy.link.is_none() {
            return;
        }
        let sending = self.buddy.up && self.own.runs();
        if sending && self.friend_size() {
            // Built anew below, with a whole picture first.
            *lock(&self.buddy.extra) = None;
            self.buddy.out = None;
        }
        if sending && self.buddy.out.is_none() {
            self.friend_send();
        } else if !sending && self.buddy.out.is_some() {
            *lock(&self.buddy.extra) = None;
            self.buddy.out = None;
            self.friend_do(|l| l.outbox().dark());
        }
        let ended = |t: &Tv| t.thread.is_finished();
        if self.buddy.tv.as_ref().is_some_and(ended) {
            self.buddy.tv = None; // its coder did not start: once more
        }
        let watching = self.buddy.up && self.on;
        if watching && self.buddy.tv.is_none() {
            self.friend_watch();
        } else if !watching && self.buddy.tv.is_some() {
            *lock(&self.buddy.target) = None;
            self.buddy.tv = None;
            self.friend_dark();
        }
        if self.buddy.seen.is_some_and(|t| t.elapsed() > GONE) {
            self.friend_dark();
        }
    }

    /// Once a second: does the line ask for the other size of the picture?
    fn friend_size(&mut self) -> bool {
        let link = self.buddy.link.as_ref();
        let Some(bits) = link.and_then(|l| l.outbox().bits()) else {
            return false;
        };
        let b = &mut self.buddy;
        let better = if b.small { bits > WIDE } else { bits < TIGHT };
        b.other = if better { b.other + 1 } else { 0 };
        if b.other < SURE {
            return false;
        }
        (b.small, b.other) = (!b.small, 0);
        true
    }

    fn friend_send(&mut self) {
        let Some(outbox) = self.buddy.link.as_ref().map(Link::outbox) else {
            return;
        };
        let (whole, dress) = (self.buddy.whole.clone(), self.buddy.dress.clone());
        let size = if self.buddy.small { SMALL } else { SIZE };
        whole.store(true, Ordering::SeqCst);
        let Some(g) = self.gpu() else { return };
        let mut encoder: Option<(Encoder, u32)> = None;
        let mut failed: Option<Instant> = None;
        let sink = Box::new(move |p: &[u8], head: Option<HeadPose>| {
            let Some(bits) = outbox.room() else { return };
            if encoder.is_none() {
                if failed.is_some_and(|t| t.elapsed() < REST) {
                    return;
                }
                encoder = Encoder::new(size, FPS, bits).ok().map(|e| (e, bits));
                failed = encoder.is_none().then(Instant::now);
                whole.store(true, Ordering::SeqCst);
            }
            let Some((e, has)) = &mut encoder else { return };
            if has.abs_diff(bits) > *has / 20 && e.set_bits(bits) {
                *has = bits;
            } else if bits < *has / 3 * 2 || bits / 2 > *has {
                // A coder that cannot change: another one, with a whole picture.
                encoder = None;
                return;
            }
            match e.encode(p, whole.swap(false, Ordering::SeqCst)) {
                Ok(packets) => send(&outbox, packets, *lock(&dress), head),
                Err(_) => encoder = None, // a new one with the next picture
            }
        });
        let device = g.device.device().clone();
        if let Ok(feed) = Feed::new(device, size, Planes::Nv12, sink) {
            // A costume that is not drawn, so that the feed follows the head.
            *lock(&self.buddy.extra) = Some(feed.input());
            self.buddy.out = Some(feed);
        }
    }

    fn friend_watch(&mut self) {
        let Some(g) = self.gpu() else { return };
        let (device, slot) = (g.device.device().clone(), g.host.frame_slot());
        let (tx, rx) = std::sync::mpsc::channel();
        let (to, tell) = (slot.clone(), self.tx.clone());
        let Some(outbox) = self.buddy.link.as_ref().map(Link::outbox) else {
            return;
        };
        let spawned = std::thread::Builder::new()
            .name("together-friend".into())
            .spawn(move || show(&device, &rx, &to, &tell, &outbox));
        if let Ok(thread) = spawned {
            *lock(&self.buddy.target) = Some(tx);
            self.buddy.tv = Some(Tv { slot, thread });
            self.friend_do(|l| l.outbox().ask_whole());
        }
    }

    /// A picture of the friend is on the way to the card.
    pub(super) fn friend_frame(&mut self, dress: Dress, head: Option<HeadPose>, at: Instant) {
        let Some(slot) = self.buddy.tv.as_ref().map(|t| t.slot.clone()) else {
            return; // from before it was switched off
        };
        self.buddy.seen = Some(Instant::now());
        if self.buddy.card.is_none() && self.on {
            let mut all: Vec<_> = self.cards.iter().map(|(s, c)| (*s, c.region)).collect();
            all.extend(self.extras());
            all.push((FRIEND, RegionRect::FULL));
            let place = self.free_spots(&all)[&FRIEND];
            let live = SourceState::Live;
            match self.create_card(FRIEND, RegionRect::FULL, place, slot, live) {
                Ok(c) => self.buddy.card = Some(c),
                Err(_) => return self.restart_graphics(),
            }
            self.buddy.theirs = Dress::default();
            self.report();
            self.state_again();
        }
        let b = &mut self.buddy;
        let Some(c) = &mut b.card else { return };
        if b.theirs != dress {
            b.theirs = dress;
            let outfit = Outfit {
                frame: b.wardrobe.frame(dress.frame.into()),
                mask: b.wardrobe.mask(dress.mask.into()),
            };
            let _ = super::dress(c, Some(&outfit));
        }
        if c.masked {
            let _ = c.handle.set_head(head, at);
        }
    }
}

fn send(
    to: &Outbox,
    packets: Vec<together_link::codec::Packet>,
    dress: Dress,
    head: Option<HeadPose>,
) {
    for p in packets {
        to.send(Frame {
            whole: p.whole,
            meta: pack(dress, head),
            data: p.data,
        });
    }
}

fn show(
    device: &windows::Win32::Graphics::Direct3D11::ID3D11Device,
    rx: &Receiver<Frame>,
    slot: &FrameSlot,
    tell: &Sender<Cmd>,
    outbox: &Outbox,
) {
    let (Ok(mut decoder), Ok(mut screen)) = (Decoder::new(), Screen::new(device)) else {
        return;
    };
    let (mut last, mut left_out) = (None, 0);
    let mut next: Option<Frame> = None;
    while let Some(f) = next.take().or_else(|| rx.recv().ok()) {
        let Ok(pictures) = decoder.decode(&f.data) else {
            // Begins again with a whole one.
            let Ok(d) = Decoder::new() else { return };
            decoder = d;
            let Some(f) = whole_one(rx, outbox) else {
                return;
            };
            next = Some(f);
            continue;
        };
        // More are waiting, after a pause of this computer: catch up without showing each.
        next = rx.try_recv().ok();
        if next.is_some() && left_out < 5 {
            left_out += 1;
            continue;
        }
        left_out = 0;
        let Some(p) = pictures.last() else { continue };
        let at = Instant::now();
        let Ok(frame) = screen.show((p.width, p.height), &p.nv12, at) else {
            continue;
        };
        let (dress, head) = unpack(&f.meta).unwrap_or_default();
        // First where the head is, then the picture it belongs to.
        if last.is_none_or(|(d, t): (Dress, Instant)| d != dress || t.elapsed() > GONE / 4)
            || head.is_some()
        {
            if tell.send(Cmd::FriendFrame(dress, head, at)).is_err() {
                return;
            }
            last = Some((dress, Instant::now()));
        }
        slot.set(frame);
    }
}

/// Leaves everything out until a whole picture comes, and asks for it once a second.
fn whole_one(rx: &Receiver<Frame>, outbox: &Outbox) -> Option<Frame> {
    let mut ask = Instant::now();
    loop {
        if ask <= Instant::now() {
            outbox.ask_whole();
            ask += Duration::from_secs(1);
        }
        match rx.recv_timeout(ask.saturating_duration_since(Instant::now())) {
            Ok(f) if f.whole => return Some(f),
            Ok(_) | Err(RecvTimeoutError::Timeout) => {}
            Err(RecvTimeoutError::Disconnected) => return None,
        }
    }
}

const LAYOUT: u8 = 1;

fn pack(dress: Dress, head: Option<HeadPose>) -> Vec<u8> {
    let mut b = vec![LAYOUT, dress.frame, dress.mask];
    if let Some(h) = head {
        let moves = h.moves.iter().flatten();
        let light = h.light.ambient.iter().chain(&h.light.key);
        let place = [h.centre.0, h.centre.1, h.scale];
        let all = h.turn.iter().chain(&place).chain(moves);
        let all = all.chain(light).chain(&h.light.from);
        all.for_each(|v| b.extend(v.to_le_bytes()));
    }
    b
}

fn unpack(b: &[u8]) -> Option<(Dress, Option<HeadPose>)> {
    let [LAYOUT, frame, mask, rest @ ..] = b else {
        return None;
    };
    let dress = Dress {
        frame: *frame,
        mask: *mask,
    };
    let v: Vec<f32> = rest
        .as_chunks::<4>()
        .0
        .iter()
        .map(|c| f32::from_le_bytes(*c))
        .collect();
    if v.len() != 7 + HOLDS * 3 + 9 || v.iter().any(|v| !v.is_finite()) {
        return Some((dress, None));
    }
    let three = |i: usize| [v[i], v[i + 1], v[i + 2]];
    let light = 7 + HOLDS * 3;
    let head = HeadPose {
        turn: [v[0], v[1], v[2], v[3]],
        centre: (v[4], v[5]),
        scale: v[6],
        moves: std::array::from_fn(|h| three(7 + h * 3)),
        light: Light {
            ambient: three(light),
            key: three(light + 3),
            from: three(light + 6),
        },
    };
    Some((dress, Some(head)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_belongs_to_a_picture_survives_the_way() {
        let dress = Dress { frame: 2, mask: 5 };
        let head = HeadPose {
            turn: [0.9, 0.1, -0.2, 0.3],
            centre: (0.4, 0.6),
            scale: 0.02,
            moves: std::array::from_fn(|i| [i as f32, 0.5, -1.0]),
            light: Light::default(),
        };
        let b = pack(dress, Some(head));
        assert!(b.len() < 130);
        assert_eq!(unpack(&b), Some((dress, Some(head))));
        assert_eq!(unpack(&pack(dress, None)), Some((dress, None)));
        // From a newer version, broken, or meant to do harm.
        assert_eq!(unpack(&[9, 1, 1]), None);
        assert_eq!(unpack(&b[..40]), Some((dress, None)));
        let mut bad = b.clone();
        bad[3..7].copy_from_slice(&f32::NAN.to_le_bytes());
        assert_eq!(unpack(&bad), Some((dress, None)));
    }
}
