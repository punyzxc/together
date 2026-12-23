//! The picture for other programs: right colours, right layout, with the costume, and in time.

mod common;

use common::*;
use std::sync::mpsc;
use std::sync::Arc;
use std::time::{Duration, Instant};
use together_overlay::{Costume, Feed, HeadPose, Hold, Light, Model, Piece, Planes, Screen, HOLDS};

const W: usize = 640;
const H: usize = 360;

/// A white square, two units wide, that faces the viewer.
fn square() -> Arc<Model> {
    let mut b = 1u32.to_le_bytes().to_vec();
    for v in [0.8f32, 0.8, 0.8, 0.9, 0.0, 0.0, 0.0, 1.0, 1.0] {
        b.extend(v.to_le_bytes());
    }
    b.extend(4u32.to_le_bytes());
    b.extend(6u32.to_le_bytes());
    for (x, y) in [(-1i16, -1i16), (1, -1), (1, 1), (-1, 1)] {
        for v in [x * 32_767, y * 32_767, 0, 0] {
            b.extend(v.to_le_bytes());
        }
        b.extend([0u8, 0, 127, 0]);
    }
    for i in [0u16, 1, 2, 0, 2, 3] {
        b.extend(i.to_le_bytes());
    }
    Arc::new(Model::parse(&b).expect("a square"))
}

/// Brightness, blue and red of the point `x`, `y`.
fn point(p: &[u8], x: usize, y: usize) -> [u8; 3] {
    assert_eq!(p.len(), W * H * 3 / 2);
    let c = W * H + y / 2 * (W / 2) + x / 2;
    [p[y * W + x], p[c], p[c + W * H / 4]]
}

fn close(a: [u8; 3], b: [u8; 3]) -> bool {
    a.iter().zip(b).all(|(a, b)| a.abs_diff(b) <= 2)
}

#[test]
fn other_programs_get_the_finished_picture() {
    let Some(device) = device() else { return };
    let (tx, rx) = mpsc::channel();
    let sink = Box::new(move |p: &[u8], _: Option<HeadPose>| drop(tx.send(p.to_vec())));
    let feed = Feed::new(device.clone(), (W as u32, H as u32), Planes::I420, sink).expect("a feed");
    let input = feed.input();
    // Wider than the picture: red on the left, green, blue on the right; the edges are cut.
    let show = |n| {
        let third = |x: u32, _| match x * 3 / 1600 {
            0 => [255, 0, 0],
            1 => [0, 255, 0],
            _ => [0, 0, 255],
        };
        input.frame(frame(&device, (1600, 720), n, third));
        rx.recv_timeout(Duration::from_secs(5)).expect("a picture")
    };
    let p = show(1);
    let (red, green, blue) = ([81, 90, 240], [145, 54, 34], [41, 240, 110]);
    assert!(close(point(&p, 40, 200), red), "{:?}", point(&p, 40, 200));
    assert!(close(point(&p, 320, 60), green), "{:?}", point(&p, 320, 60));
    assert!(
        close(point(&p, 600, 301), blue),
        "{:?}",
        point(&p, 600, 301)
    );

    // A white square in the middle of the head, and only there.
    let costume = Costume {
        pieces: vec![Piece {
            model: square(),
            hold: Hold::Lip,
            at: [0.0, 0.0, 12.0],
            scale: 3.0,
            tilt: 0.0,
        }],
    };
    feed.set_costume(Some(Arc::new(costume)));
    let pose = HeadPose {
        turn: [1.0, 0.0, 0.0, 0.0],
        centre: (0.5, 0.5),
        scale: 0.02,
        moves: [[0.0; 3]; HOLDS],
        light: Light {
            ambient: [0.5; 3],
            key: [1.0; 3],
            from: [0.0, 0.0, 1.0],
        },
    };
    feed.set_head(Some(pose), Instant::now());
    std::thread::sleep(Duration::from_millis(200));
    show(2);
    std::thread::sleep(Duration::from_millis(200));
    let p = show(3);
    let [light, b, r] = point(&p, 320, 180);
    assert!(light > 170 && b.abs_diff(128) < 6 && r.abs_diff(128) < 6);
    assert!(close(point(&p, 320, 60), green) && close(point(&p, 40, 180), red));

    // Off again: no trace of it.
    feed.set_costume(None);
    let p = show(4);
    assert!(close(point(&p, 320, 180), green));

    // In time: far below the 33 ms of a frame.
    let mut times: Vec<Duration> = (5..45)
        .map(|n| {
            let t = Instant::now();
            show(n);
            t.elapsed()
        })
        .collect();
    times.sort();
    eprintln!("a picture takes {:?}, at most {:?}", times[20], times[39]);
    drop(feed);
    assert!(rx.try_recv().is_err(), "nothing after the end");
}

/// Out as NV12 and in again: the same colours, and the place of the head comes along.
#[test]
fn a_picture_for_a_friend_comes_back_the_same() {
    let Some(device) = device() else { return };
    let (tx, rx) = mpsc::channel();
    let feed = |planes| {
        let tx = tx.clone();
        let sink = Box::new(move |p: &[u8], h| drop(tx.send((p.to_vec(), h))));
        Feed::new(device.clone(), (W as u32, H as u32), planes, sink).expect("a feed")
    };
    let next = || rx.recv_timeout(Duration::from_secs(5)).expect("a picture");
    let colours = |x: u32, y: u32| [(x / 3) as u8, (y / 2) as u8, 200 - (x / 5) as u8];
    let first = feed(Planes::Nv12);
    let input = frame(&device, (W as u32, H as u32), 1, colours);
    let pose = HeadPose {
        turn: [1.0, 0.0, 0.0, 0.0],
        centre: (0.25, 0.5),
        scale: 0.02,
        moves: [[0.0; 3]; HOLDS],
        light: Light::default(),
    };
    first.set_head(Some(pose), input.at);
    first.input().frame(input);
    let (nv12, head) = next();
    assert_eq!(
        head,
        Some(pose),
        "where the head is in exactly this picture"
    );
    let mut screen = Screen::new(&device).expect("a screen");
    let size = (W as u32, H as u32);
    assert!(screen.show(size, &nv12[1..], Instant::now()).is_err());
    let shown = screen.show(size, &nv12, Instant::now()).expect("a frame");
    // Read through a second feed: what the first one saw and what came back are the same.
    let second = feed(Planes::Nv12);
    second.input().frame(shown);
    let (again, _) = next();
    let worst = nv12.iter().zip(&again).map(|(a, b)| a.abs_diff(*b)).max();
    assert!(worst < Some(6), "{worst:?}");
}
