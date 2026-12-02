use rust_notepad::session::{self, TabReference};
use std::path::PathBuf;

#[test]
#[ntest::timeout(120000)]
fn every_stored_window_tab_can_be_resolved_from_installed_notepad_cache() {
    let root = PathBuf::from(std::env::var_os("LOCALAPPDATA").expect("LOCALAPPDATA is required"))
        .join("Packages/Microsoft.WindowsNotepad_8wekyb3d8bbwe/LocalState");
    let session = session::scan(&root).expect("cannot read Notepad LocalState");
    let mut cached=0usize;
    let mut empty=0usize;
    let mut unreadable=0usize;
    let mut missing=0usize;
    let mut missing_with = std::collections::BTreeMap::<String, usize>::new();
    for window in &session.windows {
        for (id, tab) in window.state.tab_ids.iter().zip(&window.tabs) {
            if matches!(tab, TabReference::Missing) {
                let id = rust_notepad::window_state::format_tab_id(id);
                if let Some(appdata) = std::env::var_os("APPDATA") {
                    let backup = PathBuf::from(appdata).join("NotepadManager/Backups").join(&id);
                    if let Ok(entries) = std::fs::read_dir(backup) {
                        let mut raw = false;
                        let mut text = false;
                        for entry in entries.flatten() {
                            let path = entry.path();
                            raw |= path.extension().is_some_and(|ext| ext == "bin");
                            text |= path.extension().is_some_and(|ext| ext == "txt");
                        }
                        if raw { *missing_with.entry("manager backup raw".into()).or_default() += 1; }
                        if text { *missing_with.entry("manager backup text".into()).or_default() += 1; }
                    }
                }
                for suffix in [".bin.tmp", ".bin.bak", ".0.bin", ".1.bin"] {
                    let path = root.join("TabState").join(format!("{id}{suffix}"));
                    if let Ok(metadata) = std::fs::metadata(path) {
                        let key = format!("{suffix} {}", if metadata.len() == 0 { "empty" } else { "nonempty" });
                        *missing_with.entry(key).or_default() += 1;
                    }
                }
            }
            match tab {
                TabReference::Cached { .. } => cached += 1,
                TabReference::EmptyExcluded => empty += 1,
                TabReference::Unreadable { .. } => unreadable += 1,
                TabReference::Missing => missing += 1,
                TabReference::HistoricalBackup { .. } => panic!("plain cache scan must not load backups"),
            }
        }
    }
    println!("Windows: {}; cached tabs: {cached}; excluded empty: {empty}; unreadable: {unreadable}; missing: {missing}; window errors: {}; primary errors: {}",
        session.windows.len(),session.window_failures.len(),session.cache.failures.len());
    println!("Missing tabs with related files: {missing_with:?}");
    assert!(!session.windows.is_empty(), "no window records were reconstructed");
    assert!(session.window_failures.is_empty(), "some window slots were invalid or unreadable");
    assert_eq!(unreadable, 0, "one or more stored tabs have unreadable cache records");
    assert_eq!(missing, 0, "one or more stored tabs have no primary cache record");
}