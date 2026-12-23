//! The own camera (ADR-0009): its card, and the picture other programs get from the camera
//! "Together". The camera runs while the user asked for the cards, and while some program
//! watches that camera: whoever turns the video off in the call turns its light off as well.

use super::*;
use crate::pace;
use std::sync::{Mutex, PoisonError};
use together_camera::share::Sender as Hand;
use together_camera::{HEIGHT, WIDTH};
use together_overlay::{Feed, Planes};

/// The slot of the user's own card, after those of the people in the call.
pub const ME: usize = MAX_PEOPLE;
/// How often to ask whether anybody watches.
pub(super) const ASK: Duration = Duration::from_millis(1000);
/// A camera that failed gets another chance after this.
const AGAIN: Duration = Duration::from_secs(5);
/// Pictures in the call that look like the own camera are the own camera.
const ALIKE: f32 = 0.7;
/// The next best one must be this much less alike: rather two cards of the user than none of
/// the other person.
const CLEARLY: f32 = 0.08;

#[derive(Default)]
pub(super) struct Own {
    /// There while the feature is on.
    hand: Option<Arc<Mutex<Hand>>>,
    open: Option<Open>,
    next_id: u64,
    retry: Option<Instant>,
    fault: Option<WebcamFault>,
    /// The user pressed the button and has not put the cards away since.
    asked: bool,
    /// Some program watched at the last look.
    watched: bool,
    /// Slots of the call that show the user: how sure that is.
    twins: BTreeMap<usize, i8>,
}

struct Open {
    // Field order is drop order: no pictures come any more before the rest goes.
    webcam: Webcam,
    feed: Feed,
    card: Option<Card>,
    slot: FrameSlot,
    face: Face,
    masked: bool,
    id: u64,
    /// The next frame shall be reported.
    eager: Arc<AtomicBool>,
    faced: u64,
    rest_until: Option<Instant>,
}

impl Own {
    pub fn runs(&self) -> bool {
        self.open.is_some()
    }

    pub fn card(&self) -> Option<&Card> {
        self.open.as_ref()?.card.as_ref()
    }

    pub fn card_mut(&mut self) -> Option<&mut Card> {
        self.open.as_mut()?.card.as_mut()
    }

    /// Does this slot of the call show the user, who has a card already?
    pub fn is_twin(&self, slot: usize) -> bool {
        self.card().is_some() && self.twins.get(&slot).is_some_and(|n| *n > 0)
    }

    pub fn ask(&mut self, on: bool) {
        self.asked = on;
        self.retry = None;
    }

    pub fn asked(&self) -> bool {
        self.asked
    }

    /// The user changed something: try at once.
    pub fn forgive(&mut self) {
        self.retry = None;
    }

    pub fn wears_mask(&self) -> bool {
        self.open.as_ref().is_some_and(|o| o.masked)
    }

    /// Width for a height of one.
    pub fn aspect(&self) -> f32 {
        let f = self.open.as_ref().and_then(|o| o.webcam.latest());
        let size = f.map(|f| f.content_size).filter(|s| !s.is_empty());
        size.map_or(16.0 / 9.0, |s| s.width as f32 / s.height as f32)
    }
}

impl Worker {
    /// Once a second while the feature is on: camera on or off, card there or not.
    pub(super) fn own_tick(&mut self) {
        self.own_at = None;
        let Some(choice) = self.prefs.own.clone() else {
            self.own_close();
            self.own.hand = None;
            self.own_says(None);
            return;
        };
        self.own_at = Some(Instant::now() + ASK);
        if self.own.hand.is_none() {
            self.own.hand = Hand::new().ok().map(|h| Arc::new(Mutex::new(h)));
        }
        let hand = self.own.hand.as_ref();
        let watched = hand.is_some_and(|h| lock(h).watched());
        if self.graphics_lost() {
            return self.restart_graphics();
        }
        if watched && !self.own.watched {
            // The program that starts to watch has just let go of the real camera.
            self.own.retry = None;
        }
        self.own.watched = watched;
        if !watched && !self.own.asked {
            self.own_close();
            self.own.retry = None;
            return self.own_says(None);
        }
        let ready = self.own.retry.is_none_or(|t| t <= Instant::now());
        if self.own.open.is_none() && ready {
            self.own_open(choice);
        }
        self.own_card();
    }

    fn own_says(&mut self, fault: Option<WebcamFault>) {
        if self.own.fault != fault {
            self.own.fault = fault;
            (self.sink)(Update::Own(fault));
        }
    }

