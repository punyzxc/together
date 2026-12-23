//! Things worn on the head: place, hiding, light and fading, on real cards outside the desktop.

mod common;

use common::*;
use std::sync::Arc;
use std::time::{Duration, Instant};
use together_core::Shape;
use together_overlay::{
    CardHandle, Costume, HeadPose, Hold, Light, Model, OverlayHost, Piece, HOLDS,
};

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

/// The square with a half width of `scale` centimetres at `at`.
fn wear(at: [f32; 3], scale: f32) -> Option<Arc<Costume>> {
    Some(Arc::new(Costume {
        pieces: vec![Piece {
            model: square(),
            hold: Hold::Lip,
            at,
            scale,
            tilt: 0.0,
        }],
    }))
}

/// The head in the middle of a card of 400 x 400, five pixels per centimetre.
const FRONT: HeadPose = HeadPose {
    turn: [1.0, 0.0, 0.0, 0.0],
    centre: (0.5, 0.5),
    scale: 0.0125,
    moves: [[0.0; 3]; HOLDS],
    light: Light {
        ambient: [0.5; 3],
        key: [1.0; 3],
        from: [0.0, 0.0, 1.0],
    },
};

/// Green of the card `x`, `y` centimetres from the middle of the head; the video is black.
fn green(c: &CardHandle, x: f32, y: f32) -> u8 {
    let v = c.readback().expect("readback").video();
    v.pixel((200.0 + x * 5.0) as u32, (200.0 - y * 5.0) as u32)[1]
}

fn settle(host: &OverlayHost) {
    sync(host);
    std::thread::sleep(Duration::from_millis(300));
}

#[test]
fn it_sits_on_the_head_and_goes_with_it() {
    let dev = device().expect("GPU");
    let host = OverlayHost::new(dev.clone()).expect("host");
    let cfg = config(&host, 0, (400, 400), Shape::Rect);
    let slot = cfg.frames.clone();
    let c = card(&host, cfg);
    slot.set(frame(&dev, (400, 400), 1, |_, _| [0; 3]));
    c.set_costume(wear([0.0, 0.0, 12.0], 3.0)).unwrap();
    c.set_head(Some(FRONT), Instant::now()).unwrap();
    settle(&host);
    let lit = green(&c, 0.0, 0.0);
    assert!(lit > 150, "in front of the face: {lit}");
    assert!(green(&c, 6.0, 0.0) < 10, "beside it");

    // Turned to the right of the picture by 60 degrees: 12 cm in front become 10 cm aside.
    let half = 30f32.to_radians();
    let turned = HeadPose {
        turn: [half.cos(), 0.0, half.sin(), 0.0],
        ..FRONT
    };
    c.set_head(Some(turned), Instant::now()).unwrap();
    settle(&host);
    assert!(green(&c, 11.0, 0.0) > 60, "it turned with the head");
    assert!(green(&c, 0.0, 0.0) < 10);

    // The lip moved down by two centimetres and takes it along.
    let mut open = FRONT;
    open.moves[Hold::Lip as usize] = [0.0, -4.0, 0.0];
    c.set_head(Some(open), Instant::now()).unwrap();
    settle(&host);
    assert!(green(&c, 0.0, -6.5) > 100 && green(&c, 0.0, 2.0) < 10);

    // A face in the dark wears dark things, but they can be seen.
    let dim = HeadPose {
        light: Light {
            ambient: [0.05; 3],
            key: [0.1; 3],
            ..FRONT.light
        },
        ..FRONT
    };
    c.set_head(Some(dim), Instant::now()).unwrap();
    settle(&host);
    let dark = green(&c, 0.0, 0.0);
    assert!((30..lit / 2).contains(&dark), "{dark} of {lit}");

    // Behind the head only what sticks out is seen.
    c.set_costume(wear([0.0, 0.0, -14.0], 14.0)).unwrap();
    c.set_head(Some(FRONT), Instant::now()).unwrap();
    settle(&host);
    assert!(green(&c, 0.0, 0.0) < 10, "hidden by the head");
    assert!(green(&c, 9.5, 0.0) > 100, "seen beside the head");

    // The head is lost: it fades away. Back again: it is there.
    c.set_head(None, Instant::now()).unwrap();
    for i in 2..12 {
        slot.set(frame(&dev, (400, 400), i, |_, _| [0; 3]));
        std::thread::sleep(Duration::from_millis(40));
    }
    assert!(green(&c, 9.5, 0.0) < 10, "gone with the head");
    c.set_head(Some(FRONT), Instant::now()).unwrap();
    for i in 12..22 {
        slot.set(frame(&dev, (400, 400), i, |_, _| [0; 3]));
        std::thread::sleep(Duration::from_millis(40));
    }
    assert!(green(&c, 9.5, 0.0) > 100, "back with the head");
    c.set_costume(None).unwrap();
    settle(&host);
    assert!(green(&c, 9.5, 0.0) < 10, "taken off");
}

#[test]
fn cards_of_different_sizes_wear_the_same_thing() {
    let dev = device().expect("GPU");
    let host = OverlayHost::new(dev.clone()).expect("host");
    let costume = wear([0.0, 0.0, 12.0], 3.0);
    let cards: Vec<_> = [(400, 400), (240, 240), (300, 200)]
        .into_iter()
        .enumerate()
        .map(|(i, size)| {
            let cfg = config(&host, i as i32 * 500, size, Shape::Rect);
            cfg.frames.set(frame(&dev, size, 1, |_, _| [0; 3]));
            let c = card(&host, cfg);
            c.set_costume(costume.clone()).unwrap();
            c.set_head(Some(FRONT), Instant::now()).unwrap();
            (c, size)
        })
        .collect();
    settle(&host);
    for (c, (w, h)) in &cards {
        let v = c.readback().expect("readback").video();
        assert!(v.pixel(w / 2, h / 2)[1] > 150, "{w} x {h}");
        assert!(v.pixel(4, 4)[1] < 10);
    }
}
