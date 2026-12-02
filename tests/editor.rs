use rust_notepad::editor::{Editor, EditorError};

#[test]
#[ntest::timeout(15000)]
fn split_preserves_tabs_and_rejects_stale_source() {
    let dir = tempfile::tempdir().unwrap();
    let db = dir.path().join("session.sqlite");
    let mut editor = Editor::open(&db).unwrap();
    let window = editor.new_window().unwrap();
    let id = window.id.clone();
    let first = window.tabs[0].id.clone();
    editor.edit(&id, &first, "first unsaved".into(), 1, 3).unwrap();
    let second = editor.add_tab(&id).unwrap().id.clone();
    editor.edit(&id, &second, "second unsaved".into(), 2, 4).unwrap();
    let third = editor.add_tab(&id).unwrap().id.clone();
    editor.edit(&id, &third, "third unsaved".into(), 0, 5).unwrap();
    editor.select_tab(&id, &second).unwrap();
    editor.set_word_wrap(&id, true).unwrap();
    let before = editor.windows()[0].tabs.clone();
    let mut stale = Editor::open(&db).unwrap();
    editor.set_bounds(&id, 1, 2, 800, 600).unwrap();
    assert!(matches!(stale.split_tabs(&id), Err(EditorError::Store(_))));
    assert_eq!(stale.windows()[0].tabs, before);
    let created = editor.split_tabs(&id).unwrap();
    assert_eq!(created.len(), 2);
    assert_eq!(editor.windows()[0].id, id);
    assert_eq!(editor.windows()[0].tabs, vec![before[1].clone()]);
    assert_eq!(editor.windows()[1].tabs, vec![before[0].clone()]);
    assert_eq!(editor.windows()[2].tabs, vec![before[2].clone()]);
    assert!(editor.windows().iter().all(|window| window.word_wrap));
    assert!(editor.split_tabs(&id).unwrap().is_empty());
    let persisted = editor.windows().to_vec();
    drop(editor);
    drop(stale);
    assert_eq!(Editor::open(&db).unwrap().windows(), persisted);
}

#[test]
#[ntest::timeout(15000)]
fn edited_tabs_and_selected_window_state_survive_reopening() {
    let dir = tempfile::tempdir().unwrap();
    let db = dir.path().join("session.sqlite");
    let (window_id, first_id, second_id) = {
        let mut editor = Editor::open(&db).unwrap();
        let first = editor.new_window().unwrap();
        let window_id = first.id.clone();
        let first_id = first.tabs[0].id.clone();
        editor.set_bounds(&window_id, -50, 140, 1200, 800).unwrap();
        editor
            .edit(&window_id, &first_id, "unsaved 🦀\r\ntext".into(), 2, 4)
            .unwrap();
        let second_id = editor.add_tab(&window_id).unwrap().id.clone();
        editor
            .edit(&window_id, &second_id, "second".into(), 0, 0)
            .unwrap();
        editor.select_tab(&window_id, &first_id).unwrap();
        editor.set_selection(&window_id, &first_id, 1, 7).unwrap();
        (window_id, first_id, second_id)
    };
    let mut editor = Editor::open(&db).unwrap();
    let window = &editor.windows()[0];
    assert_eq!(window.id, window_id);
    assert_eq!(window.active_tab, 0);
    assert_eq!(
        (window.x, window.y, window.width, window.height),
        (-50, 140, 1200, 800)
    );
    assert_eq!(window.tabs[0].id, first_id);
    assert_eq!(window.tabs[0].text, "unsaved 🦀\r\ntext");
    assert_eq!(
        (window.tabs[0].selection_start, window.tabs[0].selection_end),
        (1, 7)
    );
    assert_eq!(window.tabs[1].id, second_id);
    assert_eq!(window.tabs[1].text, "second");
    assert!(matches!(
        editor.close_tab(&window_id, &first_id, false),
        Err(EditorError::UnsavedChanges)
    ));
    assert_eq!(editor.windows()[0].tabs.len(), 2);
    editor.close_tab(&window_id, &first_id, true).unwrap();
    assert_eq!(editor.windows()[0].tabs[0].id, second_id);
    assert_eq!(editor.windows()[0].active_tab, 0);
    editor.close_tab(&window_id, &second_id, true).unwrap();
    drop(editor);
    assert!(Editor::open(&db).unwrap().windows().is_empty());
}

#[test]
#[ntest::timeout(15000)]
fn simultaneous_editors_do_not_overwrite_another_writer() {
    let dir = tempfile::tempdir().unwrap();
    let db = dir.path().join("session.sqlite");
    let mut first = Editor::open(&db).unwrap();
    let w = first.new_window().unwrap();
    let window_id = w.id.clone();
    let tab_id = w.tabs[0].id.clone();
    let mut second = Editor::open(&db).unwrap();
    first
        .edit(&window_id, &tab_id, "newer".into(), 0, 0)
        .unwrap();
    assert!(matches!(
        second.edit(&window_id, &tab_id, "stale".into(), 0, 0),
        Err(EditorError::Store(_))
    ));
    assert_eq!(second.windows()[0].tabs[0].text, "");
    drop(first);
    drop(second);
    assert_eq!(
        Editor::open(&db).unwrap().windows()[0].tabs[0].text,
        "newer"
    );
}

