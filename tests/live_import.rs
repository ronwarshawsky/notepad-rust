use rust_notepad::{editor::Editor, import, session};
use std::path::PathBuf;

#[test]
#[ntest::timeout(120000)]
fn imports_recoverable_live_notepad_windows_into_a_separate_temporary_store() {
    let local = PathBuf::from(std::env::var_os("LOCALAPPDATA").expect("LOCALAPPDATA"))
        .join("Packages/Microsoft.WindowsNotepad_8wekyb3d8bbwe/LocalState");
    let backups =
        PathBuf::from(std::env::var_os("APPDATA").expect("APPDATA")).join("NotepadManager/Backups");
    let snapshot = session::scan_with_backups(&local, &backups).expect("live profile scan");
    let mut source_total = 0usize;
    let mut source_exists = 0usize;
    let mut size_match = 0usize;
    let mut zero_hash = 0usize;
    for record in &snapshot.cache.records {
        if record.content_availability()
            == rust_notepad::cache::ContentAvailability::RequiresSourceFile
        {
            source_total += 1;
            if let (Some(path), Some(meta)) =
                (&record.state.source_path, &record.state.source_metadata)
            {
                if meta.sha256.iter().all(|b| *b == 0) {
                    zero_hash += 1;
                }
                if let Ok(current) = std::fs::metadata(path) {
                    source_exists += 1;
                    if current.len() == meta.size {
                        size_match += 1;
                    }
                }
            }
        }
    }
    println!(
        "Source hydration candidates: {source_total}; existing: {source_exists}; matching length: {size_match}; zero digest: {zero_hash}"
    );
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("session.sqlite");
    let mut editor = Editor::open(&path).unwrap();
    let report = import::import(&mut editor, &snapshot);
    assert!(
        report.windows_imported > 0,
        "no recoverable live windows were imported"
    );
    assert!(
        report.tabs_imported > 0,
        "no recoverable live tabs were imported"
    );
    assert_eq!(editor.windows().len(), report.windows_imported);
    assert_eq!(
        editor.windows().iter().map(|w| w.tabs.len()).sum::<usize>(),
        report.tabs_imported
    );
    let expected = editor.windows().to_vec();
    drop(editor);
    assert_eq!(Editor::open(&path).unwrap().windows(), expected);
    let mut categories = std::collections::BTreeMap::new();
    for issue in &report.issues {
        *categories.entry(issue.message.as_str()).or_insert(0usize) += 1;
    }
    println!("Issue categories: {categories:?}");
    println!(
        "Imported windows: {}; tabs: {}; reported issues: {}",
        report.windows_imported,
        report.tabs_imported,
        report.issues.len()
    );
}
