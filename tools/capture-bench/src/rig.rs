//! Test rig: child sources, one capture session wired to cards, readback decoding.

use crate::offscreen::{window_rect, KillJob};
use crate::pattern::{decode_card, Strip};
use std::io::BufRead;
use std::process::{Child, Command, Stdio};
use std::sync::mpsc::Receiver;
use std::sync::Arc;
use std::time::{Duration, Instant};
use together_capture::{CaptureConfig, CaptureEvent, CaptureSession, FrameSnapshot, GpuDevice};
use together_core::{Border, RegionRect, Shape};
use together_overlay::{
    CardConfig, CardHandle, FpsCap, FrameInput, FrameSlot, OverlayHost, Readback,
};
use windows::Win32::Foundation::{HWND, LPARAM, POINT, RECT, WPARAM};
use windows::Win32::UI::WindowsAndMessaging::*;

pub type Res<T> = Result<T, Box<dyn std::error::Error>>;

/// An own child process hosting an off-screen test window.
pub struct Source {
    child: Child,
    pub pid: u32,
    pub hwnd: HWND,
}

impl Source {
    pub fn spawn(job: &KillJob, x: i32, y: i32, w: i32, h: i32, solid: Option<u32>) -> Res<Source> {
        Source::spawn_exe(&std::env::current_exe()?, job, x, y, w, h, solid)
    }

    /// Like [`Source::spawn`], but runs the `source` subcommand of another executable (the
    /// `capture-bench` binary), so integration tests can host a source too.
    pub fn spawn_exe(
        exe: &std::path::Path,
        job: &KillJob,
        x: i32,
        y: i32,
        w: i32,
        h: i32,
        solid: Option<u32>,
    ) -> Res<Source> {
        let gdi = std::env::var_os("BENCH_GDI").is_some();
        let mut cmd = Command::new(exe);
        cmd.args([
            "source",
            "--x",
            &x.to_string(),
            "--y",
            &y.to_string(),
            "--w",
            &w.to_string(),
            "--h",
            &h.to_string(),
        ]);
        if let Some(c) = solid {
            cmd.args(["--solid", &c.to_string()]);
        }
        if gdi {
            cmd.arg("--gdi");
        }
        let mut child = cmd
            .stdout(Stdio::piped())
            .stderr(Stdio::inherit())
            .spawn()?;
        job.assign(&child)?;
        let mut line = String::new();
        let out = child.stdout.take().ok_or("no child stdout")?;
        std::io::BufReader::new(out).read_line(&mut line)?;
        let (mut pid, mut hwnd) = (0u32, 0isize);
        for tok in line.split_whitespace() {
            if let Some(v) = tok.strip_prefix("pid=") {
                pid = v.parse()?;
            }
            if let Some(v) = tok.strip_prefix("hwnd=") {
                hwnd = v.parse()?;
            }
        }
        if pid == 0 || hwnd == 0 {
            let _ = child.kill();
            return Err(format!("source did not become ready: {line:?}").into());
        }
        crate::fgwatch::register(pid);
        Ok(Source {
            child,
            pid,
            hwnd: HWND(hwnd as *mut _),
        })
    }

    pub fn rect(&self) -> RECT {
        window_rect(self.hwnd)
    }

    pub fn is_iconic(&self) -> bool {
        // SAFETY: query on a window handle.
        unsafe { IsIconic(self.hwnd).as_bool() }
    }

    pub fn resize(&self, w: i32, h: i32) {
        // SAFETY: SetWindowPos on our own child's window, no activation, no move.
        unsafe {
            let _ = SetWindowPos(
                self.hwnd,
                None,
                0,
                0,
                w,
                h,
                SWP_NOMOVE | SWP_NOZORDER | SWP_NOACTIVATE,
            );
        }
    }

