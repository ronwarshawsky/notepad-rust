//! Session operations shared by the native editor and startup recovery.
use crate::{
    font::EditorFont, text_file::Encoding,
    theme::Theme,
    workspace::{AllTabsSettings, Store, StoreError, Tab, Window},
};
use std::{error::Error, fmt, path::Path};
use windows::Win32::Security::Cryptography::{BCRYPT_USE_SYSTEM_PREFERRED_RNG, BCryptGenRandom};

#[derive(Debug)]
pub enum EditorError {
    Store(StoreError),
    File(std::io::Error),
    Save(crate::file_save::SaveError),
    NoFilePath,
    NoBaseline,
    SessionAfterSave {
        error: StoreError,
        warning: Option<String>,
    },
    UnsupportedText,
    WindowNotFound,
    TabNotFound,
    UnsavedChanges,
    IdGenerationFailed,
}
impl fmt::Display for EditorError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Store(error) => error.fmt(f),
            Self::File(error) => write!(f, "could not open the file: {error}"),
            Self::Save(error) => write!(f, "could not save the file: {error}"),
            Self::NoFilePath => f.write_str("choose a file name with Save As"),
            Self::NoBaseline => f.write_str(
                "the original file version is unknown; use Save As and confirm replacement",
            ),
            Self::SessionAfterSave { error, warning } => write!(
                f,
                "the file was saved, but its session state could not be updated: {error}. {}",
                warning
                    .as_deref()
                    .unwrap_or("The tab remains marked unsaved.")
            ),
            Self::UnsupportedText => f.write_str(
                "the file contains a NUL character that this editor cannot display safely",
            ),
            Self::WindowNotFound => f.write_str("window no longer exists"),
            Self::TabNotFound => f.write_str("tab no longer exists"),
            Self::UnsavedChanges => f.write_str("closing would discard unsaved changes"),
            Self::IdGenerationFailed => {
                f.write_str("Windows could not generate a session identifier")
            }
        }
    }
}
impl Error for EditorError {}
impl From<StoreError> for EditorError {
    fn from(error: StoreError) -> Self {
        Self::Store(error)
    }
}

pub struct Editor {
    store: Store,
    windows: Vec<Window>,
    theme: Theme,
    status_visible: bool,
    font: EditorFont,
}
impl Editor {
    /// Open the database and recover every stored window; no record is changed
    /// or discarded during startup.
    pub fn open(path: &Path) -> Result<Self, EditorError> {
        let store = Store::open(path)?;
        let windows = store.load()?;
        let theme = store.theme()?;
        let status_visible = store.status_visible()?;
        let font = store.font()?;
        Ok(Self { store, windows, theme, status_visible, font })
    }
    pub fn theme(&self) -> Theme { self.theme }
    /// The native edit control cannot safely render embedded NUL characters.
    pub fn validate_for_display(&self) -> Result<(), EditorError> {
        if self.windows.iter().any(|window| window.tabs.iter().any(|tab| tab.text.contains('\0'))) {
            return Err(EditorError::UnsupportedText);
        }
        Ok(())
    }
    pub fn resident_enabled(&self) -> Result<bool, EditorError> { Ok(self.store.resident_enabled()?) }
    pub fn set_resident_enabled(&mut self, enabled: bool) -> Result<(), EditorError> { Ok(self.store.set_resident_enabled(enabled)?) }
    pub fn all_tabs_settings(&self) -> Result<AllTabsSettings, EditorError> { Ok(self.store.all_tabs_settings()?) }
    pub fn set_all_tabs_settings(&mut self, settings: AllTabsSettings) -> Result<(), EditorError> { Ok(self.store.set_all_tabs_settings(settings)?) }
    pub fn set_theme(&mut self, theme: Theme) -> Result<(), EditorError> {
        self.store.set_theme(theme)?;
        self.theme = theme;
        Ok(())
    }
    pub fn status_visible(&self) -> bool { self.status_visible }
    pub fn font(&self) -> &EditorFont { &self.font }
    pub fn set_font(&mut self, font: EditorFont) -> Result<(), EditorError> {
        self.store.set_font(&font)?;
        self.font = font;
        Ok(())
    }
    pub fn set_status_visible(&mut self, visible: bool) -> Result<(), EditorError> {
        self.store.set_status_visible(visible)?;
        self.status_visible = visible;
        Ok(())
    }
    pub fn set_word_wrap(&mut self, id: &str, enabled: bool) -> Result<(), EditorError> {
        let index = self.index(id)?;
        let window = &mut self.windows[index];
        if window.word_wrap != enabled {
            self.store.save_word_wrap(&window.id, &mut window.revision, enabled)?;
            window.word_wrap = enabled;
        }
        Ok(())
    }
    pub(crate) fn import_window(&mut self, window: &mut Window) -> Result<(), EditorError> {
        self.store.save_window(window)?;
        self.windows.push(window.clone());
        Ok(())
    }
    pub fn windows(&self) -> &[Window] {
        &self.windows
    }

