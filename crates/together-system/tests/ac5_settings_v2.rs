//! Settings v2: a valid v1 file migrates in memory with defaults, the v1 backup
//! is kept and nothing the user set is lost. Temp folders only, never %APPDATA%.

use std::fs;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU32, Ordering};

use serde_json::{json, Value};
use together_system::settings::{
    Decor, Language, LoadStatus, ReduceMotion, Settings, SettingsError, SettingsStore,
    CURRENT_VERSION,
};

/// The full v1 example as it shipped with version 1.
const V1_FULL: &str = include_str!("fixtures/settings-v1-two-cards.json");

static COUNTER: AtomicU32 = AtomicU32::new(0);

struct TempDir(PathBuf);
impl TempDir {
    fn new() -> Self {
        let n = COUNTER.fetch_add(1, Ordering::SeqCst);
        let p = std::env::temp_dir().join(format!("together-ac5-{}-{n}", std::process::id()));
        fs::create_dir_all(&p).unwrap();
        Self(p)
    }
}
impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

/// Numbers compared by value, so `0` and `0.0` are the same.
fn normalized(v: Value) -> Value {
    match v {
        Value::Number(n) => json!(n.as_f64().unwrap()),
        Value::Array(a) => a.into_iter().map(normalized).collect(),
        Value::Object(o) => Value::Object(o.into_iter().map(|(k, v)| (k, normalized(v))).collect()),
        other => other,
    }
}

/// Removes exactly what v2 added.
fn without_v2_additions(mut v: Value) -> Value {
    v["version"] = json!(1);
    v.as_object_mut().unwrap().remove("ui").unwrap();
    let privacy = v["privacy"].as_object_mut().unwrap();
    privacy.remove("auto_show").unwrap();
    privacy.remove("hide_from_capture").unwrap();
    for card in v["cards"].as_array_mut().unwrap() {
        card.as_object_mut().unwrap().remove("decor").unwrap();
    }
    v
}

fn assert_v2_defaults(s: &Settings) {
    assert_eq!(s.version, 2);
    assert_eq!(s.ui.language, Language::System);
    assert!(s.ui.subtitle_space);
    assert!(s.ui.same_look);
    assert_eq!(s.ui.reduce_motion, ReduceMotion::System);
    assert!(!s.privacy.auto_show);
    assert!(s.privacy.hide_from_capture);
    assert!(s.cards.iter().all(|c| c.decor == Decor::default()));
    assert_eq!(Decor::default().frame, None);
    assert_eq!(Decor::default().mask, None);
}

/// The full v1 example with every switch moved away from its default.
fn customised_v1() -> Value {
    let mut v: Value = serde_json::from_str(V1_FULL).unwrap();
    v["theme"] = json!("light");
    v["autostart"] = json!(true);
    v["tray"] = json!({"enabled": false, "close_to_tray": false, "start_minimized": true});
    v["privacy"]["remember_sources"] = json!(false);
    v["hotkeys"]["open_window"] = json!("Ctrl+Shift+F5");
    v["cards"][1]["visible"] = json!(false);
    v
}

#[test]
fn current_version_is_2_and_defaults_are_v2() {
    assert_eq!(CURRENT_VERSION, 2);
    let d = Settings::default();
    assert_v2_defaults(&d);
    assert_eq!(
        serde_json::to_value(&d).unwrap()["theme"],
        json!("system"),
        "default theme stays system"
    );
}

#[test]
fn full_v1_file_migrates_with_nothing_lost_and_keeps_the_backup() {
    for original in [serde_json::from_str(V1_FULL).unwrap(), customised_v1()] {
        let original: Value = original;
        let bytes = serde_json::to_vec_pretty(&original).unwrap();
        let dir = TempDir::new();
        let mut store = SettingsStore::in_dir(&dir.0);
        fs::write(store.path(), &bytes).unwrap();

        let out = store.load();
        let LoadStatus::Migrated { from: 1, backup } = out.status else {
            panic!("expected Migrated from 1, got {:?}", out.status);
        };
        let backup = backup.expect("v1 backup");
        assert_eq!(backup, dir.0.join("settings.v1.bak"));
        assert_eq!(fs::read(&backup).unwrap(), bytes);
        assert_eq!(fs::read(store.path()).unwrap(), bytes, "in memory only");
        assert_v2_defaults(&out.settings);
        let migrated = serde_json::to_value(&out.settings).unwrap();
        assert_eq!(
            normalized(without_v2_additions(migrated)),
            normalized(original.clone())
        );

        store.save(&out.settings).unwrap();
        assert_eq!(fs::read(&backup).unwrap(), bytes, "backup kept after save");
        let again = SettingsStore::in_dir(&dir.0).load();
        assert!(matches!(again.status, LoadStatus::Loaded));
        assert_eq!(again.settings, out.settings);
    }
}

