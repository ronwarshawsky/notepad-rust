use rust_notepad::{editor::Editor, session_backup, session_recovery};

#[test]
#[ignore = "requires an explicitly selected existing session snapshot"]
#[ntest::timeout(120000)]
fn selected_session_snapshot_loads_through_recovery_preflight() {
    let path = std::path::PathBuf::from(std::env::var_os("NR_PREFLIGHT_SESSION").expect("NR_PREFLIGHT_SESSION"));
    let evidence = session_recovery::capture_preflight(&path).unwrap();
    assert_eq!(session_recovery::diagnose_preflight(&evidence).unwrap(), session_recovery::Health::Healthy);
}

#[test]
#[ntest::timeout(30000)]
fn diagnosis_distinguishes_missing_corruption_and_newer_schema() {
    use session_recovery::Health;
    let dir = tempfile::tempdir().unwrap();
    let database = dir.path().join("session.sqlite");
    assert_eq!(session_recovery::diagnose(&database).unwrap(), Health::Missing);
    std::fs::write(&database, b"invalid sqlite").unwrap();
    assert!(matches!(session_recovery::diagnose(&database).unwrap(), Health::Damaged(_)));
    std::fs::remove_file(&database).unwrap();
    drop(Editor::open(&database).unwrap());
    assert_eq!(session_recovery::diagnose(&database).unwrap(), Health::Healthy);
    let db = rusqlite::Connection::open(&database).unwrap();
    db.pragma_update(None, "user_version", 10).unwrap();
    drop(db);
    assert_eq!(session_recovery::diagnose(&database).unwrap(), Health::NewerVersion(10));
}

#[test]
#[ntest::timeout(30000)]
fn preflight_detects_logical_corruption_without_migrating_original() {
    use session_recovery::Health;
    let dir = tempfile::tempdir().unwrap();
    let database = dir.path().join("session.sqlite");
    let mut editor = Editor::open(&database).unwrap();
    editor.new_window().unwrap();
    drop(editor);
    let db = rusqlite::Connection::open(&database).unwrap();
    db.execute_batch("DROP TABLE tabs; PRAGMA user_version=8;").unwrap();
    drop(db);
    let before = std::fs::read(&database).unwrap();
    let evidence = session_recovery::capture_preflight(&database).unwrap();
    assert!(matches!(session_recovery::diagnose_preflight(&evidence).unwrap(), Health::Damaged(_)));
    assert_eq!(std::fs::read(&database).unwrap(), before);
}

#[test]
#[ntest::timeout(30000)]
fn preflight_rejects_unwritable_ids_revision_and_unrenderable_text() {
    use session_recovery::Health;
    for mutation in ["UPDATE tabs SET id=''", "UPDATE windows SET revision=9223372036854775807", "UPDATE tabs SET text=char(0)", "PRAGMA user_version=6"] {
        let dir = tempfile::tempdir().unwrap();
        let database = dir.path().join("session.sqlite");
        let mut editor = Editor::open(&database).unwrap();
        editor.new_window().unwrap();
        drop(editor);
        let db = rusqlite::Connection::open(&database).unwrap();
        db.execute_batch(mutation).unwrap();
        drop(db);
        let evidence = session_recovery::capture_preflight(&database).unwrap();
        assert!(matches!(session_recovery::diagnose_preflight(&evidence).unwrap(), Health::Damaged(_)), "failed to reject {mutation}");
    }
}

#[test]
#[ntest::timeout(30000)]
fn restores_snapshot_and_preserves_original_database_and_sidecars() {
    let dir = tempfile::tempdir().unwrap();
    let database = dir.path().join("session.sqlite");
    let mut editor = Editor::open(&database).unwrap();
    let window = editor.new_window().unwrap();
    let (window, tab) = (window.id.clone(), window.tabs[0].id.clone());
    editor.edit(&window, &tab, "recover unsaved 🦀".into(), 0, 0).unwrap();
    let snapshot = session_backup::create(&database).unwrap();
    drop(editor);
    std::fs::write(&database, b"damaged database").unwrap();
    std::fs::write(dir.path().join("session.sqlite-wal"), b"wal evidence").unwrap();
    std::fs::write(dir.path().join("session.sqlite-shm"), b"shm evidence").unwrap();
    std::fs::write(dir.path().join("session.sqlite-journal"), b"journal evidence").unwrap();
    let evidence = session_recovery::recover(&database, Some(&snapshot), |_| Ok(())).unwrap();
    assert_eq!(std::fs::read(evidence.join("original.sqlite")).unwrap(), b"damaged database");
    assert_eq!(std::fs::read(evidence.join("original.sqlite-wal")).unwrap(), b"wal evidence");
    assert_eq!(std::fs::read(evidence.join("original.sqlite-shm")).unwrap(), b"shm evidence");
    assert_eq!(std::fs::read(evidence.join("original.sqlite-journal")).unwrap(), b"journal evidence");
    assert!(!session_recovery::pending_directory(&database).exists());
    let recovered = Editor::open(&database).unwrap();
    assert_eq!(recovered.windows()[0].tabs[0].text, "recover unsaved 🦀");
    assert_eq!(recovered.windows()[0].tabs[0].id, tab);
}

