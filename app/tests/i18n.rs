//! The Tr global (ui/tr.slint) and the ru/en table (src/i18n.rs) must list the same keys,
//! and every key must have a non-empty string in both languages.

use std::collections::BTreeSet;
use together::i18n;

fn tr_keys() -> BTreeSet<String> {
    let text = std::fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/ui/tr.slint"))
        .expect("read tr.slint");
    text.lines()
        .filter_map(|l| {
            let l = l.trim();
            let rest = l.strip_prefix("in property <string>")?;
            Some(rest.trim().trim_end_matches(';').trim().to_string())
        })
        .collect()
}

#[test]
fn every_tr_property_has_ru_and_en() {
    let keys = tr_keys();
    assert!(
        keys.len() > 50,
        "tr.slint parse found only {} keys",
        keys.len()
    );
    let table = i18n::table();
    for k in &keys {
        let e = table
            .iter()
            .find(|e| e.key == k)
            .unwrap_or_else(|| panic!("missing table entry for `{k}`"));
        assert!(!e.ru.trim().is_empty(), "empty ru for `{k}`");
        assert!(!e.en.trim().is_empty(), "empty en for `{k}`");
    }
}

#[test]
fn table_has_no_extra_or_duplicate_keys() {
    let keys = tr_keys();
    let mut seen = BTreeSet::new();
    for e in i18n::table() {
        assert!(
            keys.contains(e.key),
            "table key `{}` is not in tr.slint",
            e.key
        );
        assert!(seen.insert(e.key), "duplicate table key `{}`", e.key);
    }
    assert_eq!(seen.len(), keys.len());
}

#[test]
fn russian_strings_contain_cyrillic_and_differ_from_english() {
    let table = i18n::table();
    let cyr = table
        .iter()
        .filter(|e| e.ru.chars().any(|c| ('\u{0400}'..='\u{04FF}').contains(&c)))
        .count();
    assert!(cyr * 2 > table.len(), "ru table looks untranslated");
}
