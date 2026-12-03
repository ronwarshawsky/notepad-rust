//! Verified, local snapshots of NR's own SQLite session.
//!
//! A snapshot is a recovery point, not a copy of Microsoft Notepad's cache.
//! Source connections are read-only and SQLite's online-backup API includes
//! committed WAL transactions without copying a live database file directly.
use rusqlite::{Connection, OpenFlags, backup::{Backup, StepResult}};
use std::{cell::Cell, collections::HashSet, fs, io, path::{Path, PathBuf}, sync::mpsc, thread::{self, JoinHandle}, time::{Duration, Instant, SystemTime, UNIX_EPOCH}};

const RECENT_SNAPSHOTS: usize = 12;
const DAILY_DAYS: u64 = 30;
const SECONDS_PER_DAY: u64 = 86_400;
const BACKUP_INTERVAL: Duration = Duration::from_secs(5 * 60);

/// Owns the backup thread. All filesystem and SQLite work occurs off the UI thread.
pub struct BackupWorker {
    stop: mpsc::Sender<()>,
    reports: mpsc::Receiver<Result<Snapshot, String>>,
    thread: Option<JoinHandle<()>>,
    disconnected_reported: Cell<bool>,
}

impl BackupWorker {
    pub fn start(database: PathBuf) -> io::Result<Self> {
        Self::start_with_interval(database, BACKUP_INTERVAL)
    }

    fn start_with_interval(database: PathBuf, interval: Duration) -> io::Result<Self> {
        let (stop, requests) = mpsc::channel();
        let (reports_tx, reports) = mpsc::channel();
        let thread = thread::Builder::new().name("nr-session-backup".into()).spawn(move || {
            let mut monitor = None;
            let mut version = None;
            loop {
                if monitor.is_none() {
                    match open_readonly(&database) {
                        Ok(connection) => {
                            version = perform_snapshot(&connection, &database, &reports_tx);
                            monitor = Some(connection);
                        }
                        Err(error) => { let _ = reports_tx.send(Err(format!("Could not monitor session backups: {error}"))); }
                    }
                }
                match requests.recv_timeout(interval) {
                    Ok(()) | Err(mpsc::RecvTimeoutError::Disconnected) => {
                        if let Some(connection) = &monitor { perform_snapshot(connection, &database, &reports_tx); }
                        else {
                            let result = create(&database).map_err(|error| format!("Could not back up the NR session: {error}"));
                            let _ = reports_tx.send(result);
                        }
                        break;
                    }
                    Err(mpsc::RecvTimeoutError::Timeout) => {
                        let Some(connection) = &monitor else { continue; };
                        match connection.pragma_query_value(None, "data_version", |row| row.get::<_, i64>(0)).map_err(sqlite) {
                            Ok(current) if Some(current) == version => {}
                            Ok(_) => version = perform_snapshot(connection, &database, &reports_tx),
                            Err(error) => { let _ = reports_tx.send(Err(format!("Could not check the NR session for backup: {error}"))); monitor = None; }
                        }
                    }
                }
            }
        })?;
        Ok(Self { stop, reports, thread: Some(thread), disconnected_reported: Cell::new(false) })
    }

    pub fn try_report(&self) -> Option<Result<Snapshot, String>> {
        match self.reports.try_recv() {
            Ok(report) => Some(report),
            Err(mpsc::TryRecvError::Disconnected) if !self.disconnected_reported.replace(true) =>
                Some(Err("The NR backup worker stopped unexpectedly.".into())),
            Err(_) => None,
        }
    }

    /// Finish the final snapshot before process exit and report any failures.
    pub fn shutdown(mut self) -> Vec<Result<Snapshot, String>> {
        let _ = self.stop.send(());
        let panicked = self.thread.take().is_some_and(|thread| thread.join().is_err());
        let mut reports: Vec<_> = self.reports.try_iter().collect();
        if panicked { reports.push(Err("The NR backup worker stopped unexpectedly.".into())); }
        reports
    }
}

