use rust_notepad::{editor::Editor, temporary_recovery};

fn record(text: &str) -> Vec<u8> {
    let mut result = b"NP\0\0\x01\0\0\x01\0\0\0".to_vec();
    let units: Vec<_> = text.encode_utf16().collect();
    assert!(units.len() < 128);
    result.push(units.len() as u8);
    for unit in units { result.extend(unit.to_le_bytes()); }
    result.push(1);
    let mut crc = !0u32;
    for byte in &result[3..] {
        crc ^= u32::from(*byte);
        for _ in 0..8 { crc = (crc >> 1) ^ (0xedb8_8320 & 0u32.wrapping_sub(crc & 1)); }
    }
    result.extend((!crc).to_be_bytes());
    result
}

#[test]
#[ntest::timeout(15000)]
fn imports_stable_snapshot_candidates_without_touching_sources_or_overwriting_edits() {
    let dir = tempfile::tempdir().unwrap();
    let local = dir.path().join("LocalState");
    let cache = local.join("TabState");
    std::fs::create_dir_all(&cache).unwrap();
    let temporary = cache.join("03020100-0504-0706-0809-0a0b0c0d0e0f.bin.tmp");
    let backup = cache.join("aaaaaaaa-aaaa-aaaa-aaaa-aaaaaaaaaaaa.bin.bak");
    let corrupt = cache.join("bbbbbbbb-bbbb-bbbb-bbbb-bbbbbbbbbbbb.bin.tmp");
    let empty = cache.join("cccccccc-cccc-cccc-cccc-cccccccccccc.bin.tmp");
    let encoded_empty = cache.join("dddddddd-dddd-dddd-dddd-dddddddddddd.bin.tmp");
    let whitespace = cache.join("eeeeeeee-eeee-eeee-eeee-eeeeeeeeeeee.bin.tmp");
    let unicode = cache.join("ffffffff-ffff-ffff-ffff-ffffffffffff.bin.tmp");
    let unrelated = cache.join("unrelated.tmp");
    let record = record("recover");
    std::fs::write(&temporary, &record).unwrap();
    std::fs::write(&backup, &record).unwrap();
    std::fs::write(&corrupt, b"truncated").unwrap();
    std::fs::write(&empty, []).unwrap();
    std::fs::write(&encoded_empty, self::record("")).unwrap();
    std::fs::write(&whitespace, self::record(" \r\n ")).unwrap();
    std::fs::write(&unicode, self::record("🦀\r\nsecond\nthird\rlast")).unwrap();
    std::fs::write(&unrelated, &record).unwrap();
    let db = dir.path().join("nr.sqlite");
    let mut editor = Editor::open(&db).unwrap();
    let existing = editor.new_window().unwrap().id.clone();
    let report = temporary_recovery::import(&mut editor, &local).unwrap();
    assert_eq!((report.windows_imported, report.tabs_imported), (1, 4));
    assert!(report.issues.iter().any(|issue| issue.message.contains("could not be verified")));
    let recovered = editor.windows().iter().find(|window| window.id != existing).unwrap();
    assert_eq!(recovered.tabs.len(), 4);
    assert!(recovered.tabs.iter().all(|tab| tab.path.is_none() && tab.dirty));
    assert_eq!(recovered.tabs.iter().filter(|tab| tab.text == "recover").count(), 2);
    assert!(recovered.tabs.iter().any(|tab| tab.text == " \r\n "));
    assert!(recovered.tabs.iter().any(|tab| tab.text == "🦀\r\nsecond\nthird\rlast"));
    assert!(recovered.tabs.iter().any(|tab| tab.label.as_deref().unwrap().starts_with("temporary recovery")));
    assert!(recovered.tabs.iter().any(|tab| tab.label.as_deref().unwrap().starts_with("backup recovery")));
    let window_id = recovered.id.clone();
    let tab_id = recovered.tabs[0].id.clone();
    editor.edit(&window_id, &tab_id, "user edit".into(), 0, 0).unwrap();
    let again = temporary_recovery::import(&mut editor, &local).unwrap();
    assert_eq!((again.windows_imported, again.tabs_imported), (0, 0));
    assert_eq!(editor.windows().iter().find(|window| window.id == window_id).unwrap().tabs[0].text, "user edit");
    drop(editor);
    let editor = Editor::open(&db).unwrap();
    assert_eq!(editor.windows().iter().find(|window| window.id == window_id).unwrap().tabs[0].text, "user edit");
    assert_eq!(std::fs::read(temporary).unwrap(), record);
    assert_eq!(std::fs::read(backup).unwrap(), record);
    assert_eq!(std::fs::read(corrupt).unwrap(), b"truncated");
    assert!(std::fs::read(empty).unwrap().is_empty());
    assert_eq!(std::fs::read(encoded_empty).unwrap(), self::record(""));
    assert_eq!(std::fs::read(whitespace).unwrap(), self::record(" \r\n "));
    assert_eq!(std::fs::read(unicode).unwrap(), self::record("🦀\r\nsecond\nthird\rlast"));
    assert_eq!(std::fs::read(unrelated).unwrap(), record);
}
