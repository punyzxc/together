//! Offscreen renderer for the D-10 design screens.
//!
//! A custom `slint::platform::Platform` hands out `MinimalSoftwareWindow`s, which are
//! plain in-memory surfaces: no OS window is ever created, nothing is shown, focus is
//! never touched. Each shot is a fresh component instance so that no animation is
//! captured mid-transition.

use slint::platform::software_renderer::{MinimalSoftwareWindow, RepaintBufferType};
use slint::platform::{Platform, WindowAdapter};
use slint::ComponentHandle;
use std::path::{Path, PathBuf};
use std::rc::Rc;

slint::include_modules!();

struct Offscreen;

impl Platform for Offscreen {
    fn create_window_adapter(&self) -> Result<Rc<dyn WindowAdapter>, slint::PlatformError> {
        Ok(MinimalSoftwareWindow::new(RepaintBufferType::NewBuffer))
    }
}

const W: u32 = 1100;
const H: u32 = 720;

fn save_png(path: &Path, rgba: &[u8], w: u32, h: u32) {
    let file = std::fs::File::create(path).expect("create png");
    let mut enc = png::Encoder::new(std::io::BufWriter::new(file), w, h);
    enc.set_color(png::ColorType::Rgba);
    enc.set_depth(png::BitDepth::Eight);
    enc.write_header()
        .expect("png header")
        .write_image_data(rgba)
        .expect("png data");
}

fn shot(out: &Path, name: &str, setup: impl FnOnce(&Preview)) {
    let ui = Preview::new().expect("instantiate");
    setup(&ui);
    ui.window().set_size(slint::PhysicalSize::new(W, H));
    let snap = ui.window().take_snapshot().expect("snapshot");
    let path = out.join(format!("{name}.png"));
    save_png(&path, snap.as_bytes(), snap.width(), snap.height());
    println!("wrote {name}.png {}x{}", snap.width(), snap.height());
}

fn main() {
    slint::platform::set_platform(Box::new(Offscreen)).expect("platform");
    let out: PathBuf = std::env::args()
        .nth(1)
        .map(PathBuf::from)
        .unwrap_or_else(|| Path::new(env!("CARGO_MANIFEST_DIR")).join("../shots"));
    std::fs::create_dir_all(&out).expect("out dir");
    for dark in [true, false] {
        let theme = if dark { "dark" } else { "light" };
        let cfg = |ui: &Preview, screen: i32, state: SourceState, ct: bool| {
            ui.global::<Theme>().set_dark(dark);
            ui.global::<Theme>().set_reduced_motion(true);
            ui.set_screen(screen);
            ui.set_state(state);
            ui.set_click_through(ct);
        };
        shot(&out, &format!("home-live-{theme}"), |ui| cfg(ui, 0, SourceState::Live, false));
        shot(&out, &format!("home-empty-{theme}"), |ui| cfg(ui, 0, SourceState::None, false));
        shot(&out, &format!("home-paused-{theme}"), |ui| cfg(ui, 0, SourceState::Paused, false));
        shot(&out, &format!("home-lost-{theme}"), |ui| cfg(ui, 0, SourceState::Lost, false));
        shot(&out, &format!("home-lowconf-{theme}"), |ui| cfg(ui, 0, SourceState::LowConfidence, false));
        shot(&out, &format!("home-clickthrough-{theme}"), |ui| cfg(ui, 0, SourceState::Live, true));
        shot(&out, &format!("sources-{theme}"), |ui| cfg(ui, 1, SourceState::Live, false));
        shot(&out, &format!("appearance-{theme}"), |ui| cfg(ui, 2, SourceState::Live, false));
        shot(&out, &format!("layouts-{theme}"), |ui| cfg(ui, 3, SourceState::Live, false));
        shot(&out, &format!("settings-{theme}"), |ui| cfg(ui, 4, SourceState::Live, false));
        shot(&out, &format!("about-{theme}"), |ui| cfg(ui, 5, SourceState::Live, false));
        shot(&out, &format!("components-controls-{theme}"), |ui| cfg(ui, 6, SourceState::Live, false));
        shot(&out, &format!("components-patterns-{theme}"), |ui| cfg(ui, 7, SourceState::Live, false));
    }
}
