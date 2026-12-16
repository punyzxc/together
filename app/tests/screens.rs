//! Headless render of the four screens. A custom platform hands out in-memory software
//! windows: no OS window is created, nothing is shown, focus is never touched.
//! One #[test] only: the platform and Slint components are bound to this thread.

use slint::platform::software_renderer::{MinimalSoftwareWindow, RepaintBufferType};
use slint::platform::{Platform, WindowAdapter};
use slint::{ComponentHandle, Model};
use std::rc::Rc;
use together::i18n::{self, Lang};
use together::{MainWindow, SourceItem, Tr};

struct Offscreen;
impl Platform for Offscreen {
    fn create_window_adapter(&self) -> Result<Rc<dyn WindowAdapter>, slint::PlatformError> {
        Ok(MinimalSoftwareWindow::new(RepaintBufferType::NewBuffer))
    }
}

#[test]
fn all_screens_render_in_both_languages_and_themes() {
    slint::platform::set_platform(Box::new(Offscreen)).expect("platform");
    for lang in [Lang::Ru, Lang::En] {
        for dark in [true, false] {
            for page in 0..4 {
                let ui = MainWindow::new().expect("create MainWindow");
                ui.global::<together::Theme>().set_dark(dark);
                ui.global::<together::Theme>().set_reduced_motion(true);
                i18n::apply(&ui, lang);
                ui.set_lang(lang as i32);
                ui.set_version("0.0.0".into());
                ui.set_page(page);
                ui.set_sources(
                    std::rc::Rc::new(slint::VecModel::from(vec![SourceItem {
                        kind: 0,
                        process: "Process".into(),
                        width: 1280,
                        height: 720,
                    }]))
                    .into(),
                );
                assert_eq!(ui.get_sources().row_count(), 1);
                ui.window().set_size(slint::PhysicalSize::new(1000, 680));
                let snap = ui.window().take_snapshot().expect("snapshot");
                assert_eq!((snap.width(), snap.height()), (1000, 680));
                let px = snap.as_bytes();
                assert!(
                    px.chunks(4).any(|p| p != &px[..4]),
                    "page {page} {lang:?} dark={dark} rendered a single flat colour"
                );
                let tr = ui.global::<Tr>();
                assert!(!tr.get_nav_about().is_empty());
                assert!(!tr.get_nav_home().is_empty());
                assert!(!tr.get_nav_sources().is_empty());
                assert!(!tr.get_nav_settings().is_empty());
            }
        }
    }
    // The two languages really differ.
    let ui = MainWindow::new().expect("create");
    i18n::apply(&ui, Lang::Ru);
    let ru = ui.global::<Tr>().get_nav_settings().to_string();
    i18n::apply(&ui, Lang::En);
    let en = ui.global::<Tr>().get_nav_settings().to_string();
    assert_ne!(ru, en);
}