    fn own_open(&mut self, choice: OwnCamera) {
        self.own.retry = Some(Instant::now() + AGAIN);
        let Some(hand) = self.own.hand.clone() else {
            return;
        };
        let costume = self.prefs.outfits.get(ME).and_then(|o| o.mask.clone());
        let Some(g) = self.gpu() else { return };
        let (device, slot) = (g.device.clone(), g.host.frame_slot());
        let sink = Box::new(move |p: &[u8], _| {
            lock(&hand).send(p);
        });
        let size = (WIDTH as u32, HEIGHT as u32);
        let Ok(feed) = Feed::new(device.device().clone(), size, Planes::I420, sink) else {
            return;
        };
        let masked = costume.is_some();
        feed.set_costume(costume);
        self.own.next_id += 1;
        let id = self.own.next_id;
        let tx = self.tx.clone();
        let told = Box::new(move |f| {
            let _ = tx.send(Cmd::OwnFault(id, f));
        });
        let webcam = (self.world.camera)(device, choice.id, told);
        // Thirty are what other programs expect.
        webcam.set_min_interval(Some(Duration::from_secs(1) / 30));
        let eager = Arc::new(AtomicBool::new(true));
        let (to, input, ask, tx) = (slot.clone(), feed.input(), eager.clone(), self.tx.clone());
        let friend = self.buddy.extra.clone();
        webcam.set_on_frame(Some(Arc::new(move |f| {
            let frame = FrameInput {
                srv: f.srv.clone(),
                texture_size: f.texture_size,
                content_size: f.content_size,
                generation: f.generation,
                at: f.at,
            };
            input.frame(frame.clone());
            if let Some(f) = &*lock(&friend) {
                f.frame(frame.clone());
            }
            to.set(frame);
            if ask.swap(false, Ordering::SeqCst) {
                let _ = tx.send(Cmd::OwnFrame);
            }
        })));
        self.own.open = Some(Open {
            webcam,
            feed,
            card: None,
            slot,
            face: Face::default(),
            masked,
            id,
            eager,
            faced: 0,
            rest_until: None,
        });
    }

    /// The light of the camera goes off.
    pub(super) fn own_close(&mut self) {
        let had = self.own.card().is_some();
        if self.own.open.take().is_none() {
            return;
        }
        self.own.twins.clear();
        self.friend_tick();
        self.rest();
        if had {
            self.deal_again();
            self.report();
        }
    }

    pub(super) fn own_fault(&mut self, id: u64, fault: WebcamFault) {
        if self.own.open.as_ref().is_some_and(|o| o.id == id) {
            self.own_close();
            self.own.retry = Some(Instant::now() + AGAIN);
            self.own_says(Some(fault));
        }
    }

    /// The card is there while cards are shown and the camera has a picture.
    pub(super) fn own_card(&mut self) {
        let picture = |o: &Open| o.webcam.latest().is_some();
        let wanted = self.on && self.own.open.as_ref().is_some_and(picture);
        if wanted == self.own.card().is_some() {
            return;
        }
        if wanted {
            let mut all: Vec<_> = self.cards.iter().map(|(s, c)| (*s, c.region)).collect();
            all.extend(self.extras());
            all.push((ME, RegionRect::FULL));
            let at = self.free_spots(&all)[&ME];
            let Some(slot) = self.own.open.as_ref().map(|o| o.slot.clone()) else {
                return;
            };
            let live = SourceState::Live;
            match self.create_card(ME, RegionRect::FULL, at, slot, live) {
                Ok(card) => {
                    if let Some(o) = &mut self.own.open {
                        o.card = Some(card);
                    }
                }
                Err(_) => return self.restart_graphics(),
            }
        } else if let Some(o) = &mut self.own.open {
            o.card = None;
        }
        self.report();
        // The state may be another one now, and the own picture in the call may go or come back.
        self.state_again();
    }

    pub(super) fn own_dress(&mut self) {
        let outfit = self.prefs.outfits.get(ME).cloned();
        let Some(o) = &mut self.own.open else { return };
        let costume = outfit.as_ref().and_then(|o| o.mask.clone());
        o.masked = costume.is_some();
        o.feed.set_costume(costume);
        if !o.masked {
            o.face = Face::default();
            o.feed.set_head(None, Instant::now());
            self.buddy.set_head(None, Instant::now());
        }
        if let Some(c) = &mut o.card {
            let _ = dress(c, outfit.as_ref());
        }
        o.eager.store(true, Ordering::SeqCst);
    }

    pub(super) fn own_frame(&mut self) {
        self.own_says(None); // there is a picture
        self.own_card();
        if catch_unwind(AssertUnwindSafe(|| self.own_face())).is_err() {
            self.mesh = None;
            if let Some(o) = &mut self.own.open {
                o.face = Face::default();
                o.feed.set_head(None, Instant::now());
                if let Some(c) = &o.card {
                    let _ = c.handle.set_head(None, Instant::now());
                }
                o.rest_until = Some(Instant::now() + MASKS_REST);
                o.eager.store(true, Ordering::SeqCst);
            }
        }
    }

