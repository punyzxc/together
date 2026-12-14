#![windows_subsystem = "windows"]

use eframe::egui::{
    self, Align2, Color32, CornerRadius, FontData, FontDefinitions, FontFamily, FontId, Id, Pos2,
    Rect, Sense, Stroke, StrokeKind, TextureHandle, TextureOptions, Vec2, ViewportCommand,
};
use raw_window_handle::{HasWindowHandle, RawWindowHandle};
use std::sync::OnceLock;
use std::time::{Instant, SystemTime, UNIX_EPOCH};

static T0: OnceLock<Instant> = OnceLock::new();

fn log(msg: &str) {
    let ms = T0.get().map_or(0.0, |t| t.elapsed().as_secs_f64() * 1000.0);
    let unix = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_millis());
    eprintln!("[egui] +{ms:.1}ms unix_ms={unix} {msg}");
}

const PINK: Color32 = Color32::from_rgb(0xd6, 0x33, 0x6c);
const INK: Color32 = Color32::from_rgb(0x26, 0x26, 0x2c);
const MUTED: Color32 = Color32::from_rgb(0x5a, 0x5a, 0x66);
const WIN_W: f32 = 1100.0;
const WIN_H: f32 = 720.0;
const MIN_SIZE: f32 = 30.0;

fn wid(salt: impl egui::AsIdSalt) -> Id {
    Id::NULL.with(salt)
}

fn pixel_bold() -> FontFamily {
    FontFamily::Name("pixel-bold".into())
}

fn pixel() -> FontFamily {
    FontFamily::Name("pixel".into())
}

fn load_png(ctx: &egui::Context, name: &str, bytes: &[u8]) -> TextureHandle {
    let mut dec = png::Decoder::new(bytes);
    dec.set_transformations(png::Transformations::EXPAND);
    let mut reader = dec.read_info().expect("png header");
    let mut buf = vec![0; reader.output_buffer_size()];
    let info = reader.next_frame(&mut buf).expect("png frame");
    let (w, h) = (info.width as usize, info.height as usize);
    let rgba: Vec<u8> = match info.color_type {
        png::ColorType::Rgba => buf[..w * h * 4].to_vec(),
        _ => buf[..w * h * 3]
            .chunks(3)
            .flat_map(|c| [c[0], c[1], c[2], 255])
            .collect(),
    };
    let img = egui::ColorImage::from_rgba_unmultiplied([w, h], &rgba);
    ctx.load_texture(name, img, TextureOptions::NEAREST)
}

struct Sel {
    label: &'static str,
    color: Color32,
    r: Rect, // relative to the canvas
}

struct App {
    placeholder: TextureHandle,
    panel9: TextureHandle,
    page: usize,
    toggles: [bool; 3],
    mode: usize,
    overlay_on: bool,
    sels: [Sel; 2],
    first_frame: bool,
}

