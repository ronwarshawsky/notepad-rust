use rust_notepad::{editor::Editor, import, session};
const WINDOW: &str = "aaaaaaaa-aaaa-aaaa-aaaa-aaaaaaaaaaaa";
const TAB: &str = "03020100-0504-0706-0809-0a0b0c0d0e0f";
const SLOT: &str = "4e50032c0001000102030405060708090a0b0c0d0e0f0064000000640000006400000064000000640000006400000000fa2e1689";
const RECORD: &str = "4e50000001000001000000077200650063006f0076006500720001a9dece7f";
fn bytes(hex: &str) -> Vec<u8> {
    hex.as_bytes()
        .chunks_exact(2)
        .map(|pair| u8::from_str_radix(std::str::from_utf8(pair).unwrap(), 16).unwrap())
        .collect()
}

#[test]
#[ntest::timeout(15000)]
fn imports_recoverable_session_without_modifying_cache_or_overwriting_existing_import() {
    let dir = tempfile::tempdir().unwrap();
    let local = dir.path().join("LocalState");
    std::fs::create_dir_all(local.join("TabState")).unwrap();
    std::fs::create_dir_all(local.join("WindowState")).unwrap();
    let primary = local.join("TabState").join(format!("{TAB}.bin"));
    std::fs::write(&primary, bytes(RECORD)).unwrap();
    let orphan = local.join("TabState/bbbbbbbb-bbbb-bbbb-bbbb-bbbbbbbbbbbb.bin");
    std::fs::write(&orphan, bytes(RECORD)).unwrap();
    std::fs::write(
        local.join("WindowState").join(format!("{WINDOW}.0.bin")),
        bytes(SLOT),
    )
    .unwrap();
    let snapshot = session::scan(&local).unwrap();
    let db = dir.path().join("nr.sqlite");
    let mut editor = Editor::open(&db).unwrap();
    let report = import::import(&mut editor, &snapshot);
    assert_eq!((report.windows_imported, report.tabs_imported), (1, 1));
    assert!(
        report
            .issues
            .iter()
            .any(|issue| issue.message.contains("not referenced"))
    );
    assert_eq!(editor.windows()[0].tabs[0].text, "recover");
    assert!(editor.windows()[0].tabs[0].dirty);
    let again = import::import(&mut editor, &snapshot);
    assert_eq!((again.windows_imported, again.tabs_imported), (0, 0));
    assert!(
        again
            .issues
            .iter()
            .any(|issue| issue.message.contains("another writer"))
    );
    drop(editor);
    assert_eq!(
        Editor::open(&db).unwrap().windows()[0].tabs[0].text,
        "recover"
    );
    assert_eq!(std::fs::read(primary).unwrap(), bytes(RECORD));
    assert_eq!(std::fs::read(orphan).unwrap(), bytes(RECORD));
}

#[test]
#[ntest::timeout(15000)]
fn missing_primary_is_reported_without_creating_an_empty_note() {
    let dir = tempfile::tempdir().unwrap();
    let local = dir.path().join("LocalState");
    std::fs::create_dir_all(local.join("TabState")).unwrap();
    std::fs::create_dir_all(local.join("WindowState")).unwrap();
    std::fs::write(
        local.join("WindowState").join(format!("{WINDOW}.0.bin")),
        bytes(SLOT),
    )
    .unwrap();
    let snapshot = session::scan(&local).unwrap();
    let mut editor = Editor::open(&dir.path().join("nr.sqlite")).unwrap();
    let report = import::import(&mut editor, &snapshot);
    assert_eq!((report.windows_imported, report.tabs_imported), (0, 0));
    assert!(
        report
            .issues
            .iter()
            .any(|issue| issue.message.contains("missing"))
    );
    assert!(editor.windows().is_empty());
}

fn saved_file_record(path: &str) -> Vec<u8> {
    fn varint(mut value: u64, out: &mut Vec<u8>) {
        while value >= 128 {
            out.push((value as u8) | 0x80);
            value >>= 7;
        }
        out.push(value as u8);
    }
    let mut data = b"NP\0\x01".to_vec();
    let units: Vec<_> = path.encode_utf16().collect();
    varint(units.len() as u64, &mut data);
    for unit in units {
        data.extend(unit.to_le_bytes());
    }
    data.extend([0, 5, 1, 0]);
    data.extend([0; 32]);
    data.extend([0, 1, 0, 0, 0, 0, 0, 0, 0, 0]);
    let mut crc = !0u32;
    for byte in &data[3..] {
        crc ^= u32::from(*byte);
        for _ in 0..8 {
            crc = (crc >> 1) ^ (0xedb8_8320 & 0u32.wrapping_sub(crc & 1));
        }
    }
    data.extend((!crc).to_be_bytes());
    data
}

