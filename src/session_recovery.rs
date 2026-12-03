//! Staged replacement of an unavailable session with preserved source evidence.
use crate::{editor::Editor, session_backup::Snapshot};
use std::{fs, io::{self, Read, Write}, path::{Path, PathBuf}, time::{SystemTime, UNIX_EPOCH}};

#[derive(Debug, PartialEq, Eq)]
pub enum Health { Missing, Healthy, Damaged(String), NewerVersion(i64) }

/// Inspect an existing session without creating a new database. Operational
/// errors such as access denied or a locked database are not corruption.
pub fn diagnose(database: &Path) -> io::Result<Health> {
    match fs::metadata(database) {
        Ok(metadata) if metadata.len() == 0 => return Ok(Health::Damaged("session database is empty".into())),
        Ok(_) => {}
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(Health::Missing),
        Err(error) => return Err(error),
    }
    let inspect = || -> Result<Health, rusqlite::Error> {
        let connection = rusqlite::Connection::open_with_flags(database, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY)?;
        connection.busy_timeout(std::time::Duration::from_secs(5))?;
        let version: i64 = connection.pragma_query_value(None, "user_version", |row| row.get(0))?;
        if version > 9 { return Ok(Health::NewerVersion(version)); }
        if version == 0 { return Ok(Health::Damaged("file is not an initialized NR session".into())); }
        let result: String = connection.pragma_query_value(None, "quick_check", |row| row.get(0))?;
        if result != "ok" { return Ok(Health::Damaged(format!("SQLite integrity check failed: {result}"))); }
        Ok(Health::Healthy)
    };
    match inspect() {
        Ok(result) => Ok(result),
        Err(rusqlite::Error::SqliteFailure(error, detail)) if matches!(error.code, rusqlite::ErrorCode::DatabaseCorrupt | rusqlite::ErrorCode::NotADatabase) =>
            Ok(Health::Damaged(detail.unwrap_or_else(|| error.to_string()))),
        Err(error) => Err(io::Error::other(error)),
    }
}

fn suffixed(path: &Path, suffix: &str) -> PathBuf {
    let mut value = path.as_os_str().to_os_string();
    value.push(suffix);
    value.into()
}

pub fn pending_directory(database: &Path) -> PathBuf { suffixed(database, ".recovery-in-progress") }

pub fn initialized_marker(database: &Path) -> PathBuf { suffixed(database, ".initialized") }

pub fn mark_initialized(database: &Path) -> io::Result<()> {
    let path = initialized_marker(database);
    match fs::OpenOptions::new().write(true).create_new(true).open(&path) {
        Ok(mut file) => { file.write_all(b"NR session initialized v1\n")?; file.sync_all() }
        Err(error) if error.kind() == io::ErrorKind::AlreadyExists && fs::metadata(&path)?.is_file() => Ok(()),
        Err(error) => Err(error),
    }
}

/// SQLite may update shared-memory metadata even for a read-only WAL reader.
/// Capture the files before opening SQLite so damaged-session evidence remains
/// byte-for-byte available if recovery is later selected.
pub struct PreflightEvidence { directory: tempfile::TempDir }

pub fn capture_preflight(database: &Path) -> io::Result<PreflightEvidence> {
    let parent = database.parent().ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "session has no parent directory"))?;
    let directory = tempfile::Builder::new().prefix(".nr-preflight-").tempdir_in(parent)?;
    for (source, name) in sidecars(database) {
        match fs::copy(&source, directory.path().join(name)) {
            Ok(_) => { fs::OpenOptions::new().write(true).open(directory.path().join(name))?.sync_all()?; }
            Err(error) if error.kind() == io::ErrorKind::NotFound => {}
            Err(error) => return Err(error),
        }
    }
    Ok(PreflightEvidence { directory })
}

