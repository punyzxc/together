//! AC3: Given click-through is on, when the hotkey is pressed, then it turns
//! off even if no Together window has focus.
//!
//! "Without focus" holds because the hotkey is a system-wide `RegisterHotKey`
//! on a hidden message-only window. Pure parts are tested directly; the OS
//! registration uses an obscure combination (Ctrl+Alt+Shift+F24) that is
//! released on drop. No key presses are ever synthesized.
//!
//! Needs from the crate (public, pure):
//! - `hotkey::action_for_id(i32) -> Option<HotkeyAction>`: the `WM_HOTKEY` id mapping;
//! - `hotkey::click_through_after_hotkey(current: bool) -> bool`;
//! - `hotkey::plan_registration(&Hotkeys, &dyn Fn(Hotkey) -> bool) -> HotkeyPlan`
//!   (`registrations: Vec<PlannedHotkey { action, hotkey }>`, `failures`);
//! - `hotkey::FALLBACK_EXIT_CLICK_THROUGH: &str`, used when the configured
//!   click-through key is invalid or taken, so the exit is never lost.

use together_system::hotkey::{
    action_for_id, click_through_after_hotkey, plan_registration, Hotkey,
    FALLBACK_EXIT_CLICK_THROUGH,
};
use together_system::settings::{Hotkeys, Settings};
use together_system::{HotkeyAction, HotkeyFailure, HotkeyFailureKind, SystemConfig, SystemHost};

