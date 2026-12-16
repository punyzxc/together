//! System integration for Together: settings persistence, single instance,
//! global hotkeys, tray icon and the autostart helper.
//!
//! No extra crates beyond `windows`, `serde` and `serde_json` are used: hotkeys
//! (`RegisterHotKey`) and the tray (`Shell_NotifyIconW`) live on one hidden
//! message-only window owned by [`SystemHost`].

pub mod autostart;
mod host;
pub mod hotkey;
pub mod instance;
pub mod settings;

pub use host::{
    HotkeyAction, HotkeyFailure, HotkeyFailureKind, SystemConfig, SystemEvent, SystemHost,
    TrayAction,
};
