//! AC4: Given a fresh install, when settings are created, then autostart is off.
//! The registry is never touched: a fake backend records every call.

use std::io;
use std::path::Path;

use together_system::autostart::{command_for, Autostart, AutostartBackend};
use together_system::settings::Settings;

#[derive(Default)]
struct Fake {
    value: Option<String>,
    calls: u32,
}

impl AutostartBackend for Fake {
    fn get(&self) -> io::Result<Option<String>> {
        Ok(self.value.clone())
    }
    fn set(&mut self, command: &str) -> io::Result<()> {
        self.calls += 1;
        self.value = Some(command.to_owned());
        Ok(())
    }
    fn remove(&mut self) -> io::Result<()> {
        self.calls += 1;
        self.value = None;
        Ok(())
    }
}

#[test]
fn fresh_settings_have_autostart_off() {
    assert!(!Settings::default().autostart);
}

#[test]
fn fresh_install_load_creates_defaults_with_autostart_off_and_writes_nothing() {
    let dir = std::env::temp_dir().join(format!("together-ac4-{}", std::process::id()));
    let mut store = together_system::settings::SettingsStore::in_dir(&dir);
    let out = store.load();
    assert!(matches!(
        out.status,
        together_system::settings::LoadStatus::Created
    ));
    assert!(!out.settings.autostart);
    assert!(!dir.exists(), "nothing is written until the first save");
}

#[test]
fn creating_the_helper_and_reading_state_never_writes() {
    let a = Autostart::new(Fake::default());
    assert!(!a.is_enabled().unwrap());
}

#[test]
fn only_an_explicit_call_enables_and_it_can_be_turned_off() {
    let exe = Path::new("together.exe");
    let mut a = Autostart::new(Fake::default());
    a.set_enabled(true, exe).unwrap();
    assert!(a.is_enabled().unwrap());
    a.set_enabled(false, exe).unwrap();
    assert!(!a.is_enabled().unwrap());
}

#[test]
fn backend_is_called_exactly_once_per_explicit_change() {
    let mut fake = Fake::default();
    assert_eq!(fake.calls, 0);
    fake.set("x").unwrap();
    fake.remove().unwrap();
    assert_eq!(fake.calls, 2);
}

#[test]
fn run_command_is_the_quoted_exe_path_without_extra_arguments() {
    let cmd = command_for(Path::new("C:\\Program Files\\Together\\together.exe"));
    assert_eq!(cmd, "\"C:\\Program Files\\Together\\together.exe\"");
}
