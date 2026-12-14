//! Providers that recognise call applications by process name and window class.

/// Application family of a candidate window.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum SourceKind {
    Discord,
    Telegram,
    Browser,
    Other,
}

/// Recognises one family of applications. Never receives window titles.
pub trait SourceProvider: Send + Sync {
    fn kind(&self) -> SourceKind;
    /// Score for the window; `0` means "not mine". Higher means more likely a call window.
    fn matches(&self, process_name: &str, class_name: &str) -> u32;
}

const CHROMIUM_CLASS: &str = "Chrome_WidgetWin_1";

fn proc_is(process_name: &str, expected: &str) -> bool {
    process_name.eq_ignore_ascii_case(expected)
}

pub struct DiscordProvider;
impl SourceProvider for DiscordProvider {
    fn kind(&self) -> SourceKind {
        SourceKind::Discord
    }
    fn matches(&self, p: &str, c: &str) -> u32 {
        match (proc_is(p, "Discord.exe"), c == CHROMIUM_CLASS) {
            (true, true) => 100,
            (true, false) => 20,
            _ => 0,
        }
    }
}

pub struct TelegramProvider;
impl SourceProvider for TelegramProvider {
    fn kind(&self) -> SourceKind {
        SourceKind::Telegram
    }
    fn matches(&self, p: &str, _c: &str) -> u32 {
        if proc_is(p, "Telegram.exe") {
            80
        } else {
            0
        }
    }
}

pub struct BrowserProvider;
impl SourceProvider for BrowserProvider {
    fn kind(&self) -> SourceKind {
        SourceKind::Browser
    }
    fn matches(&self, p: &str, c: &str) -> u32 {
        let chromium = proc_is(p, "msedge.exe") || proc_is(p, "chrome.exe");
        if (chromium && c == CHROMIUM_CLASS)
            || (proc_is(p, "firefox.exe") && c == "MozillaWindowClass")
        {
            50
        } else if chromium || proc_is(p, "firefox.exe") {
            10
        } else {
            0
        }
    }
}

/// Fallback: every window matches with the lowest score.
pub struct OtherProvider;
impl SourceProvider for OtherProvider {
    fn kind(&self) -> SourceKind {
        SourceKind::Other
    }
    fn matches(&self, _p: &str, _c: &str) -> u32 {
        1
    }
}

pub fn builtin_providers() -> Vec<Box<dyn SourceProvider>> {
    vec![
        Box::new(DiscordProvider),
        Box::new(TelegramProvider),
        Box::new(BrowserProvider),
        Box::new(OtherProvider),
    ]
}
