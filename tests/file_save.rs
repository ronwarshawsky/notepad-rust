use rust_notepad::{
    editor::{Editor, EditorError},
    file_save::{self, SaveError},
    text_file::Encoding,
    workspace::{Store, Tab, Window},
};
use std::{fs::OpenOptions, os::windows::fs::OpenOptionsExt};

#[test]
#[ntest::timeout(15000)]
fn unknown_imported_baseline_requires_explicit_replacement_then_tracks_new_version() {
    let dir = tempfile::tempdir().unwrap();
    let target = dir.path().join("recovered.cmd");
    let session = dir.path().join("session.sqlite");
    std::fs::write(&target, b"file on disk").unwrap();
    {
        let mut store = Store::open(&session).unwrap();
        let mut window = Window { id: "w".into(), revision: 0, x: 100, y: 100, width: 500, height: 400,
            active_tab: 0, word_wrap: false, tabs: vec![Tab { id: "t".into(), path: Some(target.clone()),
                text: "recovered edit".into(), encoding: Encoding::Utf8, dirty: true, baseline: None,
                label: None, selection_start: 0, selection_end: 0 }, Tab { id: "clean".into(), path: Some(target.clone()),
                text: "file on disk".into(), encoding: Encoding::Utf8, dirty: false, baseline: None,
                label: None, selection_start: 0, selection_end: 0 }] };
        store.save_window(&mut window).unwrap();
    }
    let mut editor = Editor::open(&session).unwrap();
    assert!(editor.save("w", "clean").is_ok(), "an unchanged tab does not need a baseline to do nothing");
    assert!(matches!(editor.save("w", "t"), Err(EditorError::NoBaseline)));
    assert_eq!(std::fs::read(&target).unwrap(), b"file on disk");
    editor.save_as("w", "t", &target, true).unwrap();
    assert_eq!(std::fs::read(&target).unwrap(), b"recovered edit");
    assert!(!editor.windows()[0].tabs[0].dirty);
    assert!(editor.windows()[0].tabs[0].baseline.is_some());
    editor.edit("w", "t", "new edit".into(), 0, 0).unwrap();
    std::fs::write(&target, b"external change").unwrap();
    assert!(matches!(editor.save("w", "t"), Err(EditorError::Save(SaveError::ChangedExternally))));
    assert_eq!(std::fs::read(&target).unwrap(), b"external change");
}

#[test]
#[ntest::timeout(15000)]
fn creates_new_file_without_overwriting_an_existing_destination() {
    let dir = tempfile::tempdir().unwrap();
    let target = dir.path().join("new.txt");
    let result = file_save::create_new(&target, b"first\r\nversion").unwrap();
    assert!(result.warning.is_none());
    assert_eq!(std::fs::read(&target).unwrap(), b"first\r\nversion");
    assert!(file_save::create_new(&target, b"must not replace").is_err());
    assert_eq!(std::fs::read(&target).unwrap(), b"first\r\nversion");
}

#[test]
#[ntest::timeout(15000)]
fn replaces_only_the_opened_version_and_refuses_external_edits() {
    let dir = tempfile::tempdir().unwrap();
    let target = dir.path().join("existing.txt");
    std::fs::write(&target, b"original").unwrap();
    let mut editor = Editor::open(&dir.path().join("session.sqlite")).unwrap();
    let window_id = editor.new_window().unwrap().id.clone();
    let baseline = editor
        .open_file(&window_id, &target)
        .unwrap()
        .baseline
        .unwrap();
    let outcome = file_save::replace_existing(&target, b"updated", Some(baseline)).unwrap();
    assert!(outcome.warning.is_none(), "{:?}", outcome.warning);
    assert_eq!(std::fs::read(&target).unwrap(), b"updated");
    assert!(matches!(
        file_save::replace_existing(&target, b"stale", Some(baseline)),
        Err(SaveError::ChangedExternally)
    ));
    assert_eq!(std::fs::read(&target).unwrap(), b"updated");
    let outcome = file_save::replace_existing(&target, b"explicit overwrite", None).unwrap();
    assert!(outcome.warning.is_none());
    assert_eq!(std::fs::read(&target).unwrap(), b"explicit overwrite");
    assert!(!std::fs::read_dir(dir.path()).unwrap().any(|e| {
        e.unwrap()
            .file_name()
            .to_string_lossy()
            .starts_with(".nr-recovery-")
    }));
}

#[test]
#[ntest::timeout(15000)]
fn locked_destination_is_left_untouched() {
    let dir = tempfile::tempdir().unwrap();
    let target = dir.path().join("locked.txt");
    std::fs::write(&target, b"locked original").unwrap();
    let lock = OpenOptions::new()
        .read(true)
        .share_mode(0)
        .open(&target)
        .unwrap();
    assert!(file_save::replace_existing(&target, b"replacement", None).is_err());
    drop(lock);
    assert_eq!(std::fs::read(target).unwrap(), b"locked original");
}

#[test]
#[ntest::timeout(15000)]
fn refuses_to_replace_a_hard_link_and_leaves_all_names_unchanged() {
    let dir = tempfile::tempdir().unwrap();
    let original = dir.path().join("original.txt");
    let alias = dir.path().join("alias.txt");
    std::fs::write(&original, b"linked original").unwrap();
    std::fs::hard_link(&original, &alias).unwrap();
    assert!(matches!(
        file_save::replace_existing(&original, b"replacement", None),
        Err(SaveError::HardLinked)
    ));
    assert_eq!(std::fs::read(&original).unwrap(), b"linked original");
    assert_eq!(std::fs::read(&alias).unwrap(), b"linked original");
}

#[test]
#[ntest::timeout(15000)]
fn refuses_to_replace_a_symbolic_link_and_leaves_its_target_unchanged() {
    let dir = tempfile::tempdir().unwrap();
    let target = dir.path().join("target.txt");
    let link = dir.path().join("link.txt");
    std::fs::write(&target, b"linked original").unwrap();
    std::os::windows::fs::symlink_file(&target, &link).unwrap();
    assert!(matches!(
        file_save::replace_existing(&link, b"replacement", None),
        Err(SaveError::SymbolicLink)
    ));
    assert!(
        std::fs::symlink_metadata(&link)
            .unwrap()
            .file_type()
            .is_symlink()
    );
    assert_eq!(std::fs::read(&target).unwrap(), b"linked original");
}
