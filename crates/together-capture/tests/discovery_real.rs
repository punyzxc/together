use together_capture::discovery::{enumerate, SourceWatcher};

#[test]
fn enumerate_real_windows_does_not_crash_prints_counts_only() {
    // Own-pid exclusion is covered by the unit tests; the test harness owns no windows.
    println!("candidates: {}", enumerate().len());
}

#[test]
fn watcher_starts_and_stops_cleanly() {
    if let Ok((w, rx)) = SourceWatcher::start() {
        drop(w);
        // After shutdown the sender is dropped, so the channel disconnects.
        while rx.try_recv().is_ok() {}
        assert!(rx.recv().is_err());
    }
}
