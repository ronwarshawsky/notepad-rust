use rust_notepad::{editor::Editor, legacy};

#[test]
#[ntest::timeout(15000)]
fn imports_unattributed_legacy_text_as_labeled_unsaved_tabs_without_changing_sources() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("NotepadBackups");
    let recovered = root.join("RecoveredSystemCache");
    std::fs::create_dir_all(&recovered).unwrap();
    std::fs::write(root.join("NotepadBackup_1.txt"), b"older snapshot").unwrap();
    std::fs::write(root.join("unrelated.txt"), b"ignore").unwrap();
    std::fs::write(recovered.join("note.txt"), b"recovered text").unwrap();
    std::fs::write(recovered.join("empty.txt"), b"").unwrap();
    std::fs::write(recovered.join("invalid.txt"), [0xff]).unwrap();
    let scan = legacy::scan(&root).unwrap();
    assert_eq!(
        (scan.items.len(), scan.empty, scan.failures.len()),
        (2, 1, 1)
    );
    let path = dir.path().join("nr.sqlite");
    let mut editor = Editor::open(&path).unwrap();
    let report = legacy::import(&mut editor, &root, &scan);
    assert_eq!((report.windows_imported, report.tabs_imported), (1, 2));
    assert!(
        report
            .issues
            .iter()
            .any(|issue| issue.message.contains("cannot be attributed"))
    );
    assert!(editor.windows()[0].tabs.iter().all(|tab| tab.path.is_none()
        && tab.dirty
        && tab.label.as_deref().unwrap().starts_with("Legacy backup:")));
    let again = legacy::import(&mut editor, &root, &scan);
    assert_eq!((again.windows_imported, again.tabs_imported), (0, 0));
    drop(editor);
    let restored = Editor::open(&path).unwrap();
    let values: Vec<_> = restored.windows()[0]
        .tabs
        .iter()
        .map(|tab| tab.text.as_str())
        .collect();
    assert!(values.contains(&"older snapshot") && values.contains(&"recovered text"));
    assert_eq!(
        std::fs::read(recovered.join("note.txt")).unwrap(),
        b"recovered text"
    );
    assert_eq!(std::fs::read(recovered.join("empty.txt")).unwrap(), b"");
}

#[test]
#[ntest::timeout(15000)]
fn reports_a_backup_being_written_instead_of_importing_a_partial_snapshot() {
    use std::os::windows::fs::OpenOptionsExt;
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("NotepadBackups");
    let recovered = root.join("RecoveredSystemCache");
    std::fs::create_dir_all(&recovered).unwrap();
    let path = recovered.join("writing.txt");
    std::fs::write(&path, b"existing").unwrap();
    let writer = std::fs::OpenOptions::new()
        .write(true)
        .share_mode(3)
        .open(&path)
        .unwrap();
    let scan = legacy::scan(&root).unwrap();
    assert!(scan.items.is_empty());
    assert_eq!(scan.failures.len(), 1);
    drop(writer);
    assert_eq!(std::fs::read(&path).unwrap(), b"existing");
}
