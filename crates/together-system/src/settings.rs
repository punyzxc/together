//! Settings file per `contracts/settings.md` (schema version 2).
//!
//! Types mirror `contracts/settings.schema.json` (closed objects, so unknown
//! fields are rejected). [`Settings::validate`] enforces the value rules the
//! schema expresses plus the cross-reference rules it cannot.

use std::collections::HashSet;
use std::fmt;
use std::fs;
use std::io::{self, Write};
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::hotkey::Hotkey;

/// Current schema version.
pub const CURRENT_VERSION: u64 = 2;
/// Settings files larger than this are treated as corrupt (the schema caps every list).
pub const MAX_FILE_BYTES: u64 = 1024 * 1024;
/// At most this many `settings.corrupt-<n>.json` backups are kept.
pub const MAX_CORRUPT_BACKUPS: usize = 5;

pub const FILE_NAME: &str = "settings.json";
/// Fixed temp name used by older builds; swept as stale on save.
const LEGACY_TMP_NAME: &str = "settings.json.tmp";
/// Temp files of other (crashed) writers are removed once older than this.
const STALE_TMP_AGE: std::time::Duration = std::time::Duration::from_secs(3600);
static TMP_COUNTER: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PerformanceMode {
    Eco,
    Balanced,
    Quality,
}

