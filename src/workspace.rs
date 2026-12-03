//! Durable NR session storage. The Microsoft Notepad profile is never modified.
use crate::{font::EditorFont, text_file::Encoding, theme::Theme};
use rusqlite::{Connection, OptionalExtension, TransactionBehavior, params};
use std::{
    error::Error,
    fmt,
    os::windows::ffi::{OsStrExt, OsStringExt},
    path::{Path, PathBuf},
    time::{Duration, Instant},
};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Tab {
    pub id: String,
    pub path: Option<PathBuf>,
    pub text: String,
    pub encoding: Encoding,
    pub dirty: bool,
    /// SHA-256 of the file bytes from which this tab was loaded or saved.
    pub baseline: Option<[u8; 32]>,
    /// A user-visible label for recovered historical content.
    pub label: Option<String>,
    pub selection_start: u32,
    pub selection_end: u32,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Window {
    pub id: String,
    pub revision: i64,
    pub x: i32,
    pub y: i32,
    pub width: i32,
    pub height: i32,
    pub active_tab: usize,
    pub word_wrap: bool,
    pub tabs: Vec<Tab>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AllTabsSettings {
    pub width: i32,
    pub height: i32,
    pub columns: [i32; 3],
    pub keep_open: bool,
}
impl Default for AllTabsSettings {
    fn default() -> Self { Self { width: 760, height: 600, columns: [275, 290, 95], keep_open: false } }
}
impl AllTabsSettings {
    fn valid(&self) -> bool {
        (420..=32767).contains(&self.width) && (300..=32767).contains(&self.height)
            && self.columns.iter().all(|width| (0..=32767).contains(width))
    }
}

#[derive(Debug)]
pub enum StoreError {
    Sql(rusqlite::Error),
    Invalid(&'static str),
    Conflict,
}
impl fmt::Display for StoreError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Sql(e) => write!(f, "session database: {e}"),
            Self::Invalid(e) => f.write_str(e),
            Self::Conflict => f.write_str("session was changed by another writer"),
        }
    }
}
impl Error for StoreError {}
impl From<rusqlite::Error> for StoreError {
    fn from(value: rusqlite::Error) -> Self {
        Self::Sql(value)
    }
}

