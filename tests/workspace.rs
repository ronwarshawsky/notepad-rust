use rust_notepad::{
    text_file::Encoding,
    workspace::{AllTabsSettings, Store, StoreError, Tab, Window},
};
use std::{path::PathBuf, process::Command};

#[test]
#[ntest::timeout(15000)]
fn migrates_existing_session_and_remembers_all_tabs_layout() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("layout.sqlite");
    {
        let mut store = Store::open(&path).unwrap();
        let mut saved_window = window(4, 1);
        store.save_window(&mut saved_window).unwrap();
    }
    {
        let conn = rusqlite::Connection::open(&path).unwrap();
        conn.execute_batch("DROP TABLE all_tabs_settings; PRAGMA user_version=7;").unwrap();
    }
    let mut store = Store::open(&path).unwrap();
    assert_eq!(store.all_tabs_settings().unwrap(), AllTabsSettings::default());
    assert_eq!(store.load().unwrap()[0].tabs[0].text, "unsaved 4/0\r\n🦀");
    let settings = AllTabsSettings { width: 1200, height: 800, columns: [400, 520, 180], keep_open: true };
    store.set_all_tabs_settings(settings).unwrap();
    drop(store);
    let mut store = Store::open(&path).unwrap();
    assert_eq!(store.all_tabs_settings().unwrap(), settings);
    let invalid = AllTabsSettings { width: 100, ..settings };
    assert!(store.set_all_tabs_settings(invalid).is_err());
    assert_eq!(store.all_tabs_settings().unwrap(), settings);
}

#[test]
#[ntest::timeout(30000)]
fn migrates_resident_setting_enabled_and_persists_opt_out() {
    let dir = tempfile::tempdir().unwrap();
    let database = dir.path().join("session.sqlite");
    {
        let mut editor = rust_notepad::editor::Editor::open(&database).unwrap();
        editor.new_window().unwrap();
    }
    {
        let connection = rusqlite::Connection::open(&database).unwrap();
        connection.execute_batch("DROP TABLE resident_settings; PRAGMA user_version=8;").unwrap();
    }
    {
        let mut editor = rust_notepad::editor::Editor::open(&database).unwrap();
        assert!(editor.resident_enabled().unwrap());
        editor.set_resident_enabled(false).unwrap();
        assert_eq!(editor.windows().len(), 1);
    }
    assert!(!rust_notepad::editor::Editor::open(&database).unwrap().resident_enabled().unwrap());
}

fn window(id: usize, count: usize) -> Window {
    Window {
        id: format!("window-{id}"),
        revision: 0,
        x: -30,
        y: 20,
        width: 900,
        height: 700,
        active_tab: count - 1,
        word_wrap: false,
        tabs: (0..count)
            .map(|n| Tab {
                id: format!("tab-{id}-{n}"),
                path: Some(PathBuf::from(format!("C:/notes/é-{id}-{n}.txt"))),
                text: format!("unsaved {id}/{n}\r\n🦀"),
                encoding: [
                    Encoding::Utf8,
                    Encoding::Utf8Bom,
                    Encoding::Utf16Le,
                    Encoding::Utf16Be,
                ][n % 4],
                dirty: true,
                baseline: None,
                label: None,
                selection_start: 2,
                selection_end: 4,
            })
            .collect(),
    }
}

#[test]
#[ntest::timeout(15000)]
fn failed_split_rolls_back_all_moved_tabs() {
    let dir = tempfile::tempdir().unwrap();
    let mut store = Store::open(&dir.path().join("session.sqlite")).unwrap();
    let mut original = window(1, 3);
    store.save_window(&mut original).unwrap();
    let mut destinations = Vec::new();
    for tab in &original.tabs[..2] {
        let mut destination = original.clone();
        destination.id = "duplicate-destination".into();
        destination.revision = 0;
        destination.active_tab = 0;
        destination.tabs = vec![tab.clone()];
        destinations.push(destination);
    }
    assert!(store.split_window(&original, &destinations).is_err());
    assert_eq!(store.load().unwrap(), vec![original]);
}

#[test]
#[ntest::timeout(120000)]
fn restores_many_windows_and_tabs_from_real_database() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("session.sqlite");
    let expected = {
        let mut store = Store::open(&path).unwrap();
        let mut windows = Vec::new();
        for id in 0..100 {
            let mut w = window(id, 100);
            store.save_window(&mut w).unwrap();
            windows.push(w);
        }
        windows
    };
    let store = Store::open(&path).unwrap();
    assert_eq!(store.load().unwrap(), expected);
}

