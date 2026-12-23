//! Pictures from Together to the programs that watch its camera, through shared memory. One
//! writer, any number of readers. Nobody waits for anybody.

use crate::media::PICTURE;
use std::ptr::{addr_of, addr_of_mut, copy_nonoverlapping};
use std::sync::atomic::{fence, AtomicU32, AtomicU64, Ordering};
use windows::core::{Result, HSTRING};
use windows::Win32::Foundation::{CloseHandle, HANDLE, INVALID_HANDLE_VALUE};
use windows::Win32::System::Memory::{
    CreateFileMappingW, MapViewOfFile, UnmapViewOfFile, FILE_MAP_ALL_ACCESS,
    MEMORY_MAPPED_VIEW_ADDRESS, PAGE_READWRITE,
};
use windows::Win32::System::SystemInformation::GetTickCount64;

/// Changes with the layout of [`Shared`], so that two versions never misread each other.
const NAME: &str = "Local\\Together-Camera-1";
const SLOTS: usize = 3;
/// Without a new picture for this long Together is gone.
const FRESH_MS: u64 = 1_000;
/// Somebody watches if there was a sign within this time.
const WATCHED_MS: u64 = 3_000;

#[repr(C)]
struct Shared {
    /// Slot of the newest picture.
    latest: AtomicU32,
    /// Odd while the slot is being written.
    turn: [AtomicU32; SLOTS],
    /// Number of pictures so far.
    count: AtomicU64,
    /// When the newest picture was written, and when somebody last asked for one.
    written: AtomicU64,
    wanted: AtomicU64,
    pictures: [[u8; PICTURE]; SLOTS],
}

struct Memory {
    map: HANDLE,
    view: MEMORY_MAPPED_VIEW_ADDRESS,
}

// SAFETY: a handle and an address that any thread may use; see `Shared` for the access.
unsafe impl Send for Memory {}
// SAFETY: as above.
unsafe impl Sync for Memory {}

impl Memory {
    fn open(name: &str) -> Result<Memory> {
        // SAFETY: plain calls; new memory is zeroed, which is a valid empty `Shared`.
        unsafe {
            let size = size_of::<Shared>() as u32;
            let name = HSTRING::from(name);
            let map =
                CreateFileMappingW(INVALID_HANDLE_VALUE, None, PAGE_READWRITE, 0, size, &name)?;
            let view = MapViewOfFile(map, FILE_MAP_ALL_ACCESS, 0, 0, size as usize);
            if view.Value.is_null() {
                let e = windows::core::Error::from_thread();
                let _ = CloseHandle(map);
                return Err(e);
            }
            Ok(Memory { map, view })
        }
    }

    fn at(&self) -> *mut Shared {
        self.view.Value.cast()
    }

    /// The counters; the pictures are only touched through pointers.
    fn state(&self) -> (&AtomicU32, &[AtomicU32; SLOTS], &AtomicU64, [&AtomicU64; 2]) {
        let s = self.at();
        // SAFETY: the view lives as long as `self` and is aligned to a page; atomics may be
        // changed by other programs at any time.
        unsafe {
            (
                &*addr_of!((*s).latest),
                &*addr_of!((*s).turn),
                &*addr_of!((*s).count),
                [&*addr_of!((*s).written), &*addr_of!((*s).wanted)],
            )
        }
    }
}

impl Drop for Memory {
    fn drop(&mut self) {
        // SAFETY: our own view and handle.
        unsafe {
            let _ = UnmapViewOfFile(self.view);
            let _ = CloseHandle(self.map);
        }
    }
}

fn now() -> u64 {
    // SAFETY: a query. Never 0 in practice, as 0 means "never" here.
    unsafe { GetTickCount64() }.max(1)
}

/// The side of Together.
pub struct Sender(Memory);

impl Sender {
    pub fn new() -> Result<Sender> {
        Self::named(&name())
    }

    /// For tests, which must not meddle with the real camera.
    pub fn named(name: &str) -> Result<Sender> {
        Memory::open(name).map(Sender)
    }

    /// Does any program watch the camera? If not, nobody needs the real one.
    pub fn watched(&self) -> bool {
        let (.., [_, wanted]) = self.0.state();
        let t = wanted.load(Ordering::Relaxed);
        t != 0 && now().saturating_sub(t) < WATCHED_MS
    }