    /// Minimizes without activation and parks the minimized rect off-screen. The normal
    /// (restore) rectangle is kept from the current placement so the window comes back where it was.
    pub fn minimize(&self, park: (i32, i32)) {
        let mut wp = WINDOWPLACEMENT {
            length: std::mem::size_of::<WINDOWPLACEMENT>() as u32,
            ..Default::default()
        };
        // SAFETY: valid placement struct for a window of our child.
        unsafe {
            if GetWindowPlacement(self.hwnd, &mut wp).is_err() {
                return;
            }
            wp.flags = WPF_SETMINPOSITION;
            wp.showCmd = SW_SHOWMINNOACTIVE.0 as u32;
            wp.ptMinPosition = POINT {
                x: park.0,
                y: park.1,
            };
            let _ = SetWindowPlacement(self.hwnd, &wp);
        }
    }

    pub fn restore(&self) {
        // SAFETY: restores our child's window without activating it.
        unsafe {
            let _ = ShowWindow(self.hwnd, SW_SHOWNOACTIVATE);
        }
    }

    pub fn close(&self) {
        // SAFETY: asks our child's window to close (it posts its own quit).
        unsafe {
            let _ = PostMessageW(Some(self.hwnd), WM_CLOSE, WPARAM(0), LPARAM(0));
        }
    }
}

impl Drop for Source {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

pub struct RigCard {
    pub handle: CardHandle,
    pub region: RegionRect,
    pub strip: Strip,
}

/// One capture session feeding any number of cards.
pub struct Rig {
    pub session: CaptureSession,
    rx: Receiver<CaptureEvent>,
    pub cards: Vec<RigCard>,
    pub log: Vec<(Instant, CaptureEvent)>,
}

pub fn frame_input(s: &FrameSnapshot) -> FrameInput {
    FrameInput {
        srv: s.srv.clone(),
        texture_size: s.texture_size,
        content_size: s.content_size,
        generation: s.generation,
        at: s.at,
    }
}

pub struct CardSpec {
    pub pos: (i32, i32),
    pub size: (u32, u32),
    pub region: RegionRect,
    pub strip: Strip,
    pub shape: Shape,
    pub border: Border,
}

impl Rig {
    pub fn start(gpu: &Arc<GpuDevice>, host: &OverlayHost, src: &Source) -> Res<(Rig, FrameSlot)> {
        let (session, rx) = CaptureSession::start(gpu.clone(), src.hwnd, CaptureConfig::default())?;
        let slot = host.frame_slot();
        let s2 = slot.clone();
        session.set_on_frame(Some(Arc::new(move |f: &FrameSnapshot| {
            s2.set(frame_input(f))
        })));
        if let Some(f) = session.latest() {
            slot.set(frame_input(&f));
        }
        Ok((
            Rig {
                session,
                rx,
                cards: Vec::new(),
                log: Vec::new(),
            },
            slot,
        ))
    }

    pub fn add_card(&mut self, host: &OverlayHost, slot: &FrameSlot, s: CardSpec) -> Res<()> {
        let handle = host.create_card(CardConfig {
            position: s.pos,
            size: s.size,
            region: s.region,
            shape: s.shape,
            border: s.border,
            fps: FpsCap::F30,
            aspect_lock: false,
            click_through: false,
            visible: true,
            frames: slot.clone(),
        })?;
        self.cards.push(RigCard {
            handle,
            region: s.region,
            strip: s.strip,
        });
        Ok(())
    }

    /// Drains capture events and forwards state changes to the cards (the integration contract).
    pub fn pump(&mut self) {
        while let Ok(e) = self.rx.try_recv() {
            self.log.push((Instant::now(), e));
            if let CaptureEvent::StateChanged(s) = e {
                for c in &self.cards {
                    let _ = c.handle.set_state(s);
                }
            }
        }
    }

