//! Run only inside an explicitly selected background Windows desktop session.
use rust_notepad::{
    editor::Editor,
    text_file::Encoding,
    workspace::{Store, Tab, Window},
};
use std::{
    collections::HashSet,
    process::{Child, Command, Stdio},
    thread,
    time::{Duration, Instant},
};
use windows_sys::Win32::{
    Foundation::{HWND, LPARAM},
    Graphics::Gdi::{GetDC, GetPixel, ReleaseDC},
    UI::{
        Controls::{EM_CANUNDO, EM_UNDO, EM_GETLINECOUNT, EM_GETSEL, EM_SETSEL, TCM_GETCURSEL, TCM_GETITEMCOUNT},
        WindowsAndMessaging::*,
    },
};

struct OwnedChild(Child);
impl Drop for OwnedChild {
    fn drop(&mut self) {
        if matches!(self.0.try_wait(), Ok(None)) {
            let _ = self.0.kill();
            let _ = self.0.wait();
        }
    }
}
fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(Some(0)).collect()
}
unsafe extern "system" fn collect(hwnd: HWND, param: LPARAM) -> i32 {
    let target = unsafe { &mut *(param as *mut (u32, Vec<HWND>)) };
    let mut pid = 0;
    unsafe {
        GetWindowThreadProcessId(hwnd, &mut pid);
    }
    if pid == target.0 && unsafe { IsWindowVisible(hwnd) } != 0 {
        target.1.push(hwnd);
    }
    1
}
fn visible_windows(pid: u32) -> Vec<HWND> {
    let mut target = (pid, Vec::new());
    unsafe {
        EnumWindows(Some(collect), &mut target as *mut _ as LPARAM);
    }
    target.1
}
fn send(hwnd: HWND, message: u32, wparam: usize, lparam: isize) -> isize {
    let mut result = 0usize;
    let delivered = unsafe {
        SendMessageTimeoutW(
            hwnd,
            message,
            wparam,
            lparam,
            SMTO_ABORTIFHUNG,
            5000,
            &mut result,
        )
    };
    assert_ne!(
        delivered, 0,
        "window failed to respond to message {message}"
    );
    result as isize
}
fn start(path: &std::path::Path) -> OwnedChild {
    OwnedChild(
        Command::new(env!("CARGO_BIN_EXE_rust-notepad"))
            .env("NR_SESSION_PATH", path)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .unwrap(),
    )
}
fn wait_for_windows(child: &mut OwnedChild, count: usize) -> Vec<HWND> {
    let deadline = Instant::now() + Duration::from_secs(45);
    loop {
        if let Some(status) = child.0.try_wait().unwrap() {
            panic!("application exited before windows were ready: {status}");
        }
        let windows = visible_windows(child.0.id());
        if windows.len() == count {
            // A top-level window becomes visible before the UI thread has
            // necessarily finished constructing the remainder of the session.
            let mut response = 0usize;
            if unsafe {
                SendMessageTimeoutW(windows[0], WM_NULL, 0, 0, SMTO_ABORTIFHUNG, 500, &mut response)
            } != 0 {
                return windows;
            }
        }
        assert!(
            Instant::now() < deadline,
            "expected {count} windows, observed {}",
            windows.len()
        );
        thread::sleep(Duration::from_millis(50));
    }
}
fn stop(child: &mut OwnedChild, windows: &[HWND]) {
    for hwnd in windows {
        assert_ne!(unsafe { PostMessageW(*hwnd, WM_CLOSE, 0, 0) }, 0);
    }
    let deadline = Instant::now() + Duration::from_secs(45);
    loop {
        if let Some(status) = child.0.try_wait().unwrap() {
            assert!(status.success());
            return;
        }
        assert!(
            Instant::now() < deadline,
            "application did not close its windows"
        );
        thread::sleep(Duration::from_millis(50));
    }
}
fn inspect(windows: &[HWND]) {
    let mut values = HashSet::new();
    for hwnd in windows {
        unsafe {
            let tabs = FindWindowExW(
                *hwnd,
                std::ptr::null_mut(),
                wide("SysTabControl32").as_ptr(),
                std::ptr::null(),
            );
            let edit = FindWindowExW(
                *hwnd,
                std::ptr::null_mut(),
                wide("EDIT").as_ptr(),
                std::ptr::null(),
            );
            assert!(!tabs.is_null() && !edit.is_null());
            assert_eq!(send(tabs, TCM_GETITEMCOUNT, 0, 0), 100);
            assert_eq!(send(tabs, TCM_GETCURSEL, 0, 0), 99);
            let mut buffer = vec![0u16; 128];
            let length = send(edit, WM_GETTEXT, buffer.len(), buffer.as_mut_ptr() as isize);
            assert!(length > 0);
            assert!(values.insert(String::from_utf16(&buffer[..length as usize]).unwrap()));
        }
    }
    let expected: HashSet<_> = (0..100).map(|id| format!("window {id} tab 99")).collect();
    assert_eq!(values, expected);
}

fn window_title(hwnd: HWND) -> String {
    let length = send(hwnd, WM_GETTEXTLENGTH, 0, 0) as usize;
    let mut buffer = vec![0u16; length + 1];
    let actual = send(hwnd, WM_GETTEXT, buffer.len(), buffer.as_mut_ptr() as isize) as usize;
    String::from_utf16(&buffer[..actual]).unwrap()
}

