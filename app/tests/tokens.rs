//! The app UI uses only design tokens: no colour literals or colour functions in app/ui.

#[test]
fn no_hardcoded_colours_in_app_slint() {
    let dir = concat!(env!("CARGO_MANIFEST_DIR"), "/ui");
    let mut checked = 0;
    for entry in std::fs::read_dir(dir).expect("ui dir") {
        let path = entry.expect("entry").path();
        if path.extension().and_then(|e| e.to_str()) != Some("slint") {
            continue;
        }
        checked += 1;
        let text = std::fs::read_to_string(&path).expect("read slint");
        for (n, line) in text.lines().enumerate() {
            let code = line.split("//").next().unwrap_or("");
            let b = code.as_bytes();
            for i in 0..b.len() {
                if b[i] == b'#' {
                    let hex = b[i + 1..]
                        .iter()
                        .take_while(|c| c.is_ascii_hexdigit())
                        .count();
                    assert!(
                        ![3, 4, 6, 8].contains(&hex),
                        "{}:{}: hex colour literal: {}",
                        path.display(),
                        n + 1,
                        line.trim()
                    );
                }
            }
            for f in ["rgb(", "rgba(", "hsl(", "hsla("] {
                assert!(
                    !code.contains(f),
                    "{}:{}: colour function `{f}`: {}",
                    path.display(),
                    n + 1,
                    line.trim()
                );
            }
        }
    }
    assert!(checked >= 2, "expected main.slint and tr.slint");
}
