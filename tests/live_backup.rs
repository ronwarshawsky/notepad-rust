use rust_notepad::{backup, session::{self, TabReference}, window_state};
use std::path::PathBuf;

#[test]
#[ntest::timeout(120000)]
fn checks_real_historical_backups_for_missing_live_tab_records() {
    let local = PathBuf::from(std::env::var_os("LOCALAPPDATA").expect("LOCALAPPDATA is required"))
        .join("Packages/Microsoft.WindowsNotepad_8wekyb3d8bbwe/LocalState");
    let backup_root = PathBuf::from(std::env::var_os("APPDATA").expect("APPDATA is required"))
        .join("NotepadManager/Backups");
    let session = session::scan(&local).expect("cannot read Notepad LocalState");
    let mut ids = std::collections::HashSet::new();
    for window in &session.windows {
        for (id, reference) in window.state.tab_ids.iter().zip(&window.tabs) {
            if matches!(reference, TabReference::Missing) { ids.insert(window_state::format_tab_id(id)); }
        }
    }
    assert!(!ids.is_empty(), "no missing tabs found in this live profile");
    let mut tabs_with_candidates=0usize;
    let mut candidates=0usize;
    let mut errors=0usize;
    let mut raw_unreadable=0usize;
    for id in &ids {
        let scan=backup::scan(&backup_root,id).expect("backup directory could not be checked");
        if !scan.candidates.is_empty() { tabs_with_candidates+=1; }
        candidates+=scan.candidates.len();
        raw_unreadable+=scan.candidates.iter().filter(|candidate| candidate.raw_state.is_err()).count();
        errors+=scan.failures.len();
    }
    println!("Missing tab IDs: {}; with checksum-verified historical candidates: {tabs_with_candidates}; candidates: {candidates}; raw parser errors: {raw_unreadable}; integrity or read errors: {errors}",ids.len());
    assert!(tabs_with_candidates>0, "no missing tab has a verified historical backup");
    assert_eq!(errors,0,"some backup candidates failed integrity or read checks");
}
#[test]
#[ntest::timeout(120000)]
fn session_scanner_labels_historical_backups_without_writing_to_notepad() {
    let local = PathBuf::from(std::env::var_os("LOCALAPPDATA").expect("LOCALAPPDATA is required"))
        .join("Packages/Microsoft.WindowsNotepad_8wekyb3d8bbwe/LocalState");
    let backup_root = PathBuf::from(std::env::var_os("APPDATA").expect("APPDATA is required"))
        .join("NotepadManager/Backups");
    let snapshot = session::scan_with_backups(&local, &backup_root).expect("cannot scan session");
    let mut candidate_tabs = 0usize;
    let mut missing_tabs = 0usize;
    for window in &snapshot.windows {
        for tab in &window.tabs {
            match tab {
                TabReference::HistoricalBackup { candidate_indices } => {
                    assert!(!candidate_indices.is_empty());
                    assert!(candidate_indices.iter().all(|index| *index < snapshot.historical_backups.len()));
                    candidate_tabs += 1;
                }
                TabReference::Missing => missing_tabs += 1,
                _ => {}
            }
        }
    }
    println!("Tabs with historical candidates: {candidate_tabs}; still missing: {missing_tabs}; backup errors: {}", snapshot.backup_failures.len());
    assert!(candidate_tabs > 0, "no live historical candidates were connected to a missing tab");
    assert!(snapshot.backup_failures.is_empty(), "backup integrity or reading failures occurred");
}