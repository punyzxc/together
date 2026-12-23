//! AC2: Given settings were saved, when Together restarts, then sources,
//! regions and card positions are restored. Also the file rules of
//! `contracts/settings.md`: atomic write, corrupted file -> backup + defaults,
//! older version -> forward migration, newer version -> untouched.
//!
//! Everything happens in a unique temp folder that is removed afterwards;
//! `%APPDATA%` is never used. No personal data: only neutral placeholders.

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};

use serde_json::{json, Value};
use together_system::settings::{
    migrate_with, LoadStatus, Migration, Settings, SettingsError, SettingsStore, FILE_NAME,
    MAX_CORRUPT_BACKUPS,
};

static COUNTER: AtomicU32 = AtomicU32::new(0);

struct TempDir(PathBuf);
impl TempDir {
    fn new() -> Self {
        let n = COUNTER.fetch_add(1, Ordering::SeqCst);
        let p = std::env::temp_dir().join(format!("together-ac2-{}-{n}", std::process::id()));
        fs::create_dir_all(&p).unwrap();
        Self(p)
    }
}
impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn two_cards() -> Settings {
    let p = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../contracts/examples/settings/two-cards.json");
    Settings::from_json(&fs::read_to_string(p).unwrap()).unwrap()
}

fn names_in(dir: &Path) -> Vec<String> {
    let mut v: Vec<String> = fs::read_dir(dir)
        .unwrap()
        .map(|e| e.unwrap().file_name().into_string().unwrap())
        .collect();
    v.sort();
    v
}

#[test]
fn saved_sources_regions_and_card_positions_are_restored_after_restart() {
    let dir = TempDir::new();
    let mut saved = two_cards();
    // Move a card: the position must come back exactly, negative values included
    // (secondary monitor left of the primary).
    saved.cards[0].placement.x = -1920;
    saved.cards[0].placement.y = 64;
    saved.cards[0].placement.width = 411;
    saved.cards[0].placement.height = 231;
    saved.cards[0].placement.monitor = "display-2".into();
    SettingsStore::in_dir(&dir.0).save(&saved).unwrap();

    // "Restart": a brand new store reads the file.
    let out = SettingsStore::in_dir(&dir.0).load();
    assert!(matches!(out.status, LoadStatus::Loaded));
    let restored = out.settings;
    assert_eq!(restored.sources, saved.sources);
    assert_eq!(restored.regions, saved.regions);
    assert_eq!(restored.cards[0].placement, saved.cards[0].placement);
    assert_eq!(restored.cards[1].placement, saved.cards[1].placement);
    assert_eq!(restored, saved);
    assert_eq!(restored.cards[0].placement.x, -1920);
}

#[test]
fn sources_are_identified_by_process_and_class_never_by_window_title() {
    let dir = TempDir::new();
    let store = SettingsStore::in_dir(&dir.0);
    store.save(&two_cards()).unwrap();
    let text = fs::read_to_string(store.path()).unwrap();
    let v: Value = serde_json::from_str(&text).unwrap();
    let m = &v["sources"][0]["match"];
    assert_eq!(m["process_name"], "Discord.exe");
    assert_eq!(m["window_class"], "Chrome_WidgetWin_1");
    assert_eq!(m.as_object().unwrap().len(), 2, "no title or other fields");
    assert!(!text
        .to_lowercase()
        .replace("subtitle_space", "")
        .contains("title"));
    // A title-based rule is refused on load (closed schema).
    let mut bad = v.clone();
    bad["sources"][0]["match"]["title"] = json!("Some call");
    assert!(Settings::from_json(&bad.to_string()).is_err());
}

#[test]
fn first_run_has_no_file_and_yields_defaults() {
    let dir = TempDir::new();
    let out = SettingsStore::in_dir(dir.0.join("not-created-yet")).load();
    assert!(matches!(out.status, LoadStatus::Created));
    assert_eq!(out.settings, Settings::default());
}

