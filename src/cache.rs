use crate::companion_state::{self, CompanionState};
use crate::tab_state::{self, TabState};
use std::fs;
use std::io;
use std::path::{Path, PathBuf};

/// Metadata about companion records whose format is not yet decoded.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Companion {
    Missing,
    Empty,
    NonEmpty { bytes: u64, state: Result<CompanionState, String>, primary_size_matches: Option<bool> },
    Unavailable { kind: io::ErrorKind },
}

#[derive(Debug, Clone)]
pub struct CacheRecord {
    pub path: PathBuf,
    pub state: TabState,
    pub companions: [Companion; 2],
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ContentAvailability {
    Cached,
    RequiresSourceFile,
}

impl CacheRecord {
    /// An unchanged saved-file cache may carry no contents. Reading the source
    /// file later gives its current contents, not proof of the past tab contents.
    pub fn content_availability(&self) -> ContentAvailability {
        if self.state.source_path.is_some() && !self.state.unsaved && self.state.content.is_empty() {
            ContentAvailability::RequiresSourceFile
        } else {
            ContentAvailability::Cached
        }
    }

    /// Only a completely empty, untitled, clean record with no nonempty or
    /// unreadable companion is known to carry no decoded note content.
    /// This does not prove that a live Notepad session no longer references it.
    pub fn has_no_decoded_content(&self) -> bool {
        self.state.source_path.is_none()
            && !self.state.unsaved
            && self.state.content.is_empty()
            && self.companions.iter().all(|part| matches!(part, Companion::Missing | Companion::Empty))
    }
}

#[derive(Debug)]
pub struct CacheFailure {
    pub path: PathBuf,
    pub message: String,
}

#[derive(Debug, Default)]
pub struct CacheScan {
    pub records: Vec<CacheRecord>,
    pub failures: Vec<CacheFailure>,
    pub zero_length_primary: usize,
    pub zero_length_paths: Vec<PathBuf>,
    pub empty_untitled: usize,
    pub excluded_empty_paths: Vec<PathBuf>,
}

/// Only canonical GUID primary records are considered. Companion files are
/// reported with their primary rather than mistaken for separate tabs.
pub fn is_primary_name(name: &str) -> bool {
    let Some(id) = name.strip_suffix(".bin") else { return false };
    id.len() == 36 && id.bytes().enumerate().all(|(index, byte)| {
        if matches!(index, 8 | 13 | 18 | 23) {
            byte == b'-'
        } else {
            byte.is_ascii_hexdigit()
        }
    })
}

/// Read current cache records without writing, deleting, or hiding failures. Empty
/// untitled records without undecoded companions are counted rather than returned.
/// Because Notepad can update the files concurrently, callers must treat the
/// result as an observation rather than a transactionally consistent session.
pub fn scan(directory: &Path) -> io::Result<CacheScan> {
    let mut result = CacheScan::default();
    for entry in fs::read_dir(directory)? {
        let entry = entry?;
        let name = entry.file_name();
        let Some(name) = name.to_str() else { continue };
        if !is_primary_name(name) { continue }
        let path = entry.path();
        let bytes = match fs::read(&path) {
            Ok(bytes) => bytes,
            Err(error) => {
                result.failures.push(CacheFailure { path, message: error.to_string() });
                continue;
            }
        };
        if bytes.is_empty() {
            result.zero_length_primary += 1;
            result.zero_length_paths.push(path);
            continue;
        }
        match tab_state::parse(&bytes) {
            Ok(state) => {
                let companions = [companion(&path, 0, bytes.len()), companion(&path, 1, bytes.len())];
                let record = CacheRecord { path, state, companions };
                if record.has_no_decoded_content() {
                    result.empty_untitled += 1;
                    result.excluded_empty_paths.push(record.path);
                } else {
                    result.records.push(record);
                }
            }
            Err(error) => result.failures.push(CacheFailure { path, message: error.to_string() }),
        }
    }
    Ok(result)
}

fn companion(primary: &Path, index: u8, primary_len: usize) -> Companion {
    match fs::read(primary.with_extension(format!("{index}.bin"))) {
        Ok(bytes) if bytes.is_empty() => Companion::Empty,
        Ok(bytes) => {
            let state = companion_state::parse(&bytes).map_err(|error| error.to_string());
            let primary_size_matches = state.as_ref().ok().map(|state| state.primary_bytes == primary_len as u64);
            Companion::NonEmpty { bytes: bytes.len() as u64, state, primary_size_matches }
        }
        Err(error) if error.kind() == io::ErrorKind::NotFound => Companion::Missing,
        Err(error) => Companion::Unavailable { kind: error.kind() },
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    #[ntest::timeout(2000)]
    fn accepts_only_guid_primary_names() {
        assert!(is_primary_name("aaaaaaaa-aaaa-aaaa-aaaa-aaaaaaaaaaaa.bin"));
        assert!(!is_primary_name("aaaaaaaa-aaaa-aaaa-aaaa-aaaaaaaaaaaa.0.bin"));
        assert!(!is_primary_name("aaaaaaaa-aaaa-aaaa-aaaa-aaaaaaaaaaaa.bin.tmp"));
        assert!(!is_primary_name("aaaaaaaa-aaaa-aaaa-aaaa-aaaaaaaaaaag.bin"));
    }

    #[test]
    #[ntest::timeout(2000)]
    fn never_calls_undecoded_companions_empty() {
        let mut record = CacheRecord {
            path: PathBuf::new(),
            state: TabState { source_path: None, source_metadata: None, content: String::new(), unsaved: false },
            companions: [Companion::Missing, Companion::Empty],
        };
        assert!(record.has_no_decoded_content());
        record.companions[0] = Companion::NonEmpty { bytes: 1, state: Err("unrecognized".into()), primary_size_matches: None };
        assert!(!record.has_no_decoded_content());
        record.companions[0] = Companion::Unavailable { kind: io::ErrorKind::PermissionDenied };
        assert!(!record.has_no_decoded_content());
        record.companions[0] = Companion::Missing;
        record.state.source_path = Some("file.txt".into());
        assert!(!record.has_no_decoded_content());
        assert_eq!(record.content_availability(), ContentAvailability::RequiresSourceFile);
        record.state.source_path = None;
        record.state.unsaved = true;
        assert!(!record.has_no_decoded_content());
    }
}