#[test]
#[ntest::timeout(90000)]
fn untitled_window_title_tracks_edits_and_survives_restart() {
    assert_eq!(std::env::var("NR_GUI_TEST").as_deref(), Ok("1"));
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("title.sqlite");
    let mut app = start(&path);
    let windows = wait_for_windows(&mut app, 1);
    let hwnd = windows[0];
    assert_eq!(window_title(hwnd), "Untitled - NR");
    let edit = unsafe { FindWindowExW(hwnd, std::ptr::null_mut(), wide("EDIT").as_ptr(), std::ptr::null()) };
    assert!(!edit.is_null());
    for unit in " \r  Привет мир  \rsecond line".encode_utf16() {
        send(edit, WM_CHAR, unit as usize, 0);
    }
    let deadline = Instant::now() + Duration::from_secs(10);
    while window_title(hwnd) != "● Untitled / Привет мир - NR" {
        assert!(Instant::now() < deadline, "edited title did not update: {:?}", window_title(hwnd));
        thread::sleep(Duration::from_millis(25));
    }
    stop(&mut app, &windows);
    let mut app = start(&path);
    let windows = wait_for_windows(&mut app, 1);
    assert_eq!(window_title(windows[0]), "● Untitled / Привет мир - NR");
    stop(&mut app, &windows);
}

#[test]
#[ntest::timeout(90000)]
fn displays_and_preserves_real_file_line_endings() {
    assert_eq!(std::env::var("NR_GUI_TEST").as_deref(), Ok("1"));
    let dir = tempfile::tempdir().unwrap();
    for (name, original, inserted_break) in [
        ("windows", "first\r\nsecond\r\nthird", Some("\r\n")),
        ("linux", "first\nsecond\nthird", Some("\n")),
        ("cr", "first\rsecond\rthird", Some("\r")),
        ("mixed", "first\nsecond\rthird\r\nfourth", None),
    ] {
        let source = dir.path().join(format!("{name}.txt"));
        let database = dir.path().join(format!("{name}.sqlite"));
        std::fs::write(&source, original).unwrap();
        {
            let mut editor = Editor::open(&database).unwrap();
            let id = editor.new_window().unwrap().id.clone();
            editor.open_file(&id, &source).unwrap();
        }
        let mut app = start(&database);
        let windows = wait_for_windows(&mut app, 1);
        let edit = unsafe { FindWindowExW(windows[0], std::ptr::null_mut(), wide("EDIT").as_ptr(), std::ptr::null()) };
        assert!(!edit.is_null());
        let expected_lines = if name == "mixed" { 4 } else { 3 };
        assert_eq!(send(edit, EM_GETLINECOUNT, 0, 0), expected_lines, "{name} line rendering");
        assert_eq!(std::fs::read(&source).unwrap(), original.as_bytes());
        let length = send(edit, WM_GETTEXTLENGTH, 0, 0);
        send(edit, EM_SETSEL, length as usize, length);
        if inserted_break.is_some() {
            send(edit, WM_CHAR, '\r' as usize, 0);
        }
        send(edit, WM_CHAR, '!' as usize, 0);
        send(windows[0], WM_COMMAND, 106, 0);
        assert_eq!(std::fs::read(&source).unwrap(), format!("{original}{}!", inserted_break.unwrap_or("")).as_bytes(), "{name} save");
        stop(&mut app, &windows);
        let mut app = start(&database);
        let windows = wait_for_windows(&mut app, 1);
        let edit = unsafe { FindWindowExW(windows[0], std::ptr::null_mut(), wide("EDIT").as_ptr(), std::ptr::null()) };
        assert_eq!(send(edit, EM_GETLINECOUNT, 0, 0), expected_lines + isize::from(inserted_break.is_some()), "{name} after restart");
        stop(&mut app, &windows);
    }
}

#[test]
#[ntest::timeout(90000)]
fn split_and_zoom_work_through_native_window_and_survive_restart() {
    assert_eq!(std::env::var("NR_GUI_TEST").as_deref(), Ok("1"));
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("split.sqlite");
    {
        let mut editor = Editor::open(&path).unwrap();
        let initial = editor.new_window().unwrap();
        let id = initial.id.clone();
        let first = initial.tabs[0].id.clone();
        editor.edit(&id, &first, "first unsaved".into(), 0, 0).unwrap();
        let second = editor.add_tab(&id).unwrap().id.clone();
        editor.edit(&id, &second, "WWWWWWWWWW second".into(), 0, 0).unwrap();
        let third = editor.add_tab(&id).unwrap().id.clone();
        editor.edit(&id, &third, "third unsaved".into(), 0, 0).unwrap();
        editor.select_tab(&id, &second).unwrap();
    }
    let mut app = start(&path);
    let windows = wait_for_windows(&mut app, 1);
    let edit = unsafe { FindWindowExW(windows[0], std::ptr::null_mut(), wide("EDIT").as_ptr(), std::ptr::null()) };
    assert!(!edit.is_null());
    let pos = |edit| (send(edit, 0xd6, 10, 0) as u32 & 0xffff) as i32; // EM_POSFROMCHAR
    let before = pos(edit);
    for _ in 0..5 { send(windows[0], WM_COMMAND, 140, 0); }
    let larger = pos(edit);
    assert!(larger > before, "zoom in should make text wider: {before} -> {larger}");
    for _ in 0..5 { send(windows[0], WM_COMMAND, 141, 0); }
    assert!(pos(edit) < larger, "zoom out should make text narrower");
    let before_wheel = pos(edit);
    send(edit, WM_MOUSEWHEEL, (120usize << 16) | 0x0008, 0); // MK_CONTROL
    let after_wheel = pos(edit);
    assert!(after_wheel > before_wheel, "Ctrl+wheel up should enlarge text: {before_wheel} -> {after_wheel}");
    send(edit, WM_MOUSEWHEEL, ((-120i16 as u16 as usize) << 16) | 0x0008, 0);
    assert!(pos(edit) < after_wheel, "Ctrl+wheel down should reduce text");
    let length = send(edit, WM_GETTEXTLENGTH, 0, 0);
    send(edit, EM_SETSEL, length as usize, length);
    send(edit, WM_CHAR, '!' as usize, 0);
    send(windows[0], WM_COMMAND, 109, 0);
    let windows = wait_for_windows(&mut app, 3);
    let read_windows = |windows: &[HWND]| {
        let mut values = HashSet::new();
        for hwnd in windows {
            let tabs = unsafe { FindWindowExW(*hwnd, std::ptr::null_mut(), wide("SysTabControl32").as_ptr(), std::ptr::null()) };
            let edit = unsafe { FindWindowExW(*hwnd, std::ptr::null_mut(), wide("EDIT").as_ptr(), std::ptr::null()) };
            assert!(!tabs.is_null() && !edit.is_null());
            assert_eq!(send(tabs, TCM_GETITEMCOUNT, 0, 0), 1);
            let mut buffer = [0u16; 128];
            let length = send(edit, WM_GETTEXT, buffer.len(), buffer.as_mut_ptr() as isize) as usize;
            assert!(values.insert(String::from_utf16(&buffer[..length]).unwrap()));
        }
        values
    };
    let expected = HashSet::from(["first unsaved".to_string(), "WWWWWWWWWW second!".to_string(), "third unsaved".to_string()]);
    assert_eq!(read_windows(&windows), expected);
    stop(&mut app, &windows);
    let mut app = start(&path);
    let windows = wait_for_windows(&mut app, 3);
    assert_eq!(read_windows(&windows), expected);
    stop(&mut app, &windows);
}

