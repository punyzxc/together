//! Together main window: pick a call window, mark participant regions, show floating cards.
//!
//! The library holds everything testable (i18n, region maths, engine); `main.rs` only starts
//! [`app::run`].

pub mod app;
pub mod engine;
pub mod exit_hotkey;
pub mod i18n;
pub mod placement;
pub mod regions;
pub mod still;

slint::include_modules!();