#[test]
fn save_is_atomic_temp_then_rename_and_leaves_no_temp_file() {
    let dir = TempDir::new();
    let store = SettingsStore::in_dir(dir.0.join("nested")); // created on first save
    let mut s = two_cards();
    store.save(&s).unwrap();
    assert_eq!(names_in(&dir.0.join("nested")), vec![FILE_NAME.to_string()]);

    // A stale temp file from a crashed write must not break or leak into the result.
    fs::write(
        dir.0.join("nested").join("settings.json.tmp"),
        b"{ half a wri",
    )
    .unwrap();
    s.cards[0].placement.x = 7;
    store.save(&s).unwrap();
    assert_eq!(names_in(&dir.0.join("nested")), vec![FILE_NAME.to_string()]);
    let text = fs::read_to_string(store.path()).unwrap();
    assert_eq!(
        Settings::from_json(&text).unwrap(),
        s,
        "full file, never partial"
    );
    assert!(!text.starts_with('\u{feff}'), "UTF-8 without BOM");
}

#[test]
fn invalid_settings_are_refused_and_the_previous_file_stays_intact() {
    let dir = TempDir::new();
    let store = SettingsStore::in_dir(&dir.0);
    let good = two_cards();
    store.save(&good).unwrap();
    let mut bad = good.clone();
    bad.cards[0].region_id = "no-such-region".into();
    assert!(store.save(&bad).is_err());
    let after = SettingsStore::in_dir(&dir.0).load();
    assert_eq!(after.settings, good);
}

