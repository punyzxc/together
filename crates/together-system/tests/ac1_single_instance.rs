//! AC1: Given Together is running, when a second instance starts, then it
//! activates the first and exits.
//!
//! Only the signal is tested (the real activation of the main window belongs
//! to the app). Names are unique per process, so a running Together is never
//! touched. No tray icon, no visible window, no focus change: `SystemHost`
//! owns a hidden message-only window.

use std::process::Command;
use std::time::Duration;

use together_system::instance::{acquire_named, Instance, InstanceNames};
use together_system::{SystemConfig, SystemEvent, SystemHost};

fn names(tag: &str, suffix: &str) -> InstanceNames {
    InstanceNames {
        mutex: format!("Local\\Together.AcTest.{tag}.{suffix}"),
        window_class: format!("Together.AcTest.{tag}.{suffix}"),
    }
}

fn config(names: InstanceNames) -> SystemConfig {
    SystemConfig {
        names,
        tray_enabled: false, // never add a tray icon from tests
        light_taskbar: false,
    }
}

#[test]
fn given_running_when_second_starts_then_first_gets_activation_and_second_is_secondary() {
    let n = names("same-process", &std::process::id().to_string());
    // Given Together is running (primary lock + its hidden message window).
    let host = SystemHost::start(config(n.clone()), || {}).unwrap();
    let first = acquire_named(&n).unwrap();
    assert!(matches!(first, Instance::Primary(_)), "first acquire wins");

    // When a second instance starts.
    let second = acquire_named(&n).unwrap();

    // Then it reports "already running" with the signal delivered (so it can exit)...
    assert!(
        matches!(second, Instance::Secondary { signal_sent: true }),
        "second acquire must be Secondary with the activation signal sent"
    );
    // ...and the first receives the activation request.
    let ev = host.events().recv_timeout(Duration::from_secs(5)).unwrap();
    assert_eq!(ev, SystemEvent::ActivateRequested);
}

#[test]
fn each_extra_instance_signals_again() {
    let n = names("repeat", &std::process::id().to_string());
    let host = SystemHost::start(config(n.clone()), || {}).unwrap();
    let _first = acquire_named(&n).unwrap();
    for _ in 0..2 {
        assert!(matches!(
            acquire_named(&n).unwrap(),
            Instance::Secondary { signal_sent: true }
        ));
        assert_eq!(
            host.events().recv_timeout(Duration::from_secs(5)).unwrap(),
            SystemEvent::ActivateRequested
        );
    }
}

#[test]
fn secondary_without_a_primary_window_still_exits_without_signal() {
    // Primary holds the lock but its window is not up (still starting): the
    // second instance must not hang forever and must report that no signal was sent.
    let n = names("no-window", &std::process::id().to_string());
    let first = acquire_named(&n).unwrap();
    assert!(matches!(first, Instance::Primary(_)));
    let second = acquire_named(&n).unwrap();
    assert!(matches!(second, Instance::Secondary { signal_sent: false }));
}

#[test]
fn lock_is_released_when_the_primary_exits() {
    let n = names("release", &std::process::id().to_string());
    let first = acquire_named(&n).unwrap();
    assert!(matches!(first, Instance::Primary(_)));
    drop(first);
    assert!(matches!(acquire_named(&n).unwrap(), Instance::Primary(_)));
}

#[test]
fn production_names_contain_no_user_data_and_are_session_local() {
    let d = InstanceNames::default();
    assert!(d.mutex.starts_with("Local\\"), "per logon session");
    assert!(d.mutex.contains("Together"));
    assert!(d.window_class.contains("Together"));
}

/// Child half of the cross-process test below. Does nothing unless the parent
/// test sets the environment, so a plain `cargo test` run passes it trivially.
#[test]
fn child_acts_as_second_instance() {
    let Ok(suffix) = std::env::var("TOGETHER_ACTEST_CHILD_SUFFIX") else {
        return;
    };
    let second = acquire_named(&names("cross-process", &suffix)).unwrap();
    assert!(
        matches!(second, Instance::Secondary { signal_sent: true }),
        "child process must see the parent as primary and signal it"
    );
}

#[test]
fn second_process_activates_first_process() {
    let suffix = format!("{}-parent", std::process::id());
    let n = names("cross-process", &suffix);
    let host = SystemHost::start(config(n.clone()), || {}).unwrap();
    let _first = acquire_named(&n).unwrap();

    // The "second instance" is a real separate process (this test binary).
    let exe = std::env::current_exe().unwrap();
    let status = Command::new(exe)
        .args([
            "--exact",
            "child_acts_as_second_instance",
            "--test-threads=1",
        ])
        .env("TOGETHER_ACTEST_CHILD_SUFFIX", &suffix)
        .status()
        .unwrap();
    assert!(status.success(), "second process must exit successfully");

    assert_eq!(
        host.events().recv_timeout(Duration::from_secs(5)).unwrap(),
        SystemEvent::ActivateRequested
    );
}
