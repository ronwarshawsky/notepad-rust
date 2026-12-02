//! Windows per-user sign-in startup registration.
use std::{ffi::OsStr, io, os::windows::ffi::OsStrExt, path::Path, ptr};
use windows_sys::Win32::{
    Foundation::{ERROR_FILE_NOT_FOUND, ERROR_SUCCESS},
    System::Registry::*,
};
const RUN_KEY: &str = "Software\\Microsoft\\Windows\\CurrentVersion\\Run";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StartupState {
    Disabled,
    Enabled,
    Foreign,
}
struct Key(HKEY);
impl Drop for Key {
    fn drop(&mut self) {
        unsafe {
            RegCloseKey(self.0);
        }
    }
}
fn wide(value: &OsStr) -> Vec<u16> {
    value.encode_wide().chain(Some(0)).collect()
}
fn open(write: bool) -> io::Result<Key> {
    let mut key = ptr::null_mut();
    let access = KEY_QUERY_VALUE | if write { KEY_SET_VALUE } else { 0 };
    let error = unsafe {
        RegOpenKeyExW(
            HKEY_CURRENT_USER,
            wide(OsStr::new(RUN_KEY)).as_ptr(),
            0,
            access,
            &mut key,
        )
    };
    if error != ERROR_SUCCESS {
        return Err(io::Error::from_raw_os_error(error as i32));
    }
    Ok(Key(key))
}
fn expected(executable: &Path, session: &Path) -> Vec<u16> {
    fn quoted(path: &Path, value: &mut Vec<u16>) {
        value.push('"' as u16);
        let units: Vec<u16> = path.as_os_str().encode_wide().collect();
        let trailing = units
            .iter()
            .rev()
            .take_while(|unit| **unit == '\\' as u16)
            .count();
        value.extend(&units);
        value.extend(std::iter::repeat_n('\\' as u16, trailing));
        value.push('"' as u16);
    }
    let mut value = Vec::new();
    quoted(executable, &mut value);
    value.extend(" --session-path ".encode_utf16());
    quoted(session, &mut value);
    value.push(0);
    value
}
fn read(key: &Key, name: &str) -> io::Result<Option<(u32, Vec<u16>)>> {
    let name = wide(OsStr::new(name));
    let mut kind = 0;
    let mut length = 0;
    let error = unsafe {
        RegQueryValueExW(
            key.0,
            name.as_ptr(),
            ptr::null(),
            &mut kind,
            ptr::null_mut(),
            &mut length,
        )
    };
    if error == ERROR_FILE_NOT_FOUND {
        return Ok(None);
    }
    if error != ERROR_SUCCESS {
        return Err(io::Error::from_raw_os_error(error as i32));
    }
    if length % 2 != 0 {
        return Ok(Some((kind, Vec::new())));
    }
    let mut bytes = vec![0u8; length as usize];
    let error = unsafe {
        RegQueryValueExW(
            key.0,
            name.as_ptr(),
            ptr::null(),
            &mut kind,
            bytes.as_mut_ptr(),
            &mut length,
        )
    };
    if error != ERROR_SUCCESS {
        return Err(io::Error::from_raw_os_error(error as i32));
    }
    if length % 2 != 0 || length as usize > bytes.len() {
        return Ok(Some((kind, Vec::new())));
    }
    bytes.truncate(length as usize);
    Ok(Some((
        kind,
        bytes
            .chunks_exact(2)
            .map(|c| u16::from_le_bytes([c[0], c[1]]))
            .collect(),
    )))
}
fn status_in(key: &Key, name: &str, executable: &Path, session: &Path) -> io::Result<StartupState> {
    Ok(match read(key, name)? {
        None => StartupState::Disabled,
        Some((kind, value)) if kind == REG_SZ && value == expected(executable, session) => {
            StartupState::Enabled
        }
        Some(_) => StartupState::Foreign,
    })
}
fn validate(name: &str, executable: &Path, session: &Path) -> io::Result<()> {
    if name.is_empty()
        || name.contains('\0')
        || !executable.is_absolute()
        || !session.is_absolute()
        || session
            .as_os_str()
            .encode_wide()
            .any(|unit| unit == 0 || unit == 34)
        || executable.as_os_str().encode_wide().any(|unit| unit == 34)
        || executable.as_os_str().encode_wide().any(|unit| unit == 0)
    {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "invalid startup name or executable path",
        ));
    }
    Ok(())
}
pub fn status(name: &str, executable: &Path, session: &Path) -> io::Result<StartupState> {
    validate(name, executable, session)?;
    status_in(&open(false)?, name, executable, session)
}
/// Never deliberately replace or delete a registration belonging to another command.
pub fn set_enabled(name: &str, executable: &Path, session: &Path, enabled: bool) -> io::Result<()> {
    validate(name, executable, session)?;
    let key = open(true)?;
    let state = status_in(&key, name, executable, session)?;
    if state == StartupState::Foreign {
        return Err(io::Error::new(
            io::ErrorKind::AlreadyExists,
            "the startup value belongs to a different command",
        ));
    }
    if (state == StartupState::Enabled) == enabled {
        return Ok(());
    }
    let name = wide(OsStr::new(name));
    let error = if enabled {
        let value = expected(executable, session);
        unsafe {
            RegSetValueExW(
                key.0,
                name.as_ptr(),
                0,
                REG_SZ,
                value.as_ptr().cast(),
                (value.len() * 2) as u32,
            )
        }
    } else {
        unsafe { RegDeleteValueW(key.0, name.as_ptr()) }
    };
    if error != ERROR_SUCCESS {
        return Err(io::Error::from_raw_os_error(error as i32));
    }
    Ok(())
}