impl App {
    fn new(cc: &eframe::CreationContext<'_>) -> Self {
        let mut fonts = FontDefinitions::default();
        fonts.font_data.insert(
            "inter".into(),
            std::sync::Arc::new(FontData::from_static(include_bytes!("../../assets/Inter-Regular.ttf"))),
        );
        fonts.font_data.insert(
            "tiny5".into(),
            std::sync::Arc::new(FontData::from_static(include_bytes!(
                "../../assets/Tiny5-Regular.ttf"
            ))),
        );
        fonts.font_data.insert(
            "tiny5b".into(),
            std::sync::Arc::new(FontData::from_static(include_bytes!(
                "../../assets/Tiny5-Bold.ttf"
            ))),
        );
        fonts
            .families
            .insert(pixel_bold(), vec!["tiny5b".into(), "inter".into()]);
        fonts
            .families
            .entry(FontFamily::Proportional)
            .or_default()
            .insert(0, "inter".into());
        fonts
            .families
            .insert(pixel(), vec!["tiny5".into(), "inter".into()]);
        cc.egui_ctx.set_fonts(fonts);
        match cc.window_handle().map(|h| h.as_raw()) {
            Ok(RawWindowHandle::Win32(h)) => log(&format!("HWND=0x{:X}", h.hwnd.get())),
            other => log(&format!("unexpected handle: {other:?}")),
        }
        let r = |x, y, w, h| Rect::from_min_size(Pos2::new(x, y), Vec2::new(w, h));
        Self {
            placeholder: load_png(
                &cc.egui_ctx,
                "placeholder",
                include_bytes!("../../assets/placeholder.png"),
            ),
            panel9: load_png(&cc.egui_ctx, "panel9", include_bytes!("../../assets/panel9.png")),
            page: 0,
            toggles: [true, true, false],
            mode: 1,
            overlay_on: false,
            sels: [
                Sel { label: "Аня", color: Color32::from_rgb(0xff, 0x4d, 0x94), r: r(60.0, 50.0, 150.0, 170.0) },
                Sel { label: "Я", color: Color32::from_rgb(0x3a, 0xa6, 0xff), r: r(290.0, 50.0, 150.0, 170.0) },
            ],
            first_frame: true,
        }
    }

    fn nine_slice(&self, p: &egui::Painter, dest: Rect) {
        let c = 6.0_f32;
        let n = 24.0_f32;
        let xs = [dest.left(), dest.left() + c, dest.right() - c, dest.right()];
        let ys = [dest.top(), dest.top() + c, dest.bottom() - c, dest.bottom()];
        let us = [0.0, c / n, 1.0 - c / n, 1.0];
        for j in 0..3 {
            for i in 0..3 {
                let d = Rect::from_min_max(Pos2::new(xs[i], ys[j]), Pos2::new(xs[i + 1], ys[j + 1]));
                let uv = Rect::from_min_max(Pos2::new(us[i], us[j]), Pos2::new(us[i + 1], us[j + 1]));
                p.image(self.panel9.id(), d, uv, Color32::WHITE);
            }
        }
    }

    fn window_chrome(&mut self, ui: &mut egui::Ui, origin: Pos2) {
        let ctx = ui.ctx().clone();
        let p = ui.painter().clone();
        let at = |x: f32, y: f32| origin + Vec2::new(x, y);
        let bar = Rect::from_min_size(origin, Vec2::new(WIN_W, 32.0));
        p.rect_filled(bar, CornerRadius::ZERO, Color32::from_rgb(0xff, 0xe3, 0xef));
        let drag = ui.interact(bar, wid("titlebar"), Sense::click_and_drag());
        if drag.is_pointer_button_down_on() && ctx.input(|i| i.pointer.primary_pressed()) {
            ctx.send_viewport_cmd(ViewportCommand::StartDrag);
        }
        p.text(at(12.0, 16.0), Align2::LEFT_CENTER, "Together", FontId::new(16.0, pixel()), Color32::from_rgb(0x7a, 0x0c, 0x3a));
        let button = |id: &str, x: f32, hover: Color32, glyph: &str| -> bool {
            let r = Rect::from_min_size(at(x, 0.0), Vec2::new(46.0, 32.0));
            let resp = ui.interact(r, wid(id), Sense::click());
            if resp.hovered() {
                p.rect_filled(r, CornerRadius::ZERO, hover);
            }
            let col = if resp.hovered() && id == "close" { Color32::WHITE } else { INK };
            p.text(r.center(), Align2::CENTER_CENTER, glyph, FontId::new(13.0, FontFamily::Proportional), col);
            resp.clicked()
        };
        if button("min", WIN_W - 92.0, Color32::from_rgb(0xf7, 0xbf, 0xd5), "—") {
            ctx.send_viewport_cmd(ViewportCommand::Minimized(true));
        }
        if button("close", WIN_W - 46.0, Color32::from_rgb(0xe5, 0x48, 0x4d), "x") {
            ctx.send_viewport_cmd(ViewportCommand::Close);
        }
    }

