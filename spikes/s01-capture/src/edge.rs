//! Chromium (Edge) hardware-accelerated source: local HTML page opened with `msedge.exe --app=...`.
use crate::util::*;
use std::path::PathBuf;
use std::process::Command;

pub const EDGE: &str = r"C:\Program Files (x86)\Microsoft\Edge\Application\msedge.exe";

const HTML: &str = r#"<!doctype html><html><head><meta charset="utf-8"><title>S01 edge source</title>
<style>html,body{margin:0;background:#101018;overflow:hidden;font-family:Consolas,monospace}
canvas{display:block}
#spin{position:absolute;right:40px;top:40px;width:120px;height:120px;background:#f80;border-radius:20px;
 animation:s 2s linear infinite;will-change:transform}
@keyframes s{to{transform:rotate(360deg)}}
#hud{position:absolute;left:20px;top:110px;color:#fff;background:#000;font-size:110px;padding:0 12px}
#clk{position:absolute;left:20px;bottom:14px;color:#000;font-size:18px;background:#fff;padding:2px 6px}
</style></head><body>
<canvas id="c"></canvas><div id="spin"></div><div id="hud">F000000</div><div id="clk"></div>
<script>
const c=document.getElementById('c'),g=c.getContext('2d'),h=document.getElementById('hud'),k=document.getElementById('clk');
function fit(){c.width=innerWidth;c.height=innerHeight}fit();addEventListener('resize',fit);
const cols=['#fff','#ff0','#0ff','#0f0','#f0f','#f00','#00f','#222'];let f=0;const t0=performance.now();
function tick(){const w=c.width,hh=c.height,bar=100,sh=(f*6)%(bar*8);
 for(let x=-bar;x<w+bar;x+=bar){const i=Math.floor((x+sh)/bar);g.fillStyle=cols[((i%8)+8)%8];g.fillRect(x-(sh%bar),0,bar,hh);}
 g.fillStyle='#fff';g.fillRect(0,(f*4)%hh,w,2);
 g.fillStyle='#000';g.font='18px Consolas';for(let x=0;x<w;x+=100)for(let y=0;y<hh;y+=100)g.fillText(x+','+y,x+2,y+16);
 h.textContent='F'+String(f).padStart(6,'0');k.textContent='wall '+((performance.now()-t0)/1000).toFixed(2)+'s '+w+'x'+hh;
 f++;requestAnimationFrame(tick);}
requestAnimationFrame(tick);
</script></body></html>"#;

pub fn scratch_dir() -> PathBuf {
    let exe = std::env::current_exe().unwrap();
    // <crate>/scratch/<exe>  or  <crate>/target/release/s01.exe
    let mut d = exe.parent().unwrap().to_path_buf();
    while !d.join("Cargo.toml").exists() {
        if !d.pop() {
            break;
        }
    }
    d.join("scratch")
}

fn file_url(p: &std::path::Path) -> String {
    let s = p.to_string_lossy().replace('\\', "/");
    let mut out = String::from("file:///");
    for b in s.bytes() {
        if b.is_ascii_alphanumeric() || b"/:._-~".contains(&b) {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

/// Starts Edge in app mode with a private profile directory. Returns the child (browser process).
pub fn start(x: i32, y: i32, w: i32, h: i32) -> std::io::Result<std::process::Child> {
    let dir = scratch_dir();
    std::fs::create_dir_all(&dir)?;
    let page = dir.join("edge-source.html");
    std::fs::write(&page, HTML)?;
    let profile = dir.join("edge-profile");
    Command::new(EDGE)
        .arg(format!("--app={}", file_url(&page)))
        .arg("--new-window")
        .arg(format!("--user-data-dir={}", profile.display()))
        .args(["--no-first-run", "--no-default-browser-check", "--disable-extensions", "--disable-sync"])
        .arg(format!("--window-position={x},{y}"))
        .arg(format!("--window-size={w},{h}"))
        .spawn()
}

pub fn run(args: &Args) {
    let (x, y) = (args.num("x", 20), args.num("y", 20));
    let (w, h) = (args.num("w", 900), args.num("h", 560));
    let child = start(x, y, w, h).expect("failed to start msedge");
    println!("READY edge pid={} url={}", child.id(), file_url(&scratch_dir().join("edge-source.html")));
    std::mem::forget(child); // keep running; the caller kills it by PID
}