#[test]
#[ntest::timeout(90000)]
fn theme_changes_all_windows_and_restores_after_restart() {
    assert_eq!(std::env::var("NR_GUI_TEST").as_deref(), Ok("1"));
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("theme.sqlite");
    {
        let mut editor = Editor::open(&path).unwrap();
        for (index, x) in [50, 600].into_iter().enumerate() {
            let window = editor.new_window().unwrap();
            let id = window.id.clone();
            let tab = window.tabs[0].id.clone();
            editor.set_bounds(&id, x, 80, 500, 500).unwrap();
            editor.edit(&id, &tab, format!("note {index}"), 0, 0).unwrap();
        }
    }
    let pixel = |hwnd| unsafe {
        let edit = FindWindowExW(hwnd, std::ptr::null_mut(), wide("EDIT").as_ptr(), std::ptr::null());
        assert!(!edit.is_null());
        let dc = GetDC(edit);
        assert!(!dc.is_null());
        let color = GetPixel(dc, 50, 50);
        ReleaseDC(edit, dc);
        color
    };
    let wait_for_color = |windows: &[HWND], expected| {
        let deadline = Instant::now() + Duration::from_secs(10);
        loop {
            let colors: Vec<_> = windows.iter().map(|hwnd| pixel(*hwnd)).collect();
            if colors.iter().all(|color| *color == expected) { break; }
            assert!(Instant::now() < deadline, "theme colors: {colors:?}; expected {expected:#x}");
            thread::sleep(Duration::from_millis(50));
        }
    };
    let mut app = start(&path);
    let windows = wait_for_windows(&mut app, 2);
    wait_for_color(&windows, 0x00ffffff);
    send(windows[0], WM_COMMAND, 151, 0);
    wait_for_color(&windows, 0x001a1614);
    send(windows[0], WM_COMMAND, 152, 0);
    wait_for_color(&windows, 0x00494440);
    stop(&mut app, &windows);
    let mut app = start(&path);
    let windows = wait_for_windows(&mut app, 2);
    wait_for_color(&windows, 0x00494440);
    send(windows[0], WM_COMMAND, 150, 0);
    wait_for_color(&windows, 0x00ffffff);
    stop(&mut app, &windows);
}

#[test]
#[ntest::timeout(90000)]
fn typing_after_new_tab_is_saved_before_forced_restart() {
    assert_eq!(std::env::var("NR_GUI_TEST").as_deref(), Ok("1"));
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("typing.sqlite");
    let mut app = start(&path);
    let windows = wait_for_windows(&mut app, 1);
    send(windows[0], WM_COMMAND, 101, 0);
    let edit = unsafe { FindWindowExW(windows[0], std::ptr::null_mut(), wide("EDIT").as_ptr(), std::ptr::null()) };
    assert!(!edit.is_null());
    let wait_for_text = |expected: &str| {
        let deadline = Instant::now() + Duration::from_secs(10);
        loop {
            let conn = rusqlite::Connection::open_with_flags(&path, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY).unwrap();
            let stored: String = conn.query_row("select t.text from windows w join tabs t on t.window_id=w.id and t.position=w.active_tab", [], |row| row.get(0)).unwrap();
            if stored == expected { break; }
            assert!(Instant::now() < deadline, "typed text was not persisted while the tab remained open");
            thread::sleep(Duration::from_millis(50));
        }
    };
    for unit in "saved while typing 🦀".encode_utf16() { send(edit, WM_CHAR, unit as usize, 0); }
    wait_for_text("saved while typing 🦀");
    let tabs = unsafe { FindWindowExW(windows[0], std::ptr::null_mut(), wide("SysTabControl32").as_ptr(), std::ptr::null()) };
    assert!(!tabs.is_null());
    for (x, expected_index) in [(10isize, 0), (250, 1)] {
        let point = (10isize << 16) | x;
        send(tabs, WM_LBUTTONDOWN, 1, point);
        send(tabs, WM_LBUTTONUP, 0, point);
        assert_eq!(send(tabs, TCM_GETCURSEL, 0, 0), expected_index);
    }
    let length = send(edit, WM_GETTEXTLENGTH, 0, 0);
    send(edit, EM_SETSEL, length as usize, length);
    for unit in " after switch".encode_utf16() { send(edit, WM_CHAR, unit as usize, 0); }
    let expected = "saved while typing 🦀 after switch";
    wait_for_text(expected);
    app.0.kill().unwrap();
    app.0.wait().unwrap();
    let mut app = start(&path);
    let windows = wait_for_windows(&mut app, 1);
    let edit = unsafe { FindWindowExW(windows[0], std::ptr::null_mut(), wide("EDIT").as_ptr(), std::ptr::null()) };
    let mut buffer = [0u16; 128];
    let length = send(edit, WM_GETTEXT, buffer.len(), buffer.as_mut_ptr() as isize) as usize;
    assert_eq!(String::from_utf16(&buffer[..length]).unwrap(), expected);
    stop(&mut app, &windows);
}

