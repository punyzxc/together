//! Hotkey strings from the settings contract: `Ctrl+Alt+C`.
//!
//! Grammar (same as `settings.schema.json#/$defs/hotkey`): 1 to 4 modifiers
//! (`Ctrl`, `Alt`, `Shift`, `Win`) followed by one key `A-Z`, `0-9` or `F1-F24`.

use std::fmt;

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