    /// Hands over a picture of [`PICTURE`] bytes: I420, [`crate::WIDTH`] x [`crate::HEIGHT`].
    /// False if it has another size.
    pub fn send(&mut self, picture: &[u8]) -> bool {
        if picture.len() != PICTURE {
            return false;
        }
        let (latest, turns, count, [written, _]) = self.0.state();
        let slot = (latest.load(Ordering::Relaxed) as usize + 1) % SLOTS;
        let turn = turns[slot].load(Ordering::Relaxed) | 1;
        turns[slot].store(turn, Ordering::Relaxed);
        fence(Ordering::Release);
        // SAFETY: both hold `PICTURE` bytes. A reader that is still in this slot sees the turn
        // change and throws its copy away.
        unsafe {
            let to = addr_of_mut!((*self.0.at()).pictures[slot]).cast();
            copy_nonoverlapping(picture.as_ptr(), to, PICTURE);
        }
        turns[slot].store(turn.wrapping_add(1), Ordering::Release);
        latest.store(slot as u32, Ordering::Release);
        written.store(now(), Ordering::Relaxed);
        count.fetch_add(1, Ordering::Release);
        true
    }
}

impl Drop for Sender {
    fn drop(&mut self) {
        let (.., [written, _]) = self.0.state();
        written.store(0, Ordering::Relaxed); // the watchers see the placeholder at once
    }
}

/// The side of the programs that watch.
pub struct Receiver(Memory);

impl Receiver {
    /// The pictures of the running Together.
    pub fn new() -> Result<Receiver> {
        Self::named(&name())
    }

    pub fn named(name: &str) -> Result<Receiver> {
        Memory::open(name).map(Receiver)
    }

    /// Tells Together that somebody watches, and says how many pictures there were.
    pub fn count(&self) -> u64 {
        let (.., count, [_, wanted]) = self.0.state();
        wanted.store(now(), Ordering::Relaxed);
        count.load(Ordering::Acquire)
    }

    /// Copies the newest picture; false if Together is not there.
    pub fn read(&self, out: &mut [u8]) -> bool {
        assert_eq!(out.len(), PICTURE);
        let (latest, turns, _, [written, _]) = self.0.state();
        let t = written.load(Ordering::Relaxed);
        if t == 0 || now().saturating_sub(t) > FRESH_MS {
            return false;
        }
        for _ in 0..4 {
            let slot = latest.load(Ordering::Acquire) as usize % SLOTS;
            let turn = turns[slot].load(Ordering::Acquire);
            if turn % 2 == 1 {
                continue;
            }
            // SAFETY: both hold `PICTURE` bytes; a copy that was overwritten is thrown away.
            unsafe {
                let from = addr_of!((*self.0.at()).pictures[slot]).cast();
                copy_nonoverlapping(from, out.as_mut_ptr(), PICTURE);
            }
            fence(Ordering::Acquire);
            if turns[slot].load(Ordering::Relaxed) == turn {
                return true;
            }
        }
        false
    }
}

/// The name of the memory. Tests set another one, so that they never meet the real camera.
fn name() -> String {
    std::env::var("TOGETHER_CAMERA_MEMORY").unwrap_or_else(|_| NAME.into())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn name(what: &str) -> String {
        format!("Local\\Together-Test-{what}-{}", std::process::id())
    }

    #[test]
    fn the_newest_picture_arrives_whole() {
        let n = name("whole");
        let (mut s, r) = (Sender::named(&n).unwrap(), Receiver::named(&n).unwrap());
        let mut out = vec![9; PICTURE];
        assert!(!r.read(&mut out), "nothing was sent yet");
        assert!(!s.send(&[1, 2, 3]));
        for i in 1..=5u8 {
            assert!(s.send(&vec![i; PICTURE]));
            assert_eq!(r.count(), u64::from(i));
            assert!(r.read(&mut out) && out.iter().all(|b| *b == i));
        }
        drop(s);
        assert!(!r.read(&mut out), "an old picture after the end");
    }

    #[test]
    fn a_picture_is_never_torn() {
        let n = name("torn");
        let (mut s, r) = (Sender::named(&n).unwrap(), Receiver::named(&n).unwrap());
        s.send(&vec![0; PICTURE]);
        std::thread::scope(|scope| {
            let writer = scope.spawn(move || {
                for i in 0..400u32 {
                    s.send(&vec![i as u8; PICTURE]);
                }
                s
            });
            let (mut out, mut got) = (vec![0; PICTURE], 0);
            while !writer.is_finished() {
                if r.read(&mut out) {
                    got += 1;
                    assert!(out.iter().all(|b| *b == out[0]), "two pictures in one");
                }
            }
            assert!(got > 10, "only {got}");
        });
    }

    #[test]
    fn together_knows_whether_somebody_watches() {
        let n = name("watched");
        let (s, r) = (Sender::named(&n).unwrap(), Receiver::named(&n).unwrap());
        assert!(!s.watched());
        r.count();
        assert!(s.watched());
        let (.., [_, wanted]) = s.0.state();
        wanted.store(
            now().saturating_sub(WATCHED_MS + 1).max(1),
            Ordering::Relaxed,
        );
        assert!(!s.watched());
    }
}
