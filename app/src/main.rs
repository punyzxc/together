#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

fn main() {
    if let Err(e) = together::app::run() {
        eprintln!("[together] fatal: {e}");
        std::process::exit(1);
    }
}