#[test]
#[ntest::timeout(15000)]
fn rejected_save_rolls_back_and_stale_writer_cannot_overwrite() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("session.sqlite");
    let mut first = Store::open(&path).unwrap();
    let mut original = window(1, 2);
    first.save_window(&mut original).unwrap();
    let mut second = Store::open(&path).unwrap();
    let mut stale = second.load().unwrap().pop().unwrap();
    original.tabs[0].text = "newer edit".into();
    first.save_window(&mut original).unwrap();
    stale.tabs[0].text = "stale edit".into();
    assert!(matches!(
        second.save_window(&mut stale),
        Err(StoreError::Conflict)
    ));
    let mut invalid = original.clone();
    invalid.tabs[1].id = invalid.tabs[0].id.clone();
    assert!(second.save_window(&mut invalid).is_err());
    assert_eq!(first.load().unwrap(), vec![original.clone()]);
    assert!(matches!(
        second.delete_window(&original.id, stale.revision),
        Err(StoreError::Conflict)
    ));
    second
        .delete_window(&original.id, original.revision)
        .unwrap();
    assert!(first.load().unwrap().is_empty());
}

#[test]
#[ntest::timeout(15000)]
fn committed_edit_survives_process_exit() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("session.sqlite");
    let status = Command::new(std::env::current_exe().unwrap())
        .args(["--exact", "child_writes_session", "--nocapture"])
        .env("NR_TEST_DATABASE", &path)
        .status()
        .unwrap();
    assert!(status.success());
    assert_eq!(
        Store::open(&path).unwrap().load().unwrap(),
        vec![{
            let mut w = window(7, 2);
            w.revision = 1;
            w
        }]
    );
}

#[test]
#[ntest::timeout(15000)]
fn child_writes_session() {
    let Some(path) = std::env::var_os("NR_TEST_DATABASE") else {
        return;
    };
    let mut store = Store::open(&PathBuf::from(path)).unwrap();
    store.save_window(&mut window(7, 2)).unwrap();
    std::process::exit(0);
}

#[test]
#[ntest::timeout(15000)]
fn individual_edit_is_durable_and_does_not_overwrite_other_tabs() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("session.sqlite");
    let mut store = Store::open(&path).unwrap();
    let mut w = window(1, 3);
    store.save_window(&mut w).unwrap();
    let mut stale = w.revision;
    w.tabs[1].text = "updated\r\n🦀".into();
    store.save_tab(&w.id, &mut w.revision, &w.tabs[1]).unwrap();
    let mut nonexistent = w.tabs[0].clone();
    nonexistent.id = "missing".into();
    assert!(matches!(
        store.save_tab(&w.id, &mut w.revision, &nonexistent),
        Err(StoreError::Invalid(_))
    ));
    assert!(matches!(
        store.save_tab(&w.id, &mut stale, &w.tabs[0]),
        Err(StoreError::Conflict)
    ));
    drop(store);
    assert_eq!(Store::open(&path).unwrap().load().unwrap(), vec![w]);
}
#[test]
#[ntest::timeout(15000)]
fn concurrent_initializers_share_one_schema() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("session.sqlite");
    let barrier = std::sync::Arc::new(std::sync::Barrier::new(8));
    let threads: Vec<_> = (0..8)
        .map(|_| {
            let path = path.clone();
            let barrier = barrier.clone();
            std::thread::spawn(move || {
                barrier.wait();
                Store::open(&path).map(|store| store.load())
            })
        })
        .collect();
    for thread in threads {
        assert!(thread.join().unwrap().unwrap().unwrap().is_empty());
    }
}

#[test]
#[ntest::timeout(15000)]
fn migrates_previous_session_schema_without_losing_unsaved_text() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("previous.sqlite");
    {
        let conn = rusqlite::Connection::open(&path).unwrap();
        conn.execute_batch("CREATE TABLE windows(id TEXT PRIMARY KEY NOT NULL, revision INTEGER NOT NULL, x INTEGER NOT NULL, y INTEGER NOT NULL, width INTEGER NOT NULL, height INTEGER NOT NULL, active_tab INTEGER NOT NULL); CREATE TABLE tabs(window_id TEXT NOT NULL REFERENCES windows(id) ON DELETE CASCADE, position INTEGER NOT NULL, id TEXT NOT NULL UNIQUE, path BLOB, text TEXT NOT NULL, encoding INTEGER NOT NULL, dirty INTEGER NOT NULL, selection_start INTEGER NOT NULL, selection_end INTEGER NOT NULL, PRIMARY KEY(window_id, position)); INSERT INTO windows VALUES ('w', 1, 0, 0, 800, 600, 0); INSERT INTO tabs VALUES ('w', 0, 't', NULL, 'unsaved before upgrade', 0, 1, 0, 0); PRAGMA user_version=1;").unwrap();
    }
    let store = Store::open(&path).unwrap();
    let windows = store.load().unwrap();
    assert_eq!(windows[0].tabs[0].text, "unsaved before upgrade");
    assert!(windows[0].tabs[0].dirty);
    assert_eq!(windows[0].tabs[0].baseline, None);
    drop(store);
    let conn = rusqlite::Connection::open(&path).unwrap();
    let version: i64 = conn
        .pragma_query_value(None, "user_version", |row| row.get(0))
        .unwrap();
    assert_eq!(version, 9);
}