#[test]
#[ntest::timeout(15000)]
fn clean_saved_tab_opens_current_file_and_reports_that_historical_contents_are_unknown() {
    let dir = tempfile::tempdir().unwrap();
    let local = dir.path().join("LocalState");
    std::fs::create_dir_all(local.join("TabState")).unwrap();
    std::fs::create_dir_all(local.join("WindowState")).unwrap();
    let source = dir.path().join("original.txt");
    std::fs::write(&source, b"current file").unwrap();
    let primary = local.join("TabState").join(format!("{TAB}.bin"));
    std::fs::write(&primary, saved_file_record(source.to_str().unwrap())).unwrap();
    std::fs::write(
        local.join("WindowState").join(format!("{WINDOW}.0.bin")),
        bytes(SLOT),
    )
    .unwrap();
    let snapshot = session::scan(&local).unwrap();
    let mut editor = Editor::open(&dir.path().join("nr.sqlite")).unwrap();
    let report = import::import(&mut editor, &snapshot);
    assert_eq!(report.tabs_imported, 1);
    assert!(report.issues.iter().any(|issue| {
        issue
            .message
            .contains("earlier file content is not verified")
    }));
    assert_eq!(editor.windows()[0].tabs[0].text, "current file");
    assert_eq!(editor.windows()[0].tabs[0].path.as_ref(), Some(&source));
    assert!(!editor.windows()[0].tabs[0].dirty);
    assert_eq!(std::fs::read(source).unwrap(), b"current file");
}

#[test]
#[ntest::timeout(15000)]
fn reports_backup_integrity_errors_in_import_report() {
    let dir = tempfile::tempdir().unwrap();
    let local = dir.path().join("LocalState");
    std::fs::create_dir_all(local.join("TabState")).unwrap();
    std::fs::create_dir_all(local.join("WindowState")).unwrap();
    std::fs::write(
        local.join("WindowState").join(format!("{WINDOW}.0.bin")),
        bytes(SLOT),
    )
    .unwrap();
    let backups = dir.path().join("backups");
    let tab_dir = backups.join(TAB);
    std::fs::create_dir_all(&tab_dir).unwrap();
    let raw_hash = "3eaa681d093719994f37e5f620407e24b4974290a4cdd6c658c7305c311eccfa";
    let text_hash = "f5dbf9fe930c4f499bc6573d86f0156f86ed10363bfee0a71efb3eacce58410f";
    std::fs::write(
        tab_dir.join(format!("{raw_hash}.bin")),
        bytes("4e5000000100000100000000003fadaf90"),
    )
    .unwrap();
    std::fs::write(
        tab_dir.join(format!("{raw_hash}--{text_hash}.txt")),
        b"damaged",
    )
    .unwrap();
    let snapshot = session::scan_with_backups(&local, &backups).unwrap();
    let mut editor = Editor::open(&dir.path().join("nr.sqlite")).unwrap();
    let report = import::import(&mut editor, &snapshot);
    assert!(report.issues.iter().any(|issue| {
        issue
            .message
            .contains("historical backup could not be verified")
    }));
    assert!(editor.windows().is_empty());
}

#[test]
#[ntest::timeout(15000)]
fn opens_verified_historical_text_as_a_labeled_unsaved_copy() {
    let dir = tempfile::tempdir().unwrap();
    let local = dir.path().join("LocalState");
    std::fs::create_dir_all(local.join("TabState")).unwrap();
    std::fs::create_dir_all(local.join("WindowState")).unwrap();
    std::fs::write(
        local.join("WindowState").join(format!("{WINDOW}.0.bin")),
        bytes(SLOT),
    )
    .unwrap();
    let backups = dir.path().join("backups");
    let tab_dir = backups.join(TAB);
    std::fs::create_dir_all(&tab_dir).unwrap();
    let raw_hash = "3eaa681d093719994f37e5f620407e24b4974290a4cdd6c658c7305c311eccfa";
    let text_hash = "f5dbf9fe930c4f499bc6573d86f0156f86ed10363bfee0a71efb3eacce58410f";
    let raw = tab_dir.join(format!("{raw_hash}.bin"));
    let text = tab_dir.join(format!("{raw_hash}--{text_hash}.txt"));
    std::fs::write(&raw, bytes("4e5000000100000100000000003fadaf90")).unwrap();
    std::fs::write(&text, b"historical").unwrap();
    let snapshot = session::scan_with_backups(&local, &backups).unwrap();
    let db = dir.path().join("nr.sqlite");
    let mut editor = Editor::open(&db).unwrap();
    let report = import::import(&mut editor, &snapshot);
    assert_eq!((report.windows_imported, report.tabs_imported), (1, 1));
    assert!(
        report
            .issues
            .iter()
            .any(|issue| issue.message.contains("may not contain the latest text"))
    );
    let window = &editor.windows()[0];
    assert_eq!(window.tabs[0].text, "historical");
    assert!(
        window.tabs[0]
            .label
            .as_deref()
            .unwrap()
            .starts_with("Historical")
    );
    assert!(window.tabs[0].path.is_none() && window.tabs[0].dirty);
    let window_id = window.id.clone();
    let tab_id = window.tabs[0].id.clone();
    drop(editor);
    let mut editor = Editor::open(&db).unwrap();
    assert!(
        editor.windows()[0].tabs[0]
            .label
            .as_deref()
            .unwrap()
            .starts_with("Historical")
    );
    let saved = dir.path().join("recovered.txt");
    editor.save_as(&window_id, &tab_id, &saved, false).unwrap();
    assert_eq!(std::fs::read(&saved).unwrap(), b"historical");
    assert_eq!(std::fs::read(&text).unwrap(), b"historical");
    assert!(editor.windows()[0].tabs[0].label.is_none());
}
