use rust_notepad::startup::{self, StartupState};
use std::{ffi::OsStr, os::windows::ffi::OsStrExt, path::Path, ptr};
use windows_sys::Win32::{Foundation::ERROR_SUCCESS, System::Registry::*};
fn wide(s: &OsStr) -> Vec<u16> {
    s.encode_wide().chain(Some(0)).collect()
}
struct Cleanup(String);
impl Drop for Cleanup {
    fn drop(&mut self) {
        unsafe {
            let mut key = ptr::null_mut();
            if RegOpenKeyExW(
                HKEY_CURRENT_USER,
                wide(OsStr::new(
                    "Software\\Microsoft\\Windows\\CurrentVersion\\Run",
                ))
                .as_ptr(),
                0,
                KEY_SET_VALUE,
                &mut key,
            ) == ERROR_SUCCESS
            {
                RegDeleteValueW(key, wide(OsStr::new(&self.0)).as_ptr());
                RegCloseKey(key);
            }
        }
    }
}
#[test]
#[ntest::timeout(15000)]
fn toggles_real_per_user_startup_and_preserves_other_commands() {
    let name = format!(
        "RustNotepad-Test-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    );
    let executable = Path::new(env!("CARGO_BIN_EXE_rust-notepad"));
    let dir = tempfile::tempdir().unwrap();
    let session = dir.path().join("session file.sqlite");
    assert_eq!(
        startup::status(&name, executable, &session).unwrap(),
        StartupState::Disabled
    );
    let _cleanup = Cleanup(name.clone());
    startup::set_enabled(&name, executable, &session, true).unwrap();
    assert_eq!(
        startup::status(&name, executable, &session).unwrap(),
        StartupState::Enabled
    );
    let other = Path::new("C:\\Windows\\System32\\notepad.exe");
    assert_eq!(
        startup::status(&name, other, &session).unwrap(),
        StartupState::Foreign
    );
    assert!(startup::set_enabled(&name, other, &session, false).is_err());
    assert!(startup::set_enabled(&name, other, &session, true).is_err());
    assert_eq!(
        startup::status(&name, executable, &session).unwrap(),
        StartupState::Enabled
    );
    startup::set_enabled(&name, executable, &session, false).unwrap();
    assert_eq!(
        startup::status(&name, executable, &session).unwrap(),
        StartupState::Disabled
    );
}
