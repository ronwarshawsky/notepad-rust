use rust_notepad::{editor::Editor, session_backup};

#[test]
#[ntest::timeout(30000)]
fn snapshot_includes_committed_wal_without_modifying_the_live_session() {
    let dir = tempfile::tempdir().unwrap();
    let database = dir.path().join("session.sqlite");
    let mut editor = Editor::open(&database).unwrap();
    let window = editor.new_window().unwrap();
    let id = window.id.clone();
    let tab = window.tabs[0].id.clone();
    editor.edit(&id, &tab, "unsaved 🦀\r\nsecond line".into(), 0, 0).unwrap();
    let snapshot = session_backup::create(&database).unwrap();
    assert_eq!((snapshot.windows, snapshot.tabs, snapshot.dirty_tabs), (1, 1, 1));
    let old = rusqlite::Connection::open_with_flags(&snapshot.path, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY).unwrap();
    let saved: String = old.query_row("SELECT text FROM tabs", [], |row| row.get(0)).unwrap();
    assert_eq!(saved, "unsaved 🦀\r\nsecond line");
    editor.edit(&id, &tab, "newer edit".into(), 0, 0).unwrap();
    let saved: String = old.query_row("SELECT text FROM tabs", [], |row| row.get(0)).unwrap();
    assert_eq!(saved, "unsaved 🦀\r\nsecond line");
    assert_eq!(editor.windows()[0].tabs[0].text, "newer edit");
    drop(old);
    let newer = session_backup::create(&database).unwrap();
    assert_ne!(snapshot.path, newer.path);
    let scan = session_backup::scan(&database).unwrap();
    assert_eq!(scan.snapshots.len(), 2);
    assert!(scan.failures.is_empty());
}

#[test]
#[ntest::timeout(30000)]
fn invalid_snapshots_are_reported_and_never_used_or_removed_by_rotation() {
    let dir = tempfile::tempdir().unwrap();
    let database = dir.path().join("session.sqlite");
    let mut editor = Editor::open(&database).unwrap();
    editor.new_window().unwrap();
    let valid = session_backup::create(&database).unwrap();
    let root = session_backup::directory(&database);
    let bad = root.join("nr-1-000000000.sqlite");
    let unrelated = root.join("personal.sqlite");
    std::fs::write(&bad, b"damaged").unwrap();
    std::fs::write(&unrelated, b"leave this alone").unwrap();
    let scan = session_backup::scan(&database).unwrap();
    assert_eq!(scan.snapshots, vec![valid.clone()]);
    assert_eq!(scan.failures.len(), 1);
    session_backup::rotate(&database, valid.timestamp).unwrap();
    assert_eq!(std::fs::read(&bad).unwrap(), b"damaged");
    assert_eq!(std::fs::read(&unrelated).unwrap(), b"leave this alone");
    assert!(valid.path.exists());
}

#[test]
#[ntest::timeout(30000)]
fn restore_validation_uses_the_editor_loader_without_modifying_the_snapshot() {
    let dir = tempfile::tempdir().unwrap();
    let database = dir.path().join("session.sqlite");
    let mut editor = Editor::open(&database).unwrap();
    editor.new_window().unwrap();
    let snapshot = session_backup::create(&database).unwrap();
    let original = std::fs::read(&snapshot.path).unwrap();
    session_backup::validate_for_restore(&snapshot).unwrap();
    assert_eq!(std::fs::read(&snapshot.path).unwrap(), original);

    let db = rusqlite::Connection::open(&snapshot.path).unwrap();
    db.execute("UPDATE windows SET active_tab=99", []).unwrap();
    drop(db);
    // SQLite itself is healthy, but the session cannot be hydrated by NR.
    let invalid = session_backup::inspect(&snapshot.path).unwrap();
    let before = std::fs::read(&snapshot.path).unwrap();
    assert!(session_backup::validate_for_restore(&invalid).is_err());
    assert_eq!(std::fs::read(&snapshot.path).unwrap(), before);
}

