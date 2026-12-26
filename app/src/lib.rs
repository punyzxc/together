//! Together: shows the cameras of a running call as cards on top of everything.
//!
//! [`pilot`] does the work on its own thread; [`app`] is the window, tray and settings around it.

pub mod app;
pub mod awake;
pub mod camera;
pub mod climb;
pub mod cover;
pub mod decor;
pub mod i18n;
pub mod invitation;
pub mod light;
pub mod pace;
pub mod people;
pub mod pilot;
pub mod spots;
pub mod store;

slint::include_modules!();