    pub fn recent_files(&self) -> Result<Vec<std::path::PathBuf>, EditorError> { Ok(self.store.recent_files()?) }
    pub fn remove_recent_file(&mut self, path: &Path) -> Result<bool, EditorError> { Ok(self.store.remove_recent_file(path)?) }
    pub fn clear_recent_files(&mut self) -> Result<(), EditorError> { Ok(self.store.clear_recent_files()?) }

    /// Keep the active tab in the existing window and move each other tab to
    /// a new window, preserving their identities, contents and file baselines.
    pub fn split_tabs(&mut self, window_id: &str) -> Result<Vec<String>, EditorError> {
        let index = self.index(window_id)?;
        let source = &self.windows[index];
        if source.tabs.len() < 2 {
            return Ok(Vec::new());
        }
        let mut destinations = Vec::with_capacity(source.tabs.len() - 1);
        for (position, tab) in source.tabs.iter().enumerate() {
            if position == source.active_tab { continue; }
            destinations.push(Window {
                id: new_id()?, revision: 0,
                x: source.x, y: source.y, width: source.width, height: source.height,
                active_tab: 0, word_wrap: source.word_wrap, tabs: vec![tab.clone()],
            });
        }
        self.store.split_window(source, &destinations)?;
        let retained = self.windows[index].tabs[self.windows[index].active_tab].clone();
        self.windows[index].tabs = vec![retained];
        self.windows[index].active_tab = 0;
        self.windows[index].revision += 1;
        let ids = destinations.iter().map(|window| window.id.clone()).collect();
        for mut window in destinations {
            window.revision = 1;
            self.windows.push(window);
        }
        Ok(ids)
    }

    pub fn new_window(&mut self) -> Result<&Window, EditorError> {
        let mut window = Window {
            id: new_id()?,
            revision: 0,
            x: 100,
            y: 100,
            width: 900,
            height: 700,
            active_tab: 0,
            word_wrap: false,
            tabs: vec![new_tab()?],
        };
        self.store.save_window(&mut window)?;
        self.windows.push(window);
        Ok(self.windows.last().expect("window was just inserted"))
    }

    pub fn add_tab(&mut self, window_id: &str) -> Result<&Tab, EditorError> {
        let index = self.index(window_id)?;
        let mut window = self.windows[index].clone();
        window.tabs.push(new_tab()?);
        window.active_tab = window.tabs.len() - 1;
        self.store.save_window(&mut window)?;
        self.windows[index] = window;
        Ok(self.windows[index]
            .tabs
            .last()
            .expect("tab was just inserted"))
    }