#[test]
#[ntest::timeout(30000)]
fn unrestorable_snapshots_do_not_replace_valid_retention_points() {
    let dir = tempfile::tempdir().unwrap();
    let database = dir.path().join("session.sqlite");
    let mut editor = Editor::open(&database).unwrap();
    editor.new_window().unwrap();
    let original = session_backup::create(&database).unwrap();
    drop(editor);
    let root = session_backup::directory(&database);
    let old = root.join(format!("nr-{}-000000000.sqlite", original.timestamp - 40 * 86_400));
    std::fs::rename(&original.path, &old).unwrap();
    for index in 0..13u32 {
        let invalid = root.join(format!("nr-{}-{:09}.sqlite", original.timestamp, index));
        std::fs::copy(&old, &invalid).unwrap();
        let db = rusqlite::Connection::open(&invalid).unwrap();
        db.execute("UPDATE windows SET active_tab=99", []).unwrap();
    }
    let scan = session_backup::scan(&database).unwrap();
    assert_eq!(scan.snapshots.len(), 1);
    assert_eq!(scan.failures.len(), 13);
    session_backup::rotate(&database, original.timestamp).unwrap();
    assert!(old.exists(), "the last restorable snapshot was rotated away");
    let db = rusqlite::Connection::open(&database).unwrap();
    db.execute("UPDATE windows SET active_tab=99", []).unwrap();
    drop(db);
    assert!(session_backup::create(&database).is_err(), "an unrestorable session was published as a backup");
    assert!(old.exists());
}

#[test]
#[ntest::timeout(30000)]
fn snapshots_with_unrenderable_text_do_not_displace_recoverable_notes() {
    let dir = tempfile::tempdir().unwrap();
    let database = dir.path().join("session.sqlite");
    let mut editor = Editor::open(&database).unwrap();
    editor.new_window().unwrap();
    let valid = session_backup::create(&database).unwrap();
    drop(editor);
    let invalid = session_backup::directory(&database).join(format!("nr-{}-999999999.sqlite", valid.timestamp));
    std::fs::copy(&valid.path, &invalid).unwrap();
    let db = rusqlite::Connection::open(&invalid).unwrap();
    db.execute("UPDATE tabs SET text=char(0)", []).unwrap();
    drop(db);
    let scan = session_backup::scan(&database).unwrap();
    assert_eq!(scan.snapshots.len(), 1);
    assert_eq!(scan.failures.len(), 1);
    session_backup::rotate(&database, valid.timestamp).unwrap();
    assert!(valid.path.exists());
}

#[test]
#[ntest::timeout(30000)]
fn retention_keeps_recent_and_daily_recovery_points() {
    let dir = tempfile::tempdir().unwrap();
    let database = dir.path().join("session.sqlite");
    let mut editor = Editor::open(&database).unwrap();
    editor.new_window().unwrap();
    let original = session_backup::create(&database).unwrap();
    let root = session_backup::directory(&database);
    let now = original.timestamp;
    for index in 1..=13u32 {
        let path = root.join(format!("nr-{}-{:09}.sqlite", now - u64::from(index), index));
        std::fs::copy(&original.path, path).unwrap();
    }
    for days in 1..=31u64 {
        let path = root.join(format!("nr-{}-000000000.sqlite", now - days * 86_400));
        std::fs::copy(&original.path, path).unwrap();
    }
    session_backup::rotate(&database, now).unwrap();
    let scan = session_backup::scan(&database).unwrap();
    assert!(scan.failures.is_empty());
    assert!(scan.snapshots.len() <= 42);
    assert!(scan.snapshots.iter().any(|snapshot| snapshot.timestamp == now - 29 * 86_400));
    assert!(!scan.snapshots.iter().any(|snapshot| snapshot.timestamp == now - 31 * 86_400));
    assert_eq!(editor.windows().len(), 1);
}

#[test]
#[ntest::timeout(30000)]
fn worker_snapshots_initial_state_and_latest_commits_on_exit() {
    let dir = tempfile::tempdir().unwrap();
    let database = dir.path().join("session.sqlite");
    let mut editor = Editor::open(&database).unwrap();
    let window = editor.new_window().unwrap();
    let window_id = window.id.clone();
    let tab_id = window.tabs[0].id.clone();
    let worker = session_backup::BackupWorker::start(database.clone()).unwrap();
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
    loop {
        if let Some(result) = worker.try_report() { result.unwrap(); break; }
        assert!(std::time::Instant::now() < deadline, "initial backup did not finish");
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    editor.edit(&window_id, &tab_id, "latest unsaved edit".into(), 0, 0).unwrap();
    let reports = worker.shutdown();
    assert_eq!(reports.len(), 1);
    let final_snapshot = reports.into_iter().next().unwrap().unwrap();
    let restored = rusqlite::Connection::open_with_flags(&final_snapshot.path, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY).unwrap();
    let text: String = restored.query_row("SELECT text FROM tabs", [], |row| row.get(0)).unwrap();
    assert_eq!(text, "latest unsaved edit");
}