fn perform_snapshot(monitor: &Connection, database: &Path, reports: &mpsc::Sender<Result<Snapshot, String>>) -> Option<i64> {
    // Read before the backup: a concurrent commit is observed on the next tick,
    // even if the snapshot captured an older view.
    let observed = monitor.pragma_query_value(None, "data_version", |row| row.get::<_, i64>(0)).map_err(sqlite);
    match observed.and_then(|value| create(database).map(|saved| (value, saved))) {
        Ok((value, saved)) => { let _ = reports.send(Ok(saved)); Some(value) }
        Err(error) => { let _ = reports.send(Err(format!("Could not back up the NR session: {error}"))); None }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Snapshot {
    pub path: PathBuf,
    pub timestamp: u64,
    pub windows: u64,
    pub tabs: u64,
    pub dirty_tabs: u64,
}

#[derive(Debug, Default)]
pub struct SnapshotScan {
    pub snapshots: Vec<Snapshot>,
    pub failures: Vec<(PathBuf, String)>,
}

fn sqlite(error: rusqlite::Error) -> io::Error { io::Error::other(error) }

pub fn directory(database: &Path) -> PathBuf {
    let mut name = database.as_os_str().to_os_string();
    name.push(".backups");
    PathBuf::from(name)
}

fn open_readonly(path: &Path) -> io::Result<Connection> {
    let conn = Connection::open_with_flags(path, OpenFlags::SQLITE_OPEN_READ_ONLY).map_err(sqlite)?;
    conn.busy_timeout(Duration::from_secs(5)).map_err(sqlite)?;
    Ok(conn)
}

fn snapshot_timestamp(path: &Path) -> Option<u64> {
    let name = path.file_name()?.to_str()?;
    let stem = name.strip_prefix("nr-")?.strip_suffix(".sqlite")?;
    let (seconds, nanos) = stem.split_once('-')?;
    if seconds.is_empty() || nanos.len() != 9 || !seconds.bytes().all(|b| b.is_ascii_digit())
        || !nanos.bytes().all(|b| b.is_ascii_digit()) { return None; }
    seconds.parse().ok()
}

/// Check SQLite integrity and the session tables without opening the file for writing.
pub fn inspect(path: &Path) -> io::Result<Snapshot> {
    let timestamp = snapshot_timestamp(path).ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "invalid NR snapshot name"))?;
    inspect_at(path, timestamp)
}

/// Validate a snapshot through the same loader used by NR without modifying
/// the recovery point. Migrations and WAL files are confined to a temporary copy.
pub fn validate_for_restore(snapshot: &Snapshot) -> io::Result<()> {
    let parent = snapshot.path.parent().ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "snapshot has no parent directory"))?;
    let staged = tempfile::Builder::new().prefix(".nr-validate-").suffix(".sqlite").tempfile_in(parent)?.into_temp_path();
    fs::copy(&snapshot.path, &staged)?;
    let editor = crate::editor::Editor::open(&staged)
        .map_err(|error| io::Error::new(io::ErrorKind::InvalidData, format!("NR cannot load this recovery point: {error}")))?;
    editor.all_tabs_settings().and_then(|_| editor.resident_enabled().map(|_| ())).and_then(|_| editor.validate_for_display())
        .map_err(|error| io::Error::new(io::ErrorKind::InvalidData, format!("NR cannot load recovery point settings: {error}")))?;
    drop(editor);
    Ok(())
}

