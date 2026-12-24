//! Keeps Discord drawing while a film covers it.
//!
//! Discord is a Chromium program, and Chromium stops drawing windows that are covered
//! completely. Started with [`FLAG`] it goes on. The option only lasts until Discord ends;
//! nothing of Discord is changed, neither files nor settings.

use std::os::windows::ffi::OsStringExt;
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Duration;
use together_capture::discovery::{enumerate, SourceKind};
use windows::core::PWSTR;
use windows::Wdk::System::Threading::{NtQueryInformationProcess, PROCESSINFOCLASS};
use windows::Win32::Foundation::{CloseHandle, FILETIME, HANDLE, HWND, UNICODE_STRING};
use windows::Win32::System::SystemInformation::GetSystemTimeAsFileTime;
use windows::Win32::System::Threading::*;
use windows::Win32::UI::WindowsAndMessaging::GetWindowThreadProcessId;

/// The Chromium option that keeps covered windows drawing.
const FLAG: &str = "--disable-backgrounding-occluded-windows";
/// Discord is only restarted without asking this soon after its start: nobody is in a call yet.
const JUST_STARTED: Duration = Duration::from_secs(90);

struct Process(HANDLE);

impl Process {
    fn open(pid: u32, more: PROCESS_ACCESS_RIGHTS) -> Option<Process> {
        // SAFETY: plain call; the handle is closed on drop.
        unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION | more, false, pid) }
            .ok()
            .map(Process)
    }

    fn exe(&self) -> Option<PathBuf> {
        let mut buf = vec![0u16; 32_768];
        let mut n = buf.len() as u32;
        // SAFETY: the buffer holds `n` characters.
        unsafe {
            QueryFullProcessImageNameW(self.0, PROCESS_NAME_WIN32, PWSTR(buf.as_mut_ptr()), &mut n)
        }
        .ok()?;
        Some(std::ffi::OsString::from_wide(&buf[..n as usize]).into())
    }

    fn command_line(&self) -> Option<String> {
        const COMMAND_LINE: PROCESSINFOCLASS = PROCESSINFOCLASS(60);
        // Eight byte units keep the structure at the start aligned.
        let mut buf = vec![0u64; 9_000];
        let size = (buf.len() * 8) as u32;
        // SAFETY: the buffer holds `size` bytes; on success it starts with a UNICODE_STRING
        // whose text lies in the same buffer.
        unsafe {
            let mut used = 0;
            let out = buf.as_mut_ptr().cast();
            NtQueryInformationProcess(self.0, COMMAND_LINE, out, size, &mut used)
                .ok()
                .ok()?;
            let s = &*buf.as_ptr().cast::<UNICODE_STRING>();
            if s.Buffer.is_null() {
                return Some(String::new());
            }
            let text = std::slice::from_raw_parts(s.Buffer.0, usize::from(s.Length) / 2);
            Some(String::from_utf16_lossy(text))
        }
    }

    fn age(&self) -> Option<Duration> {
        let (mut start, mut a, mut b, mut c) = Default::default();
        // SAFETY: valid out pointers.
        let now = unsafe {
            GetProcessTimes(self.0, &mut start, &mut a, &mut b, &mut c).ok()?;
            GetSystemTimeAsFileTime()
        };
        let ticks = |t: FILETIME| u64::from(t.dwHighDateTime) << 32 | u64::from(t.dwLowDateTime);
        Some(Duration::from_nanos(
            ticks(now).saturating_sub(ticks(start)) * 100,
        ))
    }
}

impl Drop for Process {
    fn drop(&mut self) {
        // SAFETY: our own handle.
        let _ = unsafe { CloseHandle(self.0) };
    }
}

fn is_discord(exe: &Path) -> bool {
    let name = exe.file_stem().and_then(|n| n.to_str());
    name.is_some_and(|n| n.to_ascii_lowercase().starts_with("discord"))
}

fn has_flag(command_line: &str) -> bool {
    command_line.split_whitespace().any(|a| a == FLAG)
}

fn pid_of(hwnd: isize) -> u32 {
    let mut pid = 0;
    // SAFETY: a query; a dead window leaves 0.
    unsafe { GetWindowThreadProcessId(HWND(hwnd as *mut _), Some(&mut pid)) };
    pid
}

/// Does this window belong to a Discord that stops drawing when it is covered?
pub fn sleeps(hwnd: isize) -> bool {
    let Some(p) = Process::open(pid_of(hwnd), PROCESS_ACCESS_RIGHTS(0)) else {
        return false;
    };
    p.exe().is_some_and(|e| is_discord(&e)) && p.command_line().is_some_and(|c| !has_flag(&c))
}