#[test]
#[ntest::timeout(90000)]
fn close_button_preserves_active_tab_and_confirms_discard() {
    assert_eq!(std::env::var("NR_GUI_TEST").as_deref(), Ok("1"));
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("close-button.sqlite");
    {
        let mut editor = Editor::open(&path).unwrap();
        let initial = editor.new_window().unwrap();
        let id = initial.id.clone();
        let first = initial.tabs[0].id.clone();
        editor.edit(&id, &first, "first unsaved".into(), 0, 0).unwrap();
        let second = editor.add_tab(&id).unwrap().id.clone();
        editor.edit(&id, &second, "second unsaved".into(), 0, 0).unwrap();
        let third = editor.add_tab(&id).unwrap().id.clone();
        editor.edit(&id, &third, "third unsaved".into(), 0, 0).unwrap();
    }
    let mut app = start(&path);
    let windows = wait_for_windows(&mut app, 1);
    let hwnd = windows[0];
    let edit = unsafe { FindWindowExW(hwnd, std::ptr::null_mut(), wide("EDIT").as_ptr(), std::ptr::null()) };
    let tabs = unsafe { FindWindowExW(hwnd, std::ptr::null_mut(), wide("SysTabControl32").as_ptr(), std::ptr::null()) };
    assert!(!edit.is_null() && !tabs.is_null());
    let length = send(edit, WM_GETTEXTLENGTH, 0, 0);
    send(edit, EM_SETSEL, length as usize, length);
    send(edit, WM_CHAR, '!' as usize, 0);
    assert_ne!(send(edit, EM_CANUNDO, 0, 0), 0);
    let click_close = || {
        let point = (12isize << 16) | 230;
        unsafe { assert_ne!(PostMessageW(tabs, WM_LBUTTONDOWN, 1, point), 0); assert_ne!(PostMessageW(tabs, WM_LBUTTONUP, 0, point), 0); }
    };
    let wait_dialog = || {
        let deadline = Instant::now() + Duration::from_secs(10);
        loop {
            for window in visible_windows(app.0.id()) {
                let mut class = [0u16; 64];
                let length = unsafe { GetClassNameW(window, class.as_mut_ptr(), class.len() as i32) } as usize;
                if String::from_utf16_lossy(&class[..length]) == "#32770" { return window; }
            }
            assert!(Instant::now() < deadline, "close confirmation did not appear");
            thread::sleep(Duration::from_millis(25));
        }
    };
    click_close();
    let dialog = wait_dialog();
    let mut child = std::ptr::null_mut();
    let mut identifies_target = false;
    loop {
        child = unsafe { FindWindowExW(dialog, child, wide("STATIC").as_ptr(), std::ptr::null()) };
        if child.is_null() { break; }
        let mut label = [0u16; 256];
        let length = send(child, WM_GETTEXT, label.len(), label.as_mut_ptr() as isize) as usize;
        if String::from_utf16_lossy(&label[..length]).contains("first unsaved") { identifies_target = true; }
    }
    assert!(identifies_target, "confirmation must identify the tab being closed");
    send(dialog, WM_COMMAND, IDCANCEL as usize, 0);
    assert_eq!(send(tabs, TCM_GETITEMCOUNT, 0, 0), 3);
    assert_eq!(send(tabs, TCM_GETCURSEL, 0, 0), 2);
    click_close();
    send(wait_dialog(), WM_COMMAND, IDNO as usize, 0);
    assert_eq!(send(tabs, TCM_GETITEMCOUNT, 0, 0), 2);
    assert_eq!(send(tabs, TCM_GETCURSEL, 0, 0), 1);
    assert_ne!(send(edit, EM_CANUNDO, 0, 0), 0, "closing an inactive tab must preserve undo");
    let mut text = [0u16; 128];
    let length = send(edit, WM_GETTEXT, text.len(), text.as_mut_ptr() as isize) as usize;
    assert_eq!(String::from_utf16(&text[..length]).unwrap(), "third unsaved!");
    stop(&mut app, &windows);
    let restored = Editor::open(&path).unwrap();
    let texts: Vec<_> = restored.windows()[0].tabs.iter().map(|tab| tab.text.as_str()).collect();
    assert_eq!(texts, ["second unsaved", "third unsaved!"]);

    let race_path = dir.path().join("close-race.sqlite");
    {
        let mut editor = Editor::open(&race_path).unwrap();
        let window = editor.new_window().unwrap();
        let id = window.id.clone();
        let first = window.tabs[0].id.clone();
        editor.add_tab(&id).unwrap();
        editor.select_tab(&id, &first).unwrap();
    }
    let mut race = start(&race_path);
    let windows = wait_for_windows(&mut race, 1);
    let tabs = unsafe { FindWindowExW(windows[0], std::ptr::null_mut(), wide("SysTabControl32").as_ptr(), std::ptr::null()) };
    let point = (12isize << 16) | 230;
    send(tabs, WM_LBUTTONDOWN, 1, point);
    send(windows[0], WM_COMMAND, 104, 0);
    send(tabs, WM_LBUTTONUP, 0, point);
    assert_eq!(send(tabs, TCM_GETITEMCOUNT, 0, 0), 1, "a held click must not close a different tab");
    stop(&mut race, &windows);

    let save_path = dir.path().join("close-save.sqlite");
    let source = dir.path().join("source.txt");
    std::fs::write(&source, b"before").unwrap();
    {
        let mut editor = Editor::open(&save_path).unwrap();
        let window = editor.new_window().unwrap();
        let id = window.id.clone();
        let file_tab = editor.open_file(&id, &source).unwrap().id.clone();
        editor.edit(&id, &file_tab, "saved from close".into(), 0, 0).unwrap();
        let active = editor.add_tab(&id).unwrap().id.clone();
        editor.edit(&id, &active, "keep this note".into(), 0, 0).unwrap();
    }
    let mut saving = start(&save_path);
    let windows = wait_for_windows(&mut saving, 1);
    let tabs = unsafe { FindWindowExW(windows[0], std::ptr::null_mut(), wide("SysTabControl32").as_ptr(), std::ptr::null()) };
    let point = (12isize << 16) | 470;
    unsafe { assert_ne!(PostMessageW(tabs, WM_LBUTTONDOWN, 1, point), 0); assert_ne!(PostMessageW(tabs, WM_LBUTTONUP, 0, point), 0); }
    let deadline = Instant::now() + Duration::from_secs(10);
    let dialog = loop {
        let dialog = visible_windows(saving.0.id()).into_iter().find(|hwnd| {
            let mut class = [0u16; 64];
            let n = unsafe { GetClassNameW(*hwnd, class.as_mut_ptr(), class.len() as i32) } as usize;
            String::from_utf16_lossy(&class[..n]) == "#32770"
        });
        if let Some(dialog) = dialog { break dialog; }
        assert!(Instant::now() < deadline, "save confirmation did not appear");
        thread::sleep(Duration::from_millis(25));
    };
    send(dialog, WM_COMMAND, IDYES as usize, 0);
    let deadline = Instant::now() + Duration::from_secs(10);
    while std::fs::read(&source).unwrap() != b"saved from close" || send(tabs, TCM_GETITEMCOUNT, 0, 0) != 2 {
        assert!(Instant::now() < deadline, "save and close did not complete");
        thread::sleep(Duration::from_millis(25));
    }
    assert_eq!(std::fs::read(&source).unwrap(), b"saved from close");
    assert_eq!(send(tabs, TCM_GETITEMCOUNT, 0, 0), 2);
    let edit = unsafe { FindWindowExW(windows[0], std::ptr::null_mut(), wide("EDIT").as_ptr(), std::ptr::null()) };
    let mut buffer = [0u16; 128];
    let length = send(edit, WM_GETTEXT, buffer.len(), buffer.as_mut_ptr() as isize) as usize;
    assert_eq!(String::from_utf16(&buffer[..length]).unwrap(), "keep this note");
    stop(&mut saving, &windows);
}

