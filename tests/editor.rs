use rust_notepad::editor::{Editor, EditorError};

#[test]
#[ntest::timeout(15000)]
fn reordering_tabs_preserves_selection_and_rejects_stale_session_writes() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("reorder.sqlite");
    let mut editor = Editor::open(&path).unwrap();
    let window = editor.new_window().unwrap();
    let id = window.id.clone();
    let first = window.tabs[0].id.clone();
    editor.edit(&id, &first, "first 🦀".into(), 2, 2).unwrap();
    let second = editor.add_tab(&id).unwrap().id.clone();
    editor.edit(&id, &second, "second".into(), 0, 0).unwrap();
    let third = editor.add_tab(&id).unwrap().id.clone();
    editor.edit(&id, &third, "third".into(), 0, 0).unwrap();
    editor.select_tab(&id, &second).unwrap();
    let mut stale = Editor::open(&path).unwrap();
    editor.reorder_tab(&id, &first, 2).unwrap();
    assert_eq!(editor.windows()[0].tabs.iter().map(|tab| tab.id.as_str()).collect::<Vec<_>>(), vec![second.as_str(), third.as_str(), first.as_str()]);
    assert_eq!(editor.windows()[0].tabs[editor.windows()[0].active_tab].id, second);
    assert!(stale.reorder_tab(&id, &third, 0).is_err());
    assert_eq!(stale.windows()[0].tabs.iter().map(|tab| tab.id.as_str()).collect::<Vec<_>>(), vec![first.as_str(), second.as_str(), third.as_str()]);
    drop(stale); drop(editor);
    let restored = Editor::open(&path).unwrap();
    assert_eq!(restored.windows()[0].tabs.iter().map(|tab| tab.text.as_str()).collect::<Vec<_>>(), vec!["second", "third", "first 🦀"]);
    assert_eq!(restored.windows()[0].tabs[restored.windows()[0].active_tab].id, second);
}

#[test]
#[ntest::timeout(15000)]
fn detaching_any_tab_is_atomic_and_preserves_unsaved_content() {
    for position in 0..3 {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("detach.sqlite");
        let mut editor = Editor::open(&path).unwrap();
        let window = editor.new_window().unwrap();
        let id = window.id.clone();
        let first = window.tabs[0].id.clone();
        editor.edit(&id, &first, "first 🦀".into(), 2, 2).unwrap();
        let second = editor.add_tab(&id).unwrap().id.clone();
        editor.edit(&id, &second, "second".into(), 0, 0).unwrap();
        let third = editor.add_tab(&id).unwrap().id.clone();
        editor.edit(&id, &third, "third".into(), 0, 0).unwrap();
        editor.select_tab(&id, &second).unwrap();
        let ids = [first.clone(), second.clone(), third.clone()];
        let mut stale = Editor::open(&path).unwrap();
        let detached_id = editor.detach_tab(&id, &ids[position], 700, 200).unwrap().unwrap();
        assert!(stale.detach_tab(&id, &ids[position], 700, 200).is_err());
        assert_eq!(stale.windows().len(), 1);
        assert_eq!(stale.windows()[0].tabs.len(), 3);
        drop(stale); drop(editor);
        let restored = Editor::open(&path).unwrap();
        let source = restored.windows().iter().find(|window| window.id == id).unwrap();
        let destination = restored.windows().iter().find(|window| window.id == detached_id).unwrap();
        assert_eq!(source.tabs.iter().map(|tab| tab.id.as_str()).collect::<Vec<_>>(),
            ids.iter().enumerate().filter(|(i, _)| *i != position).map(|(_, id)| id.as_str()).collect::<Vec<_>>());
        assert_eq!(destination.tabs[0].id, ids[position]);
        assert!(destination.tabs[0].dirty);
        assert_eq!(destination.tabs[0].text, ["first 🦀", "second", "third"][position]);
        assert_eq!((destination.x, destination.y), (700, 200));
        if position != 1 { assert_eq!(source.tabs[source.active_tab].id, second); }
    }
}

