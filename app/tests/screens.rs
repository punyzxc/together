//! Headless render of the panel. A custom platform hands out in-memory software windows:
//! no OS window is created, nothing is shown, focus is never touched.
//! `TOGETHER_SHOTS_DIR` saves the pictures as PNG for a human look.
//! One #[test] only: the platform and Slint components are bound to this thread.

use slint::platform::software_renderer::{MinimalSoftwareWindow, RepaintBufferType};
use slint::platform::{Platform, WindowAdapter, WindowEvent};
use slint::{ComponentHandle, ModelRc, VecModel};
use std::rc::Rc;
use together::i18n::{self, Lang};
use together::{app, MainWindow, Mark, Status, Theme};

struct Offscreen;
impl Platform for Offscreen {
    fn create_window_adapter(&self) -> Result<Rc<dyn WindowAdapter>, slint::PlatformError> {
        Ok(MinimalSoftwareWindow::new(RepaintBufferType::NewBuffer))
    }
}

const W: f32 = 360.0;
const H: f32 = 560.0;

fn shot(ui: &MainWindow, name: &str, scale: f32) {
    ui.window().dispatch_event(WindowEvent::ScaleFactorChanged {
        scale_factor: scale,
    });
    ui.window().set_size(slint::PhysicalSize::new(
        (if ui.get_page() == 2 { 760.0 } else { W } * scale) as u32,
        (H * scale) as u32,
    ));
    slint::platform::update_timers_and_animations();
    let snap = ui.window().take_snapshot().expect("snapshot");
    let px = snap.as_bytes();
    assert!(
        px.chunks(4).any(|p| p != &px[..4]),
        "{name}: one flat colour"
    );
    if let Ok(dir) = std::env::var("TOGETHER_SHOTS_DIR") {
        let f = std::fs::File::create(std::path::Path::new(&dir).join(format!("{name}.png")))
            .expect("create png");
        let mut e = png::Encoder::new(f, snap.width(), snap.height());
        e.set_color(png::ColorType::Rgba);
        e.set_depth(png::BitDepth::Eight);
        e.write_header()
            .and_then(|mut w| w.write_image_data(px))
            .expect("write png");
    }
}

fn fit(ui: &MainWindow, lang: Lang, scale: f32) {
    ui.window().dispatch_event(WindowEvent::ScaleFactorChanged {
        scale_factor: scale,
    });
    assert!((ui.get_scale() - scale).abs() < 0.001);
    app::fill_pickers(ui, lang);
    // Prepared for the exact pixel size.
    assert_eq!(ui.get_worn().ears.size().width as f32, 96.0 * scale);
}

fn window(lang: Lang, dark: bool) -> MainWindow {
    let ui = MainWindow::new().expect("create MainWindow");
    ui.global::<Theme>().set_dark(dark);
    ui.global::<Theme>().set_reduced_motion(true);
    i18n::apply_with_hotkey(&ui, lang, Some("Ctrl+Alt+C"));
    fit(&ui, lang, 1.0);
    ui.set_version("0.0.0".into());
    ui
}