/// Diagnose another copy so SQLite cannot alter the saved preflight evidence.
pub fn diagnose_preflight(evidence: &PreflightEvidence) -> io::Result<Health> {
    let probe = evidence.directory.path().join("probe");
    fs::create_dir(&probe)?;
    let database = probe.join("session.sqlite");
    for (destination, name) in sidecars(&database) {
        let source = evidence.directory.path().join(name);
        if source.exists() { fs::copy(source, destination)?; }
    }
    let health = diagnose(&database)?;
    if health != Health::Healthy { return Ok(health); }
    let loaded = Editor::open(&database).and_then(|editor| {
        editor.all_tabs_settings()?;
        editor.resident_enabled()?;
        editor.validate_for_display()?;
        Ok(editor)
    });
    match loaded {
        Ok(editor) => { drop(editor); Ok(Health::Healthy) }
        Err(crate::editor::EditorError::Store(crate::workspace::StoreError::Invalid(reason))) => Ok(Health::Damaged(reason.into())),
        Err(crate::editor::EditorError::UnsupportedText) => Ok(Health::Damaged("session contains text that the native editor cannot display safely".into())),
        Err(crate::editor::EditorError::Store(crate::workspace::StoreError::Sql(error))) => {
            let schema_error = |text: &str| text.starts_with("no such table:") || text.starts_with("no such column:")
                || text.contains("malformed database schema") || (text.starts_with("table ") && text.ends_with(" already exists"))
                || text.starts_with("duplicate column name:");
            let damaged = match &error {
                rusqlite::Error::SqliteFailure(code, detail) => matches!(code.code, rusqlite::ErrorCode::DatabaseCorrupt | rusqlite::ErrorCode::NotADatabase)
                    || detail.as_ref().is_some_and(|text| schema_error(text)),
                rusqlite::Error::SqlInputError { msg, .. } => schema_error(msg),
                rusqlite::Error::FromSqlConversionFailure(..) | rusqlite::Error::IntegralValueOutOfRange(..)
                    | rusqlite::Error::Utf8Error(..) | rusqlite::Error::QueryReturnedNoRows
                    | rusqlite::Error::InvalidColumnIndex(..) | rusqlite::Error::InvalidColumnName(..)
                    | rusqlite::Error::InvalidColumnType(..) => true,
                _ => false,
            };
            if damaged { Ok(Health::Damaged(error.to_string())) } else { Err(io::Error::other(error)) }
        }
        Err(error) => Err(io::Error::other(error)),
    }
}

fn sidecars(database: &Path) -> [(PathBuf, &'static str); 4] {
    [(database.to_owned(), "original.sqlite"), (suffixed(database, "-wal"), "original.sqlite-wal"),
     (suffixed(database, "-shm"), "original.sqlite-shm"), (suffixed(database, "-journal"), "original.sqlite-journal")]
}

fn write_marker(path: &Path) -> io::Result<()> {
    let mut file = fs::OpenOptions::new().write(true).create_new(true).open(path)?;
    file.write_all(b"NR session recovery v1\n")?;
    file.sync_all()
}

/// Prepare and validate a new session before moving any existing files.
/// The callback can explicitly import external recovery candidates into the
/// staged editor; it is never called with the existing session.
pub fn recover<F>(database: &Path, snapshot: Option<&Snapshot>, prepare: F) -> io::Result<PathBuf>
where F: FnOnce(&mut Editor) -> io::Result<()> {
    recover_with_evidence(database, snapshot, None, prepare)
}

pub fn recover_with_evidence<F>(database: &Path, snapshot: Option<&Snapshot>, evidence: Option<&PreflightEvidence>, prepare: F) -> io::Result<PathBuf>
where F: FnOnce(&mut Editor) -> io::Result<()> {
    let pending = pending_directory(database);
    if pending.exists() { return Err(io::Error::new(io::ErrorKind::AlreadyExists, "an earlier NR recovery must be finished first")); }
    let parent = database.parent().ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "session has no parent directory"))?;
    let temporary = tempfile::Builder::new().prefix(".nr-recovery-").tempdir_in(parent)?;
    if let Some(evidence) = evidence {
        for (_, name) in sidecars(database) {
            let source = evidence.directory.path().join(name);
            if source.exists() {
                let destination = temporary.path().join(name);
                fs::copy(source, &destination)?;
                fs::OpenOptions::new().write(true).open(destination)?.sync_all()?;
            }
        }
        write_marker(&temporary.path().join("preflight-present"))?;
    }
    let stage = temporary.path().join("staged.sqlite");
    if let Some(snapshot) = snapshot {
        crate::session_backup::validate_for_restore(snapshot)?;
        fs::copy(&snapshot.path, &stage)?;
    }
    {
        let mut editor = Editor::open(&stage).map_err(|error| io::Error::new(io::ErrorKind::InvalidData, format!("could not open staged recovery: {error}")))?;
        prepare(&mut editor)?;
        editor.validate_for_display().map_err(|error| io::Error::new(io::ErrorKind::InvalidData, error))?;
    }
    // Validate through NR's real loader while the original is still untouched.
    drop(Editor::open(&stage).map_err(|error| io::Error::new(io::ErrorKind::InvalidData, format!("staged recovery cannot be loaded: {error}")))?);
    // Close the WAL before publishing a self-contained file.
    {
        let connection = rusqlite::Connection::open(&stage).map_err(io::Error::other)?;
        connection.execute_batch("PRAGMA wal_checkpoint(TRUNCATE); PRAGMA journal_mode=DELETE;").map_err(io::Error::other)?;
    }
    fs::OpenOptions::new().write(true).open(&stage)?.sync_all()?;
    write_marker(&temporary.path().join("prepared"))?;
    let temporary_path = temporary.keep();
    if let Err(error) = fs::rename(&temporary_path, &pending) {
        return Err(io::Error::new(error.kind(), format!("could not stage recovery at {}: {error}; staged data remains at {}", pending.display(), temporary_path.display())));
    }
    resume(database)
}