fn inspect_at(path: &Path, timestamp: u64) -> io::Result<Snapshot> {
    let conn = open_readonly(path)?;
    let mut check = conn.prepare("PRAGMA integrity_check").map_err(sqlite)?;
    let results = check.query_map([], |row| row.get::<_, String>(0)).map_err(sqlite)?
        .collect::<Result<Vec<_>, _>>().map_err(sqlite)?;
    if results.as_slice() != ["ok"] { return Err(io::Error::new(io::ErrorKind::InvalidData, "snapshot failed SQLite integrity check")); }
    let version: i64 = conn.pragma_query_value(None, "user_version", |row| row.get(0)).map_err(sqlite)?;
    if !(1..=9).contains(&version) { return Err(io::Error::new(io::ErrorKind::InvalidData, "snapshot has an unsupported session version")); }
    let windows: i64 = conn.query_row("SELECT count(*) FROM windows", [], |row| row.get(0)).map_err(sqlite)?;
    let (tabs, dirty_tabs): (i64, i64) = conn.query_row("SELECT count(*), coalesce(sum(dirty), 0) FROM tabs", [], |row| Ok((row.get(0)?, row.get(1)?))).map_err(sqlite)?;
    let orphans: i64 = conn.query_row("SELECT count(*) FROM tabs t LEFT JOIN windows w ON w.id=t.window_id WHERE w.id IS NULL", [], |row| row.get(0)).map_err(sqlite)?;
    if orphans != 0 { return Err(io::Error::new(io::ErrorKind::InvalidData, "snapshot contains orphaned tabs")); }
    let count = |value: i64| u64::try_from(value).map_err(|_| io::Error::new(io::ErrorKind::InvalidData, "snapshot contains an invalid count"));
    Ok(Snapshot { path: path.to_path_buf(), timestamp, windows: count(windows)?, tabs: count(tabs)?, dirty_tabs: count(dirty_tabs)? })
}

/// List verified snapshots and report invalid candidates without deleting them.
pub fn scan(database: &Path) -> io::Result<SnapshotScan> {
    let root = directory(database);
    let entries = match fs::read_dir(&root) {
        Ok(entries) => entries,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(SnapshotScan::default()),
        Err(error) => return Err(error),
    };
    let mut scan = SnapshotScan::default();
    for entry in entries {
        let entry = entry?;
        if !entry.file_type()?.is_file() || snapshot_timestamp(&entry.path()).is_none() { continue; }
        match inspect(&entry.path()).and_then(|snapshot| { validate_for_restore(&snapshot)?; Ok(snapshot) }) {
            Ok(snapshot) => scan.snapshots.push(snapshot),
            Err(error) => scan.failures.push((entry.path(), error.to_string())),
        }
    }
    scan.snapshots.sort_by(|a, b| b.timestamp.cmp(&a.timestamp).then_with(|| b.path.cmp(&a.path)));
    Ok(scan)
}

/// Capture a consistent snapshot of committed session data. Incomplete or
/// invalid snapshots are never published, and the source is never modified.
pub fn create(database: &Path) -> io::Result<Snapshot> {
    let root = directory(database);
    fs::create_dir_all(&root)?;
    let source = open_readonly(database)?;
    let temp = tempfile::Builder::new().prefix(".nr-snapshot-").suffix(".tmp").tempfile_in(&root)?.into_temp_path();
    {
        let mut destination = Connection::open(&temp).map_err(sqlite)?;
        destination.busy_timeout(Duration::from_secs(5)).map_err(sqlite)?;
        {
            let backup = Backup::new(&source, &mut destination).map_err(sqlite)?;
            let deadline = Instant::now() + Duration::from_secs(30);
            loop {
                match backup.step(256).map_err(sqlite)? {
                    StepResult::Done => break,
                    StepResult::More | StepResult::Busy | StepResult::Locked => {
                        if Instant::now() >= deadline { return Err(io::Error::new(io::ErrorKind::TimedOut, "session snapshot timed out")); }
                        thread::sleep(Duration::from_millis(10));
                    }
                    _ => return Err(io::Error::other("unexpected SQLite backup status")),
                }
            }
        }
        destination.execute_batch("PRAGMA journal_mode=DELETE;").map_err(sqlite)?;
        destination.close().map_err(|(_, error)| sqlite(error))?;
    }
    drop(source);
    let now = SystemTime::now().duration_since(UNIX_EPOCH).map_err(io::Error::other)?;
    fs::OpenOptions::new().write(true).open(&temp)?.sync_all()?;
    let mut snapshot = inspect_at(&temp, now.as_secs())?;
    validate_for_restore(&snapshot)?;
    let destination = root.join(format!("nr-{}-{:09}.sqlite", now.as_secs(), now.subsec_nanos()));
    temp.persist_noclobber(&destination).map_err(|error| error.error)?;
    snapshot.path = destination;
    rotate(database, now.as_secs())?;
    Ok(snapshot)
}