    fn sidebar(&mut self, ui: &mut egui::Ui, origin: Pos2) {
        let p = ui.painter().clone();
        let side = Rect::from_min_size(origin + Vec2::new(0.0, 32.0), Vec2::new(220.0, WIN_H - 32.0));
        p.rect_filled(side, CornerRadius::ZERO, Color32::from_rgb(0xf1, 0xf1, 0xf5));
        for (i, name) in ["Главная", "Источники", "Оверлей", "Оформление", "Раскладки", "Настройки"].iter().enumerate() {
            let r = Rect::from_min_size(origin + Vec2::new(0.0, 32.0 + 12.0 + i as f32 * 38.0), Vec2::new(220.0, 36.0));
            let resp = ui.interact(r, wid(("nav", i)), Sense::click());
            let t = ui.ctx().animate_bool_with_time(wid(("navh", i)), resp.hovered(), 0.1);
            let sel = self.page == i;
            let bg = if sel {
                Color32::from_rgb(0xf8, 0xd7, 0xe4)
            } else {
                Color32::from_rgb(0xec, 0xec, 0xf1).gamma_multiply(t)
            };
            p.rect_filled(r, CornerRadius::ZERO, bg);
            if sel {
                p.rect_filled(Rect::from_min_size(r.min, Vec2::new(4.0, 36.0)), CornerRadius::ZERO, PINK);
            }
            p.text(r.left_center() + Vec2::new(16.0, 0.0), Align2::LEFT_CENTER, *name, FontId::new(14.0, FontFamily::Proportional), INK);
            if resp.clicked() {
                self.page = i;
            }
        }
        let status = if self.overlay_on { "Оверлей включён" } else { "Оверлей выключен" };
        p.text(origin + Vec2::new(16.0, WIN_H - 22.0), Align2::LEFT_CENTER, status, FontId::new(13.0, FontFamily::Proportional), MUTED);
    }

    fn content(&mut self, ui: &mut egui::Ui, origin: Pos2) {
        let p = ui.painter().clone();
        let at = |x: f32, y: f32| origin + Vec2::new(x, y);
        let body = FontId::new(14.0, FontFamily::Proportional);
        p.text(at(252.0, 52.0), Align2::LEFT_TOP, "Главная", FontId::new(32.0, pixel_bold()), INK);
        p.text(at(252.0, 96.0), Align2::LEFT_TOP, "Выберите области окна звонка и включите плавающие карточки.", body.clone(), MUTED);
        for (i, name) in ["Закрепить поверх окон", "Скрывать при сворачивании", "Звук уведомлений"].iter().enumerate() {
            let y = 132.0 + i as f32 * 34.0;
            p.text(at(252.0, y + 15.0), Align2::LEFT_CENTER, *name, body.clone(), INK);
            let r = Rect::from_min_size(at(572.0, y + 3.0), Vec2::new(44.0, 24.0));
            let resp = ui.interact(r, wid(("tog", i)), Sense::click());
            if resp.clicked() {
                self.toggles[i] = !self.toggles[i];
            }
            let t = ui.ctx().animate_bool_with_time(wid(("togv", i)), self.toggles[i], 0.15);
            let off = Color32::from_rgb(0x8a, 0x8a, 0x94);
            p.rect_filled(r, CornerRadius::same(12), off.lerp_to_gamma(PINK, t));
            let kx = r.left() + 12.0 + 22.0 * t;
            p.circle_filled(Pos2::new(kx, r.center().y), 10.0, Color32::WHITE);
        }
        // segmented
        let seg = Rect::from_min_size(at(252.0, 244.0), Vec2::new(300.0, 32.0));
        p.rect_filled(seg, CornerRadius::same(4), Color32::from_rgb(0xe6, 0xe6, 0xec));
        for (i, name) in ["Эко", "Баланс", "Качество"].iter().enumerate() {
            let r = Rect::from_min_size(seg.min + Vec2::new(i as f32 * 100.0, 0.0), Vec2::new(100.0, 32.0));
            let resp = ui.interact(r, wid(("seg", i)), Sense::click());
            let sel = self.mode == i;
            if sel {
                p.rect_filled(r, CornerRadius::same(4), PINK);
            } else if resp.hovered() {
                p.rect_filled(r, CornerRadius::same(4), Color32::from_rgb(0xd8, 0xd8, 0xe0));
            }
            let col = if sel { Color32::WHITE } else { INK };
            p.text(r.center(), Align2::CENTER_CENTER, *name, FontId::new(13.0, FontFamily::Proportional), col);
            if resp.clicked() {
                self.mode = i;
            }
        }
        self.region_editor(ui, at(252.0, 296.0));
        // primary button with 9-slice
        let br = Rect::from_min_size(at(252.0, 588.0), Vec2::new(240.0, 56.0));
        self.nine_slice(&p, br);
        let label = if self.overlay_on { "Выключить оверлей" } else { "Включить оверлей" };
        p.text(br.center(), Align2::CENTER_CENTER, label, FontId::new(24.0, pixel()), Color32::from_rgb(0x7a, 0x0c, 0x3a));
        let resp = ui.interact(br, wid("primary"), Sense::click());
        if resp.hovered() {
            ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
        }
        if resp.clicked() {
            self.overlay_on = !self.overlay_on;
        }
    }