#[test]
#[ntest::timeout(90000)]
fn search_finds_tabs_across_windows_and_reopens_closed_window() {
    assert_eq!(std::env::var("NR_GUI_TEST").as_deref(), Ok("1"));
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("search.sqlite");
    {
        let mut editor = Editor::open(&path).unwrap();
        let first = editor.new_window().unwrap();
        let first_id = first.id.clone();
        let alpha = first.tabs[0].id.clone();
        editor.edit(&first_id, &alpha, "Alpha project notes".into(), 0, 0).unwrap();
        let bravo = editor.add_tab(&first_id).unwrap().id.clone();
        editor.edit(&first_id, &bravo, "Bravo release checklist".into(), 0, 0).unwrap();
        let second = editor.new_window().unwrap();
        let second_id = second.id.clone();
        let tab = second.tabs[0].id.clone();
        editor.edit(&second_id, &tab, "Мировой проект".into(), 0, 0).unwrap();
        editor.set_theme(rust_notepad::theme::Theme::Dark).unwrap();
    }
    let mut app = start(&path);
    let windows = wait_for_windows(&mut app, 2);
    let edit_of = |hwnd| unsafe { FindWindowExW(hwnd, std::ptr::null_mut(), wide("EDIT").as_ptr(), std::ptr::null()) };
    let text_of = |hwnd| {
        let edit = edit_of(hwnd);
        let mut buffer = [0u16; 128];
        let length = send(edit, WM_GETTEXT, buffer.len(), buffer.as_mut_ptr() as isize) as usize;
        String::from_utf16(&buffer[..length]).unwrap()
    };
    let first = *windows.iter().find(|hwnd| text_of(**hwnd) == "Bravo release checklist").unwrap();
    let second = *windows.iter().find(|hwnd| text_of(**hwnd) == "Мировой проект").unwrap();
    let pid = app.0.id();
    let search_window = |pid, should_exist| {
        let deadline = Instant::now() + Duration::from_secs(10);
        loop {
            let found = visible_windows(pid).into_iter().find(|hwnd| {
                let mut class = [0u16; 64];
                let n = unsafe { GetClassNameW(*hwnd, class.as_mut_ptr(), class.len() as i32) } as usize;
                String::from_utf16_lossy(&class[..n]) == "RustNotepadTabSearch"
            });
            if found.is_some() == should_exist { return found; }
            assert!(Instant::now() < deadline, "search window state did not change");
            thread::sleep(Duration::from_millis(25));
        }
    };
    let filter_and_open = |owner, query: &str, expected_count| {
        send(owner, WM_COMMAND, 142, 0);
        let search = search_window(pid, true).unwrap();
        let edit = unsafe { GetDlgItem(search, 301) };
        let list = unsafe { GetDlgItem(search, 302) };
        assert!(!edit.is_null() && !list.is_null());
        assert_eq!(send(list, LB_GETCOUNT, 0, 0), 3);
        for unit in query.encode_utf16() { send(edit, WM_CHAR, unit as usize, 0); }
        assert_eq!(send(list, LB_GETCOUNT, 0, 0), expected_count);
        let point = (5isize << 16) | 8;
        send(list, WM_LBUTTONDOWN, 1, point);
        send(list, WM_LBUTTONUP, 0, point);
        unsafe { assert_ne!(PostMessageW(list, WM_LBUTTONDBLCLK, 1, point), 0); }
        search_window(pid, false);
    };
    filter_and_open(second, "aLpHa", 1);
    assert_eq!(text_of(first), "Alpha project notes");
    assert_eq!(text_of(second), "Мировой проект");
    unsafe { assert_ne!(PostMessageW(second, WM_CLOSE, 0, 0), 0); }
    wait_for_windows(&mut app, 1);
    filter_and_open(first, "прОЕкт", 1);
    let windows = wait_for_windows(&mut app, 2);
    let visible: HashSet<_> = windows.iter().map(|hwnd| text_of(*hwnd)).collect();
    assert_eq!(visible, HashSet::from(["Alpha project notes".to_string(), "Мировой проект".to_string()]));
    stop(&mut app, &windows);
    let mut app = start(&path);
    let windows = wait_for_windows(&mut app, 2);
    let visible: HashSet<_> = windows.iter().map(|hwnd| text_of(*hwnd)).collect();
    assert_eq!(visible, HashSet::from(["Alpha project notes".to_string(), "Мировой проект".to_string()]));
    stop(&mut app, &windows);
}