#[test]
#[ntest::timeout(15000)]
fn transferring_tabs_between_windows_checks_both_revisions_and_closes_empty_source() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("transfer.sqlite");
    let mut editor = Editor::open(&path).unwrap();
    let source = editor.new_window().unwrap();
    let source_id = source.id.clone(); let first = source.tabs[0].id.clone();
    editor.edit(&source_id, &first, "source 🦀".into(), 2, 2).unwrap();
    let second = editor.add_tab(&source_id).unwrap().id.clone();
    editor.edit(&source_id, &second, "second".into(), 0, 0).unwrap();
    let destination = editor.new_window().unwrap();
    let destination_id = destination.id.clone(); let existing = destination.tabs[0].id.clone();
    editor.edit(&destination_id, &existing, "destination".into(), 0, 0).unwrap();
    let mut stale = Editor::open(&path).unwrap();
    editor.edit(&destination_id, &existing, "destination updated".into(), 0, 0).unwrap();
    assert!(stale.transfer_tab(&source_id, &first, &destination_id, 0).is_err());
    let unchanged = Editor::open(&path).unwrap();
    assert_eq!(unchanged.windows().iter().find(|w| w.id == source_id).unwrap().tabs.len(), 2);
    assert_eq!(unchanged.windows().iter().find(|w| w.id == destination_id).unwrap().tabs[0].text, "destination updated");
    drop(unchanged); drop(stale);
    assert!(!editor.transfer_tab(&source_id, &first, &destination_id, 0).unwrap());
    assert_eq!(editor.windows().iter().find(|w| w.id == source_id).unwrap().tabs[0].id, second);
    let destination = editor.windows().iter().find(|w| w.id == destination_id).unwrap();
    assert_eq!(destination.tabs.iter().map(|tab| tab.id.as_str()).collect::<Vec<_>>(), vec![first.as_str(), existing.as_str()]);
    assert_eq!(destination.tabs[destination.active_tab].id, first);
    assert!(editor.transfer_tab(&source_id, &second, &destination_id, 2).unwrap());
    drop(editor);
    let restored = Editor::open(&path).unwrap();
    assert_eq!(restored.windows().len(), 1);
    let destination = &restored.windows()[0];
    assert_eq!(destination.id, destination_id);
    assert_eq!(destination.tabs.iter().map(|tab| tab.text.as_str()).collect::<Vec<_>>(), vec!["source 🦀", "destination updated", "second"]);
    assert_eq!(destination.tabs[destination.active_tab].id, second);
}

#[test]
#[ntest::timeout(15000)]
fn recent_files_follow_real_open_and_save_without_deleting_source_files() {
    let dir = tempfile::tempdir().unwrap();
    let db = dir.path().join("recent.sqlite");
    let first = dir.path().join("first.txt");
    let second = dir.path().join("тест.txt");
    let saved = dir.path().join("saved.txt");
    let stale_file = dir.path().join("stale.txt");
    std::fs::write(&first, "first").unwrap();
    std::fs::write(&second, "второй").unwrap();
    std::fs::write(&stale_file, "stale").unwrap();
    let mut editor = Editor::open(&db).unwrap();
    let window = editor.new_window().unwrap().id.clone();
    editor.open_file(&window, &first).unwrap();
    editor.open_file(&window, &second).unwrap();
    editor.open_file(&window, &first).unwrap();
    assert_eq!(editor.recent_files().unwrap(), vec![first.clone(), second.clone()]);
    let mut stale = Editor::open(&db).unwrap();
    let tab = editor.add_tab(&window).unwrap().id.clone();
    editor.edit(&window, &tab, "saved content".into(), 0, 0).unwrap();
    editor.save_as(&window, &tab, &saved, false).unwrap();
    assert!(stale.open_file(&window, &stale_file).is_err());
    assert_eq!(editor.recent_files().unwrap(), vec![saved.clone(), first.clone(), second.clone()]);
    drop(stale); drop(editor);
    let mut editor = Editor::open(&db).unwrap();
    assert_eq!(editor.recent_files().unwrap(), vec![saved.clone(), first.clone(), second.clone()]);
    let tabs_before = editor.windows()[0].tabs.clone();
    assert!(editor.remove_recent_file(&second).unwrap());
    assert!(!editor.remove_recent_file(&second).unwrap());
    editor.clear_recent_files().unwrap();
    assert!(editor.recent_files().unwrap().is_empty());
    assert_eq!(editor.windows()[0].tabs, tabs_before);
    assert_eq!(std::fs::read_to_string(&first).unwrap(), "first");
    assert_eq!(std::fs::read_to_string(&second).unwrap(), "второй");
    assert_eq!(std::fs::read_to_string(&saved).unwrap(), "saved content");
}

#[test]
#[ntest::timeout(15000)]
fn undo_to_saved_bytes_can_clear_dirty_without_changing_the_file() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("session.sqlite");
    let file = dir.path().join("saved.txt");
    std::fs::write(&file, "saved\r\n🦀").unwrap();
    let mut editor = Editor::open(&path).unwrap();
    let window = editor.new_window().unwrap().id.clone();
    let tab = editor.open_file(&window, &file).unwrap().id.clone();
    editor.edit(&window, &tab, "different".into(), 0, 0).unwrap();
    assert!(!editor.mark_clean_if_matches_saved(&window, &tab).unwrap());
    editor.edit(&window, &tab, "saved\r\n🦀".into(), 0, 0).unwrap();
    assert!(editor.mark_clean_if_matches_saved(&window, &tab).unwrap());
    assert!(!editor.windows()[0].tabs.last().unwrap().dirty);
    assert_eq!(std::fs::read_to_string(&file).unwrap(), "saved\r\n🦀");
    drop(editor);
    assert!(!Editor::open(&path).unwrap().windows()[0].tabs.last().unwrap().dirty);
}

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