#[test]
#[ntest::timeout(30000)]
fn failed_preparation_keeps_original_bytes_and_does_not_publish() {
    let dir = tempfile::tempdir().unwrap();
    let database = dir.path().join("session.sqlite");
    std::fs::write(&database, b"original").unwrap();
    let failure = session_recovery::recover(&database, None, |_| Err(std::io::Error::other("import failed")));
    assert!(failure.is_err());
    assert_eq!(std::fs::read(&database).unwrap(), b"original");
    assert!(!session_recovery::pending_directory(&database).exists());
}

#[test]
#[ntest::timeout(30000)]
fn interrupted_recovery_resumes_after_preserving_one_original() {
    let dir = tempfile::tempdir().unwrap();
    let database = dir.path().join("session.sqlite");
    let stage_source = dir.path().join("source.sqlite");
    let mut editor = Editor::open(&stage_source).unwrap();
    editor.new_window().unwrap();
    drop(editor);
    let pending = session_recovery::pending_directory(&database);
    std::fs::create_dir(&pending).unwrap();
    std::fs::copy(&stage_source, pending.join("staged.sqlite")).unwrap();
    std::fs::write(pending.join("prepared"), b"NR session recovery v1\n").unwrap();
    std::fs::write(pending.join("original.sqlite"), b"original").unwrap();
    std::fs::write(dir.path().join("session.sqlite-wal"), b"wal").unwrap();
    let evidence = session_recovery::resume(&database).unwrap();
    assert_eq!(std::fs::read(evidence.join("original.sqlite")).unwrap(), b"original");
    assert_eq!(std::fs::read(evidence.join("original.sqlite-wal")).unwrap(), b"wal");
    assert_eq!(Editor::open(&database).unwrap().windows().len(), 1);
}

#[test]
#[ntest::timeout(30000)]
fn interrupted_publication_finishes_without_overwriting_evidence() {
    for published_but_stage_remains in [true, false] {
        let dir = tempfile::tempdir().unwrap();
        let database = dir.path().join("session.sqlite");
        let pending = session_recovery::pending_directory(&database);
        std::fs::create_dir(&pending).unwrap();
        std::fs::write(pending.join("prepared"), b"NR session recovery v1\n").unwrap();
        std::fs::write(pending.join("ready-to-publish"), b"NR session recovery v1\n").unwrap();
        std::fs::write(pending.join("original.sqlite"), b"original evidence").unwrap();
        let staged = pending.join("staged.sqlite");
        let mut editor = Editor::open(&staged).unwrap();
        editor.new_window().unwrap();
        drop(editor);
        std::fs::hard_link(&staged, &database).unwrap();
        if !published_but_stage_remains { std::fs::remove_file(&staged).unwrap(); }
        if published_but_stage_remains {
            let archive = session_recovery::resume(&database).unwrap();
            assert_eq!(std::fs::read(archive.join("original.sqlite")).unwrap(), b"original evidence");
            assert_eq!(Editor::open(&database).unwrap().windows().len(), 1);
        } else {
            assert!(session_recovery::resume(&database).is_err());
            assert_eq!(std::fs::read(pending.join("original.sqlite")).unwrap(), b"original evidence");
            assert!(database.exists());
        }
    }
}

#[test]
#[ntest::timeout(30000)]
fn unexpected_sidecars_block_resume_without_removing_evidence() {
    let dir = tempfile::tempdir().unwrap();
    let database = dir.path().join("session.sqlite");
    let pending = session_recovery::pending_directory(&database);
    std::fs::create_dir(&pending).unwrap();
    std::fs::write(pending.join("prepared"), b"NR session recovery v1\n").unwrap();
    std::fs::write(pending.join("ready-to-publish"), b"NR session recovery v1\n").unwrap();
    std::fs::write(pending.join("original.sqlite"), b"original evidence").unwrap();
    std::fs::write(dir.path().join("session.sqlite-wal"), b"unknown wal").unwrap();
    assert!(session_recovery::resume(&database).is_err());
    assert_eq!(std::fs::read(pending.join("original.sqlite")).unwrap(), b"original evidence");
    assert_eq!(std::fs::read(dir.path().join("session.sqlite-wal")).unwrap(), b"unknown wal");
}

#[test]
#[ntest::timeout(30000)]
fn publication_never_replaces_a_different_existing_file() {
    let dir = tempfile::tempdir().unwrap();
    let database = dir.path().join("session.sqlite");
    let pending = session_recovery::pending_directory(&database);
    std::fs::create_dir(&pending).unwrap();
    std::fs::write(pending.join("prepared"), b"NR session recovery v1\n").unwrap();
    std::fs::write(pending.join("ready-to-publish"), b"NR session recovery v1\n").unwrap();
    std::fs::write(pending.join("staged.sqlite"), b"staged").unwrap();
    std::fs::write(&database, b"different existing file").unwrap();
    assert!(session_recovery::resume(&database).is_err());
    assert_eq!(std::fs::read(&database).unwrap(), b"different existing file");
    assert_eq!(std::fs::read(pending.join("staged.sqlite")).unwrap(), b"staged");
}