#[test]
#[ntest::timeout(90000)]
fn status_bar_tracks_logical_caret_and_visibility_across_restart() {
    assert_eq!(std::env::var("NR_GUI_TEST").as_deref(), Ok("1"));
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("status.sqlite");
    {
        let mut store = Store::open(&path).unwrap();
        let mut window = Window {
            id: "status-window".into(), revision: 0, x: 100, y: 100, width: 800, height: 600,
            active_tab: 0, word_wrap: false,
            tabs: vec![Tab { id: "status-tab".into(), path: None, text: "alpha\r\n🦀bravo\ncharlie\rdelta".into(),
                encoding: Encoding::Utf8, dirty: true, baseline: None, label: None, selection_start: 9, selection_end: 9 }],
        };
        store.save_window(&mut window).unwrap();
    }
    let mut app = start(&path);
    let windows = wait_for_windows(&mut app, 1);
    let hwnd = windows[0];
    let edit = unsafe { GetDlgItem(hwnd, 201) };
    let status = unsafe { GetDlgItem(hwnd, 203) };
    assert!(!edit.is_null() && !status.is_null());
    let wait_text = |expected: &str| {
        let deadline = Instant::now() + Duration::from_secs(10);
        loop {
            let mut buffer = [0u16; 128];
            let n = send(status, WM_GETTEXT, buffer.len(), buffer.as_mut_ptr() as isize) as usize;
            let actual = String::from_utf16(&buffer[..n]).unwrap();
            if actual.trim() == expected { break; }
            assert!(Instant::now() < deadline, "expected {expected}, got {actual:?}");
            thread::sleep(Duration::from_millis(25));
        }
    };
    wait_text("Ln 2, Col 2");
    send(edit, EM_SETSEL, 17, 17);
    wait_text("Ln 3, Col 3");
    send(edit, WM_CHAR, '\r' as usize, 0);
    wait_text("Ln 4, Col 1");
    let mut before = std::mem::MaybeUninit::zeroed();
    assert_ne!(unsafe { GetWindowRect(edit, before.as_mut_ptr()) }, 0);
    let before: windows_sys::Win32::Foundation::RECT = unsafe { before.assume_init() };
    send(hwnd, WM_COMMAND, 144, 0);
    let deadline = Instant::now() + Duration::from_secs(10);
    while unsafe { IsWindowVisible(status) } != 0 {
        assert!(Instant::now() < deadline); thread::sleep(Duration::from_millis(25));
    }
    let mut after = std::mem::MaybeUninit::zeroed();
    assert_ne!(unsafe { GetWindowRect(edit, after.as_mut_ptr()) }, 0);
    let after: windows_sys::Win32::Foundation::RECT = unsafe { after.assume_init() };
    assert!(after.bottom - after.top > before.bottom - before.top);
    assert_ne!(send(edit, EM_CANUNDO, 0, 0), 0, "hiding the status bar must preserve undo");
    send(hwnd, WM_COMMAND, 102, 0);
    let windows = wait_for_windows(&mut app, 2);
    for window in &windows { assert_eq!(unsafe { IsWindowVisible(GetDlgItem(*window, 203)) }, 0); }
    send(hwnd, WM_COMMAND, 144, 0);
    let deadline = Instant::now() + Duration::from_secs(10);
    while windows.iter().any(|window| unsafe { IsWindowVisible(GetDlgItem(*window, 203)) } == 0) {
        assert!(Instant::now() < deadline); thread::sleep(Duration::from_millis(25));
    }
    stop(&mut app, &windows);
    let mut app = start(&path);
    let windows = wait_for_windows(&mut app, 2);
    for window in &windows { assert_ne!(unsafe { IsWindowVisible(GetDlgItem(*window, 203)) }, 0); }
    send(windows[0], WM_COMMAND, 144, 0);
    let deadline = Instant::now() + Duration::from_secs(10);
    while windows.iter().any(|window| unsafe { IsWindowVisible(GetDlgItem(*window, 203)) } != 0) {
        assert!(Instant::now() < deadline); thread::sleep(Duration::from_millis(25));
    }
    stop(&mut app, &windows);
    let mut app = start(&path);
    let windows = wait_for_windows(&mut app, 2);
    for window in &windows { assert_eq!(unsafe { IsWindowVisible(GetDlgItem(*window, 203)) }, 0); }
    stop(&mut app, &windows);
}