    /// Move a tab within one window while preserving the selected tab identity.
    pub fn reorder_tab(&mut self, window_id: &str, tab_id: &str, destination: usize) -> Result<(), EditorError> {
        let index = self.index(window_id)?;
        let mut window = self.windows[index].clone();
        let source = window.tabs.iter().position(|tab| tab.id == tab_id).ok_or(EditorError::TabNotFound)?;
        if destination >= window.tabs.len() { return Err(EditorError::TabNotFound); }
        if source == destination { return Ok(()); }
        let selected = window.tabs[window.active_tab].id.clone();
        let tab = window.tabs.remove(source);
        window.tabs.insert(destination, tab);
        window.active_tab = window.tabs.iter().position(|tab| tab.id == selected).ok_or(EditorError::TabNotFound)?;
        self.store.save_window(&mut window)?;
        self.windows[index] = window;
        Ok(())
    }

    /// Detach a tab into a new window without rewriting its contents.
    pub fn detach_tab(&mut self, window_id: &str, tab_id: &str, x: i32, y: i32) -> Result<Option<String>, EditorError> {
        let index = self.index(window_id)?;
        let source = &self.windows[index];
        let position = source.tabs.iter().position(|tab| tab.id == tab_id).ok_or(EditorError::TabNotFound)?;
        if source.tabs.len() < 2 { return Ok(None); }
        let selected = &source.tabs[source.active_tab].id;
        let remaining_active = if selected == tab_id { position.min(source.tabs.len() - 2) }
            else if source.active_tab > position { source.active_tab - 1 }
            else { source.active_tab };
        let mut destination = Window {
            id: new_id()?, revision: 0, x, y, width: source.width, height: source.height,
            active_tab: 0, word_wrap: source.word_wrap, tabs: vec![source.tabs[position].clone()],
        };
        self.store.detach_tab(source, position, &destination, remaining_active)?;
        self.windows[index].tabs.remove(position);
        self.windows[index].active_tab = remaining_active;
        self.windows[index].revision += 1;
        destination.revision = 1;
        let id = destination.id.clone();
        self.windows.push(destination);
        Ok(Some(id))
    }

    /// Transfer a tab into another existing window; return whether the source closed.
    pub fn transfer_tab(&mut self, source_id: &str, tab_id: &str, destination_id: &str, insertion: usize) -> Result<bool, EditorError> {
        let source_index = self.index(source_id)?;
        let destination_index = self.index(destination_id)?;
        if source_index == destination_index { return Err(EditorError::WindowNotFound); }
        let source = &self.windows[source_index];
        let destination = &self.windows[destination_index];
        let position = source.tabs.iter().position(|tab| tab.id == tab_id).ok_or(EditorError::TabNotFound)?;
        if insertion > destination.tabs.len() { return Err(EditorError::TabNotFound); }
        let remaining_active = if source.tabs.len() == 1 { 0 }
            else if source.active_tab == position { position.min(source.tabs.len() - 2) }
            else if source.active_tab > position { source.active_tab - 1 }
            else { source.active_tab };
        self.store.transfer_tab(source, position, destination, insertion, remaining_active)?;
        let moved = self.windows[source_index].tabs.remove(position);
        let source_closed = self.windows[source_index].tabs.is_empty();
        if source_closed { self.windows.remove(source_index); }
        else {
            self.windows[source_index].active_tab = remaining_active;
            self.windows[source_index].revision += 1;
        }
        let destination_index = self.index(destination_id)?;
        self.windows[destination_index].tabs.insert(insertion, moved);
        self.windows[destination_index].active_tab = insertion;
        self.windows[destination_index].revision += 1;
        Ok(source_closed)
    }

