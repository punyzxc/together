//! Hotkey strings from the settings contract: `Ctrl+Alt+C`.
//!
//! Grammar (same as `settings.schema.json#/$defs/hotkey`): 1 to 4 modifiers
//! (`Ctrl`, `Alt`, `Shift`, `Win`) followed by one key `A-Z`, `0-9` or `F1-F24`.

use std::fmt;

use crate::host::{HotkeyAction, HotkeyFailure, HotkeyFailureKind, HOTKEY_ACTIONS};
use crate::settings::Hotkeys;

pub const MOD_ALT: u32 = 0x1;
pub const MOD_CONTROL: u32 = 0x2;
pub const MOD_SHIFT: u32 = 0x4;
pub const MOD_WIN: u32 = 0x8;

/// A parsed hotkey: `RegisterHotKey` modifier flags and a virtual-key code.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Hotkey {
    pub modifiers: u32,
    pub vk: u32,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HotkeyParseError(pub String);

impl fmt::Display for HotkeyParseError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "invalid hotkey: {}", self.0)
    }
}

impl std::error::Error for HotkeyParseError {}

fn err(msg: &str) -> HotkeyParseError {
    HotkeyParseError(msg.to_owned())
}

impl Hotkey {
    /// Parses a contract hotkey string (case-sensitive, like the schema).
    pub fn parse(s: &str) -> Result<Self, HotkeyParseError> {
        let parts: Vec<&str> = s.split('+').collect();
        let (key, mods) = parts.split_last().ok_or_else(|| err("empty"))?;
        if mods.is_empty() || mods.len() > 4 {
            return Err(err("1 to 4 modifiers required"));
        }
        let mut modifiers = 0;
        for m in mods {
            modifiers |= match *m {
                "Ctrl" => MOD_CONTROL,
                "Alt" => MOD_ALT,
                "Shift" => MOD_SHIFT,
                "Win" => MOD_WIN,
                _ => return Err(err("unknown modifier")),
            };
        }
        let vk = parse_key(key)?;
        Ok(Self { modifiers, vk })
    }
}

fn parse_key(key: &str) -> Result<u32, HotkeyParseError> {
    let bytes = key.as_bytes();
    if bytes.len() == 1 && (bytes[0].is_ascii_uppercase() || bytes[0].is_ascii_digit()) {
        // Virtual-key codes for 0-9 and A-Z equal their ASCII codes.
        return Ok(u32::from(bytes[0]));
    }
    if let Some(n) = key.strip_prefix('F') {
        let valid = !n.is_empty()
            && n.bytes().all(|b| b.is_ascii_digit())
            && !n.starts_with('0')
            && n.len() <= 2;
        if valid {
            if let Ok(n) = n.parse::<u32>() {
                if (1..=24).contains(&n) {
                    return Ok(0x70 + n - 1); // VK_F1 = 0x70
                }
            }
        }
    }
    Err(err("unknown key"))
}

/// Used for "exit click-through" when the configured key is invalid or taken,
/// so a way out of click-through always exists.
pub const FALLBACK_EXIT_CLICK_THROUGH: &str = "Ctrl+Alt+Shift+C";

/// Maps a `WM_HOTKEY` id (1-based, in registration order) to its action.
pub fn action_for_id(id: i32) -> Option<HotkeyAction> {
    let index = usize::try_from(id.checked_sub(1)?).ok()?;
    HOTKEY_ACTIONS.get(index).copied()
}

/// The `WM_HOTKEY` id an action is registered under.
pub(crate) fn id_for_action(action: HotkeyAction) -> i32 {
    HOTKEY_ACTIONS
        .iter()
        .position(|&a| a == action)
        .map_or(0, |i| i as i32 + 1)
}

/// What the click-through hotkey does to the current state. While click-through
/// is on, the key always turns it off (the safety exit); when off it turns it on.
pub fn click_through_after_hotkey(current: bool) -> bool {
    !current
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PlannedHotkey {
    pub action: HotkeyAction,
    pub hotkey: Hotkey,
}

/// Which hotkeys to register and which settings entries failed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HotkeyPlan {
    pub registrations: Vec<PlannedHotkey>,
    pub failures: Vec<HotkeyFailure>,
}

/// The marker failure: no way to leave click-through is registered.
pub fn exit_unavailable() -> HotkeyFailure {
    HotkeyFailure {
        action: HotkeyAction::ToggleClickThrough,
        kind: HotkeyFailureKind::ExitUnavailable,
    }
}