pub struct Store {
    conn: Connection,
}
impl Store {
    /// Open an existing database or create one. FULL synchronous WAL commits make
    /// an acknowledged edit durable through process termination and OS crashes,
    /// subject to the storage device honoring flush requests.
    pub fn open(path: &Path) -> Result<Self, StoreError> {
        let mut conn = Connection::open(path)?;
        conn.busy_timeout(Duration::from_millis(100))?;
        conn.execute_batch("PRAGMA foreign_keys=ON;")?;
        enable_wal(&conn)?;
        conn.busy_timeout(Duration::from_secs(5))?;
        conn.execute_batch("PRAGMA synchronous=FULL;")?;
        let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let version: i64 = tx.pragma_query_value(None, "user_version", |r| r.get(0))?;
        if version > 9 {
            return Err(StoreError::Invalid(
                "session database was created by a newer version",
            ));
        }
        if version == 0 {
            tx.execute_batch("
                CREATE TABLE windows(id TEXT PRIMARY KEY NOT NULL, revision INTEGER NOT NULL CHECK(revision > 0), x INTEGER NOT NULL, y INTEGER NOT NULL, width INTEGER NOT NULL CHECK(width > 0), height INTEGER NOT NULL CHECK(height > 0), active_tab INTEGER NOT NULL CHECK(active_tab >= 0));
                CREATE TABLE tabs(window_id TEXT NOT NULL REFERENCES windows(id) ON DELETE CASCADE, position INTEGER NOT NULL CHECK(position >= 0), id TEXT NOT NULL UNIQUE, path BLOB, text TEXT NOT NULL, encoding INTEGER NOT NULL CHECK(encoding BETWEEN 0 AND 3), dirty INTEGER NOT NULL CHECK(dirty IN (0,1)), selection_start INTEGER NOT NULL CHECK(selection_start >= 0), selection_end INTEGER NOT NULL CHECK(selection_end >= 0), baseline BLOB CHECK(baseline IS NULL OR length(baseline)=32), label TEXT, PRIMARY KEY(window_id, position));
                PRAGMA user_version=3;")?;
        }
        if version == 1 {
            tx.execute_batch("ALTER TABLE tabs ADD COLUMN baseline BLOB CHECK(baseline IS NULL OR length(baseline)=32); ALTER TABLE tabs ADD COLUMN label TEXT; PRAGMA user_version=3;")?;
        } else if version == 2 {
            tx.execute_batch("ALTER TABLE tabs ADD COLUMN label TEXT; PRAGMA user_version=3;")?;
        }
        if version <= 3 {
            tx.execute_batch("CREATE TABLE app_settings(id INTEGER PRIMARY KEY CHECK(id=1), theme INTEGER NOT NULL CHECK(theme BETWEEN 0 AND 2)); INSERT INTO app_settings VALUES(1, 0); PRAGMA user_version=4;")?;
        }
        if version <= 4 {
            tx.execute_batch("ALTER TABLE windows ADD COLUMN word_wrap INTEGER NOT NULL DEFAULT 0 CHECK(word_wrap IN (0,1)); ALTER TABLE app_settings ADD COLUMN status_visible INTEGER NOT NULL DEFAULT 1 CHECK(status_visible IN (0,1)); PRAGMA user_version=5;")?;
        }
        if version <= 5 {
            tx.execute_batch("ALTER TABLE app_settings ADD COLUMN font_family TEXT NOT NULL DEFAULT 'Consolas'; ALTER TABLE app_settings ADD COLUMN font_size INTEGER NOT NULL DEFAULT 120 CHECK(font_size > 0); ALTER TABLE app_settings ADD COLUMN font_weight INTEGER NOT NULL DEFAULT 400 CHECK(font_weight BETWEEN 0 AND 1000); ALTER TABLE app_settings ADD COLUMN font_italic INTEGER NOT NULL DEFAULT 0 CHECK(font_italic IN (0,1)); PRAGMA user_version=6;")?;
        }
        if version <= 6 {
            tx.execute_batch("CREATE TABLE recent_files(path BLOB PRIMARY KEY NOT NULL, last_used INTEGER NOT NULL CHECK(last_used > 0)); PRAGMA user_version=7;")?;
        }
        if version <= 7 {
            tx.execute_batch("CREATE TABLE IF NOT EXISTS all_tabs_settings(id INTEGER PRIMARY KEY CHECK(id=1), width INTEGER NOT NULL, height INTEGER NOT NULL, column_tab INTEGER NOT NULL, column_path INTEGER NOT NULL, column_window INTEGER NOT NULL, keep_open INTEGER NOT NULL CHECK(keep_open IN (0,1))); INSERT OR IGNORE INTO all_tabs_settings VALUES(1,760,600,275,290,95,0); PRAGMA user_version=8;")?;
        }
        if version <= 8 {
            tx.execute_batch("CREATE TABLE IF NOT EXISTS resident_settings(id INTEGER PRIMARY KEY CHECK(id=1), enabled INTEGER NOT NULL DEFAULT 1 CHECK(enabled IN (0,1))); INSERT OR IGNORE INTO resident_settings VALUES(1,1); PRAGMA user_version=9;")?;
        }
        tx.commit()?;
        Ok(Self { conn })
    }

    pub fn resident_enabled(&self) -> Result<bool, StoreError> {
        Ok(self.conn.query_row("SELECT enabled FROM resident_settings WHERE id=1", [], |row| row.get(0))?)
    }

    pub fn set_resident_enabled(&mut self, enabled: bool) -> Result<(), StoreError> {
        if self.conn.execute("UPDATE resident_settings SET enabled=?1 WHERE id=1", [enabled])? != 1 {
            return Err(StoreError::Invalid("resident setting is missing"));
        }
        Ok(())
    }

    pub fn all_tabs_settings(&self) -> Result<AllTabsSettings, StoreError> {
        let settings = self.conn.query_row("SELECT width,height,column_tab,column_path,column_window,keep_open FROM all_tabs_settings WHERE id=1", [], |row| Ok(AllTabsSettings {
            width: row.get(0)?, height: row.get(1)?, columns: [row.get(2)?, row.get(3)?, row.get(4)?], keep_open: row.get(5)?,
        }))?;
        if settings.valid() { Ok(settings) } else { Err(StoreError::Invalid("invalid All Tabs settings")) }
    }

    pub fn set_all_tabs_settings(&mut self, settings: AllTabsSettings) -> Result<(), StoreError> {
        if !settings.valid() { return Err(StoreError::Invalid("invalid All Tabs settings")); }
        if self.conn.execute("UPDATE all_tabs_settings SET width=?1,height=?2,column_tab=?3,column_path=?4,column_window=?5,keep_open=?6 WHERE id=1",
            params![settings.width, settings.height, settings.columns[0], settings.columns[1], settings.columns[2], settings.keep_open])? != 1 {
            return Err(StoreError::Invalid("All Tabs settings are missing"));
        }
        Ok(())
    }

    pub fn theme(&self) -> Result<Theme, StoreError> {
        let value = self.conn.query_row("SELECT theme FROM app_settings WHERE id=1", [], |row| row.get(0))?;
        Theme::from_code(value).ok_or(StoreError::Invalid("invalid theme setting"))
    }

    /// Return only paths the user opened or saved through NR, most recent first.
    pub fn recent_files(&self) -> Result<Vec<PathBuf>, StoreError> {
        let mut statement = self.conn.prepare("SELECT path FROM recent_files ORDER BY last_used DESC, rowid DESC")?;
        let mut rows = statement.query([])?;
        let mut paths = Vec::new();
        while let Some(row) = rows.next()? {
            let bytes: Vec<u8> = row.get(0)?;
            if bytes.is_empty() || bytes.len() % 2 != 0 { return Err(StoreError::Invalid("recent files contain an invalid path")); }
            let units: Vec<u16> = bytes.chunks_exact(2).map(|value| u16::from_le_bytes([value[0], value[1]])).collect();
            paths.push(PathBuf::from(std::ffi::OsString::from_wide(&units)));
        }
        Ok(paths)
    }

    pub fn remove_recent_file(&mut self, path: &Path) -> Result<bool, StoreError> {
        Ok(self.conn.execute("DELETE FROM recent_files WHERE path=?1", [path_bytes(path)?])? != 0)
    }

    pub fn clear_recent_files(&mut self) -> Result<(), StoreError> {
        self.conn.execute("DELETE FROM recent_files", [])?;
        Ok(())
    }

    pub fn set_theme(&mut self, theme: Theme) -> Result<(), StoreError> {
        if self.conn.execute("UPDATE app_settings SET theme=?1 WHERE id=1", [theme.code()])? != 1 {
            return Err(StoreError::Invalid("theme setting is missing"));
        }
        Ok(())
    }

    pub fn status_visible(&self) -> Result<bool, StoreError> {
        Ok(self.conn.query_row("SELECT status_visible FROM app_settings WHERE id=1", [], |row| row.get(0))?)
    }

    pub fn set_status_visible(&mut self, visible: bool) -> Result<(), StoreError> {
        if self.conn.execute("UPDATE app_settings SET status_visible=?1 WHERE id=1", [visible])? != 1 {
            return Err(StoreError::Invalid("status bar setting is missing"));
        }
        Ok(())
    }

    pub fn font(&self) -> Result<EditorFont, StoreError> {
        let font = self.conn.query_row("SELECT font_family, font_size, font_weight, font_italic FROM app_settings WHERE id=1", [], |row| Ok(EditorFont {
            family: row.get(0)?, size_tenths: row.get(1)?, weight: row.get(2)?, italic: row.get(3)?,
        }))?;
        if font.is_valid() { Ok(font) } else { Err(StoreError::Invalid("invalid editor font setting")) }
    }

    pub fn set_font(&mut self, font: &EditorFont) -> Result<(), StoreError> {
        if !font.is_valid() { return Err(StoreError::Invalid("invalid editor font setting")); }
        if self.conn.execute("UPDATE app_settings SET font_family=?1, font_size=?2, font_weight=?3, font_italic=?4 WHERE id=1",
            params![font.family, font.size_tenths, font.weight, font.italic])? != 1 {
            return Err(StoreError::Invalid("font setting is missing"));
        }
        Ok(())
    }

    pub fn save_word_wrap(&mut self, id: &str, revision: &mut i64, enabled: bool) -> Result<(), StoreError> {
        let next = revision.checked_add(1).ok_or(StoreError::Invalid("window revision overflow"))?;
        if self.conn.execute("UPDATE windows SET word_wrap=?1, revision=?2 WHERE id=?3 AND revision=?4",
            params![enabled, next, id, *revision])? != 1 {
            return Err(StoreError::Conflict);
        }
        *revision = next;
        Ok(())
    }

    /// Save one complete window in a single transaction. A new window has
    /// revision 0; existing windows must carry the revision last read/saved.
    /// A stale writer never overwrites newer data.
    pub fn save_window(&mut self, window: &mut Window) -> Result<(), StoreError> {
        self.save_window_with_recent(window, None)
    }

    pub(crate) fn save_window_with_recent(&mut self, window: &mut Window, recent: Option<&Path>) -> Result<(), StoreError> {
        if window.id.is_empty()
            || window.tabs.is_empty()
            || window.active_tab >= window.tabs.len()
            || window.width <= 0
            || window.height <= 0
        {
            return Err(StoreError::Invalid("invalid window state"));
        }
        if window.tabs.iter().any(|t| t.id.is_empty()) {
            return Err(StoreError::Invalid("invalid tab state"));
        }
        let next = window
            .revision
            .checked_add(1)
            .ok_or(StoreError::Invalid("window revision overflow"))?;
        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        let current: Option<i64> = tx
            .query_row(
                "SELECT revision FROM windows WHERE id=?1",
                [&window.id],
                |r| r.get(0),
            )
            .optional()?;
        if current.unwrap_or(0) != window.revision {
            return Err(StoreError::Conflict);
        }
        tx.execute("INSERT INTO windows(id, revision, x, y, width, height, active_tab, word_wrap) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8) ON CONFLICT(id) DO UPDATE SET revision=excluded.revision, x=excluded.x, y=excluded.y, width=excluded.width, height=excluded.height, active_tab=excluded.active_tab, word_wrap=excluded.word_wrap", params![window.id, next, window.x, window.y, window.width, window.height, window.active_tab as i64, window.word_wrap])?;
        tx.execute("DELETE FROM tabs WHERE window_id=?1", [&window.id])?;
        {
            let mut insert = tx.prepare("INSERT INTO tabs(window_id, position, id, path, text, encoding, dirty, selection_start, selection_end, baseline, label) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11)")?;
            for (position, tab) in window.tabs.iter().enumerate() {
                let path = tab.path.as_ref().map(|p| {
                    p.as_os_str()
                        .encode_wide()
                        .flat_map(u16::to_le_bytes)
                        .collect::<Vec<_>>()
                });
                insert.execute(params![
                    window.id,
                    position as i64,
                    tab.id,
                    path,
                    tab.text,
                    encoding_code(tab.encoding),
                    tab.dirty,
                    tab.selection_start,
                    tab.selection_end,
                    tab.baseline.as_ref().map(|v| &v[..]),
                    tab.label
                ])?;
            }
        }
        if let Some(path) = recent { record_recent(&tx, path)?; }
        tx.commit()?;
        window.revision = next;
        Ok(())
    }

    /// Commit window geometry and selected tab without rewriting document text.
    pub fn save_window_metadata(
        &mut self,
        id: &str,
        revision: &mut i64,
        x: i32,
        y: i32,
        width: i32,
        height: i32,
        active_tab: usize,
    ) -> Result<(), StoreError> {
        if id.is_empty() || width <= 0 || height <= 0 {
            return Err(StoreError::Invalid("invalid window state"));
        }
        let active =
            i64::try_from(active_tab).map_err(|_| StoreError::Invalid("invalid active tab"))?;
        let next = revision
            .checked_add(1)
            .ok_or(StoreError::Invalid("window revision overflow"))?;
        let changed = self.conn.execute("UPDATE windows SET revision=?1, x=?2, y=?3, width=?4, height=?5, active_tab=?6 WHERE id=?7 AND revision=?8 AND EXISTS (SELECT 1 FROM tabs WHERE window_id=?7 AND position=?6)", params![next, x, y, width, height, active, id, *revision])?;
        if changed != 1 {
            return Err(StoreError::Conflict);
        }
        *revision = next;
        Ok(())
    }
    /// Commit an edit without rewriting the other tabs in the window. The
    /// version check and edit happen together or neither change is applied.
    pub fn save_tab(
        &mut self,
        window_id: &str,
        revision: &mut i64,
        tab: &Tab,
    ) -> Result<(), StoreError> {
        self.save_tab_with_recent(window_id, revision, tab, None)
    }

    pub(crate) fn save_tab_with_recent(
        &mut self,
        window_id: &str,
        revision: &mut i64,
        tab: &Tab,
        recent: Option<&Path>,
    ) -> Result<(), StoreError> {
        if tab.id.is_empty() {
            return Err(StoreError::Invalid("invalid tab state"));
        }
        let next = revision
            .checked_add(1)
            .ok_or(StoreError::Invalid("window revision overflow"))?;
        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        if tx.execute(
            "UPDATE windows SET revision=?1 WHERE id=?2 AND revision=?3",
            params![next, window_id, *revision],
        )? != 1
        {
            return Err(StoreError::Conflict);
        }
        let path = tab.path.as_ref().map(|p| {
            p.as_os_str()
                .encode_wide()
                .flat_map(u16::to_le_bytes)
                .collect::<Vec<_>>()
        });
        if tx.execute("UPDATE tabs SET path=?1, text=?2, encoding=?3, dirty=?4, selection_start=?5, selection_end=?6, baseline=?7, label=?8 WHERE window_id=?9 AND id=?10", params![path, tab.text, encoding_code(tab.encoding), tab.dirty, tab.selection_start, tab.selection_end, tab.baseline.as_ref().map(|v| &v[..]), tab.label, window_id, tab.id])? != 1 {
            return Err(StoreError::Invalid("tab is not part of the window"));
        }
        if let Some(path) = recent { record_recent(&tx, path)?; }
        tx.commit()?;
        *revision = next;
        Ok(())
    }

    /// Move the inactive tabs into new windows in one transaction. No text is
    /// copied or deleted, and a stale source revision rejects the entire split.
    pub fn split_window(&mut self, source: &Window, new_windows: &[Window]) -> Result<(), StoreError> {
        if source.tabs.len() < 2 || source.active_tab >= source.tabs.len()
            || new_windows.len() + 1 != source.tabs.len() {
            return Err(StoreError::Invalid("invalid split request"));
        }
        let moved: Vec<_> = source.tabs.iter().enumerate()
            .filter(|(i, _)| *i != source.active_tab).collect();
        for ((_, tab), window) in moved.iter().zip(new_windows) {
            if window.id.is_empty() || window.revision != 0 || window.active_tab != 0
                || window.width <= 0 || window.height <= 0
                || window.tabs.len() != 1 || window.tabs[0] != **tab {
                return Err(StoreError::Invalid("invalid split destination"));
            }
        }
        let next = source.revision.checked_add(1).ok_or(StoreError::Invalid("window revision overflow"))?;
        let tx = self.conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        if tx.execute("UPDATE windows SET revision=?1, active_tab=0 WHERE id=?2 AND revision=?3",
            params![next, source.id, source.revision])? != 1 {
            return Err(StoreError::Conflict);
        }
        for ((position, tab), window) in moved.into_iter().zip(new_windows) {
            tx.execute("INSERT INTO windows(id, revision, x, y, width, height, active_tab, word_wrap) VALUES (?1, 1, ?2, ?3, ?4, ?5, 0, ?6)",
                params![window.id, window.x, window.y, window.width, window.height, window.word_wrap])?;
            if tx.execute("UPDATE tabs SET window_id=?1, position=0 WHERE window_id=?2 AND position=?3 AND id=?4",
                params![window.id, source.id, position as i64, tab.id])? != 1 {
                return Err(StoreError::Conflict);
            }
        }
        if tx.execute("UPDATE tabs SET position=0 WHERE window_id=?1 AND position=?2 AND id=?3",
            params![source.id, source.active_tab as i64, source.tabs[source.active_tab].id])? != 1 {
            return Err(StoreError::Conflict);
        }
        tx.commit()?;
        Ok(())
    }

    /// Move one existing tab to a new window as one revision-checked transaction.
    pub fn detach_tab(&mut self, source: &Window, position: usize, destination: &Window, remaining_active: usize) -> Result<(), StoreError> {
        if source.tabs.len() < 2 || position >= source.tabs.len() || source.active_tab >= source.tabs.len()
            || remaining_active >= source.tabs.len() - 1 || destination.id.is_empty()
            || destination.revision != 0 || destination.active_tab != 0 || destination.width <= 0 || destination.height <= 0
            || destination.tabs.len() != 1 || destination.tabs[0] != source.tabs[position] {
            return Err(StoreError::Invalid("invalid tab detachment"));
        }
        let next = source.revision.checked_add(1).ok_or(StoreError::Invalid("window revision overflow"))?;
        let tx = self.conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        if tx.execute("UPDATE windows SET revision=?1, active_tab=?2 WHERE id=?3 AND revision=?4",
            params![next, remaining_active as i64, source.id, source.revision])? != 1 {
            return Err(StoreError::Conflict);
        }
        tx.execute("INSERT INTO windows(id, revision, x, y, width, height, active_tab, word_wrap) VALUES (?1, 1, ?2, ?3, ?4, ?5, 0, ?6)",
            params![destination.id, destination.x, destination.y, destination.width, destination.height, destination.word_wrap])?;
        if tx.execute("UPDATE tabs SET window_id=?1, position=0 WHERE window_id=?2 AND position=?3 AND id=?4",
            params![destination.id, source.id, position as i64, source.tabs[position].id])? != 1 {
            return Err(StoreError::Conflict);
        }
        for index in position + 1..source.tabs.len() {
            if tx.execute("UPDATE tabs SET position=?1 WHERE window_id=?2 AND position=?3 AND id=?4",
                params![(index - 1) as i64, source.id, index as i64, source.tabs[index].id])? != 1 {
                return Err(StoreError::Conflict);
            }
        }
        tx.commit()?;
        Ok(())
    }

    /// Transfer a tab between existing windows atomically; remove an empty source.
    pub fn transfer_tab(&mut self, source: &Window, position: usize, destination: &Window, insertion: usize, remaining_active: usize) -> Result<(), StoreError> {
        if source.id == destination.id || source.tabs.is_empty() || destination.tabs.is_empty()
            || position >= source.tabs.len() || source.active_tab >= source.tabs.len()
            || destination.active_tab >= destination.tabs.len() || insertion > destination.tabs.len()
            || (source.tabs.len() > 1 && remaining_active >= source.tabs.len() - 1) {
            return Err(StoreError::Invalid("invalid tab transfer"));
        }
        let source_next = source.revision.checked_add(1).ok_or(StoreError::Invalid("window revision overflow"))?;
        let destination_next = destination.revision.checked_add(1).ok_or(StoreError::Invalid("window revision overflow"))?;
        let tx = self.conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        if tx.execute("UPDATE windows SET revision=?1, active_tab=?2 WHERE id=?3 AND revision=?4",
            params![source_next, remaining_active as i64, source.id, source.revision])? != 1 {
            return Err(StoreError::Conflict);
        }
        if tx.execute("UPDATE windows SET revision=?1, active_tab=?2 WHERE id=?3 AND revision=?4",
            params![destination_next, insertion as i64, destination.id, destination.revision])? != 1 {
            return Err(StoreError::Conflict);
        }
        for index in (insertion..destination.tabs.len()).rev() {
            if tx.execute("UPDATE tabs SET position=?1 WHERE window_id=?2 AND position=?3 AND id=?4",
                params![(index + 1) as i64, destination.id, index as i64, destination.tabs[index].id])? != 1 {
                return Err(StoreError::Conflict);
            }
        }
        if tx.execute("UPDATE tabs SET window_id=?1, position=?2 WHERE window_id=?3 AND position=?4 AND id=?5",
            params![destination.id, insertion as i64, source.id, position as i64, source.tabs[position].id])? != 1 {
            return Err(StoreError::Conflict);
        }
        for index in position + 1..source.tabs.len() {
            if tx.execute("UPDATE tabs SET position=?1 WHERE window_id=?2 AND position=?3 AND id=?4",
                params![(index - 1) as i64, source.id, index as i64, source.tabs[index].id])? != 1 {
                return Err(StoreError::Conflict);
            }
        }
        if source.tabs.len() == 1 && tx.execute("DELETE FROM windows WHERE id=?1 AND revision=?2", params![source.id, source_next])? != 1 {
            return Err(StoreError::Conflict);
        }
        tx.commit()?;
        Ok(())
    }
    /// Delete only the version the caller has read. This operation is for an
    /// explicit close, never for a failed save or session startup.
    pub fn delete_window(&mut self, id: &str, revision: i64) -> Result<(), StoreError> {
        if self.conn.execute(
            "DELETE FROM windows WHERE id=?1 AND revision=?2",
            params![id, revision],
        )? != 1
        {
            return Err(StoreError::Conflict);
        }
        Ok(())
    }

    pub fn load(&self) -> Result<Vec<Window>, StoreError> {
        let mut stmt = self.conn.prepare(
            "SELECT id, revision, x, y, width, height, active_tab, word_wrap FROM windows ORDER BY rowid",
        )?;
        let mut rows = stmt.query([])?;
        let mut windows = Vec::new();
        while let Some(row) = rows.next()? {
            let id: String = row.get(0)?;
            let revision: i64 = row.get(1)?;
            let width: i32 = row.get(4)?;
            let height: i32 = row.get(5)?;
            if id.is_empty() || revision <= 0 || revision == i64::MAX || width <= 0 || height <= 0 {
                return Err(StoreError::Invalid("session has an invalid window state"));
            }
            let active: i64 = row.get(6)?;
            let mut ts = self.conn.prepare("SELECT position, id, path, text, encoding, dirty, selection_start, selection_end, baseline, label FROM tabs WHERE window_id=?1 ORDER BY position")?;
            let mut tab_rows = ts.query([&id])?;
            let mut tabs = Vec::new();
            while let Some(tab) = tab_rows.next()? {
                let position: i64 = tab.get(0)?;
                if position != tabs.len() as i64 {
                    return Err(StoreError::Invalid("session has an invalid tab order"));
                }
                let path: Option<Vec<u8>> = tab.get(2)?;
                let path = path
                    .map(|bytes| {
                        if bytes.len() % 2 != 0 {
                            return Err(StoreError::Invalid("session has an invalid path"));
                        }
                        let wide: Vec<u16> = bytes
                            .chunks_exact(2)
                            .map(|v| u16::from_le_bytes([v[0], v[1]]))
                            .collect();
                        Ok(PathBuf::from(std::ffi::OsString::from_wide(&wide)))
                    })
                    .transpose()?;
                let tab_id: String = tab.get(1)?;
                if tab_id.is_empty() { return Err(StoreError::Invalid("session has an invalid tab state")); }
                tabs.push(Tab {
                    id: tab_id,
                    path,
                    text: tab.get(3)?,
                    encoding: decode_encoding(tab.get(4)?)?,
                    dirty: tab.get(5)?,
                    baseline: tab
                        .get::<_, Option<Vec<u8>>>(8)?
                        .map(|v| {
                            v.try_into().map_err(|_| {
                                StoreError::Invalid("session has an invalid file hash")
                            })
                        })
                        .transpose()?,
                    label: tab.get(9)?,
                    selection_start: tab.get(6)?,
                    selection_end: tab.get(7)?,
                });
            }
            let active_tab = usize::try_from(active)
                .map_err(|_| StoreError::Invalid("session has an invalid active tab"))?;
            if tabs.is_empty() || active_tab >= tabs.len() {
                return Err(StoreError::Invalid("session has an invalid active tab"));
            }
            windows.push(Window {
                id,
                revision,
                x: row.get(2)?,
                y: row.get(3)?,
                width,
                height,
                active_tab,
                word_wrap: row.get(7)?,
                tabs,
            });
        }
        Ok(windows)
    }
}

fn path_bytes(path: &Path) -> Result<Vec<u8>, StoreError> {
    let bytes: Vec<u8> = path.as_os_str().encode_wide().flat_map(u16::to_le_bytes).collect();
    if bytes.is_empty() { return Err(StoreError::Invalid("recent file path is empty")); }
    Ok(bytes)
}

fn record_recent(tx: &rusqlite::Transaction<'_>, path: &Path) -> Result<(), StoreError> {
    let current: i64 = tx.query_row("SELECT COALESCE(MAX(last_used), 0) FROM recent_files", [], |row| row.get(0))?;
    let next = current.checked_add(1).ok_or(StoreError::Invalid("recent file order overflow"))?;
    tx.execute("INSERT INTO recent_files(path, last_used) VALUES(?1, ?2) ON CONFLICT(path) DO UPDATE SET last_used=excluded.last_used", params![path_bytes(path)?, next])?;
    Ok(())
}

fn encoding_code(encoding: Encoding) -> i64 {
    match encoding {
        Encoding::Utf8 => 0,
        Encoding::Utf8Bom => 1,
        Encoding::Utf16Le => 2,
        Encoding::Utf16Be => 3,
    }
}

fn decode_encoding(code: i64) -> Result<Encoding, StoreError> {
    match code {
        0 => Ok(Encoding::Utf8),
        1 => Ok(Encoding::Utf8Bom),
        2 => Ok(Encoding::Utf16Le),
        3 => Ok(Encoding::Utf16Be),
        _ => Err(StoreError::Invalid("session has an unsupported encoding")),
    }
}

// Concurrent first-open can return SQLITE_BUSY while changing journal modes
// even with a busy handler. Retry only that result, with a bounded deadline.
fn enable_wal(conn: &Connection) -> Result<(), StoreError> {
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        match conn.query_row("PRAGMA journal_mode=WAL", [], |row| row.get::<_, String>(0)) {
            Ok(mode) if mode.eq_ignore_ascii_case("wal") => return Ok(()),
            Ok(_) => return Err(StoreError::Invalid("session database cannot enable WAL")),
            Err(error)
                if matches!(&error, rusqlite::Error::SqliteFailure(code, _) if code.code == rusqlite::ErrorCode::DatabaseBusy)
                    && Instant::now() < deadline =>
            {
                std::thread::sleep(Duration::from_millis(10));
            }
            Err(error) => return Err(error.into()),
        }
    }
}
