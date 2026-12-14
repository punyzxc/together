//! Re-renders assets/brand/preview/*.png from the brand SVGs (D-10 recolor).
//! Exact-size rasterization: logo-small at its own 16 px grid, logo-color from the 1024 master.

use std::path::Path;

fn render(svg: &Path, size: u32, out: &Path) {
    let data = std::fs::read(svg).expect("read svg");
    let tree = resvg::usvg::Tree::from_data(&data, &resvg::usvg::Options::default()).expect("parse svg");
    let mut pixmap = resvg::tiny_skia::Pixmap::new(size, size).expect("pixmap");
    let s = tree.size();
    let tf = resvg::tiny_skia::Transform::from_scale(size as f32 / s.width(), size as f32 / s.height());
    resvg::render(&tree, tf, &mut pixmap.as_mut());
    pixmap.save_png(out).expect("save png");
    println!("wrote {}", out.file_name().unwrap().to_string_lossy());
}

fn main() {
    let brand = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../assets/brand");
    let prev = brand.join("preview");
    for (name, sizes) in [("logo-color", [16u32, 24, 32, 48, 256]), ("logo-small", [16, 24, 32, 48, 256])] {
        for sz in sizes {
            render(&brand.join(format!("{name}.svg")), sz, &prev.join(format!("{name}-{sz}.png")));
        }
    }
}