    fn own_face(&mut self) {
        let (Some(o), Some(g)) = (&mut self.own.open, &mut self.gpu) else {
            return;
        };
        if !o.masked {
            return;
        }
        let begun = Instant::now();
        let frame = o.webcam.latest().filter(|f| f.generation != o.faced);
        let resting = o.rest_until.is_some_and(|t| t > begun);
        if let Some(frame) = frame.filter(|_| !resting) {
            o.faced = frame.generation;
            let mut eyes = Eyes {
                faces: &mut g.faces,
                glances: &mut g.glances,
                net: self.mesh.get_or_insert_with(|| (self.world.masks)()),
                cameras: &mut self.cameras,
                started: self.started,
            };
            if o.face.follow(&mut eyes, &frame, RegionRect::FULL) {
                o.feed.set_head(o.face.pose, frame.at);
                self.buddy.set_head(o.face.pose, frame.at);
                if let Some(c) = &o.card {
                    let _ = c.handle.set_head(o.face.pose, frame.at);
                }
            }
            // Never more than about half of one core.
            o.rest_until = Some(Instant::now() + begun.elapsed());
        }
        o.eager.store(true, Ordering::SeqCst);
    }

    /// Finds the user among the people of the call, in the picture `img` of its window.
    pub(super) fn find_twins(&mut self, img: &SampleImage) {
        let (Some(o), Some(g)) = (&self.own.open, &mut self.gpu) else {
            return;
        };
        let Some(frame) = o.webcam.latest().filter(|_| o.card.is_some()) else {
            return;
        };
        let size = frame.content_size;
        let mut alike = Vec::new();
        for p in self.people.shown() {
            // The call may cut the picture to the shape of its tile.
            let tile = (img.width as f32 * p.region.w) / (img.height as f32 * p.region.h).max(1.0);
            let whole = [0.0, 0.0, size.width as f32, size.height as f32];
            let c = together_overlay::fill_crop(whole, tile, (0.5, 0.5));
            let (w, h) = (whole[2].max(1.0), whole[3].max(1.0));
            let Ok(part) = RegionRect::new(c[0] / w, c[1] / h, c[2] / w, c[3] / h) else {
                continue;
            };
            let mine = sample(&mut g.glances, &frame, part, GLANCE.0, GLANCE.1);
            let (Some(mine), Some(tile)) = (mine, crop(img, p.region)) else {
                continue;
            };
            alike.push((pace::alike(&mine.bgra, &tile), p.slot));
        }
        let me = clearest(&alike);
        for (_, slot) in alike {
            let sure = self.own.twins.entry(slot).or_insert(-1);
            *sure = (*sure + if me == Some(slot) { 1 } else { -1 }).clamp(-1, 3);
        }
    }
}

/// The slot that is the user beyond doubt, from likeness and slot of everybody.
fn clearest(all: &[(f32, usize)]) -> Option<usize> {
    let best = all.iter().max_by(|a, b| a.0.total_cmp(&b.0))?;
    let others = all.iter().filter(|o| o.1 != best.1).map(|o| o.0);
    (best.0 > ALIKE && others.fold(0.0, f32::max) < best.0 - CLEARLY).then_some(best.1)
}

/// A part of the picture in the size [`GLANCE`].
fn crop(img: &SampleImage, r: RegionRect) -> Option<Vec<u8>> {
    let (iw, ih) = (img.width as usize, img.height as usize);
    let at = |v: f32, n: usize| ((v * n as f32) as usize).min(n);
    let (x0, y0) = (at(r.x, iw), at(r.y, ih));
    let (x1, y1) = (at(r.x + r.w, iw), at(r.y + r.h, ih));
    let mut part = Vec::with_capacity((x1 - x0) * (y1 - y0) * 4);
    for y in y0..y1 {
        part.extend_from_slice(img.bgra.get((y * iw + x0) * 4..(y * iw + x1) * 4)?);
    }
    let small = shrink(&part, (x1 - x0) as u32, (y1 - y0) as u32);
    (!small.is_empty()).then_some(small)
}

fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

#[cfg(test)]
mod tests {
    use super::clearest;

    #[test]
    fn nobody_is_taken_for_the_user_in_doubt() {
        assert_eq!(clearest(&[(0.2, 0), (0.95, 1)]), Some(1));
        assert_eq!(clearest(&[(0.9, 4)]), Some(4));
        assert_eq!(clearest(&[(0.93, 0), (0.95, 1)]), None, "the same room");
        assert_eq!(clearest(&[(0.6, 0), (0.1, 1)]), None, "too different");
        assert_eq!(clearest(&[]), None);
    }
}
