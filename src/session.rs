use crate::cache::{self, CacheScan};
use crate::window_state::{self, WindowState};
use std::collections::{BTreeMap, HashMap};
use std::fs;
use std::io;
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TabReference {
    Cached { record_index: usize },
    EmptyExcluded,
    Unreadable { failure_index: usize },
    Missing,
    HistoricalBackup { candidate_indices: Vec<usize> },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RecoveredWindow {
    pub id: String,
    pub state: WindowState,
    pub tabs: Vec<TabReference>,
}

#[derive(Debug)]
pub struct WindowFailure {
    pub path: PathBuf,
    pub message: String,
}

#[derive(Debug)]
pub struct SessionSnapshot {
    pub cache: CacheScan,
    pub windows: Vec<RecoveredWindow>,
    pub window_failures: Vec<WindowFailure>,
    pub empty_window_slots: usize,
    pub historical_backups: Vec<crate::backup::BackupCandidate>,
    pub backup_failures: Vec<crate::backup::BackupFailure>,
}

/// Read the current session without mutating Notepad. Each valid window slot is
/// checked independently. A conflicted or unreadable slot is reported, not silently
/// treated as a complete reconstruction. Notepad can change files during the scan.
pub fn scan(local_state: &Path) -> io::Result<SessionSnapshot> {
    let cache = cache::scan(&local_state.join("TabState"))?;
    let mut groups = BTreeMap::<String, Vec<(PathBuf, WindowState)>>::new();
    let mut window_failures = Vec::new();
    let mut blocked_windows = std::collections::HashSet::new();
    let mut empty_window_slots = 0usize;
    for entry in fs::read_dir(local_state.join("WindowState"))? {
        let entry = entry?;
        let name = entry.file_name();
        let Some(name) = name.to_str() else { continue };
        let Some((id, _slot)) = window_slot_name(name) else { continue };
        let path = entry.path();
        let data = match fs::read(&path) {
            Ok(data) => data,
            Err(error) => {
                blocked_windows.insert(id.to_ascii_lowercase());
                window_failures.push(WindowFailure { path, message: error.to_string() });
                continue;
            }
        };
        if data.is_empty() { empty_window_slots += 1; continue }
        match window_state::parse(&data) {
            Ok(state) => groups.entry(id.to_ascii_lowercase()).or_default().push((path, state)),
            Err(error) => {
                blocked_windows.insert(id.to_ascii_lowercase());
                window_failures.push(WindowFailure { path, message: error.to_string() });
            },
        }
    }

    let mut records = HashMap::<String, usize>::new();
    for (index, record) in cache.records.iter().enumerate() {
        if let Some(id) = primary_id(&record.path) { records.insert(id, index); }
    }
    let mut failures = HashMap::<String, usize>::new();
    for (index, failure) in cache.failures.iter().enumerate() {
        if let Some(id) = primary_id(&failure.path) { failures.insert(id, index); }
    }
    let empty = cache.excluded_empty_paths.iter().chain(cache.zero_length_paths.iter()).filter_map(|path| primary_id(path))
        .collect::<std::collections::HashSet<_>>();

    let mut windows = Vec::new();
    for (id, mut slots) in groups {
        if blocked_windows.contains(&id) { continue }
        slots.sort_by_key(|(_, state)| state.sequence);
        let Some((selected_path, state)) = slots.pop() else { continue };
        if let Some((_, previous)) = slots.last() {
            if previous.sequence == state.sequence && previous != &state {
                window_failures.push(WindowFailure { path: selected_path,
                    message: "window slots have the same sequence but different states".into() });
                continue;
            }
        }
        let tabs = state.tab_ids.iter().map(|id| {
            let id = window_state::format_tab_id(id);
            if let Some(index) = records.get(&id) {
                TabReference::Cached { record_index: *index }
            } else if empty.contains(&id) {
                TabReference::EmptyExcluded
            } else if let Some(index) = failures.get(&id) {
                TabReference::Unreadable { failure_index: *index }
            } else {
                TabReference::Missing
            }
        }).collect();
        windows.push(RecoveredWindow { id, state, tabs });
    }
    Ok(SessionSnapshot { cache, windows, window_failures, empty_window_slots, historical_backups: Vec::new(), backup_failures: Vec::new() })
}

/// Additionally locate checksum-verified historical backups for missing tab
/// records. Candidates remain explicitly labeled and are never applied.
pub fn scan_with_backups(local_state: &Path, backup_root: &Path) -> io::Result<SessionSnapshot> {
    let mut snapshot = scan(local_state)?;
    let mut by_tab = HashMap::<String, Vec<usize>>::new();
    for window in &mut snapshot.windows {
        for (id, reference) in window.state.tab_ids.iter().zip(&mut window.tabs) {
            if !matches!(reference, TabReference::Missing) { continue }
            let id = window_state::format_tab_id(id);
            let indices = if let Some(existing) = by_tab.get(&id) {
                existing.clone()
            } else {
                let mut indices = Vec::new();
                match crate::backup::scan(backup_root, &id) {
                    Ok(result) => {
                        for candidate in result.candidates {
                            indices.push(snapshot.historical_backups.len());
                            snapshot.historical_backups.push(candidate);
                        }
                        snapshot.backup_failures.extend(result.failures);
                    }
                    Err(error) => snapshot.backup_failures.push(crate::backup::BackupFailure {
                        path: backup_root.join(&id), message: error.to_string()
                    }),
                }
                by_tab.insert(id, indices.clone());
                indices
            };
            if !indices.is_empty() {
                *reference = TabReference::HistoricalBackup { candidate_indices: indices };
            }
        }
    }
    Ok(snapshot)
}
fn primary_id(path: &Path) -> Option<String> {
    let name = path.file_name()?.to_str()?;
    if !cache::is_primary_name(name) { return None }
    Some(name.strip_suffix(".bin")?.to_ascii_lowercase())
}

fn window_slot_name(name: &str) -> Option<(&str, u8)> {
    if name.len() != 42 || !name.is_ascii() { return None }
    let id = &name[..36];
    if !cache::is_primary_name(&format!("{id}.bin")) { return None }
    let slot = match &name[36..] { ".0.bin" => 0, ".1.bin" => 1, _ => return None };
    Some((id, slot))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    #[ntest::timeout(2000)]
    fn accepts_only_guid_window_slot_names() {
        assert_eq!(window_slot_name("aaaaaaaa-aaaa-aaaa-aaaa-aaaaaaaaaaaa.0.bin").unwrap().1, 0);
        assert_eq!(window_slot_name("aaaaaaaa-aaaa-aaaa-aaaa-aaaaaaaaaaaa.1.bin").unwrap().1, 1);
        assert!(window_slot_name("aaaaaaaa-aaaa-aaaa-aaaa-aaaaaaaaaaaa.2.bin").is_none());
        assert!(window_slot_name("aaaaaaaa-aaaa-aaaa-aaaa-aaaaaaaaaaaa.bin").is_none());
    }
}