    fn region_editor(&mut self, ui: &mut egui::Ui, origin: Pos2) {
        let canvas = Rect::from_min_size(origin, Vec2::new(480.0, 270.0));
        let p = ui.painter().with_clip_rect(canvas);
        p.image(self.placeholder.id(), canvas, Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0)), Color32::WHITE);
        let mut stopped = false;
        for si in 0..2 {
            let (label, color) = (self.sels[si].label, self.sels[si].color);
            let abs = self.sels[si].r.translate(origin.to_vec2());
            p.rect_filled(abs, CornerRadius::ZERO, color.gamma_multiply(0.15));
            p.rect_stroke(abs, CornerRadius::ZERO, Stroke::new(2.0, color), StrokeKind::Inside);
            p.text(abs.min + Vec2::new(4.0, 2.0), Align2::LEFT_TOP, label, FontId::new(12.0, FontFamily::Proportional), Color32::WHITE);
            let body = ui.interact(abs, wid(("selbody", si)), Sense::drag());
            if body.hovered() || body.dragged() {
                ui.ctx().set_cursor_icon(egui::CursorIcon::Move);
            }
            stopped |= body.drag_stopped();
            let r = &mut self.sels[si].r;
            if body.dragged() {
                let d = body.drag_delta();
                r.min.x = (r.min.x + d.x).clamp(0.0, 480.0 - r.width());
                r.min.y = (r.min.y + d.y).clamp(0.0, 270.0 - r.height());
                *r = Rect::from_min_size(r.min, abs.size());
            }
            let handles = [(0.0, 0.0), (0.5, 0.0), (1.0, 0.0), (0.0, 0.5), (1.0, 0.5), (0.0, 1.0), (0.5, 1.0), (1.0, 1.0)];
            for (hi, (fx, fy)) in handles.iter().enumerate() {
                let cur = self.sels[si].r.translate(origin.to_vec2());
                let c = Pos2::new(cur.left() + cur.width() * fx, cur.top() + cur.height() * fy);
                let hr = Rect::from_center_size(c, Vec2::splat(14.0));
                p.rect_filled(Rect::from_center_size(c, Vec2::splat(8.0)), CornerRadius::ZERO, Color32::WHITE);
                p.rect_stroke(Rect::from_center_size(c, Vec2::splat(8.0)), CornerRadius::ZERO, Stroke::new(2.0, color), StrokeKind::Inside);
                let resp = ui.interact(hr, wid(("selh", si, hi)), Sense::drag());
                if resp.hovered() || resp.dragged() {
                    let icon = if *fx == 0.5 {
                        egui::CursorIcon::ResizeVertical
                    } else if *fy == 0.5 {
                        egui::CursorIcon::ResizeHorizontal
                    } else if fx == fy {
                        egui::CursorIcon::ResizeNwSe
                    } else {
                        egui::CursorIcon::ResizeNeSw
                    };
                    ui.ctx().set_cursor_icon(icon);
                }
                stopped |= resp.drag_stopped();
                if resp.dragged() {
                    let d = resp.drag_delta();
                    let r = &mut self.sels[si].r;
                    let (mut x0, mut y0, mut x1, mut y1) = (r.left(), r.top(), r.right(), r.bottom());
                    if *fx == 0.0 {
                        x0 = (x0 + d.x).clamp(0.0, x1 - MIN_SIZE);
                    } else if *fx == 1.0 {
                        x1 = (x1 + d.x).clamp(x0 + MIN_SIZE, 480.0);
                    }
                    if *fy == 0.0 {
                        y0 = (y0 + d.y).clamp(0.0, y1 - MIN_SIZE);
                    } else if *fy == 1.0 {
                        y1 = (y1 + d.y).clamp(y0 + MIN_SIZE, 270.0);
                    }
                    *r = Rect::from_min_max(Pos2::new(x0, y0), Pos2::new(x1, y1));
                }
            }
        }
        if stopped {
            let s: Vec<String> = self.sels.iter().map(|s| format!("{} {:.0},{:.0} {:.0}x{:.0}", s.label, s.r.left(), s.r.top(), s.r.width(), s.r.height())).collect();
            log(&format!("rect {}", s.join(" | ")));
        }
    }

    fn resize_edges(&self, ctx: &egui::Context) {
        use egui::viewport::ResizeDirection as D;
        let Some(pos) = ctx.input(|i| i.pointer.hover_pos()) else { return };
        let m = 5.0;
        let (l, r, t, b) = (pos.x < m, pos.x > WIN_W - m, pos.y < m, pos.y > WIN_H - m);
        let dir = match (l, r, t, b) {
            (true, _, true, _) => Some((D::NorthWest, egui::CursorIcon::ResizeNwSe)),
            (_, true, true, _) => Some((D::NorthEast, egui::CursorIcon::ResizeNeSw)),
            (true, _, _, true) => Some((D::SouthWest, egui::CursorIcon::ResizeNeSw)),
            (_, true, _, true) => Some((D::SouthEast, egui::CursorIcon::ResizeNwSe)),
            (true, ..) => Some((D::West, egui::CursorIcon::ResizeHorizontal)),
            (_, true, ..) => Some((D::East, egui::CursorIcon::ResizeHorizontal)),
            (_, _, true, _) => Some((D::North, egui::CursorIcon::ResizeVertical)),
            (_, _, _, true) => Some((D::South, egui::CursorIcon::ResizeVertical)),
            _ => None,
        };
        if let Some((d, icon)) = dir {
            ctx.set_cursor_icon(icon);
            if ctx.input(|i| i.pointer.primary_pressed()) {
                ctx.send_viewport_cmd(ViewportCommand::BeginResize(d));
            }
        }
    }
}

impl eframe::App for App {
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        let origin = ctx.content_rect().min;
        self.window_chrome(ui, origin);
        self.sidebar(ui, origin);
        self.content(ui, origin);
        self.resize_edges(&ctx);
        if self.first_frame {
            self.first_frame = false;
            log("first frame update() finished (before swap)");
        }
    }

    fn clear_color(&self, _visuals: &egui::Visuals) -> [f32; 4] {
        [0.98, 0.98, 0.99, 1.0]
    }
}

fn main() -> eframe::Result<()> {
    T0.get_or_init(Instant::now);
    log("main start");
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_inner_size([WIN_W, WIN_H])
            .with_decorations(false)
            .with_title("Together S-02a egui"),
        renderer: eframe::Renderer::Glow,
        ..Default::default()
    };
    eframe::run_native("Together S-02a egui", options, Box::new(|cc| Ok(Box::new(App::new(cc)))))
}
