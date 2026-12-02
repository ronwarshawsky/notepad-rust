use std::collections::BTreeMap;
use std::path::PathBuf;

/// Read-only coverage of the currently installed Notepad's primary cache records.
/// This test reports counts only, never note text or file names.
#[test]
#[ntest::timeout(120000)]
fn installed_notepad_primary_cache_records_are_readable() {
    let root = PathBuf::from(std::env::var_os("LOCALAPPDATA").expect("LOCALAPPDATA is required"))
        .join("Packages/Microsoft.WindowsNotepad_8wekyb3d8bbwe/LocalState/TabState");
    let mut parsed = 0usize;
    let mut errors = BTreeMap::<String, usize>::new();
    let mut records = 0usize;
    let mut empty = BTreeMap::<(bool, bool), usize>::new();
    let mut empty_with_sidecar_data = 0usize;
    for entry in std::fs::read_dir(root).expect("Notepad cache directory is unavailable") {
        let entry = entry.expect("cannot enumerate cache directory");
        let name = entry.file_name();
        let Some(name) = name.to_str() else { continue };
        let Some(id) = name.strip_suffix(".bin") else { continue };
        if id.len() != 36 || !id.bytes().enumerate().all(|(i, byte)| {
            if matches!(i, 8 | 13 | 18 | 23) { byte == b'-' } else { byte.is_ascii_hexdigit() }
        }) { continue }
        records += 1;
        match std::fs::read(entry.path()) {
            Ok(bytes) => match rust_notepad::tab_state::parse(&bytes) {
                Ok(state) => { parsed += 1; if state.content.is_empty() { *empty.entry((state.source_path.is_some(), state.unsaved)).or_default() += 1; if state.source_path.is_none() { let stem=entry.path().with_extension(""); for side in ["0", "1"] { if std::fs::metadata(stem.with_extension(format!("{side}.bin"))).map(|m| m.len()>0).unwrap_or(false) { empty_with_sidecar_data += 1; break; } } } } },
                Err(error) => *errors.entry(format!("{} ({} bytes, stable reread: {})", error, bytes.len(), std::fs::read(entry.path()).map(|again| again == bytes).unwrap_or(false))).or_default() += 1,
            },
            Err(error) => *errors.entry(format!("read error: {:?}", error.kind())).or_default() += 1,
        }
    }
    println!("Primary records: {records}; parsed: {parsed}; errors by type: {errors:?}; empty by (has source path, unsaved): {empty:?}; blank untitled with nonempty sidecars: {empty_with_sidecar_data}");
    assert!(records > 0, "no primary cache records found");
    assert_eq!(parsed, records, "not all cache records could be reconstructed");
}
/// Counts parse outcomes for Notepad's nonempty companion records; no note text is emitted.
#[test]
#[ntest::timeout(120000)]
fn inspect_nonempty_companion_record_formats() {
    let root = PathBuf::from(std::env::var_os("LOCALAPPDATA").expect("LOCALAPPDATA is required"))
        .join("Packages/Microsoft.WindowsNotepad_8wekyb3d8bbwe/LocalState/TabState");
    let mut nonempty = 0usize;
    let mut readable = 0usize;
    let mut length_mismatches = 0usize;
    let mut failures = BTreeMap::<String, usize>::new();
    for entry in std::fs::read_dir(root).expect("Notepad cache directory is unavailable") {
        let entry = entry.expect("cannot enumerate cache directory");
        let name = entry.file_name();
        let Some(name) = name.to_str() else { continue };
        if name.len() != 42 || !(name.ends_with(".0.bin") || name.ends_with(".1.bin")) { continue }
        let bytes = std::fs::read(entry.path()).expect("cannot read companion record");
        if bytes.is_empty() { continue }
        nonempty += 1;
        match rust_notepad::companion_state::parse(&bytes) {
            Ok(state) => {
                readable += 1;
                let primary = entry.path().with_file_name(format!("{}.bin", &name[..36]));
                if std::fs::metadata(primary).map(|m| m.len() != state.primary_bytes).unwrap_or(true) {
                    length_mismatches += 1;
                }
            }
            Err(err) => *failures.entry(err.to_string()).or_default() += 1,
        }
    }
    println!("Nonempty companions: {nonempty}; parsed: {readable}; primary-size mismatches: {length_mismatches}; errors by type: {failures:?}");
    assert!(nonempty > 0, "no nonempty Notepad companions found");
    assert_eq!(readable, nonempty, "not all companion records could be reconstructed");
}
#[test]
#[ntest::timeout(120000)]
fn actual_cache_scan_accounts_for_primary_records_and_keeps_unknown_companions() {
    let root = PathBuf::from(std::env::var_os("LOCALAPPDATA").expect("LOCALAPPDATA is required"))
        .join("Packages/Microsoft.WindowsNotepad_8wekyb3d8bbwe/LocalState/TabState");
    let names = || -> std::collections::BTreeSet<String> {
        std::fs::read_dir(&root).unwrap().map(|entry| entry.unwrap().file_name())
            .filter_map(|name| name.into_string().ok())
            .filter(|name| rust_notepad::cache::is_primary_name(name))
            .collect()
    };
    let before = names();
    let scan = rust_notepad::cache::scan(&root).unwrap();
    let after = names();
    assert_eq!(before, after, "Notepad cache inventory changed during the scan");
    assert!(!before.is_empty(), "no primary Notepad records found");
    assert_eq!(scan.records.len() + scan.empty_untitled + scan.zero_length_primary + scan.failures.len(), before.len());
    let unknown = scan.records.iter().filter(|record| record.companions.iter()
        .any(|companion| matches!(companion, rust_notepad::cache::Companion::NonEmpty { .. }))).count();
    println!("Primary records: {}; shown: {}; empty: {}; zero length: {}; failures: {}; with nonempty companions: {}",
        before.len(), scan.records.len(), scan.empty_untitled, scan.zero_length_primary, scan.failures.len(), unknown);
    assert!(unknown > 0, "no live record with companion data was observed");
}