fn files_equal(a: &Path, b: &Path) -> io::Result<bool> {
    let mut a = fs::File::open(a)?;
    let mut b = fs::File::open(b)?;
    if a.metadata()?.len() != b.metadata()?.len() { return Ok(false); }
    let mut left = [0u8; 65536];
    let mut right = [0u8; 65536];
    loop {
        let count = a.read(&mut left)?;
        b.read_exact(&mut right[..count])?;
        if left[..count] != right[..count] { return Ok(false); }
        if count == 0 { return Ok(true); }
    }
}

/// Finish an interrupted recovery without discarding the original database or
/// any sidecars. A conflict stops recovery rather than replacing another file.
pub fn resume(database: &Path) -> io::Result<PathBuf> {
    let pending = pending_directory(database);
    if !pending.join("prepared").is_file() { return Err(io::Error::new(io::ErrorKind::InvalidData, "incomplete recovery metadata; original files were not replaced")); }
    let ready = pending.join("ready-to-publish");
    if !ready.exists() {
        if !pending.join("staged.sqlite").is_file() {
            return Err(io::Error::new(io::ErrorKind::NotFound, "staged recovery is missing; original files were preserved"));
        }
        for (source, name) in sidecars(database) {
            let target = if pending.join("preflight-present").exists() {
                format!("post-inspection-{}", name)
            } else { name.to_owned() };
            let evidence = pending.join(target);
            if source.exists() {
                if evidence.exists() { return Err(io::Error::new(io::ErrorKind::AlreadyExists, format!("recovery conflict for {}", source.display()))); }
                fs::rename(&source, &evidence)?;
            }
        }
        write_marker(&ready)?;
    }
    for (source, _) in sidecars(database).into_iter().skip(1) {
        if source.exists() { return Err(io::Error::new(io::ErrorKind::AlreadyExists, format!("a new SQLite sidecar appeared during recovery: {}", source.display()))); }
    }
    let stage = pending.join("staged.sqlite");
    if stage.exists() {
        if database.exists() {
            if !files_equal(&stage, database)? { return Err(io::Error::new(io::ErrorKind::AlreadyExists, "another file appeared at the session path during recovery")); }
        } else {
            // Atomic and no-replace: a competing file is never overwritten.
            fs::hard_link(&stage, database)?;
        }
    } else {
        return Err(io::Error::new(io::ErrorKind::NotFound, "staged recovery is missing; the published file was not changed"));
    }
    let now = SystemTime::now().duration_since(UNIX_EPOCH).map_err(io::Error::other)?.as_nanos();
    let archive = suffixed(database, &format!(".recovery-evidence-{now}"));
    fs::rename(&pending, &archive)?;
    fs::remove_file(archive.join("staged.sqlite"))?;
    Ok(archive)
}