#[test]
fn v1_file_carrying_v2_fields_is_not_silently_accepted() {
    for edit in [
        (|v: &mut Value| v["ui"] = json!({})) as fn(&mut Value),
        |v| v["privacy"]["auto_show"] = json!(true),
        |v| v["privacy"]["hide_from_capture"] = json!(false),
        |v| v["cards"][0]["decor"] = json!({"frame": null, "mask": null}),
        |v| v["privacy"] = json!("nonsense"),
        |v| v["cards"] = json!([1]),
    ] {
        let mut v: Value = serde_json::from_str(V1_FULL).unwrap();
        edit(&mut v);
        let dir = TempDir::new();
        let mut store = SettingsStore::in_dir(&dir.0);
        fs::write(store.path(), v.to_string()).unwrap();
        let out = store.load();
        assert!(matches!(out.status, LoadStatus::Recovered { .. }), "{v}");
    }
}

fn v2_full() -> Value {
    let p = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../contracts/examples/settings/two-cards.json");
    serde_json::from_str(&fs::read_to_string(p).unwrap()).unwrap()
}

#[test]
fn v2_values_round_trip() {
    let mut v = v2_full();
    v["ui"] = json!({"language": "ru", "subtitle_space": false, "same_look": false, "reduce_motion": "off"});
    v["privacy"]["auto_show"] = json!(true);
    v["privacy"]["hide_from_capture"] = json!(false);
    let longest = format!("a{}", "-9".repeat(15) + "z");
    v["cards"][0]["decor"] = json!({"frame": longest, "mask": "cat-ears"});
    let s = Settings::from_json(&v.to_string()).unwrap();
    assert_eq!(s.ui.language, Language::Ru);
    assert_eq!(s.ui.reduce_motion, ReduceMotion::Off);
    assert_eq!(s.cards[0].decor.mask.as_deref(), Some("cat-ears"));
    let back: Value = serde_json::from_str(&s.to_json().unwrap()).unwrap();
    assert_eq!(normalized(back), normalized(v));
}

#[test]
fn bad_v2_values_and_missing_v2_fields_are_rejected() {
    let too_long = "a".repeat(33);
    for (pointer, bad) in [
        ("/ui/language", json!("de")),
        ("/ui/reduce_motion", json!(true)),
        ("/cards/0/decor/frame", json!("")),
        ("/cards/0/decor/frame", json!("1abc")),
        ("/cards/0/decor/frame", json!("-abc")),
        ("/cards/0/decor/mask", json!("Cat")),
        ("/cards/0/decor/mask", json!("a_b")),
        ("/cards/0/decor/mask", json!(too_long)),
        ("/privacy/save_frames", json!(true)),
        ("/privacy/send_telemetry", json!(true)),
    ] {
        let mut v = v2_full();
        *v.pointer_mut(pointer).unwrap() = bad.clone();
        assert!(
            Settings::from_json(&v.to_string()).is_err(),
            "{pointer} {bad}"
        );
    }
    for (parent, key) in [
        ("", "ui"),
        ("/ui", "language"),
        ("/privacy", "auto_show"),
        ("/privacy", "hide_from_capture"),
        ("/cards/0", "decor"),
        ("/cards/0/decor", "frame"),
        ("/cards/0/decor", "mask"),
    ] {
        let mut v = v2_full();
        let o = v.pointer_mut(parent).unwrap().as_object_mut().unwrap();
        o.remove(key).unwrap();
        assert!(
            Settings::from_json(&v.to_string()).is_err(),
            "{parent}/{key}"
        );
    }
    let mut s = Settings::from_json(&v2_full().to_string()).unwrap();
    s.cards[0].decor.frame = Some("Bad Id".into());
    assert!(matches!(s.validate(), Err(SettingsError::Invalid(_))));
}

#[test]
fn the_call_window_is_only_moved_if_the_user_wants_it() {
    let mut s = Settings::from_json(&v2_full().to_string()).unwrap();
    assert!(!s.ui.keep_call_alive);
    s.ui.keep_call_alive = true;
    let text = serde_json::to_string(&s).unwrap();
    assert!(Settings::from_json(&text).unwrap().ui.keep_call_alive);
}
