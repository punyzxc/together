mod ctl;
mod dwm;
mod edge;
mod experiments;
mod gpu;
mod overlay;
mod testsrc;
mod util;
mod wgc;
fn main() {
    let a: Vec<String> = std::env::args().skip(1).collect();
    let args = util::Args(a.clone());
    match a.first().map(String::as_str) {
        Some("testsrc") => testsrc::run(&args),
        Some("ctl") => ctl::run(&args),
        Some("edgesrc") => edge::run(&args),
        Some("dwm") => {
            if let Err(e) = dwm::run(&args) {
                eprintln!("dwm failed: {e}");
                std::process::exit(1);
            }
        }
        Some("experiments") => experiments::run(&args),
        Some("wgc") => {
            if let Err(e) = wgc::run(&args) {
                eprintln!("wgc failed: {e}");
                std::process::exit(1);
            }
        }
        _ => eprintln!("usage: s01 testsrc|edgesrc|wgc|dwm|experiments"),
    }
}