#[test]
#[ntest::timeout(15000)]
fn changes_window_metadata_without_replacing_tabs_and_rejects_stale_or_invalid_updates() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("session.sqlite");
    let mut first = Store::open(&path).unwrap();
    let mut w = window(4, 100);
    first.save_window(&mut w).unwrap();
    let mut stale = w.revision;
    first
        .save_window_metadata(&w.id, &mut w.revision, -40, 30, 1024, 768, 20)
        .unwrap();
    (w.x, w.y, w.width, w.height, w.active_tab) = (-40, 30, 1024, 768, 20);
    assert!(matches!(
        first.save_window_metadata(&w.id, &mut stale, 0, 0, 800, 600, 1),
        Err(StoreError::Conflict)
    ));
    let old_revision = w.revision;
    assert!(matches!(
        first.save_window_metadata(&w.id, &mut w.revision, 0, 0, 800, 600, 100),
        Err(StoreError::Conflict)
    ));
    assert_eq!(w.revision, old_revision);
    drop(first);
    assert_eq!(Store::open(&path).unwrap().load().unwrap(), vec![w]);
}

#[test]
#[ntest::timeout(15000)]
fn migrates_version_two_and_preserves_the_saved_file_baseline() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("previous-v2.sqlite");
    {
        let conn = rusqlite::Connection::open(&path).unwrap();
        conn.execute_batch("CREATE TABLE windows(id TEXT PRIMARY KEY NOT NULL, revision INTEGER NOT NULL, x INTEGER NOT NULL, y INTEGER NOT NULL, width INTEGER NOT NULL, height INTEGER NOT NULL, active_tab INTEGER NOT NULL); CREATE TABLE tabs(window_id TEXT NOT NULL REFERENCES windows(id) ON DELETE CASCADE, position INTEGER NOT NULL, id TEXT NOT NULL UNIQUE, path BLOB, text TEXT NOT NULL, encoding INTEGER NOT NULL, dirty INTEGER NOT NULL, selection_start INTEGER NOT NULL, selection_end INTEGER NOT NULL, baseline BLOB, PRIMARY KEY(window_id, position)); INSERT INTO windows VALUES ('w', 1, 0, 0, 800, 600, 0); INSERT INTO tabs VALUES ('w', 0, 't', NULL, 'kept', 0, 1, 0, 0, zeroblob(32)); PRAGMA user_version=2;").unwrap();
    }
    let store = Store::open(&path).unwrap();
    let windows = store.load().unwrap();
    assert_eq!(windows[0].tabs[0].text, "kept");
    assert_eq!(windows[0].tabs[0].baseline, Some([0; 32]));
    assert_eq!(windows[0].tabs[0].label, None);
    drop(store);
    let conn = rusqlite::Connection::open(&path).unwrap();
    let version: i64 = conn
        .pragma_query_value(None, "user_version", |row| row.get(0))
        .unwrap();
    assert_eq!(version, 9);
}

#[test]
#[ntest::timeout(15000)]
fn upgrades_version_three_and_persists_theme_without_changing_tabs() {
    use rust_notepad::theme::Theme;
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("previous-v3.sqlite");
    let expected = {
        let mut store = Store::open(&path).unwrap();
        let mut existing = window(3, 3);
        store.save_window(&mut existing).unwrap();
        existing
    };
    {
        let conn = rusqlite::Connection::open(&path).unwrap();
        conn.execute_batch("DROP TABLE recent_files; ALTER TABLE windows DROP COLUMN word_wrap; DROP TABLE app_settings; PRAGMA user_version=3;").unwrap();
    }
    let mut store = Store::open(&path).unwrap();
    assert_eq!(store.load().unwrap(), vec![expected.clone()]);
    assert_eq!(store.theme().unwrap(), Theme::Light);
    for theme in [Theme::Dark, Theme::Gray, Theme::Light] {
        store.set_theme(theme).unwrap();
        drop(store);
        store = Store::open(&path).unwrap();
        assert_eq!(store.theme().unwrap(), theme);
        assert_eq!(store.load().unwrap(), vec![expected.clone()]);
    }
}

