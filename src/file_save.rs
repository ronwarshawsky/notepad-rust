//! File saving with checked replacement and recovery of the previous file.
use std::{
    error::Error,
    fmt,
    fs::{self, OpenOptions},
    io::{self, Read, Write},
    os::windows::{ffi::OsStrExt, fs::OpenOptionsExt, io::AsRawHandle},
    path::{Path, PathBuf},
};
use windows_sys::Win32::Storage::FileSystem::{
    BY_HANDLE_FILE_INFORMATION, FILE_SHARE_DELETE, FILE_SHARE_READ, GetFileInformationByHandle,
    ReplaceFileW,
};

#[derive(Debug)]
pub enum SaveError {
    Io(io::Error),
    ChangedExternally,
    HardLinked,
    SymbolicLink,
    Replacement {
        error: io::Error,
        recovery_directory: PathBuf,
    },
}
impl fmt::Display for SaveError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Io(error) => write!(f, "{error}"),
            Self::HardLinked => f.write_str("this file has multiple hard links; choose a different path with Save As to preserve those links"),
            Self::SymbolicLink => f.write_str("saving through a symbolic link is not supported safely; choose the target file or another path"),            Self::ChangedExternally => f.write_str("the file changed since it was opened; choose another path or explicitly replace it"),
            Self::Replacement { error, recovery_directory } => write!(f, "file replacement failed: {error}. Check the recovery directory {} before retrying", recovery_directory.display()),
        }
    }
}
impl Error for SaveError {}
impl From<io::Error> for SaveError {
    fn from(error: io::Error) -> Self {
        Self::Io(error)
    }
}

#[derive(Debug)]
pub struct SaveOutcome {
    pub digest: [u8; 32],
    pub warning: Option<String>,
}
fn digest(bytes: &[u8]) -> Result<[u8; 32], SaveError> {
    crate::source_file::sha256(bytes).map_err(|error| SaveError::Io(io::Error::other(error)))
}
fn parent(path: &Path) -> &Path {
    path.parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."))
}
fn write_temp(path: &Path, bytes: &[u8]) -> Result<tempfile::NamedTempFile, SaveError> {
    let mut temp = tempfile::Builder::new()
        .prefix(".nr-save-")
        .tempfile_in(parent(path))?;
    temp.write_all(bytes)?;
    temp.as_file().sync_all()?;
    Ok(temp)
}
fn wide(path: &Path) -> Vec<u16> {
    path.as_os_str().encode_wide().chain(Some(0)).collect()
}

/// Publish a new file only if the destination is absent. The fully written
/// temporary file is on the same volume and an existing destination is never
/// deliberately overwritten by this operation.
pub fn create_new(path: &Path, bytes: &[u8]) -> Result<SaveOutcome, SaveError> {
    let digest = digest(bytes)?;
    let temp = write_temp(path, bytes)?;
    temp.persist_noclobber(path)
        .map_err(|error| SaveError::Io(error.error))?;
    Ok(SaveOutcome {
        digest,
        warning: None,
    })
}

/// Replace an existing file. If expected is supplied, refuse if the bytes no
/// longer match the version originally opened. Passing None is valid only
/// after the user explicitly confirmed replacement of this target.
pub fn replace_existing(
    path: &Path,
    bytes: &[u8],
    expected: Option<[u8; 32]>,
) -> Result<SaveOutcome, SaveError> {
    let digest = digest(bytes)?;
    if fs::symlink_metadata(path)?.file_type().is_symlink() {
        return Err(SaveError::SymbolicLink);
    }
    let mut original = OpenOptions::new()
        .read(true)
        .share_mode(FILE_SHARE_READ | FILE_SHARE_DELETE)
        .open(path)?;
    let mut info: BY_HANDLE_FILE_INFORMATION = unsafe { std::mem::zeroed() };
    if unsafe { GetFileInformationByHandle(original.as_raw_handle() as _, &mut info) } == 0 {
        return Err(SaveError::Io(io::Error::last_os_error()));
    }
    if info.nNumberOfLinks > 1 {
        return Err(SaveError::HardLinked);
    }
    let mut old_bytes = Vec::new();
    original.read_to_end(&mut old_bytes)?;
    let old_digest = digest_bytes(&old_bytes)?;
    if expected.is_some_and(|hash| hash != old_digest) {
        return Err(SaveError::ChangedExternally);
    }
    let replacement = write_temp(path, bytes)?.into_temp_path();
    let recovery = tempfile::Builder::new()
        .prefix(".nr-recovery-")
        .tempdir_in(parent(path))?
        .keep();
    let backup = recovery.join("previous");
    let result = unsafe {
        ReplaceFileW(
            wide(path).as_ptr(),
            wide(&replacement).as_ptr(),
            wide(&backup).as_ptr(),
            0,
            std::ptr::null(),
            std::ptr::null(),
        )
    };
    if result == 0 {
        let error = io::Error::last_os_error();
        return Err(SaveError::Replacement {
            error,
            recovery_directory: recovery,
        });
    }
    // The backup is retained if its identity differs from the locked original,
    // if verification fails, or if cleanup is denied.
    let warning =
        match fs::read(&backup).and_then(|data| digest_bytes(&data).map_err(io::Error::other)) {
            Ok(hash) if hash == old_digest => {
                match fs::remove_file(&backup).and_then(|_| fs::remove_dir(&recovery)) {
                    Ok(()) => None,
                    Err(error) => Some(format!(
                        "The previous file could not be cleaned up at {}: {error}",
                        recovery.display()
                    )),
                }
            }
            Ok(_) => Some(format!(
                "The prior file changed during replacement and was retained at {}",
                backup.display()
            )),
            Err(error) => Some(format!(
                "The prior file could not be verified and was retained at {}: {error}",
                backup.display()
            )),
        };
    Ok(SaveOutcome { digest, warning })
}
fn digest_bytes(bytes: &[u8]) -> Result<[u8; 32], SaveError> {
    digest(bytes)
}
