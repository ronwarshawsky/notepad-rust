//! Explicit, read-only recovery of Notepad's temporary and backup snapshots.
use crate::{cache, editor::{self, Editor}, import::{ImportIssue, ImportReport}, source_file,
    tab_state, text_file::Encoding, workspace::{Tab, Window}};
use std::{collections::HashSet, fs, io, path::Path};

/// Copy stable, checksum-valid, nonempty snapshot candidates into a separate NR
/// window. Originals are never modified; candidates can be stale or incomplete.
pub fn import(editor: &mut Editor, local_state: &Path) -> io::Result<ImportReport> {
    let root = local_state.join("TabState");
    let mut entries = fs::read_dir(&root)?.collect::<Result<Vec<_>, _>>()?;
    entries.sort_by_key(|entry| entry.file_name());
    let mut report = ImportReport::default();
    let mut existing: HashSet<String> = editor.windows().iter().flat_map(|window| window.tabs.iter().map(|tab| tab.id.clone())).collect();
    let mut tabs = Vec::new();
    for entry in entries {
        let name = entry.file_name();
        let Some(name) = name.to_str() else { continue; };
        let lower = name.to_ascii_lowercase();
        let (primary, kind) = if let Some(primary) = lower.strip_suffix(".tmp") { (primary, "temporary") }
            else if let Some(primary) = lower.strip_suffix(".bak") { (primary, "backup") }
            else { continue; };
        if !cache::is_primary_name(primary) { continue; }
        let id = &primary[..primary.len() - 4];
        let mut issue = |message: String| report.issues.push(ImportIssue { window_id: String::new(), tab_id: Some(id.to_owned()), message });
        match entry.file_type() {
            Ok(kind) if kind.is_file() => {},
            Ok(_) => { issue(format!("{kind} snapshot is not a regular file")); continue; }
            Err(error) => { issue(format!("could not inspect {kind} snapshot: {error}")); continue; }
        }
        let bytes = match fs::read(entry.path()) { Ok(bytes) => bytes, Err(error) => { issue(format!("could not read {kind} snapshot: {error}")); continue; } };
        match fs::read(entry.path()) {
            Ok(again) if again == bytes => {},
            Ok(_) => { issue(format!("{kind} snapshot changed while being read")); continue; },
            Err(error) => { issue(format!("could not re-read {kind} snapshot: {error}")); continue; }
        }
        if bytes.is_empty() { continue; }
        let state = match tab_state::parse(&bytes) { Ok(state) => state, Err(error) => { issue(format!("{kind} snapshot could not be verified: {error}")); continue; } };
        if state.content.is_empty() { continue; }
        if state.content.contains('\0') { issue(format!("{kind} snapshot contains a NUL character unsupported by the editor")); continue; }
        let digest = match source_file::sha256(&bytes) { Ok(digest) => digest, Err(error) => { issue(format!("could not fingerprint {kind} snapshot: {error}")); continue; } };
        let hash: String = digest.iter().map(|byte| format!("{byte:02x}")).collect();
        let tab_id = format!("notepad-{kind}:{id}:{hash}");
        if !existing.insert(tab_id.clone()) { issue(format!("this {kind} snapshot is already open in NR")); continue; }
        let first = state.content.split(['\r', '\n']).map(str::trim).find(|line| !line.is_empty()).unwrap_or("");
        let preview: String = first.chars().take(50).collect();
        let label = if preview.is_empty() { format!("{} recovery / {}", kind, &id[..8]) }
            else { format!("{} recovery / {}", kind, preview) };
        tabs.push(Tab { id: tab_id, path: None, text: state.content, encoding: Encoding::Utf8, dirty: true,
            baseline: None, label: Some(label), selection_start: 0, selection_end: 0 });
        issue(format!("{kind} snapshot is a recovery candidate; its content may be stale or incomplete"));
    }
    if !tabs.is_empty() {
        let id = editor::new_id().map_err(io::Error::other)?;
        let count = tabs.len();
        let mut window = Window { id, revision: 0, x: 100, y: 100, width: 900, height: 700, active_tab: 0, word_wrap: false, tabs };
        match editor.import_window(&mut window) {
            Ok(()) => { report.windows_imported = 1; report.tabs_imported = count; }
            Err(error) => report.issues.push(ImportIssue { window_id: String::new(), tab_id: None, message: format!("could not preserve recovery candidates in NR: {error}") }),
        }
    }
    Ok(report)
}