/// Retain the newest twelve snapshots and the newest snapshot on each of the
/// preceding thirty UTC days. Unknown or invalid files are never removed.
pub fn rotate(database: &Path, now: u64) -> io::Result<()> {
    let scan = scan(database)?;
    let mut keep = HashSet::new();
    let mut days = HashSet::new();
    let today = now / SECONDS_PER_DAY;
    for (index, snapshot) in scan.snapshots.iter().enumerate() {
        let day = snapshot.timestamp / SECONDS_PER_DAY;
        let daily = day <= today && today - day < DAILY_DAYS && days.insert(day);
        if index < RECENT_SNAPSHOTS || snapshot.timestamp > now || daily {
            keep.insert(snapshot.path.clone());
        }
    }
    for snapshot in scan.snapshots {
        if !keep.contains(&snapshot.path) { fs::remove_file(snapshot.path)?; }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    #[ntest::timeout(30000)]
    fn periodic_worker_detects_a_real_committed_edit() {
        let dir = tempfile::tempdir().unwrap();
        let database = dir.path().join("session.sqlite");
        let mut editor = crate::editor::Editor::open(&database).unwrap();
        let window = editor.new_window().unwrap();
        let window_id = window.id.clone();
        let tab_id = window.tabs[0].id.clone();
        let worker = BackupWorker::start_with_interval(database.clone(), Duration::from_millis(100)).unwrap();
        let deadline = Instant::now() + Duration::from_secs(10);
        loop {
            if let Some(report) = worker.try_report() { report.unwrap(); break; }
            assert!(Instant::now() < deadline);
            thread::sleep(Duration::from_millis(10));
        }
        editor.edit(&window_id, &tab_id, "periodic change".into(), 0, 0).unwrap();
        let saved = loop {
            if let Some(report) = worker.try_report() { break report.unwrap(); }
            assert!(Instant::now() < deadline, "worker did not produce a changed snapshot");
            thread::sleep(Duration::from_millis(10));
        };
        let db = open_readonly(&saved.path).unwrap();
        let text: String = db.query_row("SELECT text FROM tabs", [], |row| row.get(0)).unwrap();
        assert_eq!(text, "periodic change");
        assert!(worker.shutdown().into_iter().all(|result| result.is_ok()));
    }

    #[test]
    #[ntest::timeout(30000)]
    fn worker_retries_after_session_becomes_available() {
        let dir = tempfile::tempdir().unwrap();
        let database = dir.path().join("not-yet-created.sqlite");
        let worker = BackupWorker::start_with_interval(database.clone(), Duration::from_millis(100)).unwrap();
        let deadline = Instant::now() + Duration::from_secs(10);
        loop {
            if let Some(report) = worker.try_report() { assert!(report.is_err()); break; }
            assert!(Instant::now() < deadline);
            thread::sleep(Duration::from_millis(10));
        }
        let mut editor = crate::editor::Editor::open(&database).unwrap();
        editor.new_window().unwrap();
        loop {
            if let Some(Ok(snapshot)) = worker.try_report() { assert_eq!(snapshot.windows, 1); break; }
            assert!(Instant::now() < deadline, "backup worker did not recover after the session became available");
            thread::sleep(Duration::from_millis(10));
        }
        assert!(worker.shutdown().into_iter().all(|result| result.is_ok()));
    }

    #[test]
    #[ntest::timeout(30000)]
    fn worker_reports_failed_final_backup_when_session_remains_unavailable() {
        let dir = tempfile::tempdir().unwrap();
        let worker = BackupWorker::start_with_interval(dir.path().join("missing.sqlite"), Duration::from_secs(60)).unwrap();
        let reports = worker.shutdown();
        assert!(reports.iter().any(|report| report.is_err()), "an unavailable final snapshot was not reported");
        assert!(!reports.iter().any(|report| report.is_ok()));
    }
}
