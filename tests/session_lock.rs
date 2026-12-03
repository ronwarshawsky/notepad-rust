use rust_notepad::session_lock;

#[test]
#[ntest::timeout(30000)]
fn session_ownership_excludes_another_handle_and_releases_on_drop() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("session.sqlite");
    let first = session_lock::acquire(&path).unwrap();
    let error = match session_lock::acquire(&path) { Ok(_) => panic!("second owner acquired the same session"), Err(error) => error };
    assert_eq!(error.raw_os_error(), Some(32));
    drop(first);
    let _next = session_lock::acquire(&path).unwrap();
}

#[test]
#[ignore = "requires a running NR process in a different Windows session"]
#[ntest::timeout(30000)]
fn a_real_nr_process_in_another_windows_session_excludes_this_owner() {
    use windows_sys::Win32::System::{RemoteDesktop::ProcessIdToSessionId, Threading::GetCurrentProcessId};
    let path = std::path::PathBuf::from(std::env::var_os("NR_CROSS_SESSION_PATH").expect("NR_CROSS_SESSION_PATH"));
    let other_pid: u32 = std::env::var("NR_CROSS_SESSION_PID").expect("NR_CROSS_SESSION_PID").parse().unwrap();
    let (mut current, mut other) = (0, 0);
    assert_ne!(unsafe { ProcessIdToSessionId(GetCurrentProcessId(), &mut current) }, 0);
    assert_ne!(unsafe { ProcessIdToSessionId(other_pid, &mut other) }, 0);
    assert_ne!(current, other, "test processes must run in different Windows sessions");
    let error = match session_lock::acquire(&path) { Ok(_) => panic!("a second Windows session acquired the active NR database"), Err(error) => error };
    assert_eq!(error.raw_os_error(), Some(32));
}