type Case = (&'static str, Hotkeys, Box<dyn Fn(Hotkey) -> bool>);

fn defaults() -> Hotkeys {
    Settings::default().hotkeys
}

#[test]
fn pressing_the_hotkey_with_click_through_on_turns_it_off() {
    assert!(!click_through_after_hotkey(true));
}

#[test]
fn hotkey_ids_map_to_actions_and_unknown_ids_are_ignored() {
    assert_eq!(action_for_id(1), Some(HotkeyAction::ToggleClickThrough));
    assert_eq!(action_for_id(2), Some(HotkeyAction::ToggleCards));
    assert_eq!(action_for_id(3), Some(HotkeyAction::OpenWindow));
    for id in [0, 4, -1, i32::MAX] {
        assert_eq!(action_for_id(id), None);
    }
}

#[test]
fn defaults_register_all_three_actions_with_no_failures() {
    let plan = plan_registration(&defaults(), &|_| true);
    assert!(plan.failures.is_empty());
    let actions: Vec<_> = plan.registrations.iter().map(|r| r.action).collect();
    assert_eq!(
        actions,
        vec![
            HotkeyAction::ToggleClickThrough,
            HotkeyAction::ToggleCards,
            HotkeyAction::OpenWindow
        ]
    );
}

#[test]
fn the_exit_click_through_action_is_always_registered() {
    let free = |_: Hotkey| true;
    let taken_default = Hotkey::parse(&defaults().toggle_click_through).unwrap();
    let cases: Vec<Case> = vec![
        (
            "invalid string",
            Hotkeys {
                toggle_click_through: "nonsense".into(),
                ..defaults()
            },
            Box::new(free),
        ),
        (
            "empty string",
            Hotkeys {
                toggle_click_through: String::new(),
                ..defaults()
            },
            Box::new(free),
        ),
        (
            "taken by another app",
            defaults(),
            Box::new(move |h| h != taken_default),
        ),
    ];
    for (label, hk, is_free) in cases {
        let plan = plan_registration(&hk, &*is_free);
        assert!(
            plan.registrations
                .iter()
                .any(|r| r.action == HotkeyAction::ToggleClickThrough),
            "{label}: exit hotkey must still be registered (fallback)"
        );
        assert!(
            plan.failures
                .iter()
                .any(|f| f.action == HotkeyAction::ToggleClickThrough),
            "{label}: the conflict must be reported"
        );
        let fallback = plan
            .registrations
            .iter()
            .find(|r| r.action == HotkeyAction::ToggleClickThrough)
            .unwrap();
        assert_eq!(
            fallback.hotkey,
            Hotkey::parse(FALLBACK_EXIT_CLICK_THROUGH).unwrap(),
            "{label}"
        );
    }
}

#[test]
fn registration_conflict_is_reported_as_a_failure_kind() {
    let taken = Hotkey::parse(&defaults().toggle_cards).unwrap();
    let plan = plan_registration(&defaults(), &move |h| h != taken);
    assert_eq!(
        plan.failures,
        vec![HotkeyFailure {
            action: HotkeyAction::ToggleCards,
            kind: HotkeyFailureKind::Taken
        }]
    );
    assert!(
        plan.registrations
            .iter()
            .all(|r| r.action != HotkeyAction::ToggleCards),
        "only the exit hotkey gets a fallback; other actions stay unregistered"
    );
    assert!(plan
        .registrations
        .iter()
        .any(|r| r.action == HotkeyAction::ToggleClickThrough));
}

#[test]
fn fallback_is_a_valid_distinct_combination() {
    let fb = Hotkey::parse(FALLBACK_EXIT_CLICK_THROUGH).unwrap();
    assert_ne!(fb, Hotkey::parse(&defaults().toggle_click_through).unwrap());
}

#[test]
fn if_even_the_fallback_is_taken_the_failure_is_still_reported() {
    let plan = plan_registration(&defaults(), &|_| false);
    assert!(plan.failures.iter().any(
        |f| f.action == HotkeyAction::ToggleClickThrough && f.kind == HotkeyFailureKind::Taken
    ));
}

#[test]
fn hotkey_strings_follow_the_contract_grammar() {
    assert!(Hotkey::parse("Ctrl+Alt+Shift+F24").is_ok());
    for bad in ["", "C", "Ctrl+", "Ctrl+Alt+Shift+Win+Ctrl+C", "Ctrl+f1"] {
        assert!(Hotkey::parse(bad).is_err(), "{bad:?}");
    }
}

#[test]
fn real_registration_with_an_obscure_combination_works_and_is_released_on_drop() {
    // Hidden message-only window, no tray icon, no focus change.
    let pid = std::process::id();
    let cfg = |tag: &str| SystemConfig {
        names: together_system::instance::InstanceNames {
            mutex: format!("Local\\Together.Ac3Test.{tag}.{pid}"),
            window_class: format!("Together.Ac3Test.{tag}.{pid}"),
        },
        tray_enabled: false,
        light_taskbar: false,
    };
    let hk = Hotkeys {
        toggle_click_through: "Ctrl+Alt+Shift+F24".into(),
        toggle_cards: "Ctrl+Alt+Shift+F23".into(),
        open_window: "Ctrl+Alt+Shift+F22".into(),
    };
    let a = SystemHost::start(cfg("a"), || {}).unwrap();
    let first = a.register_hotkeys(&hk);
    if !first.is_empty() {
        // Combination owned by something else on this machine: nothing to prove.
        return;
    }
    // A second owner of the same keys is refused with Taken (exit keeps a fallback).
    let b = SystemHost::start(cfg("b"), || {}).unwrap();
    let second = b.register_hotkeys(&hk);
    assert!(second.iter().any(
        |f| f.action == HotkeyAction::ToggleClickThrough && f.kind == HotkeyFailureKind::Taken
    ));
    drop(a); // unregisters
    drop(b);
    // Released: a new host can take the same combination again.
    let c = SystemHost::start(cfg("c"), || {}).unwrap();
    assert!(c.register_hotkeys(&hk).is_empty());
}

#[test]
fn when_no_exit_hotkey_can_be_registered_the_failure_says_so() {
    use together_system::hotkey::exit_hotkey_lost;
    let none_free = plan_registration(&defaults(), &|_| false);
    assert!(exit_hotkey_lost(&none_free.failures));
    assert!(none_free
        .failures
        .iter()
        .any(|f| f.kind == HotkeyFailureKind::ExitUnavailable));
    // With the fallback available the exit is kept, so the app may enable click-through.
    let fb = Hotkey::parse(FALLBACK_EXIT_CLICK_THROUGH).unwrap();
    let ok = plan_registration(&defaults(), &move |h| h == fb);
    assert!(!exit_hotkey_lost(&ok.failures));
}