impl PerformanceMode {
    /// Upper bound of capture and render rate.
    pub const fn fps(self) -> u32 {
        match self {
            Self::Eco => 15,
            Self::Balanced => 30,
            Self::Quality => 60,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Theme {
    System,
    Light,
    Dark,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Tray {
    pub enabled: bool,
    pub close_to_tray: bool,
    pub start_minimized: bool,
}

/// Interface language; `System` follows the Windows display language.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Language {
    #[default]
    System,
    Ru,
    En,
}

/// Animation preference; `System` follows the Windows setting.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ReduceMotion {
    #[default]
    System,
    On,
    Off,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Ui {
    pub language: Language,
    /// Keep the subtitle zone of the screen free of cards.
    pub subtitle_space: bool,
    /// All cards share one look.
    pub same_look: bool,
    pub reduce_motion: ReduceMotion,
    /// Restart Discord right after its start so that it keeps drawing behind other windows.
    /// Only `true` after the user agreed; written only then.
    #[serde(default, skip_serializing_if = "is_off")]
    pub keep_call_alive: bool,
}

fn is_off(v: &bool) -> bool {
    !*v
}

impl Default for Ui {
    fn default() -> Self {
        Self {
            language: Language::System,
            subtitle_space: true,
            same_look: true,
            reduce_motion: ReduceMotion::System,
            keep_call_alive: false,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Privacy {
    pub remember_sources: bool,
    /// Always `false`; any other value is rejected by validation.
    pub save_frames: bool,
    /// Always `false`; any other value is rejected by validation.
    pub send_telemetry: bool,
    /// Capture starts by itself; `true` only after the user agreed once.
    pub auto_show: bool,
    /// Keep cards out of screen recordings and screen sharing.
    pub hide_from_capture: bool,
    /// Together may open the user's own camera. Only `true` after the user agreed; written
    /// only then.
    #[serde(default, skip_serializing_if = "is_off")]
    pub own_camera: bool,
    /// Which one; missing: the first.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub camera_id: Option<String>,
    /// The key of this computer for the connection with the friend, and the public one of the
    /// friend. Written once the user invited somebody or was invited.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub link_key: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub friend: Option<String>,
    /// An invitation nobody has used yet: one that was sent, or one from somebody else.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub invitation: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Hotkeys {
    pub toggle_click_through: String,
    pub toggle_cards: String,
    pub open_window: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SourceKind {
    Discord,
    Telegram,
    Browser,
    Other,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SourceMatch {
    pub process_name: String,
    pub window_class: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Source {
    pub id: String,
    pub kind: SourceKind,
    #[serde(rename = "match")]
    pub matcher: SourceMatch,
}

/// Normalized rectangle (fractions of the source window).
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Rect {
    pub x: f64,
    pub y: f64,
    pub w: f64,
    pub h: f64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Region {
    pub id: String,
    pub source_id: String,
    pub rect: Rect,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Shape {
    Rect,
    Rounded,
    Square,
    Circle,
    Oval,
    Heart,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Frame {
    None,
    Thin,
    Thick,
    Double,
    Polaroid,
    FilmStrip,
    Minimal,
    Pixel,
    Hearts,
    Stars,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Filter {
    None,
    Warm,
    Cool,
    Grayscale,
    Retro,
    Vhs,
    SoftLight,
    Saturation,
    Contrast,
    Brightness,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PresetId {
    Minimal,
    Pixel,
    Polaroid,
}

/// `appearance.schema.json#/$defs/CardAppearance`, version 1.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CardAppearance {
    pub version: u64,
    pub shape: Shape,
    pub frame: Frame,
    pub border_color: String,
    pub border_width: f64,
    pub radius: f64,
    pub padding: f64,
    pub decor_opacity: f64,
    pub decor_scale: f64,
    pub shadow: bool,
    pub filter: Filter,
    pub intensity: f64,
    pub preset_id: Option<PresetId>,
}

/// Device-local placement: physical pixels of the virtual desktop.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CardPlacement {
    pub x: i64,
    pub y: i64,
    pub width: i64,
    pub height: i64,
    pub monitor: String,
    pub window_opacity: f64,
    pub click_through: bool,
    pub z_order: i64,
    pub locked: bool,
}

/// Decorations chosen for a card: asset ids, `None` = no decoration.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Decor {
    // `deserialize_with` makes the key mandatory, as in the schema: a plain
    // `Option` field may be omitted.
    #[serde(deserialize_with = "Option::deserialize")]
    pub frame: Option<String>,
    #[serde(deserialize_with = "Option::deserialize")]
    pub mask: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Card {
    pub id: String,
    pub region_id: String,
    pub label: String,
    pub visible: bool,
    pub appearance: CardAppearance,
    pub placement: CardPlacement,
    pub decor: Decor,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Layout {
    pub id: String,
    pub name: String,
    pub card_ids: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Settings {
    pub version: u64,
    pub performance_mode: PerformanceMode,
    pub theme: Theme,
    pub autostart: bool,
    pub tray: Tray,
    pub ui: Ui,
    pub privacy: Privacy,
    pub hotkeys: Hotkeys,
    pub sources: Vec<Source>,
    pub regions: Vec<Region>,
    pub cards: Vec<Card>,
    pub layouts: Vec<Layout>,
}

impl Default for Settings {
    /// Equals `contracts/examples/settings/minimal.json`.
    fn default() -> Self {
        Self {
            version: CURRENT_VERSION,
            performance_mode: PerformanceMode::Balanced,
            theme: Theme::System,
            autostart: false,
            tray: Tray {
                enabled: true,
                close_to_tray: true,
                start_minimized: false,
            },
            ui: Ui::default(),
            privacy: Privacy {
                remember_sources: true,
                save_frames: false,
                send_telemetry: false,
                auto_show: false,
                hide_from_capture: true,
                own_camera: false,
                camera_id: None,
                link_key: None,
                friend: None,
                invitation: None,
            },
            hotkeys: Hotkeys {
                toggle_click_through: "Ctrl+Alt+C".into(),
                toggle_cards: "Ctrl+Alt+H".into(),
                open_window: "Ctrl+Alt+T".into(),
            },
            sources: Vec::new(),
            regions: Vec::new(),
            cards: Vec::new(),
            layouts: Vec::new(),
        }
    }
}

/// Everything that can go wrong reading or writing settings. Messages never
/// contain file contents, only field paths and rule names.
#[derive(Debug)]
pub enum SettingsError {
    Io(io::Error),
    TooLarge(u64),
    NotUtf8,
    Json(String),
    /// Version is missing, not an integer, or 0.
    BadVersion,
    /// Written by a newer Together; never read nor overwritten.
    NewerVersion(u64),
    Invalid(String),
    /// A save was refused because the file on disk belongs to a newer version.
    ReadOnly,
}

impl fmt::Display for SettingsError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Io(e) => write!(f, "settings I/O error: {e}"),
            Self::TooLarge(n) => write!(f, "settings file too large ({n} bytes)"),
            Self::NotUtf8 => f.write_str("settings file is not valid UTF-8"),
            Self::Json(m) => write!(f, "settings JSON error: {m}"),
            Self::BadVersion => f.write_str("settings version is missing or invalid"),
            Self::NewerVersion(v) => write!(f, "settings were written by a newer version ({v})"),
            Self::Invalid(m) => write!(f, "settings are invalid: {m}"),
            Self::ReadOnly => f.write_str("settings file is from a newer version; not overwritten"),
        }
    }
}

impl std::error::Error for SettingsError {}

impl From<io::Error> for SettingsError {
    fn from(e: io::Error) -> Self {
        Self::Io(e)
    }
}

fn invalid<T>(msg: impl Into<String>) -> Result<T, SettingsError> {
    Err(SettingsError::Invalid(msg.into()))
}

fn is_id(s: &str) -> bool {
    (1..=32).contains(&s.len())
        && s.bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_' || b == b'-')
}

/// `^[a-z][a-z0-9-]{0,31}$`
fn is_decor_id(s: &str) -> bool {
    s.len() <= 32
        && s.starts_with(|c: char| c.is_ascii_lowercase())
        && s.bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
}

fn all_in(s: &str, max: usize, extra: &str) -> bool {
    (1..=max).contains(&s.len())
        && s.chars()
            .all(|c| c.is_ascii_alphanumeric() || extra.contains(c))
}

fn in_range(v: f64, lo: f64, hi: f64) -> bool {
    v.is_finite() && (lo..=hi).contains(&v)
}

fn is_color(s: &str) -> bool {
    s.len() == 7 && s.starts_with('#') && s[1..].bytes().all(|b| b.is_ascii_hexdigit())
}

fn check_unique<'a>(
    what: &str,
    ids: impl Iterator<Item = &'a String>,
) -> Result<HashSet<&'a str>, SettingsError> {
    let mut seen = HashSet::new();
    for id in ids {
        if !is_id(id) {
            return invalid(format!("{what}: bad id"));
        }
        if !seen.insert(id.as_str()) {
            return invalid(format!("{what}: duplicate id"));
        }
    }
    Ok(seen)
}

impl CardAppearance {
    pub fn validate(&self) -> Result<(), SettingsError> {
        if self.version != 1 {
            return invalid("appearance.version");
        }
        if !is_color(&self.border_color) {
            return invalid("appearance.border_color");
        }
        let checks = [
            ("border_width", self.border_width, 0.0, 64.0),
            ("radius", self.radius, 0.0, 512.0),
            ("padding", self.padding, 0.0, 64.0),
            ("decor_opacity", self.decor_opacity, 0.0, 1.0),
            ("decor_scale", self.decor_scale, 0.25, 4.0),
            ("intensity", self.intensity, 0.0, 1.0),
        ];
        for (name, v, lo, hi) in checks {
            if !in_range(v, lo, hi) {
                return invalid(format!("appearance.{name} out of range"));
            }
        }
        Ok(())
    }
}

impl CardPlacement {
    pub fn validate(&self) -> Result<(), SettingsError> {
        if !(-1_000_000..=1_000_000).contains(&self.x)
            || !(-1_000_000..=1_000_000).contains(&self.y)
        {
            return invalid("placement.x/y out of range");
        }
        if !(1..=100_000).contains(&self.width) || !(1..=100_000).contains(&self.height) {
            return invalid("placement.width/height out of range");
        }
        if !all_in(&self.monitor, 64, "_.:-") {
            return invalid("placement.monitor");
        }
        if !in_range(self.window_opacity, 0.0, 1.0) {
            return invalid("placement.window_opacity out of range");
        }
        if !(0..=65535).contains(&self.z_order) {
            return invalid("placement.z_order out of range");
        }
        Ok(())
    }
}

impl Settings {
    /// Schema value rules plus the cross-reference rules from the contract.
    pub fn validate(&self) -> Result<(), SettingsError> {
        if self.version != CURRENT_VERSION {
            return invalid("version");
        }
        if self.privacy.save_frames || self.privacy.send_telemetry {
            return invalid("privacy.save_frames and privacy.send_telemetry must be false");
        }
        for (name, s) in [
            ("toggle_click_through", &self.hotkeys.toggle_click_through),
            ("toggle_cards", &self.hotkeys.toggle_cards),
            ("open_window", &self.hotkeys.open_window),
        ] {
            if Hotkey::parse(s).is_err() {
                return invalid(format!("hotkeys.{name}"));
            }
        }
        if self.sources.len() > 32
            || self.regions.len() > 256
            || self.cards.len() > 64
            || self.layouts.len() > 64
        {
            return invalid("list too long");
        }

        let source_ids = check_unique("sources", self.sources.iter().map(|s| &s.id))?;
        for s in &self.sources {
            if !all_in(&s.matcher.process_name, 64, "_.-") {
                return invalid("sources.match.process_name");
            }
            if !all_in(&s.matcher.window_class, 256, "_.:$-") {
                return invalid("sources.match.window_class");
            }
        }

        let region_ids = check_unique("regions", self.regions.iter().map(|r| &r.id))?;
        for r in &self.regions {
            if !source_ids.contains(r.source_id.as_str()) {
                return invalid("regions.source_id references a missing source");
            }
            let Rect { x, y, w, h } = r.rect;
            let ok = in_range(x, 0.0, 1.0)
                && in_range(y, 0.0, 1.0)
                && w.is_finite()
                && h.is_finite()
                && w > 0.0
                && h > 0.0
                && w <= 1.0
                && h <= 1.0
                && x + w <= 1.0
                && y + h <= 1.0;
            if !ok {
                return invalid("regions.rect out of range");
            }
        }

        let card_ids = check_unique("cards", self.cards.iter().map(|c| &c.id))?;
        for c in &self.cards {
            if !region_ids.contains(c.region_id.as_str()) {
                return invalid("cards.region_id references a missing region");
            }
            if c.label.chars().count() > 64 {
                return invalid("cards.label too long");
            }
            c.appearance.validate()?;
            c.placement.validate()?;
            let decor = [&c.decor.frame, &c.decor.mask];
            if !decor.into_iter().flatten().all(|id| is_decor_id(id)) {
                return invalid("cards.decor: bad id");
            }
        }

        check_unique("layouts", self.layouts.iter().map(|l| &l.id))?;
        for l in &self.layouts {
            let n = l.name.chars().count();
            if !(1..=64).contains(&n) {
                return invalid("layouts.name length");
            }
            if l.card_ids.len() > 64 {
                return invalid("layouts.card_ids too long");
            }
            let mut seen = HashSet::new();
            for id in &l.card_ids {
                if !card_ids.contains(id.as_str()) {
                    return invalid("layouts.card_ids references a missing card");
                }
                if !seen.insert(id.as_str()) {
                    return invalid("layouts.card_ids has duplicates");
                }
            }
        }
        Ok(())
    }

    /// Parses and validates settings JSON of the current version.
    pub fn from_json(text: &str) -> Result<Self, SettingsError> {
        let value: Value =
            serde_json::from_str(text).map_err(|e| SettingsError::Json(e.to_string()))?;
        Self::from_value(value)
    }

    fn from_value(value: Value) -> Result<Self, SettingsError> {
        let s: Settings =
            serde_json::from_value(value).map_err(|e| SettingsError::Json(e.to_string()))?;
        s.validate()?;
        Ok(s)
    }

    pub fn to_json(&self) -> Result<String, SettingsError> {
        serde_json::to_string_pretty(self).map_err(|e| SettingsError::Json(e.to_string()))
    }
}

/// One forward migration: `vN` to `vN+1`, a pure function on the JSON value.
pub type Migration = fn(Value) -> Result<Value, SettingsError>;

/// `MIGRATIONS[n - 1]` upgrades version `n` to `n + 1`.
const MIGRATIONS: &[Migration] = &[v1_to_v2];
const _: () = assert!(MIGRATIONS.len() as u64 == CURRENT_VERSION - 1);

/// Adds a field that the older version did not have. A file that already
/// carries it never matched the older (closed) schema, so it is refused rather
/// than overwritten.
fn add_field(
    object: &mut serde_json::Map<String, Value>,
    key: &str,
    value: Value,
) -> Result<(), SettingsError> {
    match object.insert(key.into(), value) {
        None => Ok(()),
        Some(_) => invalid(format!("unknown field: {key}")),
    }
}

/// v2 adds `ui`, `privacy.auto_show`, `privacy.hide_from_capture` and
/// `cards[].decor`, all at their defaults. Wrong shapes are left as they are:
/// parsing the result rejects them.
fn v1_to_v2(mut value: Value) -> Result<Value, SettingsError> {
    let to_value = |e: serde_json::Error| SettingsError::Json(e.to_string());
    let ui = serde_json::to_value(Ui::default()).map_err(to_value)?;
    let decor = serde_json::to_value(Decor::default()).map_err(to_value)?;
    if let Some(root) = value.as_object_mut() {
        add_field(root, "ui", ui)?;
    }
    if let Some(privacy) = value.get_mut("privacy").and_then(Value::as_object_mut) {
        add_field(privacy, "auto_show", Value::Bool(false))?;
        add_field(privacy, "hide_from_capture", Value::Bool(true))?;
    }
    if let Some(cards) = value.get_mut("cards").and_then(Value::as_array_mut) {
        for card in cards.iter_mut().filter_map(Value::as_object_mut) {
            add_field(card, "decor", decor.clone())?;
        }
    }
    Ok(value)
}

fn version_of(value: &Value) -> Result<u64, SettingsError> {
    match value.get("version").and_then(Value::as_u64) {
        Some(v) if v >= 1 => Ok(v),
        _ => Err(SettingsError::BadVersion),
    }
}

/// Applies forward migrations until `target` is reached. Returns the migrated value.
pub fn migrate_with(
    mut value: Value,
    table: &[Migration],
    target: u64,
) -> Result<Value, SettingsError> {
    let mut v = version_of(&value)?;
    if v > target {
        return Err(SettingsError::NewerVersion(v));
    }
    while v < target {
        let step = table
            .get((v - 1) as usize)
            .ok_or_else(|| SettingsError::Invalid("missing migration".into()))?;
        value = step(value)?;
        v += 1;
        match value.as_object_mut() {
            Some(o) => o.insert("version".into(), Value::from(v)),
            None => return Err(SettingsError::Json("settings root is not an object".into())),
        };
    }
    Ok(value)
}

/// How a load ended. The UI shows a notice for everything except `Loaded` and `Created`.
#[derive(Debug)]
pub enum LoadStatus {
    /// File read and valid.
    Loaded,
    /// No file yet: defaults, nothing written until the first save.
    Created,
    /// File of an older version was migrated in memory; `backup` is the
    /// `settings.v<N>.bak` copy, `None` if the copy could not be made.
    Migrated { from: u64, backup: Option<PathBuf> },
    /// File was unreadable or invalid: defaults are used, `error` is for the UI,
    /// `backup` is the renamed `settings.corrupt-<n>.json` if the rename worked.
    Recovered {
        error: SettingsError,
        backup: Option<PathBuf>,
    },
    /// File is from a newer version: defaults in memory, file untouched, saving refused.
    NewerVersion { found: u64 },
    /// The file exists but could not be read (I/O error, not corruption):
    /// defaults in memory, file untouched, saving refused until the next load succeeds.
    Unreadable { error: SettingsError },
}

#[derive(Debug)]
pub struct LoadOutcome {
    pub settings: Settings,
    pub status: LoadStatus,
}

/// Settings file in one directory.
#[derive(Debug)]
pub struct SettingsStore {
    dir: PathBuf,
    read_only: bool,
}

impl SettingsStore {
    /// Store in an explicit directory (used by tests with temp dirs).
    pub fn in_dir(dir: impl Into<PathBuf>) -> Self {
        Self {
            dir: dir.into(),
            read_only: false,
        }
    }

    /// Store at `%APPDATA%\Together`, resolved at runtime via the known-folder API.
    pub fn default_location() -> Result<Self, SettingsError> {
        Ok(Self::in_dir(roaming_app_data()?.join("Together")))
    }

    pub fn path(&self) -> PathBuf {
        self.dir.join(FILE_NAME)
    }

    /// True after a newer-version file was found: [`save`](Self::save) refuses.
    pub fn is_read_only(&self) -> bool {
        self.read_only
    }

    /// Loads settings. Never fails: problems become a [`LoadStatus`] and defaults.
    pub fn load(&mut self) -> LoadOutcome {
        self.read_only = false;
        let path = self.path();
        let bytes = match read_limited(&path) {
            Ok(Some(b)) => b,
            Ok(None) => return outcome(Settings::default(), LoadStatus::Created),
            // An I/O error (lock, antivirus, permissions) says nothing about the
            // content: keep the file untouched and refuse to save over it.
            Err(SettingsError::Io(e)) => {
                self.read_only = true;
                return outcome(
                    Settings::default(),
                    LoadStatus::Unreadable {
                        error: SettingsError::Io(e),
                    },
                );
            }
            Err(e) => return self.recover(e),
        };
        match self.parse_bytes(&bytes) {
            Ok((settings, None)) => outcome(settings, LoadStatus::Loaded),
            Ok((settings, Some(from))) => {
                let backup = self.backup_old_version(&path, from);
                outcome(settings, LoadStatus::Migrated { from, backup })
            }
            Err(SettingsError::NewerVersion(found)) => {
                self.read_only = true;
                outcome(Settings::default(), LoadStatus::NewerVersion { found })
            }
            Err(e) => self.recover(e),
        }
    }

    /// Returns settings and, when migrated, the original version.
    fn parse_bytes(&self, bytes: &[u8]) -> Result<(Settings, Option<u64>), SettingsError> {
        let text = std::str::from_utf8(bytes).map_err(|_| SettingsError::NotUtf8)?;
        let text = text.strip_prefix('\u{feff}').unwrap_or(text);
        let value: Value =
            serde_json::from_str(text).map_err(|e| SettingsError::Json(e.to_string()))?;
        let from = version_of(&value)?;
        let migrated = migrate_with(value, MIGRATIONS, CURRENT_VERSION)?;
        let settings = Settings::from_value(migrated)?;
        Ok((settings, (from < CURRENT_VERSION).then_some(from)))
    }

    fn backup_old_version(&self, path: &Path, from: u64) -> Option<PathBuf> {
        let bak = self.dir.join(format!("settings.v{from}.bak"));
        fs::copy(path, &bak).ok().map(|_| bak)
    }

    fn recover(&self, error: SettingsError) -> LoadOutcome {
        let backup = self.quarantine_corrupt();
        outcome(Settings::default(), LoadStatus::Recovered { error, backup })
    }

    /// Renames the bad file to `settings.corrupt-<n>.json` and prunes old backups.
    fn quarantine_corrupt(&self) -> Option<PathBuf> {
        let mut n = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_secs());
        let target = loop {
            let t = self.dir.join(format!("settings.corrupt-{n}.json"));
            if !t.exists() {
                break t;
            }
            n += 1;
        };
        let renamed = fs::rename(self.path(), &target).is_ok();
        self.prune_corrupt();
        renamed.then_some(target)
    }

    fn prune_corrupt(&self) {
        let Ok(rd) = fs::read_dir(&self.dir) else {
            return;
        };
        let mut found: Vec<(u64, PathBuf)> = rd
            .filter_map(Result::ok)
            .filter_map(|e| {
                let name = e.file_name().into_string().ok()?;
                let n = name
                    .strip_prefix("settings.corrupt-")?
                    .strip_suffix(".json")?
                    .parse::<u64>()
                    .ok()?;
                Some((n, e.path()))
            })
            .collect();
        found.sort();
        let excess = found.len().saturating_sub(MAX_CORRUPT_BACKUPS);
        for (_, p) in found.into_iter().take(excess) {
            let _ = fs::remove_file(p);
        }
    }

    /// Removes the legacy fixed temp file and temp files left by crashed
    /// writers (older than [`STALE_TMP_AGE`]). Fresh temp files may belong to a
    /// concurrent save and are never touched.
    fn sweep_stale_tmp(&self) {
        let _ = fs::remove_file(self.dir.join(LEGACY_TMP_NAME));
        let Ok(rd) = fs::read_dir(&self.dir) else {
            return;
        };
        for e in rd.filter_map(Result::ok) {
            let name = e.file_name();
            let name = name.to_string_lossy();
            if !(name.starts_with("settings.json.") && name.ends_with(".tmp")) {
                continue;
            }
            let old = e
                .metadata()
                .and_then(|m| m.modified())
                .ok()
                .and_then(|t| t.elapsed().ok())
                .is_some_and(|age| age > STALE_TMP_AGE);
            if old {
                let _ = fs::remove_file(e.path());
            }
        }
    }

    /// Validates and atomically writes settings: full temp file in the same
    /// directory, flushed to disk, then renamed over `settings.json`.
    pub fn save(&self, settings: &Settings) -> Result<(), SettingsError> {
        if self.read_only {
            return Err(SettingsError::ReadOnly);
        }
        settings.validate()?;
        let json = settings.to_json()?;
        fs::create_dir_all(&self.dir)?;
        self.sweep_stale_tmp();
        let tmp = self.dir.join(format!(
            "settings.json.{}-{}.tmp",
            std::process::id(),
            TMP_COUNTER.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
        ));
        let write = || -> io::Result<()> {
            let mut f = fs::File::create(&tmp)?;
            f.write_all(json.as_bytes())?;
            f.sync_all()
        };
        if let Err(e) = write() {
            let _ = fs::remove_file(&tmp);
            return Err(e.into());
        }
        // std::fs::rename uses MoveFileExW(MOVEFILE_REPLACE_EXISTING) on Windows.
        if let Err(e) = fs::rename(&tmp, self.path()) {
            let _ = fs::remove_file(&tmp);
            return Err(e.into());
        }
        Ok(())
    }
}

fn outcome(settings: Settings, status: LoadStatus) -> LoadOutcome {
    LoadOutcome { settings, status }
}

/// Reads the file with the size limit. `Ok(None)` when it does not exist.
fn read_limited(path: &Path) -> Result<Option<Vec<u8>>, SettingsError> {
    let meta = match fs::metadata(path) {
        Ok(m) => m,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(e.into()),
    };
    if meta.len() > MAX_FILE_BYTES {
        return Err(SettingsError::TooLarge(meta.len()));
    }
    Ok(Some(fs::read(path)?))
}

/// `%APPDATA%` (FOLDERID_RoamingAppData) via the known-folder API.
fn roaming_app_data() -> Result<PathBuf, SettingsError> {
    use std::os::windows::ffi::OsStringExt;
    use windows::Win32::System::Com::CoTaskMemFree;
    use windows::Win32::UI::Shell::{
        FOLDERID_RoamingAppData, SHGetKnownFolderPath, KF_FLAG_DEFAULT,
    };

    // SAFETY: the returned PWSTR is a NUL-terminated CoTaskMem allocation; it is
    // copied into an OsString and freed exactly once before returning.
    unsafe {
        let p = SHGetKnownFolderPath(&FOLDERID_RoamingAppData, KF_FLAG_DEFAULT, None)
            .map_err(|e| SettingsError::Io(io::Error::other(e.to_string())))?;
        let path = PathBuf::from(std::ffi::OsString::from_wide(p.as_wide()));
        CoTaskMemFree(Some(p.as_ptr().cast()));
        Ok(path)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicU32, Ordering};

    static COUNTER: AtomicU32 = AtomicU32::new(0);

    /// Temp directory removed on drop; never the real %APPDATA%.
    struct TempDir(PathBuf);

    impl TempDir {
        fn new() -> Self {
            let n = COUNTER.fetch_add(1, Ordering::SeqCst);
            let p = std::env::temp_dir()
                .join(format!("together-system-test-{}-{n}", std::process::id()));
            fs::create_dir_all(&p).unwrap();
            Self(p)
        }
    }

    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    fn example(rel: &str) -> String {
        let p = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../contracts/examples/settings")
            .join(rel);
        fs::read_to_string(p).unwrap()
    }

    fn invalid_examples() -> Vec<(String, String)> {
        let dir =
            Path::new(env!("CARGO_MANIFEST_DIR")).join("../../contracts/examples/settings/invalid");
        let mut v: Vec<_> = fs::read_dir(dir)
            .unwrap()
            .map(|e| {
                let e = e.unwrap();
                (
                    e.file_name().into_string().unwrap(),
                    fs::read_to_string(e.path()).unwrap(),
                )
            })
            .collect();
        v.sort();
        v
    }

    #[test]
    fn valid_examples_round_trip() {
        for name in ["minimal.json", "two-cards.json"] {
            let text = example(name);
            let s = Settings::from_json(&text).unwrap_or_else(|e| panic!("{name}: {e}"));
            let back = Settings::from_json(&s.to_json().unwrap()).unwrap();
            assert_eq!(s, back, "{name}");
        }
    }

    #[test]
    fn defaults_equal_minimal_example() {
        let min = Settings::from_json(&example("minimal.json")).unwrap();
        assert_eq!(min, Settings::default());
        assert!(
            !Settings::default().autostart,
            "fresh install: autostart off"
        );
    }

    #[test]
    fn invalid_examples_are_rejected() {
        let all = invalid_examples();
        assert!(all.len() >= 5);
        for (name, text) in all {
            assert!(
                Settings::from_json(&text).is_err(),
                "{name} must be rejected"
            );
        }
    }

    #[test]
    fn cross_reference_and_value_rules() {
        let base = Settings::from_json(&example("two-cards.json")).unwrap();
        let mut s = base.clone();
        s.regions[0].source_id = "nope".into();
        assert!(s.validate().is_err());
        let mut s = base.clone();
        s.cards[1].id = "card-1".into();
        assert!(s.validate().is_err());
        let mut s = base.clone();
        s.layouts[0].card_ids.push("card-1".into());
        assert!(s.validate().is_err());
        let mut s = base.clone();
        s.regions[1].rect.x = 0.75;
        assert!(s.validate().is_err(), "x + w > 1");
        let mut s = base.clone();
        s.privacy.send_telemetry = true;
        assert!(s.validate().is_err());
        let mut s = base.clone();
        s.hotkeys.open_window = "C".into();
        assert!(s.validate().is_err());
        let mut s = base;
        s.cards[0].placement.window_opacity = f64::NAN;
        assert!(s.validate().is_err());
    }

    #[test]
    fn missing_file_gives_defaults_and_writes_nothing() {
        let t = TempDir::new();
        let mut store = SettingsStore::in_dir(t.0.join("Together"));
        let out = store.load();
        assert!(matches!(out.status, LoadStatus::Created));
        assert_eq!(out.settings, Settings::default());
        assert!(!store.path().exists());
    }

    #[test]
    fn save_then_load_restores_everything() {
        let t = TempDir::new();
        let mut store = SettingsStore::in_dir(t.0.join("Together"));
        let s = Settings::from_json(&example("two-cards.json")).unwrap();
        store.save(&s).unwrap();
        assert!(!store.dir.join(LEGACY_TMP_NAME).exists());
        let leftovers = fs::read_dir(&store.dir).unwrap().count();
        assert_eq!(leftovers, 1, "temp file renamed away");
        let out = store.load();
        assert!(matches!(out.status, LoadStatus::Loaded));
        assert_eq!(out.settings, s);
        assert_eq!(out.settings.cards[1].placement.x, -400);
    }

    #[test]
    fn save_overwrites_and_leaves_no_temp() {
        let t = TempDir::new();
        let store = SettingsStore::in_dir(&t.0);
        let mut s = Settings::default();
        store.save(&s).unwrap();
        s.theme = Theme::Dark;
        store.save(&s).unwrap();
        let on_disk = fs::read_to_string(store.path()).unwrap();
        assert_eq!(Settings::from_json(&on_disk).unwrap().theme, Theme::Dark);
        assert_eq!(fs::read_dir(&t.0).unwrap().count(), 1, "only settings.json");
    }

    #[test]
    fn invalid_settings_are_not_written() {
        let t = TempDir::new();
        let store = SettingsStore::in_dir(&t.0);
        let mut s = Settings::default();
        s.privacy.save_frames = true;
        assert!(store.save(&s).is_err());
        assert!(!store.path().exists());
    }

    #[test]
    fn corrupt_file_is_backed_up_and_defaults_used() {
        let t = TempDir::new();
        let mut store = SettingsStore::in_dir(&t.0);
        fs::write(store.path(), b"{ not json").unwrap();
        let out = store.load();
        assert_eq!(out.settings, Settings::default());
        match out.status {
            LoadStatus::Recovered { error, backup } => {
                assert!(matches!(error, SettingsError::Json(_)));
                let b = backup.expect("backup path");
                let name = b.file_name().unwrap().to_str().unwrap().to_owned();
                assert!(name.starts_with("settings.corrupt-") && name.ends_with(".json"));
                assert_eq!(fs::read(b).unwrap(), b"{ not json");
            }
            other => panic!("unexpected {other:?}"),
        }
        assert!(!store.path().exists(), "original moved away");
        store.save(&Settings::default()).unwrap();
    }

    #[test]
    fn invalid_and_bad_version_files_are_corrupt() {
        for (name, text) in invalid_examples() {
            if name == "future-version.json" {
                continue;
            }
            let t = TempDir::new();
            let mut store = SettingsStore::in_dir(&t.0);
            fs::write(store.path(), text).unwrap();
            let out = store.load();
            assert!(matches!(out.status, LoadStatus::Recovered { .. }), "{name}");
        }
        for text in [
            r#"{"version":0}"#,
            r#"{"version":1.5}"#,
            r#"{"version":"1"}"#,
            "{}",
        ] {
            let t = TempDir::new();
            let mut store = SettingsStore::in_dir(&t.0);
            fs::write(store.path(), text).unwrap();
            let out = store.load();
            assert!(
                matches!(
                    out.status,
                    LoadStatus::Recovered {
                        error: SettingsError::BadVersion,
                        ..
                    }
                ),
                "{text}"
            );
        }
    }

    #[test]
    fn non_utf8_and_oversize_are_corrupt() {
        let t = TempDir::new();
        let mut store = SettingsStore::in_dir(&t.0);
        fs::write(store.path(), [0xff, 0xfe, 0x00, 0x80]).unwrap();
        assert!(matches!(
            store.load().status,
            LoadStatus::Recovered {
                error: SettingsError::NotUtf8,
                ..
            }
        ));
        fs::write(store.path(), vec![b' '; MAX_FILE_BYTES as usize + 1]).unwrap();
        assert!(matches!(
            store.load().status,
            LoadStatus::Recovered {
                error: SettingsError::TooLarge(_),
                ..
            }
        ));
    }

    #[test]
    fn only_five_corrupt_backups_are_kept() {
        let t = TempDir::new();
        let mut store = SettingsStore::in_dir(&t.0);
        for _ in 0..8 {
            fs::write(store.path(), b"garbage").unwrap();
            store.load();
        }
        let n = fs::read_dir(&t.0)
            .unwrap()
            .filter(|e| {
                e.as_ref()
                    .unwrap()
                    .file_name()
                    .to_string_lossy()
                    .starts_with("settings.corrupt-")
            })
            .count();
        assert_eq!(n, MAX_CORRUPT_BACKUPS);
    }

    #[test]
    fn future_version_is_not_read_or_overwritten() {
        let t = TempDir::new();
        let mut store = SettingsStore::in_dir(&t.0);
        let text = example("invalid/future-version.json");
        fs::write(store.path(), &text).unwrap();
        let out = store.load();
        assert!(matches!(out.status, LoadStatus::NewerVersion { found: 3 }));
        assert_eq!(out.settings, Settings::default());
        assert!(store.is_read_only());
        assert!(matches!(
            store.save(&Settings::default()),
            Err(SettingsError::ReadOnly)
        ));
        assert_eq!(fs::read_to_string(store.path()).unwrap(), text);
    }

    #[test]
    fn migrations_run_forward_one_step_at_a_time() {
        fn v1_to_v2(mut v: Value) -> Result<Value, SettingsError> {
            v["added"] = Value::from(true);
            Ok(v)
        }
        fn v2_to_v3(mut v: Value) -> Result<Value, SettingsError> {
            v["added2"] = Value::from(v["added"].as_bool().unwrap());
            Ok(v)
        }
        let table: &[Migration] = &[v1_to_v2, v2_to_v3];
        let out = migrate_with(serde_json::json!({"version": 1}), table, 3).unwrap();
        assert_eq!(out["version"], 3);
        assert_eq!(out["added2"], true);
        assert!(matches!(
            migrate_with(serde_json::json!({"version": 4}), table, 3),
            Err(SettingsError::NewerVersion(4))
        ));
        assert!(matches!(
            migrate_with(serde_json::json!({"version": 0}), table, 3),
            Err(SettingsError::BadVersion)
        ));
        let same = migrate_with(serde_json::json!({"version": 3, "k": 1}), table, 3).unwrap();
        assert_eq!(same["k"], 1);
    }

    #[test]
    fn default_location_resolves_without_creating_anything() {
        let store = SettingsStore::default_location().unwrap();
        let p = store.path();
        assert!(p.ends_with("Together\\settings.json") || p.ends_with("Together/settings.json"));
    }
}