    /// Open a real file in a new tab without changing the source file. An
    /// unsupported encoding or embedded NUL is reported before session writes.
    pub fn open_file(&mut self, window_id: &str, path: &Path) -> Result<&Tab, EditorError> {
        let index = self.index(window_id)?;
        let bytes = std::fs::read(path).map_err(EditorError::File)?;
        let file = crate::text_file::TextFile::decode(&bytes).map_err(EditorError::File)?;
        let baseline = crate::source_file::sha256(&bytes)
            .map_err(|error| EditorError::File(std::io::Error::other(error)))?;
        if file.text.contains('\0') {
            return Err(EditorError::UnsupportedText);
        }
        let (text, dirty, selection) = if crate::text_file::is_log_file(&file.text) {
            let timestamp = crate::datetime::local_datetime()
                .map_err(|error| EditorError::File(std::io::Error::other(error)))?;
            let text = crate::text_file::append_log_timestamp(&file.text, &timestamp);
            let end = u32::try_from(text.encode_utf16().count())
                .map_err(|_| EditorError::File(std::io::Error::other("the log is too large for the editor")))?;
            (text, true, end)
        } else { (file.text, false, 0) };
        let mut window = self.windows[index].clone();
        window.tabs.push(Tab {
            id: new_id()?,
            path: Some(path.to_path_buf()),
            text,
            encoding: file.encoding,
            dirty,
            baseline: Some(baseline),
            label: None,
            selection_start: selection,
            selection_end: selection,
        });
        window.active_tab = window.tabs.len() - 1;
        self.store.save_window_with_recent(&mut window, Some(path))?;
        self.windows[index] = window;
        Ok(self.windows[index]
            .tabs
            .last()
            .expect("tab was just inserted"))
    }
    pub fn select_tab(&mut self, window_id: &str, tab_id: &str) -> Result<(), EditorError> {
        let index = self.index(window_id)?;
        let window = &mut self.windows[index];
        let active = window
            .tabs
            .iter()
            .position(|tab| tab.id == tab_id)
            .ok_or(EditorError::TabNotFound)?;
        if active == window.active_tab {
            return Ok(());
        }
        self.store.save_window_metadata(
            &window.id,
            &mut window.revision,
            window.x,
            window.y,
            window.width,
            window.height,
            active,
        )?;
        window.active_tab = active;
        Ok(())
    }

    /// Preserve the restored position and size after a user moves or resizes a window.
    pub fn set_bounds(
        &mut self,
        window_id: &str,
        x: i32,
        y: i32,
        width: i32,
        height: i32,
    ) -> Result<(), EditorError> {
        let index = self.index(window_id)?;
        let window = &mut self.windows[index];
        if (window.x, window.y, window.width, window.height) == (x, y, width, height) {
            return Ok(());
        }
        self.store.save_window_metadata(
            &window.id,
            &mut window.revision,
            x,
            y,
            width,
            height,
            window.active_tab,
        )?;
        (window.x, window.y, window.width, window.height) = (x, y, width, height);
        Ok(())
    }
    /// Change the output encoding as part of the tab's unsaved state.
    pub fn set_encoding(
        &mut self,
        window_id: &str,
        tab_id: &str,
        encoding: Encoding,
    ) -> Result<(), EditorError> {
        let index = self.index(window_id)?;
        let tab_index = self.windows[index]
            .tabs
            .iter()
            .position(|tab| tab.id == tab_id)
            .ok_or(EditorError::TabNotFound)?;
        let mut tab = self.windows[index].tabs[tab_index].clone();
        if tab.encoding == encoding {
            return Ok(());
        }
        tab.encoding = encoding;
        tab.dirty = true;
        self.store
            .save_tab(window_id, &mut self.windows[index].revision, &tab)?;
        self.windows[index].tabs[tab_index] = tab;
        Ok(())
    }
    pub fn set_selection(
        &mut self,
        window_id: &str,
        tab_id: &str,
        start: u32,
        end: u32,
    ) -> Result<(), EditorError> {
        let index = self.index(window_id)?;
        let tab_index = self.windows[index]
            .tabs
            .iter()
            .position(|tab| tab.id == tab_id)
            .ok_or(EditorError::TabNotFound)?;
        let mut tab = self.windows[index].tabs[tab_index].clone();
        if (tab.selection_start, tab.selection_end) == (start, end) {
            return Ok(());
        }
        tab.selection_start = start;
        tab.selection_end = end;
        self.store
            .save_tab(window_id, &mut self.windows[index].revision, &tab)?;
        self.windows[index].tabs[tab_index] = tab;
        Ok(())
    }
    /// An edit is accepted only after the complete changed tab has committed.
    /// On an error the caller must retain the text it supplied and retry or
    /// display the failure; the previously committed state remains untouched.
    pub fn edit(
        &mut self,
        window_id: &str,
        tab_id: &str,
        text: String,
        selection_start: u32,
        selection_end: u32,
    ) -> Result<(), EditorError> {
        let index = self.index(window_id)?;
        let tab_index = self.windows[index]
            .tabs
            .iter()
            .position(|tab| tab.id == tab_id)
            .ok_or(EditorError::TabNotFound)?;
        let mut tab = self.windows[index].tabs[tab_index].clone();
        tab.text = text;
        tab.selection_start = selection_start;
        tab.selection_end = selection_end;
        tab.dirty = true;
        self.store
            .save_tab(window_id, &mut self.windows[index].revision, &tab)?;
        self.windows[index].tabs[tab_index] = tab;
        Ok(())
    }

