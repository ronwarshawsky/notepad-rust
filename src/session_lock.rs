//! Cross-Windows-session ownership of one NR database.
use std::{io, os::windows::ffi::OsStrExt, path::{Path, PathBuf}, ptr};
use windows_sys::Win32::{Foundation::{CloseHandle, GENERIC_READ, GENERIC_WRITE, HANDLE, INVALID_HANDLE_VALUE}, Storage::FileSystem::{CreateFileW, FILE_ATTRIBUTE_NORMAL, OPEN_ALWAYS}};

pub struct SessionLock(HANDLE);

impl Drop for SessionLock {
    fn drop(&mut self) { unsafe { CloseHandle(self.0); } }
}

fn canonical_database(path: &Path) -> io::Result<PathBuf> {
    if path.exists() { std::fs::canonicalize(path) }
    else {
        let parent = path.parent().ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "session has no parent directory"))?;
        Ok(std::fs::canonicalize(parent)?.join(path.file_name().ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "session has no file name"))?))
    }
}

/// The zero-byte sidecar is intentionally retained: deleting a lock file can
/// allow another process to lock a replacement while an older handle exists.
pub fn acquire(path: &Path) -> io::Result<SessionLock> {
    let mut lock = canonical_database(path)?.into_os_string();
    lock.push(".nr-lock");
    let wide: Vec<u16> = lock.encode_wide().chain(Some(0)).collect();
    let handle = unsafe { CreateFileW(wide.as_ptr(), GENERIC_READ | GENERIC_WRITE, 0, ptr::null(), OPEN_ALWAYS, FILE_ATTRIBUTE_NORMAL, ptr::null_mut()) };
    if handle == INVALID_HANDLE_VALUE { return Err(io::Error::last_os_error()); }
    Ok(SessionLock(handle))
}
