//! Read-only import of recoverable Microsoft Notepad session entries.
//! A live cache scan is not an atomic snapshot, so every import is best effort.
use crate::{
    cache::{Companion, ContentAvailability},
    editor::Editor,
    session::{SessionSnapshot, TabReference},
    text_file::Encoding,
    window_state,
    workspace::{Tab, Window},
};
use std::path::PathBuf;

#[derive(Debug, Default)]
pub struct ImportReport {
    pub windows_imported: usize,
    pub tabs_imported: usize,
    pub issues: Vec<ImportIssue>,
}
#[derive(Debug)]
pub struct ImportIssue {
    pub window_id: String,
    pub tab_id: Option<String>,
    pub message: String,
}

/// Import only records whose text is recoverable. Missing, unreadable and
/// historical-only entries are reported, never replaced by invented text.
/// Existing NR windows with matching import IDs are not overwritten.
pub fn import(editor: &mut Editor, snapshot: &SessionSnapshot) -> ImportReport {
    let mut report = ImportReport::default();
    let mut referenced = std::collections::HashSet::new();
    let mut referenced_failures = std::collections::HashSet::new();
    for recovered in &snapshot.windows {
        let id = format!("ms-notepad:{}", recovered.id);
        let mut tabs = Vec::new();
        let mut active = None;
        for (index, (tab_id, reference)) in recovered
            .state
            .tab_ids
            .iter()
            .zip(&recovered.tabs)
            .enumerate()
        {
            let tab_id = window_state::format_tab_id(tab_id);
            let tab = match reference {
                TabReference::Cached { record_index } => {
                    referenced.insert(*record_index);
                    let Some(record) = snapshot.cache.records.get(*record_index) else {
                        issue(
                            &mut report,
                            &recovered.id,
                            Some(&tab_id),
                            "cache index is invalid",
                        );
                        continue;
                    };
                    let (text, encoding, baseline) = if record.content_availability()
                        == ContentAvailability::RequiresSourceFile
                    {
                        let Some(path) = &record.state.source_path else {
                            issue(
                                &mut report,
                                &recovered.id,
                                Some(&tab_id),
                                "source path is unavailable",
                            );
                            continue;
                        };
                        let loaded = (|| -> std::io::Result<_> {
                            let bytes = std::fs::read(path)?;
                            let file = crate::text_file::TextFile::decode(&bytes)?;
                            let digest = crate::source_file::sha256(&bytes)
                                .map_err(std::io::Error::other)?;
                            Ok((file, digest))
                        })();
                        match loaded {
                            Ok((file, digest)) => {
                                issue(
                                    &mut report,
                                    &recovered.id,
                                    Some(&tab_id),
                                    "opened the current source file; the earlier file content is not verified",
                                );
                                (file.text, file.encoding, Some(digest))
                            }
                            Err(error) => {
                                issue(
                                    &mut report,
                                    &recovered.id,
                                    Some(&tab_id),
                                    &format!("source file could not be read: {error}"),
                                );
                                continue;
                            }
                        }
                    } else {
                        let encoding =
                            match record.state.source_metadata.as_ref().map(|m| m.encoding) {
                                None | Some(5) => Encoding::Utf8,
                                Some(2) => Encoding::Utf16Le,
                                Some(3) => Encoding::Utf16Be,
                                Some(4) => Encoding::Utf8Bom,
                                Some(_) => {
                                    issue(
                                        &mut report,
                                        &recovered.id,
                                        Some(&tab_id),
                                        "source encoding is not supported",
                                    );
                                    continue;
                                }
                            };
                        let baseline = record.state.source_metadata.as_ref().and_then(|meta| {
                            if meta.sha256.iter().any(|b| *b != 0) {
                                Some(meta.sha256)
                            } else {
                                None
                            }
                        });
                        (record.state.content.clone(), encoding, baseline)
                    };
                    if text.contains('\0') {
                        issue(
                            &mut report,
                            &recovered.id,
                            Some(&tab_id),
                            "text contains a NUL character unsupported by the editor",
                        );
                        continue;
                    }
                    let candidates = record.companions.iter().filter_map(|c| match c {
                        Companion::NonEmpty {
                            state: Ok(state),
                            primary_size_matches,
                            ..
                        } => Some((state, *primary_size_matches)),
                        _ => None,
                    });
                    let newest = candidates.max_by_key(|(state, _)| state.sequence);
                    let (selection_start, selection_end) = match newest {
                        Some((state, Some(true))) => match (
                            u32::try_from(state.selection_start),
                            u32::try_from(state.selection_end),
                        ) {
                            (Ok(start), Ok(end)) => (start, end),
                            _ => {
                                issue(
                                    &mut report,
                                    &recovered.id,
                                    Some(&tab_id),
                                    "selection is too large to restore",
                                );
                                (0, 0)
                            }
                        },
                        Some(_) => {
                            issue(
                                &mut report,
                                &recovered.id,
                                Some(&tab_id),
                                "latest companion does not match the primary record; selection was not restored",
                            );
                            (0, 0)
                        }
                        None => (0, 0),
                    };
                    if record.companions.iter().any(|part| {
                        matches!(
                            part,
                            Companion::Unavailable { .. }
                                | Companion::NonEmpty { state: Err(_), .. }
                        )
                    }) {
                        issue(
                            &mut report,
                            &recovered.id,
                            Some(&tab_id),
                            "a companion record could not be verified",
                        );
                    }
                    Tab {
                        id: format!("{id}:{index}:{tab_id}"),
                        path: record.state.source_path.as_ref().map(PathBuf::from),
                        text,
                        encoding,
                        dirty: record.state.unsaved || record.state.source_path.is_none(),
                        baseline,
                        label: None,
                        selection_start,
                        selection_end,
                    }
                }
                TabReference::EmptyExcluded => continue,
                TabReference::Unreadable { failure_index } => {
                    referenced_failures.insert(*failure_index);
                    issue(
                        &mut report,
                        &recovered.id,
                        Some(&tab_id),
                        "primary cache record is unreadable",
                    );
                    continue;
                }
                TabReference::Missing => {
                    issue(
                        &mut report,
                        &recovered.id,
                        Some(&tab_id),
                        "primary cache record is missing",
                    );
                    continue;
                }
                TabReference::HistoricalBackup { candidate_indices } => {
                    let mut added = 0usize;
                    for (ordinal, candidate_index) in candidate_indices.iter().enumerate() {
                        let Some(candidate) = snapshot.historical_backups.get(*candidate_index)
                        else {
                            issue(
                                &mut report,
                                &recovered.id,
                                Some(&tab_id),
                                "historical backup index is invalid",
                            );
                            continue;
                        };
                        if candidate.text.is_empty() {
                            issue(
                                &mut report,
                                &recovered.id,
                                Some(&tab_id),
                                "empty historical backup was excluded",
                            );
                            continue;
                        }
                        if candidate.text.contains('\0') {
                            issue(
                                &mut report,
                                &recovered.id,
                                Some(&tab_id),
                                "historical backup contains a NUL character unsupported by the editor",
                            );
                            continue;
                        }
                        if index as u64 == recovered.state.active_tab && active.is_none() {
                            active = Some(tabs.len());
                        }
                        let label = format!("Historical {} #{}", &tab_id[..8], ordinal + 1);
                        tabs.push(Tab {
                            id: format!("{id}:{index}:{tab_id}:backup:{ordinal}"),
                            path: None,
                            text: candidate.text.clone(),
                            encoding: Encoding::Utf8,
                            dirty: true,
                            baseline: None,
                            label: Some(label.clone()),
                            selection_start: 0,
                            selection_end: 0,
                        });
                        added += 1;
                        issue(
                            &mut report,
                            &recovered.id,
                            Some(&tab_id),
                            &format!(
                                "{label} is a historical backup; it may not contain the latest text"
                            ),
                        );
                        if candidate.raw_state.is_err() {
                            issue(
                                &mut report,
                                &recovered.id,
                                Some(&tab_id),
                                "historical backup raw state could not be parsed; the text checksum was verified",
                            );
                        }
                    }
                    if added == 0 {
                        issue(
                            &mut report,
                            &recovered.id,
                            Some(&tab_id),
                            "no historical backup text could be opened",
                        );
                    }
                    continue;
                }
            };
            if index as u64 == recovered.state.active_tab {
                active = Some(tabs.len());
            }
            tabs.push(tab);
        }
        if tabs.is_empty() {
            continue;
        }
        let (width, height) = match (
            i32::try_from(recovered.state.width),
            i32::try_from(recovered.state.height),
        ) {
            (Ok(width), Ok(height)) if width > 0 && height > 0 => (width, height),
            _ => {
                issue(
                    &mut report,
                    &recovered.id,
                    None,
                    "window bounds are invalid",
                );
                continue;
            }
        };
        if active.is_none() {
            issue(
                &mut report,
                &recovered.id,
                None,
                "the active tab was excluded or unavailable",
            );
        }
        let mut window = Window {
            id,
            revision: 0,
            x: recovered.state.left,
            y: recovered.state.top,
            width,
            height,
            active_tab: active.unwrap_or(0),
            word_wrap: false,
            tabs,
        };
        let count = window.tabs.len();
        match editor.import_window(&mut window) {
            Ok(()) => {
                report.windows_imported += 1;
                report.tabs_imported += count;
            }
            Err(error) => issue(&mut report, &recovered.id, None, &error.to_string()),
        }
    }
    for (index, record) in snapshot.cache.records.iter().enumerate() {
        if !referenced.contains(&index) {
            report.issues.push(ImportIssue {
                window_id: String::new(),
                tab_id: record
                    .path
                    .file_stem()
                    .and_then(|s| s.to_str())
                    .map(str::to_owned),
                message: "cache record is not referenced by a readable window and was not imported"
                    .into(),
            });
        }
    }
    for (index, error) in snapshot.cache.failures.iter().enumerate() {
        if !referenced_failures.contains(&index) {
            report.issues.push(ImportIssue {
                window_id: String::new(),
                tab_id: error
                    .path
                    .file_stem()
                    .and_then(|s| s.to_str())
                    .map(str::to_owned),
                message: format!(
                    "unreferenced cache record could not be read: {}",
                    error.message
                ),
            });
        }
    }
    for error in &snapshot.backup_failures {
        report.issues.push(ImportIssue {
            window_id: String::new(),
            tab_id: None,
            message: format!("historical backup could not be verified: {}", error.message),
        });
    }
    for error in &snapshot.window_failures {
        report.issues.push(ImportIssue {
            window_id: error.path.to_string_lossy().into_owned(),
            tab_id: None,
            message: error.message.clone(),
        });
    }
    report
}
fn issue(report: &mut ImportReport, window_id: &str, tab_id: Option<&str>, message: &str) {
    report.issues.push(ImportIssue {
        window_id: window_id.into(),
        tab_id: tab_id.map(str::to_owned),
        message: message.into(),
    });
}
