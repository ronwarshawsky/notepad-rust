use crate::tab_state::{self, TabState};
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

#[derive(Debug)]
pub struct BackupCandidate {
    pub text_path: PathBuf,
    pub raw_path: PathBuf,
    /// Historical backup contents, not proof of the most recent live tab text.
    pub text: String,
    pub raw_state: Result<TabState, String>,
    pub modified: Option<SystemTime>,
}

#[derive(Debug)]
pub struct BackupFailure {
    pub path: PathBuf,
    pub message: String,
}

#[derive(Debug, Default)]
pub struct BackupScan {
    pub candidates: Vec<BackupCandidate>,
    pub failures: Vec<BackupFailure>,
}

/// Find independently verified historical Notepad Manager backups for one exact
/// tab ID. Integrity checks validate content against the names of both files;
/// they do not establish freshness or authenticate the person who made a backup.
pub fn scan(backup_root: &Path, tab_id: &str) -> io::Result<BackupScan> {
    if !crate::cache::is_primary_name(&format!("{tab_id}.bin")) {
        return Err(io::Error::new(io::ErrorKind::InvalidInput, "invalid tab ID"));
    }
    let directory = backup_root.join(tab_id);
    let entries = match fs::read_dir(&directory) {
        Ok(entries) => entries,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(BackupScan::default()),
        Err(error) => return Err(error),
    };
    let mut scan = BackupScan::default();
    for entry in entries {
        let entry = entry?;
        let name = entry.file_name();
        let Some(name) = name.to_str() else { continue };
        let Some(stem) = name.strip_suffix(".txt") else { continue };
        let Some((raw_hash, text_hash)) = stem.split_once("--") else { continue };
        if !is_sha256(raw_hash) || !is_sha256(text_hash) { continue }
        let text_path = entry.path();
        let raw_path = directory.join(format!("{raw_hash}.bin"));
        let result = (|| -> io::Result<BackupCandidate> {
            let raw = fs::read(&raw_path)?;
            let text_bytes = fs::read(&text_path)?;
            verify_hash(&raw, raw_hash)?;
            verify_hash(&text_bytes, text_hash)?;
            let text = String::from_utf8(text_bytes)
                .map_err(|_| io::Error::new(io::ErrorKind::InvalidData, "backup text is not UTF-8"))?;
            let raw_state = tab_state::parse(&raw).map_err(|error| error.to_string());
            let modified = entry.metadata().ok().and_then(|metadata| metadata.modified().ok());
            Ok(BackupCandidate { text_path: text_path.clone(), raw_path, text, raw_state, modified })
        })();
        match result {
            Ok(candidate) => scan.candidates.push(candidate),
            Err(error) => scan.failures.push(BackupFailure { path: text_path, message: error.to_string() }),
        }
    }
    scan.candidates.sort_by(|a, b| b.modified.cmp(&a.modified).then_with(|| a.text_path.cmp(&b.text_path)));
    Ok(scan)
}

fn is_sha256(text: &str) -> bool {
    text.len() == 64 && text.bytes().all(|byte| byte.is_ascii_hexdigit())
}

fn verify_hash(bytes: &[u8], expected: &str) -> io::Result<()> {
    let digest = crate::source_file::sha256(bytes).map_err(io::Error::other)?;
    let mut actual = String::with_capacity(64);
    use std::fmt::Write;
    for byte in digest { write!(&mut actual, "{byte:02x}").expect("writing to a String cannot fail"); }
    if !actual.eq_ignore_ascii_case(expected) {
        return Err(io::Error::new(io::ErrorKind::InvalidData, "backup checksum mismatch"));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    #[ntest::timeout(2000)]
    fn rejects_non_guid_ids() {
        let error = scan(Path::new("."), "../not-a-guid").unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::InvalidInput);
    }
    #[test]
    #[ntest::timeout(2000)]
    fn validates_hash_format() {
        assert!(is_sha256(&"a".repeat(64)));
        assert!(!is_sha256(&"a".repeat(63)));
        assert!(!is_sha256(&"g".repeat(64)));
    }
}