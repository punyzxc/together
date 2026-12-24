//! Two friends in one program: they meet with a code, find each other again, see each other,
//! and nobody else gets in. No network outside this computer is used.

use std::sync::mpsc::{channel, Receiver};
use std::sync::Arc;
use std::time::{Duration, Instant};
use together_link::codec::{nv12_size, Decoder, Encoder};
use together_link::{Frame, Friend, Key, Link, MemoryLookup, News, Reach};

struct Side {
    link: Link,
    news: Receiver<News>,
}

impl Side {
    fn new(key: &Key, friend: Option<Friend>, net: &MemoryLookup) -> Side {
        Self::reach(key, friend, Reach::Here(net.clone()))
    }

    fn reach(key: &Key, friend: Option<Friend>, reach: Reach) -> Side {
        Self::with(key, friend, None, reach)
    }

    fn with(key: &Key, friend: Option<Friend>, code: Option<&str>, reach: Reach) -> Side {
        let (tx, news) = channel();
        let hear = Arc::new(move |n| drop(tx.send(n)));
        let link = Link::start(key.clone(), friend, code, reach, hear).unwrap();
        Side { link, news }
    }

    /// Waits for the first piece of news that `f` accepts.
    fn wait<T>(&self, what: &str, f: impl Fn(News) -> Option<T>) -> T {
        let begun = Instant::now();
        loop {
            let left = Duration::from_secs(12).saturating_sub(begun.elapsed());
            let n = self.news.recv_timeout(left);
            if let Some(t) = f(n.unwrap_or_else(|_| panic!("{what}: nothing"))) {
                return t;
            }
        }
    }

    fn up(&self) {
        self.wait("up", |n| matches!(n, News::Up { .. }).then_some(()));
    }

    fn quiet(&self, long: u64) {
        let end = Instant::now() + Duration::from_millis(long);
        let left = || end.saturating_duration_since(Instant::now());
        while let Ok(n) = self.news.recv_timeout(left()) {
            assert!(!matches!(n, News::Up { .. } | News::Met(_)), "{n:?}");
        }
    }
}

#[test]
fn friends_meet_once_and_find_each_other_again() {
    let net = MemoryLookup::new();
    let (ka, kb) = (Key::new(), Key::new());
    let (a, b) = (Side::new(&ka, None, &net), Side::new(&kb, None, &net));
    a.link.invite();
    let code = a.wait("code", |n| match n {
        News::Invite(c) => Some(c),
        _ => None,
    });
    b.link.join("together-nonsense");
    b.wait("wrong code", |n| (n == News::NotMet).then_some(()));
    b.link.join(&code);
    let met = |n| match n {
        News::Met(f) => Some(f),
        _ => None,
    };
    assert_eq!(a.wait("a meets", met), kb.friend());
    assert_eq!(b.wait("b meets", met), ka.friend());
    a.up();
    b.up();

    // The code is used up: a third one gets nothing.
    let c = Side::new(&Key::new(), None, &net);
    c.link.join(&code);
    c.wait("a stranger", |n| (n == News::NotMet).then_some(()));
    c.quiet(300);

    // One program ends and starts again: they find each other by themselves.
    drop(b);
    a.wait("gone", |n| (n == News::Down).then_some(()));
    let b = Side::new(&kb, Some(ka.friend()), &net);
    b.up();
    a.up();

    // Forgotten: no way back without a new code.
    a.link.forget();
    b.wait("forgotten", |n| (n == News::Down).then_some(()));
    a.quiet(2500);
}

/// The code was sent; both programs were closed and opened again in any order.
#[test]
fn an_invitation_survives_a_restart() {
    let net = MemoryLookup::new();
    let here = || Reach::Here(net.clone());
    let (ka, kb) = (Key::new(), Key::new());
    let a = Side::new(&ka, None, &net);
    let invite = |a: &Side| {
        a.link.invite();
        a.wait("code", |n| match n {
            News::Invite(c) => Some(c),
            _ => None,
        })
    };
    let code = invite(&a);
    assert_eq!(invite(&a), code, "the one that was sent stays good");
    drop(a);
    let file = format!("Together-{} (1).exe", &code["together-".len()..]);
    assert_eq!(Link::code_in(&file), Some((code.clone(), ka.friend())));

    // The guest is first and waits.
    let b = Side::with(&kb, None, Some(&code), here());
    b.quiet(1500);
    let a = Side::with(&ka, None, Some(&code), here());
    let met = |n| match n {
        News::Met(f) => Some(f),
        _ => None,
    };
    assert_eq!(a.wait("a meets", met), kb.friend());
    assert_eq!(b.wait("b meets", met), ka.friend());
    a.up();
    b.up();

    // Used up, for a stranger; but not for the friend who did not hear the answer.
    let c = Side::with(&Key::new(), None, Some(&code), here());
    c.wait("a stranger", |n| (n == News::NotMet).then_some(()));
    drop(b);
    let b = Side::with(&kb, None, Some(&code), here());
    assert_eq!(b.wait("b again", met), ka.friend());
}