/// The window of a running Discord that would fall asleep.
pub fn sleeper() -> Option<isize> {
    enumerate()
        .into_iter()
        .filter(|c| c.kind == SourceKind::Discord)
        .map(|c| c.hwnd)
        .find(|h| sleeps(*h))
}

/// How to start this Discord again: its own updater starts the newest version.
fn starter(exe: &Path) -> Option<Command> {
    let name = exe.file_name()?;
    let home = exe.parent()?.parent()?;
    let updater = home.join("Update.exe");
    let mut c;
    if updater.is_file() {
        c = Command::new(updater);
        c.arg("--processStart").arg(name);
        c.arg("--process-start-args").arg(FLAG);
        c.current_dir(home);
    } else {
        c = Command::new(exe);
        c.arg(FLAG).current_dir(exe.parent()?);
    }
    c.creation_flags((DETACHED_PROCESS | CREATE_NEW_PROCESS_GROUP).0);
    Some(c)
}

fn may_restart(asked: bool, age: Duration) -> bool {
    asked || age < JUST_STARTED
}

/// Ends the Discord of this window and starts it so that it stays awake. Without `asked` only
/// if it was started a moment ago. Takes up to some seconds; true if it was restarted.
pub fn wake(hwnd: isize, asked: bool) -> bool {
    if !sleeps(hwnd) {
        return false;
    }
    let Some(p) = Process::open(pid_of(hwnd), PROCESS_TERMINATE | PROCESS_SYNCHRONIZE) else {
        return false;
    };
    let young = p.age().is_some_and(|age| may_restart(asked, age));
    let Some(mut start) = p.exe().and_then(|e| starter(&e)).filter(|_| young) else {
        return false;
    };
    // Its window only hides when it is asked to close, so the process is ended; the helpers
    // follow by themselves.
    // SAFETY: our own handle with the rights for both calls.
    unsafe {
        if TerminateProcess(p.0, 0).is_err() {
            return false;
        }
        WaitForSingleObject(p.0, 5_000);
    }
    std::thread::sleep(Duration::from_millis(700));
    start.spawn().is_ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_flag_is_found_as_a_whole_word() {
        assert!(has_flag(&format!(r#""C:\a b\Discord.exe" {FLAG}"#)));
        assert!(has_flag(&format!("Discord.exe --x {FLAG} --y")));
        assert!(!has_flag(r#""C:\a b\Discord.exe" --start-minimized"#));
        assert!(!has_flag(&format!("Discord.exe {FLAG}-not")));
    }

    #[test]
    fn facts_about_a_process() {
        let me = Process::open(std::process::id(), PROCESS_ACCESS_RIGHTS(0)).expect("own process");
        let exe = me.exe().expect("path");
        assert_eq!(
            exe.file_name(),
            std::env::current_exe().unwrap().file_name()
        );
        assert!(!is_discord(&exe));
        assert!(me.command_line().is_some_and(|c| !c.is_empty()));
        assert!(me.age().is_some_and(|a| a < Duration::from_secs(3600)));
        assert!(!sleeps(0));
    }

    #[test]
    fn it_is_started_through_its_updater() {
        let home = std::env::temp_dir().join(format!("together-awake-{}", std::process::id()));
        let app = home.join("app-1.0.1");
        std::fs::create_dir_all(&app).unwrap();
        let exe = app.join("DiscordPTB.exe");
        let args = |c: &Command| -> Vec<String> {
            c.get_args().map(|a| a.to_string_lossy().into()).collect()
        };
        let c = starter(&exe).unwrap();
        assert_eq!(
            (c.get_program(), args(&c)),
            (exe.as_os_str(), vec![FLAG.into()])
        );
        std::fs::write(home.join("Update.exe"), b"").unwrap();
        let c = starter(&exe).unwrap();
        assert!(c.get_program().to_string_lossy().ends_with("Update.exe"));
        assert_eq!(
            args(&c),
            [
                "--processStart",
                "DiscordPTB.exe",
                "--process-start-args",
                FLAG
            ]
        );
        std::fs::remove_dir_all(&home).unwrap();
        assert!(is_discord(&exe) && !is_discord(Path::new("chrome.exe")));
    }

    #[test]
    fn nobody_is_interrupted_without_being_asked() {
        assert!(may_restart(false, Duration::from_secs(20)));
        assert!(!may_restart(false, Duration::from_secs(300)));
        assert!(may_restart(true, Duration::from_secs(300)));
    }
}