#[test]
fn corrupted_file_is_backed_up_and_defaults_are_used() {
    for (label, bytes) in [
        ("garbage", b"\x00\x01 not json".to_vec()),
        ("truncated", b"{\"version\": 1, \"autost".to_vec()),
        ("bad-utf8", vec![0xff, 0xfe, 0xfd]),
        ("version-zero", br#"{"version":0}"#.to_vec()),
        ("missing-version", br#"{"theme":"dark"}"#.to_vec()),
        (
            "unknown-field",
            br#"{"version":1,"surprise":true}"#.to_vec(),
        ),
    ] {
        let dir = TempDir::new();
        let mut store = SettingsStore::in_dir(&dir.0);
        fs::write(store.path(), &bytes).unwrap();
        let out = store.load();
        assert_eq!(out.settings, Settings::default(), "{label}");
        let LoadStatus::Recovered { backup, .. } = out.status else {
            panic!("{label}: expected Recovered");
        };
        let backup = backup.unwrap_or_else(|| panic!("{label}: backup must exist"));
        assert!(backup
            .file_name()
            .unwrap()
            .to_string_lossy()
            .starts_with("settings.corrupt-"));
        assert_eq!(fs::read(&backup).unwrap(), bytes, "{label}: original kept");
        // The app can now save defaults and the next start is clean.
        store.save(&out.settings).unwrap();
        assert!(matches!(
            SettingsStore::in_dir(&dir.0).load().status,
            LoadStatus::Loaded
        ));
    }
}

#[test]
fn at_most_five_corrupt_backups_are_kept() {
    let dir = TempDir::new();
    let mut store = SettingsStore::in_dir(&dir.0);
    for i in 0..(MAX_CORRUPT_BACKUPS + 3) {
        fs::write(store.path(), format!("broken {i}")).unwrap();
        let _ = store.load();
    }
    let n = names_in(&dir.0)
        .iter()
        .filter(|f| f.starts_with("settings.corrupt-"))
        .count();
    assert_eq!(n, MAX_CORRUPT_BACKUPS);
}

#[test]
fn oversized_file_is_treated_as_corrupt() {
    let dir = TempDir::new();
    let mut store = SettingsStore::in_dir(&dir.0);
    fs::write(store.path(), vec![b' '; 1024 * 1024 + 1]).unwrap();
    assert!(matches!(store.load().status, LoadStatus::Recovered { .. }));
}

#[test]
fn newer_version_is_neither_read_nor_overwritten() {
    let dir = TempDir::new();
    let mut store = SettingsStore::in_dir(&dir.0);
    let future = br#"{"version":3,"anything":"from the future"}"#;
    fs::write(store.path(), future).unwrap();
    let out = store.load();
    assert_eq!(out.settings, Settings::default());
    assert!(matches!(out.status, LoadStatus::NewerVersion { found: 3 }));
    assert!(store.is_read_only());
    assert!(matches!(
        store.save(&Settings::default()),
        Err(SettingsError::ReadOnly)
    ));
    assert_eq!(fs::read(store.path()).unwrap(), future, "file untouched");
    assert_eq!(
        names_in(&dir.0),
        vec![FILE_NAME.to_string()],
        "no backup either"
    );
}

#[test]
fn older_versions_migrate_forward_one_step_at_a_time() {
    // The contract rule (pure vN -> vN+1 steps, in order, version bumped by the
    // runner) is exercised with an explicit table; the real v1 -> v2 step is
    // covered in ac5_settings_v2.rs.
    fn v1_to_v2(mut v: Value) -> Result<Value, SettingsError> {
        v["added_in_v2"] = json!("default");
        Ok(v)
    }
    fn v2_to_v3(mut v: Value) -> Result<Value, SettingsError> {
        v["added_in_v3"] = json!(3);
        Ok(v)
    }
    let table: [Migration; 2] = [v1_to_v2, v2_to_v3];

    let out = migrate_with(json!({"version": 1, "keep": "me"}), &table, 3).unwrap();
    assert_eq!(out["version"], 3);
    assert_eq!(out["keep"], "me");
    assert_eq!(out["added_in_v2"], "default");
    assert_eq!(out["added_in_v3"], 3);

    let from2 = migrate_with(json!({"version": 2}), &table, 3).unwrap();
    assert_eq!(from2["version"], 3);
    assert!(from2.get("added_in_v2").is_none(), "v1->v2 must not rerun");

    let same = migrate_with(json!({"version": 3, "x": 1}), &table, 3).unwrap();
    assert_eq!(same, json!({"version": 3, "x": 1}));

    assert!(matches!(
        migrate_with(json!({"version": 4}), &table, 3),
        Err(SettingsError::NewerVersion(4))
    ));
    for bad in [json!({}), json!({"version": 0}), json!({"version": "1"})] {
        assert!(matches!(
            migrate_with(bad, &table, 3),
            Err(SettingsError::BadVersion)
        ));
    }
}

#[test]
fn defaults_match_the_contract_minimal_example() {
    let p = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../contracts/examples/settings/minimal.json");
    let minimal = Settings::from_json(&fs::read_to_string(p).unwrap()).unwrap();
    assert_eq!(minimal, Settings::default());
    assert!(!Settings::default().privacy.save_frames);
    assert!(!Settings::default().privacy.send_telemetry);
}

#[test]
fn io_error_reading_the_file_is_not_corruption_and_blocks_saving() {
    // A directory named settings.json makes the read fail deterministically
    // with an I/O error (like a sharing violation), without a real lock.
    let dir = TempDir::new();
    let mut store = SettingsStore::in_dir(&dir.0);
    fs::create_dir(store.path()).unwrap();
    let out = store.load();
    assert_eq!(out.settings, Settings::default());
    assert!(
        matches!(out.status, LoadStatus::Unreadable { .. }),
        "I/O error must not be treated as corruption"
    );
    assert!(store.is_read_only());
    assert!(store.path().is_dir(), "the file was not renamed away");
    assert_eq!(
        names_in(&dir.0),
        vec![FILE_NAME.to_string()],
        "no corrupt-* backup"
    );
    assert!(matches!(
        store.save(&Settings::default()),
        Err(SettingsError::ReadOnly)
    ));
    // Once the problem is gone the next load works and saving is allowed again.
    fs::remove_dir(store.path()).unwrap();
    assert!(matches!(store.load().status, LoadStatus::Created));
    store.save(&Settings::default()).unwrap();
}

#[test]
fn concurrent_saves_use_distinct_temp_files_and_leave_a_valid_file() {
    let dir = TempDir::new();
    let base = two_cards();
    std::thread::scope(|sc| {
        for i in 0..4_i64 {
            let (path, mut s) = (dir.0.clone(), base.clone());
            sc.spawn(move || {
                let store = SettingsStore::in_dir(path);
                for j in 0..10_i64 {
                    s.cards[0].placement.x = i * 100 + j;
                    store.save(&s).unwrap();
                }
            });
        }
    });
    assert_eq!(
        names_in(&dir.0),
        vec![FILE_NAME.to_string()],
        "no temp left over"
    );
    let out = SettingsStore::in_dir(&dir.0).load();
    assert!(matches!(out.status, LoadStatus::Loaded));
}