#[test]
fn every_state_renders_in_both_languages_and_themes() {
    slint::platform::set_platform(Box::new(Offscreen)).expect("platform");
    for (lang, l) in [(Lang::Ru, "ru"), (Lang::En, "en")] {
        for (dark, t) in [(false, "light"), (true, "dark")] {
            let ui = window(lang, dark);
            for (s, name) in [
                (Status::Idle, "idle"),
                (Status::Looking, "looking"),
                (Status::NoCall, "no-call"),
                (Status::NoCameras, "no-cameras"),
                (Status::Minimized, "minimized"),
                (Status::Frozen, "frozen"),
                (Status::Failed, "failed"),
            ] {
                ui.set_status(s);
                shot(&ui, &format!("{l}-{t}-{name}"), 1.0);
            }
            ui.set_status(Status::Live);
            ui.set_people(ModelRc::new(VecModel::from(vec![
                i18n::text(lang, "everyone").into(),
                slint::format!("{} 1", i18n::text(lang, "person")),
                slint::format!("{} 2", i18n::text(lang, "person")),
            ])));
            ui.set_cards(2);
            ui.set_choices(2);
            ui.set_frame(1);
            ui.set_mask(3);
            shot(&ui, &format!("{l}-{t}-live"), 1.0);
            fit(&ui, lang, 1.5);
            shot(&ui, &format!("{l}-{t}-live-150"), 1.5);
            ui.set_cards(0);
            ui.set_status(Status::Idle);
            shot(&ui, &format!("{l}-{t}-rest-150"), 1.5);
            ui.set_cards(2);
            ui.set_status(Status::Live);
            fit(&ui, lang, 1.0);
            ui.set_taken(true);
            shot(&ui, &format!("{l}-{t}-live-taken"), 1.0);
            ui.set_taken(false);
            ui.set_status(Status::Frozen);
            shot(&ui, &format!("{l}-{t}-live-frozen"), 1.0);
            ui.set_status(Status::Live);
            ui.set_sleepy(true);
            shot(&ui, &format!("{l}-{t}-live-sleepy"), 1.0);
            ui.set_page(4);
            shot(&ui, &format!("{l}-{t}-wake"), 1.0);
            ui.set_page(1);
            shot(&ui, &format!("{l}-{t}-settings"), 1.0);
            ui.set_page(7);
            shot(&ui, &format!("{l}-{t}-guest"), 1.0);
            ui.set_page(6);
            shot(&ui, &format!("{l}-{t}-friend"), 1.0);
            ui.set_friend_note(i18n::text(lang, "friend-file").into());
            shot(&ui, &format!("{l}-{t}-friend-invited"), 1.0);
            ui.set_friend_note("".into());
            ui.set_friend_known(true);
            ui.set_friend_up(true);
            shot(&ui, &format!("{l}-{t}-friend-up"), 1.0);
            ui.set_friend_direct(false);
            shot(&ui, &format!("{l}-{t}-friend-server"), 1.0);
            ui.set_friend_direct(true);
            ui.set_page(0);
            ui.set_sleepy(false);
            ui.set_only_me(true);
            ui.set_me_here(true);
            ui.set_choices(1);
            shot(&ui, &format!("{l}-{t}-live-friend"), 1.0);
            ui.set_only_me(false);
            ui.set_me_here(false);
            ui.set_choices(2);
            ui.set_sleepy(true);
            ui.set_page(5);
            shot(&ui, &format!("{l}-{t}-own"), 1.0);
            ui.set_cameras(ModelRc::new(VecModel::from(vec![
                "HD Webcam".into(),
                "A camera with quite a long name, number two".into(),
            ])));
            ui.set_own(true);
            ui.set_own_note(i18n::text(lang, "own-busy").into());
            shot(&ui, &format!("{l}-{t}-own-on"), 1.0);
            ui.set_page(0);
            ui.set_sleepy(false);
            shot(&ui, &format!("{l}-{t}-live-own-busy"), 1.0);
            ui.set_own_note("".into());
            ui.set_page(3);
            shot(&ui, &format!("{l}-{t}-windows-none"), 1.0);
            ui.set_windows(ModelRc::new(VecModel::from(vec![
                "Discord, 1280 × 720".into(),
                "Browser (chrome), 1920 × 1040".into(),
            ])));
            shot(&ui, &format!("{l}-{t}-windows"), 1.0);
            ui.set_page(2);
            shot(&ui, &format!("{l}-{t}-mark-empty"), 1.0);
            ui.set_still(slint::Image::from_rgba8(slint::SharedPixelBuffer::new(
                320, 180,
            )));
            ui.set_still_aspect(16.0 / 9.0);
            let mark = |x| Mark {
                x,
                y: 0.25,
                w: 0.42,
                h: 0.42,
            };
            ui.set_marks(ModelRc::new(VecModel::from(vec![mark(0.05), mark(0.53)])));
            shot(&ui, &format!("{l}-{t}-mark"), 1.0);
        }
    }
}