    /// Waits for a matching event logged after this call; returns the delay until it was seen.
    pub fn wait_event(
        &mut self,
        timeout: Duration,
        pred: impl Fn(&CaptureEvent) -> bool,
    ) -> Option<Duration> {
        let t0 = Instant::now();
        let mut from = self.log.len();
        loop {
            self.pump();
            if let Some((t, _)) = self.log[from..].iter().find(|(_, e)| pred(e)) {
                return Some(t.duration_since(t0));
            }
            from = from.min(self.log.len());
            if t0.elapsed() > timeout {
                return None;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
    }

    pub fn readback(&self, i: usize) -> Option<Readback> {
        self.cards[i].handle.readback().ok()
    }

    pub fn decode(&self, i: usize) -> Option<u32> {
        let img = self.readback(i)?;
        let c = &self.cards[i];
        decode_card(&img, c.region, self.session.content_size(), c.strip)
    }

    /// Reads all cards `n` times `every` apart; one vector of decoded counters per card.
    pub fn series(&mut self, n: usize, every: Duration) -> Vec<Vec<Option<u32>>> {
        let mut out = vec![Vec::new(); self.cards.len()];
        for _ in 0..n {
            self.pump();
            for (i, o) in out.iter_mut().enumerate() {
                o.push(self.decode(i));
            }
            std::thread::sleep(every);
        }
        out
    }
}

/// (decoded samples, steps where the counter advanced) for a series.
pub fn progress(s: &[Option<u32>]) -> (usize, usize) {
    let dec: Vec<u32> = s.iter().flatten().copied().collect();
    let adv = dec
        .windows(2)
        .filter(|w| (1..2048).contains(&(w[1].wrapping_sub(w[0]) & 0xFFF)))
        .count();
    (dec.len(), adv)
}

pub fn fmt_series(s: &[Option<u32>]) -> String {
    s.iter()
        .map(|v| v.map_or("-".to_string(), |v| v.to_string()))
        .collect::<Vec<_>>()
        .join(",")
}

/// A series counts as live when most samples decode and the counter keeps advancing.
pub fn live_ok(s: &[Option<u32>]) -> bool {
    let (dec, adv) = progress(s);
    dec * 10 >= s.len() * 7 && adv >= 3 && adv * 2 >= dec
}

/// Renders a window of ours into a bitmap with `PrintWindow(PW_RENDERFULLCONTENT)`.
/// This reads DWM's own surface of the window and so proves whether the source really draws,
/// independently of the capture pipeline. Diagnostic only; the bitmap never leaves memory.
pub fn print_window(hwnd: HWND, w: u32, h: u32) -> Option<Readback> {
    use windows::Win32::Graphics::Gdi::*;
    use windows::Win32::Storage::Xps::{PrintWindow, PRINT_WINDOW_FLAGS};
    // SAFETY: standard GDI sequence on objects created and released here.
    unsafe {
        let screen = GetDC(None);
        let mem = CreateCompatibleDC(Some(screen));
        let bmi = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: w as i32,
                biHeight: -(h as i32),
                biPlanes: 1,
                biBitCount: 32,
                biCompression: 0,
                ..Default::default()
            },
            ..Default::default()
        };
        let mut bits = std::ptr::null_mut();
        let bmp = CreateDIBSection(Some(screen), &bmi, DIB_RGB_COLORS, &mut bits, None, 0).ok();
        let mut out = None;
        if let Some(bmp) = bmp {
            let old = SelectObject(mem, bmp.into());
            // PW_RENDERFULLCONTENT = 2
            if PrintWindow(hwnd, mem, PRINT_WINDOW_FLAGS(2)).as_bool() {
                let n = (w * h * 4) as usize;
                out = Some(Readback {
                    margin: [0; 4],
                    width: w,
                    height: h,
                    bgra: std::slice::from_raw_parts(bits.cast::<u8>(), n).to_vec(),
                });
            }
            SelectObject(mem, old);
            let _ = DeleteObject(bmp.into());
        }
        let _ = DeleteDC(mem);
        ReleaseDC(None, screen);
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn progress_handles_wrap() {
        assert_eq!(
            progress(&[Some(4090), Some(4094), Some(2), None, Some(6)]),
            (4, 3)
        );
        assert_eq!(progress(&[None, None]), (0, 0));
    }

    #[test]
    fn live_requires_motion() {
        assert!(live_ok(&[
            Some(1),
            Some(5),
            Some(9),
            Some(13),
            Some(17),
            Some(21)
        ]));
        assert!(!live_ok(&[Some(5); 6]));
        assert!(!live_ok(&[None; 6]));
    }
}