#[test]
#[ntest::timeout(15000)]
fn opening_files_preserves_encoding_and_never_modifies_the_source() {
    use rust_notepad::text_file::Encoding;
    let dir = tempfile::tempdir().unwrap();
    let db = dir.path().join("session.sqlite");
    let source = dir.path().join("unicode.txt");
    let bytes = [0xff, 0xfe, b'H', 0, b'i', 0, b'\n', 0];
    std::fs::write(&source, bytes).unwrap();
    let mut editor = Editor::open(&db).unwrap();
    let id = editor.new_window().unwrap().id.clone();
    let tab = editor.open_file(&id, &source).unwrap();
    assert_eq!(
        (tab.text.as_str(), tab.encoding, tab.dirty),
        ("Hi\n", Encoding::Utf16Le, false)
    );
    assert_eq!(tab.path.as_ref(), Some(&source));
    let count = editor.windows()[0].tabs.len();
    let invalid = dir.path().join("invalid.txt");
    std::fs::write(&invalid, [0xff, 0xfd]).unwrap();
    assert!(editor.open_file(&id, &invalid).is_err());
    let nul = dir.path().join("nul.txt");
    std::fs::write(&nul, b"a\0b").unwrap();
    assert!(matches!(
        editor.open_file(&id, &nul),
        Err(EditorError::UnsupportedText)
    ));
    assert_eq!(editor.windows()[0].tabs.len(), count);
    drop(editor);
    let restored = Editor::open(&db).unwrap();
    assert_eq!(restored.windows()[0].tabs[1].text, "Hi\n");
    assert_eq!(std::fs::read(&source).unwrap(), bytes);
}

#[test]
#[ntest::timeout(15000)]
fn saves_edits_and_rejects_stale_overwrite_then_saves_as_new_file() {
    let dir = tempfile::tempdir().unwrap();
    let db = dir.path().join("session.sqlite");
    let file = dir.path().join("source.txt");
    std::fs::write(&file, [0xef, 0xbb, 0xbf, b'o', b'l', b'd']).unwrap();
    let mut editor = Editor::open(&db).unwrap();
    let id = editor.new_window().unwrap().id.clone();
    let tab = editor.open_file(&id, &file).unwrap().id.clone();
    editor.edit(&id, &tab, "first edit".into(), 0, 0).unwrap();
    assert!(editor.save(&id, &tab).unwrap().is_none());
    assert_eq!(
        std::fs::read(&file).unwrap(),
        [
            0xef, 0xbb, 0xbf, b'f', b'i', b'r', b's', b't', b' ', b'e', b'd', b'i', b't'
        ]
    );
    assert!(!editor.windows()[0].tabs[1].dirty);
    editor.edit(&id, &tab, "unsaved edit".into(), 0, 0).unwrap();
    std::fs::write(&file, b"external change").unwrap();
    assert!(matches!(editor.save(&id, &tab), Err(EditorError::Save(_))));
    assert_eq!(std::fs::read(&file).unwrap(), b"external change");
    assert!(editor.windows()[0].tabs[1].dirty);
    let new_file = dir.path().join("new.txt");
    editor.save_as(&id, &tab, &new_file, false).unwrap();
    assert_eq!(
        std::fs::read(&new_file).unwrap(),
        [
            0xef, 0xbb, 0xbf, b'u', b'n', b's', b'a', b'v', b'e', b'd', b' ', b'e', b'd', b'i',
            b't'
        ]
    );
    assert!(!editor.windows()[0].tabs[1].dirty);
    assert_eq!(editor.windows()[0].tabs[1].path.as_ref(), Some(&new_file));
    drop(editor);
    let restored = Editor::open(&db).unwrap();
    assert_eq!(restored.windows()[0].tabs[1].text, "unsaved edit");
    assert!(!restored.windows()[0].tabs[1].dirty);
}

#[test]
#[ntest::timeout(15000)]
fn changing_encoding_is_persisted_and_used_for_the_saved_file() {
    use rust_notepad::text_file::Encoding;
    let dir = tempfile::tempdir().unwrap();
    let db = dir.path().join("session.sqlite");
    let path = dir.path().join("utf16.txt");
    let mut editor = Editor::open(&db).unwrap();
    let window = editor.new_window().unwrap();
    let window_id = window.id.clone();
    let tab_id = window.tabs[0].id.clone();
    editor.edit(&window_id, &tab_id, "Aé".into(), 0, 0).unwrap();
    editor
        .set_encoding(&window_id, &tab_id, Encoding::Utf16Be)
        .unwrap();
    drop(editor);
    let mut editor = Editor::open(&db).unwrap();
    assert_eq!(editor.windows()[0].tabs[0].encoding, Encoding::Utf16Be);
    assert!(editor.windows()[0].tabs[0].dirty);
    editor.save_as(&window_id, &tab_id, &path, false).unwrap();
    assert_eq!(
        std::fs::read(path).unwrap(),
        [0xfe, 0xff, 0x00, 0x41, 0x00, 0xe9]
    );
    assert!(!editor.windows()[0].tabs[0].dirty);
}
