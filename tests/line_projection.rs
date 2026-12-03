use rust_notepad::{editor::Editor, line_projection::{LineProjection, ProjectedEdit}};

#[test]
#[ntest::timeout(15000)]
fn mapped_edit_preserves_distinct_line_endings_in_real_session_storage() {
    let dir = tempfile::tempdir().unwrap();
    let database = dir.path().join("projection.sqlite");
    let source = "a\r\n\nb\r😀";
    let expected = "a\r\nb\r😀";
    {
        let mut editor = Editor::open(&database).unwrap();
        let window = editor.new_window().unwrap();
        let (window_id, tab_id) = (window.id.clone(), window.tabs[0].id.clone());
        editor.edit(&window_id, &tab_id, source.into(), 0, 0).unwrap();
        let revision = u64::try_from(editor.windows()[0].revision).unwrap();
        let view = LineProjection::new(source, &tab_id, revision).unwrap();
        let edit = ProjectedEdit { range: (2, 3), replacement: String::new() };
        let updated = view.apply(source, &tab_id, revision, &[edit]).unwrap();
        assert_eq!(updated, expected);
        let refreshed = LineProjection::new(&updated, &tab_id, revision).unwrap();
        let selection = refreshed.source_range(&tab_id, revision, (2, 2)).unwrap();
        editor.edit(&window_id, &tab_id, updated, selection.0, selection.1).unwrap();
        let new_revision = u64::try_from(editor.windows()[0].revision).unwrap();
        assert_ne!(new_revision, revision);
        assert!(view.source_range(&tab_id, new_revision, (0, 1)).is_err());
    }
    let editor = Editor::open(&database).unwrap();
    let tab = &editor.windows()[0].tabs[0];
    assert_eq!(tab.text, expected);
    assert_eq!((tab.selection_start, tab.selection_end), (3, 3));
}
