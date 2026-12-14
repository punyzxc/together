//! Source discovery: finds top-level windows that may host a call.
//!
//! Matching uses process name and window class only. Window titles are never read,
//! stored or logged here (the UI may fetch a title itself for display).

mod provider;
mod watcher;
mod win;

pub use provider::{
    builtin_providers, BrowserProvider, DiscordProvider, OtherProvider, SourceKind, SourceProvider,
    TelegramProvider,
};
pub use watcher::{SourceEvent, SourceWatcher};
pub use win::enumerate;

/// A window that can be offered in the source picker.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SourceCandidate {
    /// Raw `HWND` value.
    pub hwnd: isize,
    pub kind: SourceKind,
    /// File name of the executable, e.g. `Discord.exe` (no directory).
    pub process_name: String,
    pub class_name: String,
    /// Window size in physical pixels (restored size for minimized windows).
    pub size: (u32, u32),
    /// Higher is more likely a call window.
    pub score: u32,
}

/// Minimum width and height for a window to be offered.
pub const MIN_SIDE: u32 = 120;

/// Facts about one window, gathered without touching its title.
#[derive(Clone, Debug)]
pub struct WindowFacts {
    pub hwnd: isize,
    pub pid: u32,
    pub process_name: String,
    pub class_name: String,
    pub size: (u32, u32),
    pub visible: bool,
    pub minimized: bool,
    pub tool_window: bool,
    pub cloaked: bool,
    pub has_owner: bool,
}

/// Pure filter + ranking of one window. `None` when it must not be offered.
pub fn evaluate(
    f: &WindowFacts,
    own_pid: u32,
    providers: &[Box<dyn SourceProvider>],
) -> Option<SourceCandidate> {
    if f.pid == own_pid
        || f.has_owner
        || f.tool_window
        || f.cloaked
        || !(f.visible || f.minimized)
        || f.size.0 < MIN_SIDE
        || f.size.1 < MIN_SIDE
        || f.process_name.is_empty()
    {
        return None;
    }
    let (kind, score) = providers
        .iter()
        .map(|p| (p.kind(), p.matches(&f.process_name, &f.class_name)))
        .filter(|(_, s)| *s > 0)
        .max_by_key(|(_, s)| *s)?;
    Some(SourceCandidate {
        hwnd: f.hwnd,
        kind,
        process_name: f.process_name.clone(),
        class_name: f.class_name.clone(),
        size: f.size,
        score,
    })
}

/// Filters and ranks windows: score descending, then area descending, then handle.
pub fn select(
    facts: &[WindowFacts],
    own_pid: u32,
    providers: &[Box<dyn SourceProvider>],
) -> Vec<SourceCandidate> {
    let mut out: Vec<_> = facts
        .iter()
        .filter_map(|f| evaluate(f, own_pid, providers))
        .collect();
    out.sort_by(|a, b| {
        let area = |c: &SourceCandidate| u64::from(c.size.0) * u64::from(c.size.1);
        b.score
            .cmp(&a.score)
            .then(area(b).cmp(&area(a)))
            .then(a.hwnd.cmp(&b.hwnd))
    });
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn facts(hwnd: isize, proc_: &str, class: &str, size: (u32, u32)) -> WindowFacts {
        WindowFacts {
            hwnd,
            pid: 10,
            process_name: proc_.into(),
            class_name: class.into(),
            size,
            visible: true,
            minimized: false,
            tool_window: false,
            cloaked: false,
            has_owner: false,
        }
    }

    fn sel(v: &[WindowFacts]) -> Vec<SourceCandidate> {
        select(v, 99, &builtin_providers())
    }

    #[test]
    fn discord_ranks_above_browser_above_other() {
        let v = [
            facts(1, "notepad.exe", "Notepad", (800, 600)),
            facts(2, "chrome.exe", "Chrome_WidgetWin_1", (1900, 1000)),
            facts(3, "Discord.exe", "Chrome_WidgetWin_1", (900, 700)),
            facts(4, "Telegram.exe", "Qt51518QWindowIcon", (900, 700)),
        ];
        let kinds: Vec<_> = sel(&v).iter().map(|c| c.kind).collect();
        assert_eq!(
            kinds,
            [
                SourceKind::Discord,
                SourceKind::Telegram,
                SourceKind::Browser,
                SourceKind::Other
            ]
        );
    }

    #[test]
    fn process_match_is_case_insensitive_and_class_matters() {
        let v = [
            facts(1, "discord.EXE", "Chrome_WidgetWin_1", (800, 600)),
            facts(2, "Discord.exe", "SomeOtherClass", (800, 600)),
        ];
        let r = sel(&v);
        assert_eq!(r[0].hwnd, 1);
        assert!(r[0].score > r[1].score);
    }

    #[test]
    fn same_score_sorted_by_area_then_handle() {
        let v = [
            facts(5, "x.exe", "A", (200, 200)),
            facts(3, "y.exe", "B", (400, 400)),
            facts(2, "z.exe", "C", (200, 200)),
        ];
        let h: Vec<_> = sel(&v).iter().map(|c| c.hwnd).collect();
        assert_eq!(h, [3, 2, 5]);
    }

    #[test]
    fn filters_unsuitable_windows() {
        let mut own = facts(1, "a.exe", "A", (800, 600));
        own.pid = 99;
        let mut tool = facts(2, "a.exe", "A", (800, 600));
        tool.tool_window = true;
        let mut cloaked = facts(3, "a.exe", "A", (800, 600));
        cloaked.cloaked = true;
        let mut hidden = facts(4, "a.exe", "A", (800, 600));
        hidden.visible = false;
        let mut owned = facts(5, "a.exe", "A", (800, 600));
        owned.has_owner = true;
        let tiny = facts(6, "a.exe", "A", (50, 800));
        let mut minimized = facts(7, "a.exe", "A", (800, 600));
        minimized.visible = false;
        minimized.minimized = true;
        let v = [own, tool, cloaked, hidden, owned, tiny, minimized];
        let r = sel(&v);
        assert_eq!(r.len(), 1);
        assert_eq!(r[0].hwnd, 7);
    }

    struct Fake;
    impl SourceProvider for Fake {
        fn kind(&self) -> SourceKind {
            SourceKind::Telegram
        }
        fn matches(&self, p: &str, _c: &str) -> u32 {
            if p == "fake.exe" {
                500
            } else {
                0
            }
        }
    }

    #[test]
    fn custom_provider_without_core_changes() {
        let providers: Vec<Box<dyn SourceProvider>> = vec![Box::new(Fake), Box::new(OtherProvider)];
        let v = [
            facts(1, "other.exe", "A", (800, 600)),
            facts(2, "fake.exe", "A", (300, 300)),
        ];
        let r = select(&v, 99, &providers);
        assert_eq!(r[0].hwnd, 2);
        assert_eq!(r[0].score, 500);
    }
}
