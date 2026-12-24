//! A narrow line for real: everything goes through a proxy in this test that lets only so many
//! bits a second pass, and through the servers of iroh on the internet. Prints how old the
//! pictures are when they arrive.
//! `cargo test -p together-link --test narrow -- --ignored --nocapture`

use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::mpsc::channel;
use std::sync::Arc;
use std::time::{Duration, Instant};
use together_link::{Frame, Friend, Key, Link, News, Reach, RelayUrl};

/// Lets `bits` a second pass in each direction of each connection.
fn proxy(bits: Arc<AtomicU32>) -> RelayUrl {
    let door = TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}", door.local_addr().unwrap());
    std::thread::spawn(move || {
        for c in door.incoming().flatten() {
            let bits = bits.clone();
            std::thread::spawn(move || serve(c, &bits));
        }
    });
    url.parse().unwrap()
}

fn serve(mut c: TcpStream, bits: &Arc<AtomicU32>) -> Option<()> {
    let mut head = Vec::new();
    while !head.ends_with(b"\r\n\r\n") {
        let mut b = [0];
        c.read_exact(&mut b).ok()?;
        head.push(b[0]);
    }
    let head = String::from_utf8(head).ok()?;
    let to = head
        .strip_prefix("CONNECT ")?
        .split(' ')
        .next()?
        .to_string();
    let s = TcpStream::connect(to).ok()?;
    c.write_all(b"HTTP/1.1 200 OK\r\n\r\n").ok()?;
    for (a, b) in [(&c, &s), (&s, &c)] {
        a.set_nodelay(true).ok()?;
        let (mut a, mut b) = (a.try_clone().ok()?, b.try_clone().ok()?);
        let bits = bits.clone();
        std::thread::spawn(move || {
            let mut block = [0u8; 1500];
            let mut free = Instant::now();
            while let Ok(n @ 1..) = a.read(&mut block) {
                let long = n as f64 * 8.0 / f64::from(bits.load(Ordering::Relaxed));
                // Windows sleeps longer than asked: what was missed is made up for.
                let credit = Instant::now() - Duration::from_millis(30);
                free = free.max(credit) + Duration::from_secs_f64(long);
                std::thread::sleep(free.saturating_duration_since(Instant::now()));
                if b.write_all(&block[..n]).is_err() {
                    break;
                }
            }
            let _ = b.shutdown(std::net::Shutdown::Both);
        });
    }
    Some(())
}

#[test]
#[ignore = "uses the internet"]
fn pictures_stay_fresh_on_a_narrow_line() {
    let (narrow, wide) = (Arc::new(AtomicU32::new(8_000_000)), 50_000_000);
    let (ka, kb) = (Key::new(), Key::new());
    let begin = Instant::now();
    let side = |k: &Key, f: Friend, bits| {
        let (tx, rx) = channel();
        let hear = Arc::new(move |n| drop(tx.send((n, Instant::now()))));
        let reach = Reach::Behind(proxy(bits));
        (
            Link::start(k.clone(), Some(f), None, reach, hear).unwrap(),
            rx,
        )
    };
    let (a, news_a) = side(&ka, kb.friend(), narrow.clone());
    let (_b, news) = side(&kb, ka.friend(), Arc::new(AtomicU32::new(wide)));
    while !matches!(
        news.recv_timeout(Duration::from_secs(40)).expect("met").0,
        News::Up { .. }
    ) {}
    eprintln!("met after {:?}", begin.elapsed());
    let (out, begin, mut seed) = (a.outbox(), Instant::now(), 7u32);
    let parts = [(8_000_000, 8), (700_000, 14), (8_000_000, 12)];
    for (n, (line, seconds)) in parts.into_iter().enumerate() {
        narrow.store(line, Ordering::Relaxed);
        let (from, mut bits) = (begin.elapsed(), 0);
        let mut whole = n == 0;
        for tick in 0..seconds * 30 {
            whole |= news_a.try_iter().any(|n| n.0 == News::Whole);
            if let Some(b) = out.room() {
                bits = b;
                seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                let size = b as usize / 240 * (150 + (seed >> 24) as usize) / 278;
                out.send(Frame {
                    whole,
                    meta: (begin.elapsed().as_millis() as u32).to_le_bytes().into(),
                    data: vec![1; if whole { size * 5 } else { size }],
                });
                whole = false;
            }
            let next = from + Duration::from_millis(33) * (tick + 1);
            std::thread::sleep(next.saturating_sub(begin.elapsed()));
        }
        // The first seconds after a change are for finding out about it.
        let settled = (from + Duration::from_secs(3)).as_millis() as u32;
        let mut ages: Vec<u32> = news
            .try_iter()
            .filter_map(|(n, at)| {
                let News::Frame(f) = n else { return None };
                let sent = u32::from_le_bytes(f.meta.try_into().ok()?);
                let age = (at - begin).as_millis() as u32 - sent;
                (sent > settled).then_some(age)
            })
            .collect();
        ages.sort_unstable();
        let count = ages.len();
        let rate = count as u32 / (seconds - 3);
        eprintln!(
            "{line} bit/s: {bits} used, {rate} a second, usually {} ms old, 95% {}, at most {}",
            ages[count / 2],
            ages[count * 95 / 100],
            ages[count - 1]
        );
        assert!(rate >= 10 && ages[count * 95 / 100] < 500);
    }
}
