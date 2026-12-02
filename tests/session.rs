use rust_notepad::session::{self, TabReference};
use std::path::Path;

const SLOT3: &str = "4e50032c0001000102030405060708090a0b0c0d0e0f0064000000640000006400000064000000640000006400000000fa2e1689";
const SLOT4: &str = "4e50042c0001000102030405060708090a0b0c0d0e0f00640000006400000064000000640000006400000064000000005e23d231";
const CONFLICT3: &str = "4e50032c0001000102030405060708090a0b0c0d0e0f00c8000000c8000000c8000000c8000000c8000000c8000000009d324029";
const BLANK: &str = "4e5000000100000100000000003fadaf90";
const WINDOW: &str = "aaaaaaaa-aaaa-aaaa-aaaa-aaaaaaaaaaaa";
const TAB: &str = "03020100-0504-0706-0809-0a0b0c0d0e0f";

fn bytes(hex: &str) -> Vec<u8> {
    hex.as_bytes().chunks_exact(2).map(|pair| {
        u8::from_str_radix(std::str::from_utf8(pair).unwrap(), 16).unwrap()
    }).collect()
}
fn setup(root: &Path) {
    std::fs::create_dir(root.join("TabState")).unwrap();
    std::fs::create_dir(root.join("WindowState")).unwrap();
    std::fs::write(root.join("TabState").join(format!("{TAB}.bin")), bytes(BLANK)).unwrap();
}
fn slot(root: &Path, index: u8, payload: &str) {
    std::fs::write(root.join("WindowState").join(format!("{WINDOW}.{index}.bin")), bytes(payload)).unwrap();
}

#[test]
#[ntest::timeout(5000)]
fn selects_latest_valid_window_and_maps_excluded_empty_tab() {
    let dir = tempfile::tempdir().unwrap();
    setup(dir.path());
    slot(dir.path(), 0, SLOT3);
    slot(dir.path(), 1, SLOT4);
    let snapshot = session::scan(dir.path()).unwrap();
    assert!(snapshot.window_failures.is_empty());
    assert_eq!(snapshot.windows.len(), 1);
    assert_eq!(snapshot.windows[0].state.sequence, 4);
    assert_eq!(snapshot.windows[0].tabs, [TabReference::EmptyExcluded]);
}

#[test]
#[ntest::timeout(5000)]
fn damaged_or_conflicting_slots_are_reported_and_not_selected() {
    let dir = tempfile::tempdir().unwrap();
    setup(dir.path());
    slot(dir.path(), 0, SLOT3);
    let damaged = dir.path().join("WindowState").join(format!("{WINDOW}.1.bin"));
    std::fs::write(&damaged, b"bad").unwrap();
    let snapshot = session::scan(dir.path()).unwrap();
    assert!(snapshot.windows.is_empty());
    assert_eq!(snapshot.window_failures.len(), 1);

    slot(dir.path(), 1, CONFLICT3);
    let snapshot = session::scan(dir.path()).unwrap();
    assert!(snapshot.windows.is_empty());
    assert!(snapshot.window_failures[0].message.contains("same sequence"));
}
#[test]
#[ntest::timeout(5000)]
fn missing_tab_returns_labeled_verified_backup_candidates_without_restoring_them() {
    let dir = tempfile::tempdir().unwrap();
    setup(dir.path());
    let tab_path = dir.path().join("TabState").join(format!("{TAB}.bin"));
    std::fs::remove_file(&tab_path).unwrap();
    slot(dir.path(), 0, SLOT3);
    let backup_root = dir.path().join("backups");
    let tab_backups = backup_root.join(TAB);
    std::fs::create_dir_all(&tab_backups).unwrap();
    let raw_hash = "3eaa681d093719994f37e5f620407e24b4974290a4cdd6c658c7305c311eccfa";
    let text_hash = "f5dbf9fe930c4f499bc6573d86f0156f86ed10363bfee0a71efb3eacce58410f";
    std::fs::write(tab_backups.join(format!("{raw_hash}.bin")), bytes(BLANK)).unwrap();
    let text_path = tab_backups.join(format!("{raw_hash}--{text_hash}.txt"));
    std::fs::write(&text_path, b"historical").unwrap();

    let snapshot = session::scan_with_backups(dir.path(), &backup_root).unwrap();
    assert_eq!(snapshot.windows.len(), 1);
    assert_eq!(snapshot.windows[0].tabs, [TabReference::HistoricalBackup { candidate_indices: vec![0] }]);
    assert_eq!(snapshot.historical_backups[0].text, "historical");
    assert!(snapshot.backup_failures.is_empty());
    assert!(!tab_path.exists(), "reading historical candidates must not recreate or restore a live cache file");

    std::fs::write(&text_path, b"tampered").unwrap();
    let snapshot = session::scan_with_backups(dir.path(), &backup_root).unwrap();
    assert_eq!(snapshot.windows[0].tabs, [TabReference::Missing]);
    assert!(snapshot.historical_backups.is_empty());
    assert_eq!(snapshot.backup_failures.len(), 1);
}