    /// Clear the modified marker only when the current encoded bytes exactly
    /// match the baseline captured when this file was opened or last saved.
    pub fn mark_clean_if_matches_saved(&mut self, window_id: &str, tab_id: &str) -> Result<bool, EditorError> {
        let index = self.index(window_id)?;
        let tab_index = self.windows[index].tabs.iter().position(|tab| tab.id == tab_id).ok_or(EditorError::TabNotFound)?;
        let mut tab = self.windows[index].tabs[tab_index].clone();
        let Some(baseline) = tab.baseline.filter(|_| tab.path.is_some() && tab.dirty) else { return Ok(false); };
        let bytes = crate::text_file::TextFile { text: tab.text.clone(), encoding: tab.encoding }.encode();
        let hash = crate::source_file::sha256(&bytes).map_err(|error| EditorError::File(std::io::Error::other(error)))?;
        if hash != baseline { return Ok(false); }
        tab.dirty = false;
        self.store.save_tab(window_id, &mut self.windows[index].revision, &tab)?;
        self.windows[index].tabs[tab_index] = tab;
        Ok(true)
    }

    /// Save a tab to its existing path only when the file still matches the
    /// bytes originally opened or last saved.
    pub fn save(&mut self, window_id: &str, tab_id: &str) -> Result<Option<String>, EditorError> {
        let index = self.index(window_id)?;
        let tab_index = self.windows[index]
            .tabs
            .iter()
            .position(|tab| tab.id == tab_id)
            .ok_or(EditorError::TabNotFound)?;
        let tab = &self.windows[index].tabs[tab_index];
        let path = tab.path.clone().ok_or(EditorError::NoFilePath)?;
        if !tab.dirty {
            return Ok(None);
        }
        let baseline = tab.baseline.ok_or(EditorError::NoBaseline)?;
        let bytes = crate::text_file::TextFile {
            text: tab.text.clone(),
            encoding: tab.encoding,
        }
        .encode();
        let outcome = crate::file_save::replace_existing(&path, &bytes, Some(baseline))
            .map_err(EditorError::Save)?;
        self.record_saved(index, tab_index, path, outcome)
    }

    /// Save As publishes a new file unless the caller explicitly confirmed
    /// overwriting the selected existing path.
    pub fn save_as(
        &mut self,
        window_id: &str,
        tab_id: &str,
        path: &Path,
        overwrite_confirmed: bool,
    ) -> Result<Option<String>, EditorError> {
        let index = self.index(window_id)?;
        let tab_index = self.windows[index]
            .tabs
            .iter()
            .position(|tab| tab.id == tab_id)
            .ok_or(EditorError::TabNotFound)?;
        let tab = &self.windows[index].tabs[tab_index];
        let bytes = crate::text_file::TextFile {
            text: tab.text.clone(),
            encoding: tab.encoding,
        }
        .encode();
        let outcome = if overwrite_confirmed {
            crate::file_save::replace_existing(path, &bytes, None)
        } else {
            crate::file_save::create_new(path, &bytes)
        }
        .map_err(EditorError::Save)?;
        self.record_saved(index, tab_index, path.to_path_buf(), outcome)
    }