fn picture(n: u32) -> Vec<u8> {
    let (w, h) = (1280u32, 720);
    let mut p: Vec<u8> = (0..w * h)
        .map(|i| (((i % w + n * 5) / 40 + i / w / 40) % 2 * 90 + 60) as u8)
        .collect();
    p.resize(nv12_size(w, h), 128);
    p
}

#[test]
fn a_friend_is_seen_at_once() {
    let net = MemoryLookup::new();
    let (ka, kb) = (Key::new(), Key::new());
    let a = Side::new(&ka, Some(kb.friend()), &net);
    let b = Side::new(&kb, Some(ka.friend()), &net);
    a.up();
    b.up();
    let mut e = Encoder::new((1280, 720), 30, 2_500_000).unwrap();
    let mut d = Decoder::new().unwrap();
    let ready: Vec<Vec<u8>> = (0..16).map(picture).collect();
    let mut times = Vec::new();
    for n in 0..90u32 {
        let t = Instant::now();
        for p in e.encode(&ready[n as usize % 16], n == 0).unwrap() {
            a.link.outbox().send(Frame {
                whole: p.whole,
                meta: n.to_le_bytes().to_vec(),
                data: p.data,
            });
        }
        let f = b.wait("a picture", |n| match n {
            News::Frame(f) => Some(f),
            _ => None,
        });
        assert_eq!(f.meta, n.to_le_bytes());
        assert_eq!(d.decode(&f.data).unwrap().len(), 1);
        times.push(t.elapsed());
        std::thread::sleep(Duration::from_millis(33).saturating_sub(t.elapsed()));
    }
    times.sort();
    eprintln!(
        "compress, send, show: {:?}, at most {:?}",
        times[45], times[89]
    );
    a.link.outbox().dark();
    b.wait("dark", |n| (n == News::Dark).then_some(()));
}

/// The same through the services of iroh on the internet; prints how long it takes.
#[test]
#[ignore = "uses the internet"]
fn friends_meet_over_the_internet() {
    let (ka, kb) = (Key::new(), Key::new());
    let begun = Instant::now();
    let a = Side::reach(&ka, None, Reach::Internet);
    let b = Side::reach(&kb, None, Reach::Internet);
    a.link.invite();
    let code = a.wait("code", |n| match n {
        News::Invite(c) => Some(c),
        _ => None,
    });
    for n in 1.. {
        b.link.join(&code);
        let met = b.wait("an answer", |n| match n {
            News::Met(_) => Some(true),
            News::NotMet => Some(false),
            _ => None,
        });
        if met {
            break;
        }
        assert!(n < 5, "not met");
        std::thread::sleep(Duration::from_secs(1));
    }
    b.wait("up", |n| match n {
        News::Up { direct } => {
            eprintln!("met after {:?}, direct at once {direct}", begun.elapsed());
            Some(())
        }
        _ => None,
    });
    let mut times = Vec::new();
    for n in 0..60u32 {
        let t = Instant::now();
        a.link.outbox().send(Frame {
            whole: true,
            meta: n.to_le_bytes().to_vec(),
            data: vec![n as u8; 12_000],
        });
        b.wait("a picture", |n| matches!(n, News::Frame(_)).then_some(()));
        times.push(t.elapsed());
        std::thread::sleep(Duration::from_millis(33).saturating_sub(t.elapsed()));
    }
    let first = times[0];
    times.sort();
    eprintln!(
        "first {first:?}, usually {:?}, at most {:?}",
        times[30], times[59]
    );
    drop(b);
    a.wait("gone", |n| (n == News::Down).then_some(()));
    let begun = Instant::now();
    let b = Side::reach(&kb, Some(ka.friend()), Reach::Internet);
    b.up();
    eprintln!("found again after {:?}", begun.elapsed());
}
