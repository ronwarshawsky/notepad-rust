use std::path::PathBuf;

#[test]
#[ntest::timeout(120000)]
fn reads_all_nonempty_installed_notepad_window_records() {
    let root = PathBuf::from(std::env::var_os("LOCALAPPDATA").expect("LOCALAPPDATA is required"))
        .join("Packages/Microsoft.WindowsNotepad_8wekyb3d8bbwe/LocalState/WindowState");
    let mut checked = 0usize;
    let mut failures = std::collections::BTreeMap::<String, usize>::new();
    let mut empty = 0usize;
    for item in std::fs::read_dir(root).expect("Notepad WindowState directory is unavailable") {
        let item = item.expect("cannot enumerate WindowState directory");
        if item.path().extension().and_then(|value| value.to_str()) != Some("bin") { continue }
        let data = std::fs::read(item.path()).expect("cannot read WindowState file");
        if data.is_empty() { empty += 1; continue }
        checked += 1;
        if let Err(error) = rust_notepad::window_state::parse(&data) {
            *failures.entry(error.to_string()).or_default() += 1;
        }
    }
    println!("Nonempty window state records: {checked}; empty companion slots: {empty}; errors: {failures:?}");
    assert!(checked > 0, "no nonempty WindowState records found");
    assert!(failures.is_empty(), "one or more window records did not parse");
}
#[test]
#[ntest::timeout(120000)]
fn reports_whether_empty_records_are_still_referenced_by_window_states() {
    let root = PathBuf::from(std::env::var_os("LOCALAPPDATA").expect("LOCALAPPDATA is required"))
        .join("Packages/Microsoft.WindowsNotepad_8wekyb3d8bbwe/LocalState");
    let scan = rust_notepad::cache::scan(&root.join("TabState")).unwrap();
    let mut referenced = std::collections::HashSet::new();
    let mut checked = 0usize;
    for item in std::fs::read_dir(root.join("WindowState")).unwrap() {
        let path = item.unwrap().path();
        if path.extension().and_then(|value| value.to_str()) != Some("bin") { continue }
        let data = std::fs::read(path).unwrap();
        if data.is_empty() { continue }
        let window = rust_notepad::window_state::parse(&data).expect("window state is not understood");
        checked += 1;
        referenced.extend(window.tab_ids.iter().map(rust_notepad::window_state::format_tab_id));
    }
    assert!(checked > 0, "no window records were checked");
    let in_window = scan.excluded_empty_paths.iter().filter(|path| {
        path.file_stem().and_then(|name| name.to_str())
            .is_some_and(|name| referenced.contains(&name.to_ascii_lowercase()))
    }).count();
    let corrupt_referenced = scan.failures.iter().filter(|failure| {
        failure.path.file_stem().and_then(|name| name.to_str())
            .is_some_and(|name| referenced.contains(&name.to_ascii_lowercase()))
    }).count();
    println!("Empty primary records: {}; referenced by a window record: {in_window}; unreadable primary records referenced by a window: {corrupt_referenced}", scan.empty_untitled);
    assert_eq!(in_window, 0, "empty primary records are still referenced by stored windows");
}