#[test]
#[ntest::timeout(90000)]
fn word_wrap_preserves_file_text_selection_zoom_and_undo_across_restart() {
    assert_eq!(std::env::var("NR_GUI_TEST").as_deref(), Ok("1"));
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("wrap.sqlite");
    let source = dir.path().join("mixed.txt");
    let original = format!("{}\r\n🦀last\nthird\r", "word ".repeat(90));
    std::fs::write(&source, &original).unwrap();
    {
        let mut editor = Editor::open(&path).unwrap();
        let window = editor.new_window().unwrap();
        let id = window.id.clone();
        editor.open_file(&id, &source).unwrap();
    }
    let mut app = start(&path);
    let windows = wait_for_windows(&mut app, 1);
    let hwnd = windows[0];
    let mut edit = unsafe { GetDlgItem(hwnd, 201) };
    assert!(!edit.is_null());
    let text_of = |edit| {
        let len = send(edit, WM_GETTEXTLENGTH, 0, 0) as usize;
        let mut buffer = vec![0u16; len + 1];
        let copied = send(edit, WM_GETTEXT, buffer.len(), buffer.as_mut_ptr() as isize) as usize;
        String::from_utf16(&buffer[..copied]).unwrap()
    };
    let unwrapped_lines = send(edit, EM_GETLINECOUNT, 0, 0);
    assert_eq!(unwrapped_lines, 4);
    send(edit, EM_SETSEL, 5, 5);
    send(edit, WM_CHAR, 'Z' as usize, 0);
    let mut edited = original.clone();
    edited.insert(5, 'Z');
    assert_eq!(text_of(edit), edited);
    assert_ne!(send(edit, EM_CANUNDO, 0, 0), 0);
    send(edit, EM_SETSEL, 3, 7);
    for _ in 0..3 { send(hwnd, WM_COMMAND, 140, 0); }
    let position_before = (send(edit, 0xd6, 10, 0) as u32) & 0xffff;
    let wait_replacement = |old: HWND| {
        let deadline = Instant::now() + Duration::from_secs(10);
        loop {
            let current = unsafe { GetDlgItem(hwnd, 201) };
            if !current.is_null() && current != old { return current; }
            for window in visible_windows(app.0.id()) {
                let mut class = [0u16; 64];
                let n = unsafe { GetClassNameW(window, class.as_mut_ptr(), class.len() as i32) } as usize;
                if String::from_utf16_lossy(&class[..n]) == "#32770" {
                    let mut child = std::ptr::null_mut();
                    let mut message = String::new();
                    loop {
                        child = unsafe { FindWindowExW(window, child, wide("STATIC").as_ptr(), std::ptr::null()) };
                        if child.is_null() { break; }
                        let mut text = [0u16; 512];
                        let n = send(child, WM_GETTEXT, text.len(), text.as_mut_ptr() as isize) as usize;
                        message.push_str(&String::from_utf16_lossy(&text[..n]));
                    }
                    panic!("word wrap reported: {message}");
                }
            }
            assert!(Instant::now() < deadline, "editor was not replaced after changing wrap");
            thread::sleep(Duration::from_millis(25));
        }
    };
    unsafe { assert_ne!(PostMessageW(hwnd, WM_COMMAND, 143, 0), 0); }
    edit = wait_replacement(edit);
    assert!(send(edit, EM_GETLINECOUNT, 0, 0) > unwrapped_lines);
    assert_eq!(text_of(edit), edited);
    let selection = send(edit, EM_GETSEL, 0, 0) as u32;
    assert_eq!((selection & 0xffff, selection >> 16), (3, 7));
    assert_eq!((send(edit, 0xd6, 10, 0) as u32) & 0xffff, position_before);
    assert_ne!(send(edit, EM_UNDO, 0, 0), 0);
    assert_eq!(text_of(edit), original);
    assert_ne!(send(edit, EM_UNDO, 0, 0), 0);
    assert_eq!(text_of(edit), edited);
    send(edit, EM_SETSEL, 200, 200);
    let status = unsafe { GetDlgItem(hwnd, 203) };
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        let mut buffer = [0u16; 128];
        let n = send(status, WM_GETTEXT, buffer.len(), buffer.as_mut_ptr() as isize) as usize;
        if String::from_utf16(&buffer[..n]).unwrap().trim() == "Ln 1, Col 201" { break; }
        assert!(Instant::now() < deadline, "status must count logical rather than wrapped lines");
        thread::sleep(Duration::from_millis(25));
    }
    send(edit, EM_SETSEL, 1, 4);
    send(edit, 0x00c2, 1, wide("🦀").as_ptr() as isize);
    let mut replaced = edited.clone();
    replaced.replace_range(1..4, "🦀");
    assert_eq!(text_of(edit), replaced);
    unsafe { assert_ne!(PostMessageW(hwnd, WM_COMMAND, 143, 0), 0); }
    edit = wait_replacement(edit);
    assert_eq!(send(edit, EM_GETLINECOUNT, 0, 0), unwrapped_lines);
    assert_eq!(text_of(edit), replaced);
    assert_ne!(send(edit, EM_UNDO, 0, 0), 0);
    assert_eq!(text_of(edit), edited);
    assert_ne!(send(edit, EM_UNDO, 0, 0), 0);
    assert_eq!(text_of(edit), replaced);
    send(edit, EM_SETSEL, 1, 3);
    send(edit, 0x00c2, 1, wide("").as_ptr() as isize);
    let mut deleted = replaced.clone();
    deleted.replace_range(1..5, "");
    assert_eq!(text_of(edit), deleted);
    unsafe { assert_ne!(PostMessageW(hwnd, WM_COMMAND, 143, 0), 0); }
    edit = wait_replacement(edit);
    assert!(send(edit, EM_GETLINECOUNT, 0, 0) > unwrapped_lines);
    assert_eq!(text_of(edit), deleted);
    assert_ne!(send(edit, EM_UNDO, 0, 0), 0);
    assert_eq!(text_of(edit), replaced);
    assert_ne!(send(edit, EM_UNDO, 0, 0), 0);
    assert_eq!(text_of(edit), deleted);
    send(hwnd, WM_COMMAND, 106, 0);
    assert_eq!(std::fs::read(&source).unwrap(), deleted.as_bytes());
    stop(&mut app, &windows);
    let mut app = start(&path);
    let windows = wait_for_windows(&mut app, 1);
    let edit = unsafe { GetDlgItem(windows[0], 201) };
    assert_eq!(text_of(edit), deleted);
    assert!(send(edit, EM_GETLINECOUNT, 0, 0) > unwrapped_lines);
    stop(&mut app, &windows);
}