    fn record_saved(
        &mut self,
        index: usize,
        tab_index: usize,
        path: std::path::PathBuf,
        outcome: crate::file_save::SaveOutcome,
    ) -> Result<Option<String>, EditorError> {
        let mut tab = self.windows[index].tabs[tab_index].clone();
        tab.path = Some(path);
        tab.label = None;
        tab.baseline = Some(outcome.digest);
        tab.dirty = false;
        let window = &mut self.windows[index];
        if let Err(error) = self.store.save_tab_with_recent(&window.id, &mut window.revision, &tab, tab.path.as_deref()) {
            return Err(EditorError::SessionAfterSave {
                error,
                warning: outcome.warning,
            });
        }
        self.windows[index].tabs[tab_index] = tab;
        Ok(outcome.warning)
    }
    /// Closing the last tab closes its window. Unsaved text requires an
    /// explicit discard decision; process shutdown itself does not call this.
    pub fn close_tab(
        &mut self,
        window_id: &str,
        tab_id: &str,
        discard_unsaved: bool,
    ) -> Result<(), EditorError> {
        let index = self.index(window_id)?;
        let mut window = self.windows[index].clone();
        let tab_index = window
            .tabs
            .iter()
            .position(|tab| tab.id == tab_id)
            .ok_or(EditorError::TabNotFound)?;
        if window.tabs[tab_index].dirty && !discard_unsaved {
            return Err(EditorError::UnsavedChanges);
        }
        if window.tabs.len() == 1 {
            self.store.delete_window(&window.id, window.revision)?;
            self.windows.remove(index);
        } else {
            window.tabs.remove(tab_index);
            if window.active_tab > tab_index {
                window.active_tab -= 1;
            } else if window.active_tab == tab_index {
                window.active_tab = tab_index.min(window.tabs.len() - 1);
            }
            self.store.save_window(&mut window)?;
            self.windows[index] = window;
        }
        Ok(())
    }

    fn index(&self, window_id: &str) -> Result<usize, EditorError> {
        self.windows
            .iter()
            .position(|window| window.id == window_id)
            .ok_or(EditorError::WindowNotFound)
    }
}
fn new_tab() -> Result<Tab, EditorError> {
    Ok(Tab {
        id: new_id()?,
        path: None,
        text: String::new(),
        encoding: Encoding::Utf8,
        dirty: false,
        baseline: None,
        label: None,
        selection_start: 0,
        selection_end: 0,
    })
}
pub(crate) fn new_id() -> Result<String, EditorError> {
    let mut bytes = [0u8; 16];
    let result = unsafe { BCryptGenRandom(None, &mut bytes, BCRYPT_USE_SYSTEM_PREFERRED_RNG) };
    if result.0 < 0 {
        return Err(EditorError::IdGenerationFailed);
    }
    bytes[6] = (bytes[6] & 0x0f) | 0x40;
    bytes[8] = (bytes[8] & 0x3f) | 0x80;
    Ok(format!(
        "{:02x}{:02x}{:02x}{:02x}-{:02x}{:02x}-{:02x}{:02x}-{:02x}{:02x}-{:02x}{:02x}{:02x}{:02x}{:02x}{:02x}",
        bytes[0],
        bytes[1],
        bytes[2],
        bytes[3],
        bytes[4],
        bytes[5],
        bytes[6],
        bytes[7],
        bytes[8],
        bytes[9],
        bytes[10],
        bytes[11],
        bytes[12],
        bytes[13],
        bytes[14],
        bytes[15]
    ))
}
