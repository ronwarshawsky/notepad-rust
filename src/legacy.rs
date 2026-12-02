//! Read-only access to older Notepad Manager text backups.
use crate::{
    editor::Editor,
    import::{ImportIssue, ImportReport},
    text_file::Encoding,
    workspace::{Tab, Window},
};
use std::{
    fs::{self, OpenOptions},
    io::{self, Read},
    os::windows::{ffi::OsStrExt, fs::OpenOptionsExt},
    path::{Path, PathBuf},
};

pub struct LegacyItem {
    pub path: PathBuf,
    pub text: String,
}
pub struct LegacyFailure {
    pub path: PathBuf,
    pub message: String,
}
#[derive(Default)]
pub struct LegacyScan {
    pub items: Vec<LegacyItem>,
    pub failures: Vec<LegacyFailure>,
    pub empty: usize,
}

/// Read the old manager's root snapshots and RecoveredSystemCache text files.
/// These files have no tab identifiers; no association with a missing tab is inferred.
pub fn scan(root: &Path) -> io::Result<LegacyScan> {
    let mut scan = LegacyScan::default();
    scan_folder(root, true, &mut scan)?;
    let recovered = root.join("RecoveredSystemCache");
    match scan_folder(&recovered, false, &mut scan) {
        Ok(()) => {}
        Err(error) if error.kind() == io::ErrorKind::NotFound => {}
        Err(error) => scan.failures.push(LegacyFailure {
            path: recovered,
            message: error.to_string(),
        }),
    }
    scan.items.sort_by(|a, b| a.path.cmp(&b.path));
    Ok(scan)
}
fn scan_folder(folder: &Path, snapshots_only: bool, scan: &mut LegacyScan) -> io::Result<()> {
    for entry in fs::read_dir(folder)? {
        let entry = entry?;
        let name = entry.file_name();
        let name = name.to_string_lossy();
        if !name.to_ascii_lowercase().ends_with(".txt")
            || (snapshots_only && !name.starts_with("NotepadBackup_"))
        {
            continue;
        }
        let path = entry.path();
        let result = (|| -> io::Result<String> {
            if !entry.file_type()?.is_file() {
                return Err(io::Error::other("not a regular file"));
            }
            let mut file = OpenOptions::new()
                .read(true)
                .share_mode(windows::Win32::Storage::FileSystem::FILE_SHARE_READ.0)
                .open(&path)?;
            let mut data = Vec::new();
            file.read_to_end(&mut data)?;
            let data = data.strip_prefix(&[0xef, 0xbb, 0xbf]).unwrap_or(&data);
            let text = std::str::from_utf8(data).map_err(|_| {
                io::Error::new(io::ErrorKind::InvalidData, "backup text is not UTF-8")
            })?;
            if text.contains('\0') {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidData,
                    "backup text contains a NUL character",
                ));
            }
            Ok(text.to_owned())
        })();
        match result {
            Ok(text) if text.is_empty() => scan.empty += 1,
            Ok(text) => scan.items.push(LegacyItem { path, text }),
            Err(error) => scan.failures.push(LegacyFailure {
                path,
                message: error.to_string(),
            }),
        }
    }
    Ok(())
}
fn path_id(path: &Path) -> Result<String, String> {
    let bytes: Vec<u8> = path
        .as_os_str()
        .encode_wide()
        .flat_map(u16::to_le_bytes)
        .collect();
    let digest = crate::source_file::sha256(&bytes).map_err(|error| error.to_string())?;
    Ok(digest.iter().map(|byte| format!("{byte:02x}")).collect())
}
/// Copy legacy text into labeled unsaved tabs. Existing imported windows are
/// not overwritten, and source backup files are never modified.
pub fn import(editor: &mut Editor, root: &Path, scan: &LegacyScan) -> ImportReport {
    let mut report = ImportReport::default();
    for failure in &scan.failures {
        report.issues.push(ImportIssue {
            window_id: String::new(),
            tab_id: Some(failure.path.to_string_lossy().into_owned()),
            message: failure.message.clone(),
        });
    }
    if scan.empty > 0 {
        report.issues.push(ImportIssue {
            window_id: String::new(),
            tab_id: None,
            message: format!("{} empty legacy backup files were excluded", scan.empty),
        });
    }
    let root_id = match path_id(root) {
        Ok(id) => id,
        Err(message) => {
            report.issues.push(ImportIssue {
                window_id: String::new(),
                tab_id: None,
                message,
            });
            return report;
        }
    };
    let window_id = format!("legacy:{root_id}");
    let mut tabs = Vec::new();
    for item in &scan.items {
        let id = match path_id(&item.path) {
            Ok(id) => id,
            Err(message) => {
                report.issues.push(ImportIssue {
                    window_id: window_id.clone(),
                    tab_id: None,
                    message,
                });
                continue;
            }
        };
        let name = item
            .path
            .file_name()
            .map(|name| name.to_string_lossy().into_owned())
            .unwrap_or_else(|| id.clone());
        tabs.push(Tab {
            id: format!("{window_id}:{id}"),
            path: None,
            text: item.text.clone(),
            encoding: Encoding::Utf8,
            dirty: true,
            baseline: None,
            label: Some(format!("Legacy backup: {name}")),
            selection_start: 0,
            selection_end: 0,
        });
    }
    if tabs.is_empty() {
        return report;
    }
    let count = tabs.len();
    let mut window = Window {
        id: window_id.clone(),
        revision: 0,
        x: 100,
        y: 100,
        width: 1000,
        height: 700,
        active_tab: 0,
        word_wrap: false,
        tabs,
    };
    match editor.import_window(&mut window) {
        Ok(()) => {
            report.windows_imported = 1;
            report.tabs_imported = count;
            report.issues.push(ImportIssue { window_id: String::new(), tab_id: None, message: "These historical files have no matching tab IDs; they may be older and cannot be attributed to the missing tabs automatically.".into() });
        }
        Err(error) => report.issues.push(ImportIssue {
            window_id,
            tab_id: None,
            message: error.to_string(),
        }),
    }
    report
}