#[test]
#[ntest::timeout(180000)]
fn restores_100_windows_with_100_tabs_each_through_native_runtime() {
    assert_eq!(
        std::env::var("NR_GUI_TEST").as_deref(),
        Ok("1"),
        "run this test only in the designated background desktop"
    );
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("session.sqlite");
    {
        let mut store = Store::open(&path).unwrap();
        for id in 0..100 {
            let tabs = (0..100)
                .map(|n| Tab {
                    id: format!("tab-{id}-{n}"),
                    path: None,
                    text: format!("window {id} tab {n}"),
                    encoding: Encoding::Utf8,
                    dirty: true,
                    baseline: None,
                    label: None,
                    selection_start: 0,
                    selection_end: 0,
                })
                .collect();
            let mut window = Window {
                id: format!("window-{id}"),
                revision: 0,
                x: 100,
                y: 100,
                width: 800,
                height: 600,
                active_tab: 99,
                word_wrap: false,
                tabs,
            };
            store.save_window(&mut window).unwrap();
        }
    }
    let first_start = Instant::now();
    let mut first = start(&path);
    let windows = wait_for_windows(&mut first, 100);
    inspect(&windows);
    println!(
        "First launch, 100 windows inspected: {:?}",
        first_start.elapsed()
    );
    let search_start = Instant::now();
    send(windows[0], WM_COMMAND, 142, 0);
    let search = visible_windows(first.0.id()).into_iter().find(|hwnd| {
        let mut class = [0u16; 64];
        let length = unsafe { GetClassNameW(*hwnd, class.as_mut_ptr(), class.len() as i32) } as usize;
        String::from_utf16_lossy(&class[..length]) == "RustNotepadTabSearch"
    }).expect("search window should open");
    let search_edit = unsafe { GetDlgItem(search, 301) };
    let search_list = unsafe { GetDlgItem(search, 302) };
    assert!(!search_edit.is_null() && !search_list.is_null());
    assert_eq!(send(search_list, LB_GETCOUNT, 0, 0), 10_000);
    for unit in "window 73 tab 99".encode_utf16() { send(search_edit, WM_CHAR, unit as usize, 0); }
    assert_eq!(send(search_list, LB_GETCOUNT, 0, 0), 1);
    send(search, WM_COMMAND, IDOK as usize, 0);
    println!("10,000 tabs listed and filtered: {:?}", search_start.elapsed());
    inspect(&windows);
    let first_close = Instant::now();
    stop(&mut first, &windows);
    println!("First close, 100 windows: {:?}", first_close.elapsed());
    let second_start = Instant::now();
    let mut second = start(&path);
    let windows = wait_for_windows(&mut second, 100);
    inspect(&windows);
    println!(
        "Restart, 100 windows inspected: {:?}",
        second_start.elapsed()
    );
    let second_close = Instant::now();
    stop(&mut second, &windows);
    println!("Second close, 100 windows: {:?}", second_close.elapsed());
    let mixed_path = dir.path().join("mixed.sqlite");
    let original = "first\nsecond\rthird\r\nfourth";
    {
        let mut store = Store::open(&mixed_path).unwrap();
        let mut window = Window {
            id: "mixed".into(),
            revision: 0,
            x: 100,
            y: 100,
            width: 800,
            height: 600,
            active_tab: 0,
            word_wrap: false,
            tabs: vec![Tab {
                id: "mixed-tab".into(),
                path: None,
                text: original.into(),
                encoding: Encoding::Utf8,
                dirty: true,
                baseline: None,
                label: None,
                selection_start: 2,
                selection_end: 7,
            }],
        };
        store.save_window(&mut window).unwrap();
    }
    let mut mixed = start(&mixed_path);
    let windows = wait_for_windows(&mut mixed, 1);
    unsafe {
        let edit = FindWindowExW(
            windows[0],
            std::ptr::null_mut(),
            wide("EDIT").as_ptr(),
            std::ptr::null(),
        );
        assert!(!edit.is_null());
        let selection = send(edit, EM_GETSEL, 0, 0) as u32;
        assert_eq!((selection & 0xffff, selection >> 16), (2, 7));
        let mut buffer = [0u16; 128];
        let length = send(edit, WM_GETTEXT, buffer.len(), buffer.as_mut_ptr() as isize);
        assert_eq!(
            String::from_utf16(&buffer[..length as usize]).unwrap(),
            original
        );
        let menu = GetMenu(windows[0]);
        let edit_menu = GetSubMenu(menu, 1);
        assert!(!edit_menu.is_null());
        assert_eq!(GetMenuItemCount(edit_menu), 8);
        send(windows[0], WM_COMMAND, 135, 0); // Select all
        let selection = send(edit, EM_GETSEL, 0, 0) as u32;
        assert_eq!((selection & 0xffff, selection >> 16), (0, original.encode_utf16().count() as u32));
        send(windows[0], WM_COMMAND, 134, 0); // Delete
        assert_eq!(send(edit, WM_GETTEXTLENGTH, 0, 0), 0);
        send(windows[0], WM_COMMAND, 130, 0); // Undo
        let length = send(edit, WM_GETTEXT, buffer.len(), buffer.as_mut_ptr() as isize);
        assert_eq!(String::from_utf16(&buffer[..length as usize]).unwrap(), original);
    }
    stop(&mut mixed, &windows);
    assert_eq!(
        Store::open(&mixed_path).unwrap().load().unwrap()[0].tabs[0].text,
        original
    );
}