/// True if the failures say the exit hotkey is lost. The app must then refuse
/// to enable click-through.
pub fn exit_hotkey_lost(failures: &[HotkeyFailure]) -> bool {
    failures.contains(&exit_unavailable())
}

/// The fallback to try when registering `failed` for click-through failed
/// after the availability probe passed; `None` if `failed` already is the fallback.
pub fn fallback_after_failed_registration(failed: Hotkey) -> Option<Hotkey> {
    Hotkey::parse(FALLBACK_EXIT_CLICK_THROUGH)
        .ok()
        .filter(|&f| f != failed)
}

/// Pure planning: parses the settings strings and asks `is_free` whether a
/// combination can be used. A failed click-through key is reported but replaced
/// by [`FALLBACK_EXIT_CLICK_THROUGH`] (if that is free) so the exit never disappears.
pub fn plan_registration(hotkeys: &Hotkeys, is_free: &dyn Fn(Hotkey) -> bool) -> HotkeyPlan {
    let strings = [
        &hotkeys.toggle_click_through,
        &hotkeys.toggle_cards,
        &hotkeys.open_window,
    ];
    let mut plan = HotkeyPlan {
        registrations: Vec::new(),
        failures: Vec::new(),
    };
    for (&action, s) in HOTKEY_ACTIONS.iter().zip(strings) {
        let kind = match Hotkey::parse(s) {
            Err(_) => HotkeyFailureKind::InvalidString,
            Ok(hotkey) if is_free(hotkey) => {
                plan.registrations.push(PlannedHotkey { action, hotkey });
                continue;
            }
            Ok(_) => HotkeyFailureKind::Taken,
        };
        plan.failures.push(HotkeyFailure { action, kind });
        if action == HotkeyAction::ToggleClickThrough {
            if let Ok(hotkey) = Hotkey::parse(FALLBACK_EXIT_CLICK_THROUGH) {
                if is_free(hotkey) {
                    plan.registrations.push(PlannedHotkey { action, hotkey });
                    continue;
                }
            }
            plan.failures.push(exit_unavailable());
        }
    }
    plan
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_defaults() {
        let h = Hotkey::parse("Ctrl+Alt+C").unwrap();
        assert_eq!(h.modifiers, MOD_CONTROL | MOD_ALT);
        assert_eq!(h.vk, 0x43);
    }

    #[test]
    fn parses_function_and_digit_keys() {
        assert_eq!(Hotkey::parse("Win+F1").unwrap().vk, 0x70);
        assert_eq!(Hotkey::parse("Win+F24").unwrap().vk, 0x87);
        assert_eq!(Hotkey::parse("Shift+Ctrl+Alt+Win+0").unwrap().vk, 0x30);
    }

    #[test]
    fn rejects_bad_strings() {
        for bad in [
            "",
            "C",
            "Ctrl",
            "Ctrl+",
            "Ctrl+c",
            "ctrl+C",
            "Ctrl+F0",
            "Ctrl+F25",
            "Ctrl+F01",
            "Ctrl+Space",
            "Ctrl+AB",
            "+C",
            "Ctrl+Alt+Shift+Win+Ctrl+C",
            "Ctrl + C",
            "Ctrl+Alt+C ",
        ] {
            assert!(Hotkey::parse(bad).is_err(), "{bad:?} must be rejected");
        }
    }
}

#[cfg(test)]
mod exit_tests {
    use super::*;

    #[test]
    fn exit_lost_only_when_no_fallback_is_free() {
        let hk = Hotkeys {
            toggle_click_through: "Ctrl+Alt+C".into(),
            toggle_cards: "Ctrl+Alt+H".into(),
            open_window: "Ctrl+Alt+T".into(),
        };
        assert!(exit_hotkey_lost(
            &plan_registration(&hk, &|_| false).failures
        ));
        let fb = Hotkey::parse(FALLBACK_EXIT_CLICK_THROUGH).unwrap();
        let only_fb = plan_registration(&hk, &move |h| h == fb);
        assert!(!exit_hotkey_lost(&only_fb.failures));
        assert!(!exit_hotkey_lost(
            &plan_registration(&hk, &|_| true).failures
        ));
    }

    #[test]
    fn failed_final_registration_falls_back_once() {
        let fb = Hotkey::parse(FALLBACK_EXIT_CLICK_THROUGH).unwrap();
        let other = Hotkey::parse("Ctrl+Alt+C").unwrap();
        assert_eq!(fallback_after_failed_registration(other), Some(fb));
        assert_eq!(fallback_after_failed_registration(fb), None);
    }
}