#[test]
#[ntest::timeout(15000)]
fn upgrades_version_four_and_preserves_status_and_wrap_settings() {
    use rust_notepad::theme::Theme;
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("previous-v4.sqlite");
    let mut expected = {
        let mut store = Store::open(&path).unwrap();
        let mut existing = window(8, 2);
        store.save_window(&mut existing).unwrap();
        store.set_theme(Theme::Gray).unwrap();
        existing
    };
    {
        let conn = rusqlite::Connection::open(&path).unwrap();
        conn.execute_batch("DROP TABLE recent_files; ALTER TABLE windows DROP COLUMN word_wrap; ALTER TABLE app_settings DROP COLUMN status_visible; ALTER TABLE app_settings DROP COLUMN font_family; ALTER TABLE app_settings DROP COLUMN font_size; ALTER TABLE app_settings DROP COLUMN font_weight; ALTER TABLE app_settings DROP COLUMN font_italic; PRAGMA user_version=4;").unwrap();
    }
    let mut store = Store::open(&path).unwrap();
    assert_eq!(store.load().unwrap(), vec![expected.clone()]);
    assert_eq!(store.theme().unwrap(), Theme::Gray);
    assert!(store.status_visible().unwrap());
    let mut stale = expected.revision;
    store.save_word_wrap(&expected.id, &mut expected.revision, true).unwrap();
    expected.word_wrap = true;
    assert!(matches!(store.save_word_wrap(&expected.id, &mut stale, false), Err(StoreError::Conflict)));
    store.set_status_visible(false).unwrap();
    drop(store);
    let reopened = Store::open(&path).unwrap();
    assert!(!reopened.status_visible().unwrap());
    assert_eq!(reopened.theme().unwrap(), Theme::Gray);
    assert_eq!(reopened.load().unwrap(), vec![expected]);
}

#[test]
#[ntest::timeout(15000)]
fn upgrades_version_five_and_persists_font_without_changing_tabs() {
    use rust_notepad::font::EditorFont;
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("previous-v5.sqlite");
    let expected = {
        let mut store = Store::open(&path).unwrap();
        let mut existing = window(9, 2);
        store.save_window(&mut existing).unwrap();
        existing
    };
    {
        let conn = rusqlite::Connection::open(&path).unwrap();
        conn.execute_batch("DROP TABLE recent_files; ALTER TABLE app_settings DROP COLUMN font_family; ALTER TABLE app_settings DROP COLUMN font_size; ALTER TABLE app_settings DROP COLUMN font_weight; ALTER TABLE app_settings DROP COLUMN font_italic; PRAGMA user_version=5;").unwrap();
    }
    let mut store = Store::open(&path).unwrap();
    assert_eq!(store.font().unwrap(), EditorFont::default());
    assert_eq!(store.load().unwrap(), vec![expected.clone()]);
    let chosen = EditorFont { family: "Segoe UI".into(), size_tenths: 180, weight: 700, italic: true };
    store.set_font(&chosen).unwrap();
    assert!(store.set_font(&EditorFont { size_tenths: 0, ..chosen.clone() }).is_err());
    drop(store);
    let store = Store::open(&path).unwrap();
    assert_eq!(store.font().unwrap(), chosen);
    assert_eq!(store.load().unwrap(), vec![expected]);
}

#[test]
#[ntest::timeout(15000)]
fn upgrades_version_six_without_changing_unsaved_tabs_or_settings() {
    use rust_notepad::font::EditorFont;
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("previous-v6.sqlite");
    let font = EditorFont { family: "Segoe UI".into(), size_tenths: 180, weight: 700, italic: true };
    let expected = {
        let mut store = Store::open(&path).unwrap();
        let mut existing = window(10, 3);
        existing.tabs[0].text = "unsaved 🦀".into();
        existing.tabs[0].dirty = true;
        store.save_window(&mut existing).unwrap();
        store.set_font(&font).unwrap();
        existing
    };
    {
        let conn = rusqlite::Connection::open(&path).unwrap();
        conn.execute_batch("DROP TABLE recent_files; PRAGMA user_version=6;").unwrap();
    }
    let store = Store::open(&path).unwrap();
    assert_eq!(store.load().unwrap(), vec![expected]);
    assert_eq!(store.font().unwrap(), font);
    assert!(store.recent_files().unwrap().is_empty());
    drop(store);
    let conn = rusqlite::Connection::open(&path).unwrap();
    assert_eq!(conn.pragma_query_value::<i64, _>(None, "user_version", |row| row.get(0)).unwrap(), 9);
}
