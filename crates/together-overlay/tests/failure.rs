//! Drawing breaks: the owner of the cards hears of it and can start again.

mod common;

use common::*;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use together_core::Shape;
use together_overlay::{OverlayEvent, OverlayHost};

#[test]
fn a_failure_in_the_drawing_thread_is_reported() {
    let Some(device) = device() else { return };
    let host = OverlayHost::new(device.clone()).expect("host");
    let card = card(
        &host,
        config(&host, offscreen_x(), (200, 200), Shape::Circle),
    );
    let (tripped, lost) = (AtomicBool::new(false), Arc::new(AtomicBool::new(false)));
    let heard = lost.clone();
    host.set_event_callback(Some(Arc::new(move |ev| {
        if matches!(ev, OverlayEvent::DeviceLost) {
            heard.store(true, Ordering::SeqCst);
        } else if !tripped.swap(true, Ordering::SeqCst) {
            panic!("a failure on purpose");
        }
    })));
    let _ = host.set_exclude_from_capture_all(true);
    assert!(
        wait_until(|| lost.load(Ordering::SeqCst)),
        "nobody was told"
    );
    // Nothing waits for the thread that is gone.
    assert!(wait_until(|| host.set_click_through_all(true).is_err()));
    drop(card);
    drop(host);
    OverlayHost::new(device).expect("a new host");
}
