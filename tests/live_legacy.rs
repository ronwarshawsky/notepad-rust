use rust_notepad::{editor::Editor, legacy};
use std::path::PathBuf;
#[test]
#[ntest::timeout(120000)]
fn reads_and_copies_actual_legacy_backups_without_modifying_them() {
    let root = PathBuf::from(std::env::var_os("APPDATA").expect("APPDATA")).join("NotepadBackups");
    let scan = legacy::scan(&root).expect("read legacy backup folder");
    assert!(!scan.items.is_empty(), "no readable legacy backups found");
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("session.sqlite");
    let mut editor = Editor::open(&path).unwrap();
    let report = legacy::import(&mut editor, &root, &scan);
    assert_eq!(report.windows_imported, 1);
    assert_eq!(report.tabs_imported, scan.items.len());
    assert_eq!(editor.windows()[0].tabs.len(), scan.items.len());
    let expected = editor.windows().to_vec();
    drop(editor);
    assert_eq!(Editor::open(&path).unwrap().windows(), expected);
    println!(
        "Unattributed historical backups: {}; empty: {}; read errors: {}",
        scan.items.len(),
        scan.empty,
        scan.failures.len()
    );
}
