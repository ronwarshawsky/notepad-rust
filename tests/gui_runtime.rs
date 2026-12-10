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
    Foundation::{CloseHandle, HWND, LPARAM},
    Graphics::Gdi::{ClientToScreen, GetDC, GetPixel, ReleaseDC},
    System::{Diagnostics::Debug::{ReadProcessMemory, WriteProcessMemory}, Memory::{VirtualAllocEx, VirtualFreeEx, MEM_COMMIT, MEM_RELEASE, MEM_RESERVE, PAGE_READWRITE},
        Threading::{OpenProcess, PROCESS_VM_OPERATION, PROCESS_VM_READ, PROCESS_VM_WRITE}},
    UI::{
        Input::KeyboardAndMouse::IsWindowEnabled,
        Controls::{EM_CANUNDO, EM_UNDO, EM_GETLINECOUNT, EM_GETSEL, EM_SETSEL, EM_REPLACESEL, TCM_GETCURSEL, TCM_GETITEMCOUNT,
            LVITEMW, LVIF_TEXT, LVM_GETITEMW, LVM_GETHEADER, LVM_GETITEMCOUNT, LVM_GETITEMTEXTW, LVM_GETNEXTITEM, LVM_SETITEMSTATE, LVM_GETCOLUMNWIDTH, LVM_SETCOLUMNWIDTH, LVIS_FOCUSED, LVIS_SELECTED, LVNI_SELECTED},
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

#[test]
#[ntest::timeout(120000)]
fn markdown_preview_renders_updates_and_preserves_source_across_restart() {
    use base64::{engine::general_purpose::STANDARD, Engine};
    use windows::Win32::{Foundation::HWND as AutomationHwnd, System::Com::{CoCreateInstance, CoInitializeEx, CoUninitialize, CLSCTX_INPROC_SERVER, COINIT_MULTITHREADED}, UI::Accessibility::{CUIAutomation, IUIAutomation, IUIAutomationTextPattern, TreeScope_Descendants, UIA_TextPatternId}};
    assert_eq!(std::env::var("NR_GUI_TEST").as_deref(), Ok("1"));
    let dir = tempfile::tempdir().unwrap();
    let session = dir.path().join("markdown.sqlite");
    let source = "# Заголовок 🦀\r\n\r\nA **bold** word.\r\n\r\n![red square](red%20square.png)\r\n";
    let file = dir.path().join("note.md");
    std::fs::write(&file, source).unwrap();
    std::fs::write(dir.path().join("red square.png"), STANDARD.decode("iVBORw0KGgoAAAANSUhEUgAAACAAAAAgCAIAAAD8GO2jAAAAKElEQVR4nO3NsQ0AAAzCMP5/un0CNkuZ41wybXsHAAAAAAAAAAAAxR4yw/wuPL6QkAAAAABJRU5ErkJggg==").unwrap()).unwrap();
    let mut app = start(&session);
    let windows = wait_for_windows(&mut app, 1);
    let hwnd = windows[0];
    assert_ne!(unsafe { PostMessageW(hwnd, WM_COMMAND, 105, 0) }, 0);
    let deadline = Instant::now() + Duration::from_secs(15);
    let open_dialog = loop {
        if let Some(dialog) = visible_windows(app.0.id()).into_iter().find(|window| {
            let mut class = [0u16; 64];
            let n = unsafe { GetClassNameW(*window, class.as_mut_ptr(), class.len() as i32) } as usize;
            String::from_utf16_lossy(&class[..n]) == "#32770"
        }) { break dialog; }
        assert!(Instant::now() < deadline, "Markdown Open dialog did not appear");
        thread::sleep(Duration::from_millis(25));
    };
    unsafe extern "system" fn filename_field(window: HWND, data: LPARAM) -> i32 {
        if unsafe { GetDlgCtrlID(window) } == 0x47c {
            let mut class = [0u16; 32];
            let n = unsafe { GetClassNameW(window, class.as_mut_ptr(), class.len() as i32) } as usize;
            if String::from_utf16_lossy(&class[..n]) == "Edit" {
                unsafe { *(data as *mut HWND) = window; }
                return 0;
            }
        }
        1
    }
    let mut filename: HWND = std::ptr::null_mut();
    unsafe { EnumChildWindows(open_dialog, Some(filename_field), &mut filename as *mut _ as LPARAM); }
    assert!(!filename.is_null());
    send(filename, WM_SETTEXT, 0, wide(file.to_str().unwrap()).as_ptr() as isize);
    assert_ne!(unsafe { PostMessageW(open_dialog, WM_COMMAND, IDOK as usize, 0) }, 0);
    let edit = unsafe { GetDlgItem(hwnd, 201) };
    loop {
        if send(edit, WM_GETTEXTLENGTH, 0, 0) as usize == source.encode_utf16().count() { break; }
        assert!(Instant::now() < deadline, "Markdown file did not open");
        thread::sleep(Duration::from_millis(25));
    }
    send(hwnd, WM_COMMAND, 175, 0);
    let deadline = Instant::now() + Duration::from_secs(30);
    let preview = loop {
        if let Some(window) = visible_windows(app.0.id()).into_iter().find(|window| window_title(*window) == "Markdown preview - NR") { break window; }
        assert!(Instant::now() < deadline, "Markdown preview window did not open");
        thread::sleep(Duration::from_millis(50));
    };
    unsafe { CoInitializeEx(None, COINIT_MULTITHREADED).ok().unwrap(); }
    let automation: IUIAutomation = unsafe { CoCreateInstance(&CUIAutomation, None, CLSCTX_INPROC_SERVER).unwrap() };
    let text = || -> String {
        unsafe {
            let Ok(root) = automation.ElementFromHandle(AutomationHwnd(preview)) else { return String::new(); };
            let Ok(condition) = automation.CreateTrueCondition() else { return String::new(); };
            let Ok(items) = root.FindAll(TreeScope_Descendants, &condition) else { return String::new(); };
            let mut result = String::new();
            for index in 0..items.Length().unwrap_or(0) {
                if let Ok(item) = items.GetElement(index) {
                    if let Ok(name) = item.CurrentName() { result.push_str(&name.to_string()); result.push('\n'); }
                    if let Ok(pattern) = item.GetCurrentPatternAs::<IUIAutomationTextPattern>(UIA_TextPatternId) {
                        if let Ok(range) = pattern.DocumentRange() { if let Ok(value) = range.GetText(-1) { result.push_str(&value.to_string()); } }
                    }
                }
            }
            result
        }
    };
    let wait_text = |needle: &str| {
        let deadline = Instant::now() + Duration::from_secs(30);
        loop {
            let rendered = text();
            if rendered.contains(needle) { return rendered; }
            assert!(Instant::now() < deadline, "preview did not show {needle:?}; UI Automation text: {rendered:?}");
            thread::sleep(Duration::from_millis(100));
        }
    };
    let rendered = wait_text("Заголовок 🦀");
    assert!(rendered.contains("bold"));
    assert!(!rendered.contains("**bold**"), "preview must render formatting instead of showing its markup");
    let wait_image = |color: u32| {
      let deadline = Instant::now() + Duration::from_secs(20);
      loop {
        let red_image_visible = unsafe {
            let root = automation.ElementFromHandle(AutomationHwnd(preview)).unwrap();
            let condition = automation.CreateTrueCondition().unwrap();
            let items = root.FindAll(TreeScope_Descendants, &condition).unwrap();
            (0..items.Length().unwrap()).any(|index| {
                let item = items.GetElement(index).unwrap();
                if item.CurrentName().ok().map(|value| value.to_string()).as_deref() != Some("red square") { return false; }
                let Ok(rect) = item.CurrentBoundingRectangle() else { return false; };
                if rect.right - rect.left < 16 || rect.bottom - rect.top < 16 { return false; }
                let dc = GetDC(std::ptr::null_mut());
                let pixel = GetPixel(dc, (rect.left + rect.right) / 2, (rect.top + rect.bottom) / 2);
                ReleaseDC(std::ptr::null_mut(), dc);
                pixel == color
            })
        };
        if red_image_visible { break; }
        assert!(Instant::now() < deadline, "local Markdown image did not render with expected color {color:#x}");
        thread::sleep(Duration::from_millis(100));
      }
    };
    wait_image(0x000000ff);
    assert_ne!(unsafe { PostMessageW(hwnd, WM_COMMAND, 107, 0) }, 0);
    let deadline = Instant::now() + Duration::from_secs(15);
    let save_dialog = loop {
        if let Some(dialog) = visible_windows(app.0.id()).into_iter().find(|window| {
            let mut class = [0u16; 64];
            let n = unsafe { GetClassNameW(*window, class.as_mut_ptr(), class.len() as i32) } as usize;
            String::from_utf16_lossy(&class[..n]) == "#32770"
        }) { break dialog; }
        assert!(Instant::now() < deadline, "Markdown Save As dialog did not appear");
        thread::sleep(Duration::from_millis(25));
    };
    let mut filename: HWND = std::ptr::null_mut();
    unsafe { EnumChildWindows(save_dialog, Some(filename_field), &mut filename as *mut _ as LPARAM); }
    assert!(!filename.is_null());
    let other_dir = dir.path().join("other");
    std::fs::create_dir(&other_dir).unwrap();
    std::fs::write(other_dir.join("red square.png"), STANDARD.decode("iVBORw0KGgoAAAANSUhEUgAAACAAAAAgCAIAAAD8GO2jAAAAJklEQVR4nO3NsQkAAAjAsP7/tF7hIASyp6ZbAoFAIBAIBAKB4EuwNof8LkGrxSIAAAAASUVORK5CYII=").unwrap()).unwrap();
    let copy = other_dir.join("copy");
    send(filename, WM_SETTEXT, 0, wide(copy.to_str().unwrap()).as_ptr() as isize);
    assert_ne!(unsafe { PostMessageW(save_dialog, WM_COMMAND, IDOK as usize, 0) }, 0);
    let copy = other_dir.join("copy.md");
    while !copy.exists() {
        assert!(Instant::now() < deadline, "Save As did not create copy.md");
        thread::sleep(Duration::from_millis(25));
    }
    assert_eq!(std::fs::read_to_string(copy).unwrap(), source);
    wait_image(0x0000ff00);
    send(edit, EM_SETSEL, usize::MAX, -1);
    send(edit, EM_REPLACESEL, 1, wide("New preview text").as_ptr() as isize);
    wait_text("New preview text");
    send(hwnd, WM_COMMAND, 130, 0);
    let deadline = Instant::now() + Duration::from_secs(20);
    while text().contains("New preview text") {
        assert!(Instant::now() < deadline, "preview did not update after undo");
        thread::sleep(Duration::from_millis(100));
    }
    send(hwnd, WM_COMMAND, 148, 0);
    wait_text("New preview text");
    for (theme, background) in [(151, 0x00171311), (152, 0x0059534e), (150, 0x00ffffff)] {
        send(hwnd, WM_COMMAND, theme, 0);
        let deadline = Instant::now() + Duration::from_secs(20);
        loop {
            let actual = unsafe {
                let mut rect = std::mem::zeroed();
                GetClientRect(preview, &mut rect);
                let mut point = windows_sys::Win32::Foundation::POINT { x: rect.right - 40, y: rect.bottom - 40 };
                ClientToScreen(preview, &mut point);
                let dc = GetDC(std::ptr::null_mut());
                let pixel = GetPixel(dc, point.x, point.y);
                ReleaseDC(std::ptr::null_mut(), dc);
                pixel
            };
            if actual == background { break; }
            assert!(Instant::now() < deadline, "preview theme {theme} background was {actual:#x}, expected {background:#x}");
            thread::sleep(Duration::from_millis(100));
        }
    }
    assert_eq!(std::fs::read_to_string(&file).unwrap(), source);
    send(preview, WM_CLOSE, 0, 0);
    drop(automation);
    unsafe { CoUninitialize(); }
    send(hwnd, WM_COMMAND, 175, 0);
    let next = visible_windows(app.0.id()).into_iter().find(|window| window_title(*window) == "Markdown preview - NR").expect("preview did not reopen");
    send(next, WM_CLOSE, 0, 0);
    send(hwnd, WM_COMMAND, 175, 0);
    assert!(visible_windows(app.0.id()).into_iter().any(|window| window_title(window) == "Markdown preview - NR"));
    stop(&mut app, &windows);
    let restored = Editor::open(&session).unwrap();
    assert!(restored.windows()[0].tabs[1].text.contains("New preview text"));
    assert_eq!(std::fs::read_to_string(&file).unwrap(), source);
}

#[test]
#[ntest::timeout(90000)]
fn save_as_file_type_selects_text_and_markdown_extensions() {
    assert_eq!(std::env::var("NR_GUI_TEST").as_deref(), Ok("1"));
    let dir = tempfile::tempdir().unwrap();
    let mut app = start(&dir.path().join("save-as.sqlite"));
    let windows = wait_for_windows(&mut app, 1);
    let hwnd = windows[0];
    let edit = unsafe { GetDlgItem(hwnd, 201) };
    let save = |name: &str, markdown: bool| {
        send(edit, WM_SETTEXT, 0, wide("save as content").as_ptr() as isize);
        assert_ne!(unsafe { PostMessageW(hwnd, WM_COMMAND, 107, 0) }, 0);
        let deadline = Instant::now() + Duration::from_secs(20);
        let dialog = loop {
            if let Some(dialog) = visible_windows(app.0.id()).into_iter().find(|window| {
                let mut class = [0u16; 64];
                let n = unsafe { GetClassNameW(*window, class.as_mut_ptr(), class.len() as i32) } as usize;
                String::from_utf16_lossy(&class[..n]) == "#32770"
            }) { break dialog; }
            assert!(Instant::now() < deadline, "Save As dialog did not appear");
            thread::sleep(Duration::from_millis(25));
        };
        unsafe extern "system" fn find_fields(window: HWND, data: LPARAM) -> i32 {
            let fields = unsafe { &mut *(data as *mut (HWND, HWND)) };
            let mut class = [0u16; 32];
            let n = unsafe { GetClassNameW(window, class.as_mut_ptr(), class.len() as i32) } as usize;
            let class = String::from_utf16_lossy(&class[..n]);
            match (unsafe { GetDlgCtrlID(window) }, class.as_str()) {
                (0x47c, "Edit") => fields.0 = window,
                (0x470, "ComboBox") => fields.1 = window,
                _ => {}
            }
            1
        }
        let mut fields: (HWND, HWND) = (std::ptr::null_mut(), std::ptr::null_mut());
        unsafe { EnumChildWindows(dialog, Some(find_fields), &mut fields as *mut _ as LPARAM); }
        assert!(!fields.0.is_null() && !fields.1.is_null(), "Save As fields not found");
        if markdown {
            send(fields.1, CB_SHOWDROPDOWN, 1, 0);
            send(fields.1, WM_KEYDOWN, 0x28, 0); // Down arrow
            send(fields.1, WM_KEYDOWN, 0x0d, 0); // Enter
            assert_eq!(send(fields.1, CB_GETCURSEL, 0, 0), 1);
        }
        let path = dir.path().join(name);
        send(fields.0, WM_SETTEXT, 0, wide(path.to_str().unwrap()).as_ptr() as isize);
        assert_ne!(unsafe { PostMessageW(dialog, WM_COMMAND, IDOK as usize, 0) }, 0);
        let actual = path.with_extension(if markdown { "md" } else { "txt" });
        while !actual.exists() {
            assert!(Instant::now() < deadline, "Save As did not create {}", actual.display());
            thread::sleep(Duration::from_millis(25));
        }
        assert_eq!(std::fs::read_to_string(actual).unwrap(), "save as content");
    };
    save("text-copy", false);
    send(hwnd, WM_COMMAND, 101, 0);
    save("markdown-copy", true);
    stop(&mut app, &windows);
}

#[test]
#[ntest::timeout(120000)]
fn large_markdown_preview_keeps_editor_responsive_and_renders_the_end() {
    use windows::Win32::{Foundation::HWND as AutomationHwnd, System::Com::{CoCreateInstance, CoInitializeEx, CoUninitialize, CLSCTX_INPROC_SERVER, COINIT_MULTITHREADED}, UI::Accessibility::{CUIAutomation, IUIAutomation, IUIAutomationTextPattern, TreeScope_Descendants, UIA_TextPatternId}};
    assert_eq!(std::env::var("NR_GUI_TEST").as_deref(), Ok("1"));
    let dir = tempfile::tempdir().unwrap();
    let session = dir.path().join("large-markdown.sqlite");
    let source = format!("# Preview start\r\n\r\n{}\r\n\r\n# Preview end marker", "abc def ".repeat(180_000));
    {
        let mut editor = Editor::open(&session).unwrap();
        let window = editor.new_window().unwrap();
        let id = window.id.clone(); let tab = window.tabs[0].id.clone();
        editor.edit(&id, &tab, source.clone(), 0, 0).unwrap();
    }
    let mut app = start(&session);
    let windows = wait_for_windows(&mut app, 1);
    let hwnd = windows[0];
    send(hwnd, WM_COMMAND, 175, 0);
    let deadline = Instant::now() + Duration::from_secs(45);
    let preview = loop {
        if let Some(window) = visible_windows(app.0.id()).into_iter().find(|window| window_title(*window) == "Markdown preview - NR") { break window; }
        assert!(Instant::now() < deadline, "large Markdown preview did not open");
        thread::sleep(Duration::from_millis(50));
    };
    for _ in 0..20 {
        let mut response = 0usize;
        assert_ne!(unsafe { SendMessageTimeoutW(hwnd, WM_NULL, 0, 0, SMTO_ABORTIFHUNG, 2000, &mut response) }, 0, "editor stopped responding during Markdown rendering");
        thread::sleep(Duration::from_millis(50));
    }
    unsafe { CoInitializeEx(None, COINIT_MULTITHREADED).ok().unwrap(); }
    let automation: IUIAutomation = unsafe { CoCreateInstance(&CUIAutomation, None, CLSCTX_INPROC_SERVER).unwrap() };
    loop {
        let complete = unsafe {
            if let Ok(root) = automation.ElementFromHandle(AutomationHwnd(preview)) {
                let condition = automation.CreateTrueCondition().unwrap();
                if let Ok(items) = root.FindAll(TreeScope_Descendants, &condition) {
                    (0..items.Length().unwrap_or(0)).any(|index| {
                        let Ok(item) = items.GetElement(index) else { return false; };
                        let Ok(pattern) = item.GetCurrentPatternAs::<IUIAutomationTextPattern>(UIA_TextPatternId) else { return false; };
                        let Ok(range) = pattern.DocumentRange() else { return false; };
                        range.GetText(-1).ok().is_some_and(|text| text.to_string().contains("Preview end marker"))
                    })
                } else { false }
            } else { false }
        };
        if complete { break; }
        assert!(Instant::now() < deadline, "large Markdown preview did not render the document end");
        thread::sleep(Duration::from_millis(100));
    }
    let edit = unsafe { GetDlgItem(hwnd, 201) };
    for marker in ["first update ", "latest update "] {
        send(edit, EM_SETSEL, 0, 0);
        send(edit, EM_REPLACESEL, 1, wide(marker).as_ptr() as isize);
        thread::sleep(Duration::from_millis(350));
    }
    let deadline = Instant::now() + Duration::from_secs(45);
    loop {
        let latest = unsafe {
            if let Ok(root) = automation.ElementFromHandle(AutomationHwnd(preview)) {
                let condition = automation.CreateTrueCondition().unwrap();
                if let Ok(items) = root.FindAll(TreeScope_Descendants, &condition) {
                    (0..items.Length().unwrap_or(0)).any(|index| {
                        let Ok(item) = items.GetElement(index) else { return false; };
                        let Ok(pattern) = item.GetCurrentPatternAs::<IUIAutomationTextPattern>(UIA_TextPatternId) else { return false; };
                        let Ok(range) = pattern.DocumentRange() else { return false; };
                        range.GetText(-1).ok().is_some_and(|text| text.to_string().contains("latest update first update"))
                    })
                } else { false }
            } else { false }
        };
        if latest { break; }
        assert!(Instant::now() < deadline, "preview did not render the latest of consecutive large-document edits");
        thread::sleep(Duration::from_millis(100));
    }
    drop(automation);
    unsafe { CoUninitialize(); }
    stop(&mut app, &windows);
    let restored = Editor::open(&session).unwrap();
    assert_eq!(restored.windows()[0].tabs[0].text, format!("latest update first update {source}"));
}
fn start(path: &std::path::Path) -> OwnedChild {
    let binary = std::env::var_os("NR_GUI_TEST_BINARY")
        .unwrap_or_else(|| env!("CARGO_BIN_EXE_rust-notepad").into());
    OwnedChild(
        Command::new(binary)
            .env("NR_SESSION_PATH", path)
            .env("NR_WEBVIEW_DATA_DIR", path.parent().unwrap().join("webview2"))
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
            "expected {count} windows, observed {}: {:?}",
            windows.len(), windows.iter().map(|h| (current_window_class(*h), current_window_title(*h))).collect::<Vec<_>>()
        );
        thread::sleep(Duration::from_millis(50));
    }
}
fn process_resident_host(pid: u32) -> HWND {
    unsafe extern "system" fn find(hwnd: HWND, parameter: LPARAM) -> i32 {
        let request = unsafe { &mut *(parameter as *mut (u32, HWND)) };
        let mut owner = 0;
        unsafe { GetWindowThreadProcessId(hwnd, &mut owner); }
        let mut name = [0u16; 64];
        let n = unsafe { GetClassNameW(hwnd, name.as_mut_ptr(), name.len() as i32) }.max(0) as usize;
        if owner == request.0 && String::from_utf16_lossy(&name[..n]) == "RustNotepadResident" { request.1 = hwnd; return 0; }
        1
    }
    let mut request: (u32, HWND) = (pid, std::ptr::null_mut());
    unsafe { EnumWindows(Some(find), &mut request as *mut _ as LPARAM); }
    request.1
}
fn stop(child: &mut OwnedChild, windows: &[HWND]) {
    let host = process_resident_host(child.0.id());
    if !host.is_null() {
        assert_ne!(unsafe { PostMessageW(host, WM_APP + 83, 0, 0) }, 0);
    } else {
        for hwnd in windows {
            assert_ne!(unsafe { PostMessageW(*hwnd, WM_CLOSE, 0, 0) }, 0);
        }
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
            let edit = GetDlgItem(*hwnd, 201);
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

fn current_window_title(hwnd: HWND) -> String {
    let mut buffer = [0u16; 512];
    let length = unsafe { GetWindowTextW(hwnd, buffer.as_mut_ptr(), buffer.len() as i32) }.max(0) as usize;
    String::from_utf16_lossy(&buffer[..length])
}

fn current_window_class(hwnd: HWND) -> String {
    let mut buffer = [0u16; 256];
    let length = unsafe { GetClassNameW(hwnd, buffer.as_mut_ptr(), buffer.len() as i32) }.max(0) as usize;
    String::from_utf16_lossy(&buffer[..length])
}

fn dialog_text(hwnd: HWND) -> String {
    unsafe extern "system" fn collect_text(child: HWND, parameter: LPARAM) -> i32 {
        let parts = unsafe { &mut *(parameter as *mut Vec<String>) };
        let text = window_title(child);
        if !text.is_empty() { parts.push(format!("{}:{}", unsafe { GetDlgCtrlID(child) }, text)); }
        1
    }
    let mut parts = Vec::<String>::new();
    unsafe { EnumChildWindows(hwnd, Some(collect_text), &mut parts as *mut _ as LPARAM); }
    parts.join(" | ")
}

fn dialog_button(hwnd: HWND, label: &str) -> HWND {
    unsafe extern "system" fn find(child: HWND, parameter: LPARAM) -> i32 {
        let request = unsafe { &mut *(parameter as *mut (&str, HWND)) };
        let mut class = [0u16; 32];
        let n = unsafe { GetClassNameW(child, class.as_mut_ptr(), class.len() as i32) }.max(0) as usize;
        if String::from_utf16_lossy(&class[..n]).eq_ignore_ascii_case("button") && window_title(child) == request.0 {
            request.1 = child; return 0;
        }
        1
    }
    let mut request: (&str, HWND) = (label, std::ptr::null_mut());
    unsafe { EnumChildWindows(hwnd, Some(find), &mut request as *mut _ as LPARAM); }
    request.1
}

#[test]
#[ntest::timeout(90000)]
fn application_and_tray_use_embedded_nr_icon() {
    use windows_sys::Win32::{Foundation::RECT, UI::Shell::{ExtractIconExW, Shell_NotifyIconGetRect, NOTIFYICONIDENTIFIER}};
    assert_eq!(std::env::var("NR_GUI_TEST").as_deref(), Ok("1"));
    let binary = std::env::var_os("NR_GUI_TEST_BINARY").unwrap_or_else(|| env!("CARGO_BIN_EXE_rust-notepad").into());
    let path = wide(&std::path::PathBuf::from(binary).to_string_lossy());
    let (mut large, mut small) = (std::ptr::null_mut(), std::ptr::null_mut());
    assert_ne!(unsafe { ExtractIconExW(path.as_ptr(), 0, &mut large, &mut small, 1) }, 0, "the executable must expose an icon to Explorer");
    assert!(!large.is_null() && !small.is_null());
    unsafe { DestroyIcon(large); DestroyIcon(small); }

    let dir = tempfile::tempdir().unwrap();
    let session = dir.path().join("icon-session.sqlite");
    let mut app = start(&session);
    let windows = wait_for_windows(&mut app, 1);
    let class_icon = unsafe { GetClassLongPtrW(windows[0], GCLP_HICON) } as HICON;
    let generic = unsafe { LoadIconW(std::ptr::null_mut(), IDI_APPLICATION) };
    assert!(!class_icon.is_null() && class_icon != generic, "the editor must not use the generic application icon");
    let host = process_resident_host(app.0.id());
    let mut id: NOTIFYICONIDENTIFIER = unsafe { std::mem::zeroed() };
    id.cbSize = std::mem::size_of::<NOTIFYICONIDENTIFIER>() as u32;
    id.hWnd = host;
    id.uID = 1;
    let mut rect: RECT = unsafe { std::mem::zeroed() };
    let deadline = Instant::now() + Duration::from_secs(15);
    while unsafe { Shell_NotifyIconGetRect(&id, &mut rect) } != 0 {
        assert!(Instant::now() < deadline, "Explorer did not register the NR notification icon");
        thread::sleep(Duration::from_millis(50));
    }
    stop(&mut app, &windows);
}

#[test]
#[ntest::timeout(90000)]
fn application_menu_items_have_icons_and_keep_native_checkmarks() {
    assert_eq!(std::env::var("NR_GUI_TEST").as_deref(), Ok("1"));
    let dir = tempfile::tempdir().unwrap();
    let session = dir.path().join("menu-icons.sqlite");
    let mut app = start(&session);
    let main = wait_for_windows(&mut app, 1)[0];
    unsafe fn inspect(menu: HMENU, count: &mut usize) {
        unsafe {
            let n = GetMenuItemCount(menu);
            assert!(n > 0);
            for index in 0..n as u32 {
                let mut item: MENUITEMINFOW = std::mem::zeroed();
                item.cbSize = std::mem::size_of::<MENUITEMINFOW>() as u32;
                item.fMask = MIIM_FTYPE | MIIM_BITMAP | MIIM_SUBMENU;
                assert_ne!(GetMenuItemInfoW(menu, index, 1, &mut item), 0);
                if item.fType & MFT_SEPARATOR != 0 { continue; }
                assert!(item.fType & MFT_OWNERDRAW != 0 || !item.hbmpItem.is_null(), "menu item {index} has no icon");
                *count += 1;
                if !item.hSubMenu.is_null() { inspect(item.hSubMenu, count); }
            }
        }
    }
    let menu = unsafe { GetMenu(main) };
    assert!(!menu.is_null());
    let mut count = 0;
    unsafe { inspect(menu, &mut count); }
    assert!(count >= 40, "unexpectedly few menu commands: {count}");
    let icon = || {
        let mut item: MENUITEMINFOW = unsafe { std::mem::zeroed() };
        item.cbSize = std::mem::size_of::<MENUITEMINFOW>() as u32;
        item.fMask = MIIM_BITMAP;
        assert_ne!(unsafe { GetMenuItemInfoW(menu, 0, 1, &mut item) }, 0);
        item.hbmpItem
    };
    let before_color_change = icon();
    send(main, WM_SYSCOLORCHANGE, 0, 0);
    assert_eq!(icon(), before_color_change, "system color refresh replaced a bitmap still referenced by a menu");
    assert!(!visible_windows(app.0.id()).iter().any(|window| current_window_class(*window) == "#32770"), "system color refresh reported an error");
    let view = unsafe { GetSubMenu(menu, 4) };
    assert!(!view.is_null());
    send(main, WM_INITMENUPOPUP, view as usize, 0);
    let before = unsafe { GetMenuState(view, 143, MF_BYCOMMAND) } & MF_CHECKED;
    send(main, WM_COMMAND, 143, 0);
    send(main, WM_INITMENUPOPUP, view as usize, 0);
    let after = unsafe { GetMenuState(view, 143, MF_BYCOMMAND) } & MF_CHECKED;
    assert_ne!(before, after, "word-wrap checkmark did not update");
    stop(&mut app, &[main]);
}

#[test]
#[ntest::timeout(90000)]
fn editor_context_menu_with_icons_keeps_commands_working() {
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::{keybd_event, mouse_event, KEYEVENTF_KEYUP, MOUSEEVENTF_LEFTDOWN, MOUSEEVENTF_LEFTUP, MOUSEEVENTF_RIGHTDOWN, MOUSEEVENTF_RIGHTUP, VK_UP, VK_RETURN};
    assert_eq!(std::env::var("NR_GUI_TEST").as_deref(), Ok("1"));
    let dir = tempfile::tempdir().unwrap();
    let session = dir.path().join("context-menu-icons.sqlite");
    {
        let mut editor = Editor::open(&session).unwrap();
        let window = editor.new_window().unwrap();
        let (id, tab) = (window.id.clone(), window.tabs[0].id.clone());
        editor.edit(&id, &tab, "hello".into(), 0, 0).unwrap();
    }
    let mut app = start(&session);
    let main = wait_for_windows(&mut app, 1)[0];
    let edit = unsafe { GetDlgItem(main, 201) };
    let mut rect = unsafe { std::mem::zeroed::<windows_sys::Win32::Foundation::RECT>() };
    assert_ne!(unsafe { GetWindowRect(main, &mut rect) }, 0);
    assert_ne!(unsafe { SetCursorPos(rect.left + 150, rect.top + 12) }, 0);
    unsafe { mouse_event(MOUSEEVENTF_LEFTDOWN, 0, 0, 0, 0); mouse_event(MOUSEEVENTF_LEFTUP, 0, 0, 0, 0); }
    let deadline = Instant::now() + Duration::from_secs(10);
    while unsafe { GetForegroundWindow() } != main {
        let foreground = unsafe { GetForegroundWindow() };
        assert!(Instant::now() < deadline, "could not activate editor; foreground class={:?} title={:?}", current_window_class(foreground), current_window_title(foreground));
        thread::sleep(Duration::from_millis(20));
    }
    assert_ne!(unsafe { GetWindowRect(edit, &mut rect) }, 0);
    assert_ne!(unsafe { SetCursorPos(rect.left + 30, rect.top + 15) }, 0);
    unsafe { mouse_event(MOUSEEVENTF_RIGHTDOWN, 0, 0, 0, 0); mouse_event(MOUSEEVENTF_RIGHTUP, 0, 0, 0, 0); }
    let deadline = Instant::now() + Duration::from_secs(10);
    while !visible_windows(app.0.id()).iter().any(|h| current_window_class(*h) == "#32768") {
        assert!(Instant::now() < deadline, "editor context menu did not open"); thread::sleep(Duration::from_millis(20));
    }
    thread::sleep(Duration::from_millis(300));
    unsafe { keybd_event(VK_UP as u8, 0, 0, 0); keybd_event(VK_UP as u8, 0, KEYEVENTF_KEYUP, 0); }
    thread::sleep(Duration::from_millis(100));
    unsafe { keybd_event(VK_RETURN as u8, 0, 0, 0); keybd_event(VK_RETURN as u8, 0, KEYEVENTF_KEYUP, 0); }
    let deadline = Instant::now() + Duration::from_secs(10);
    while send(edit, EM_GETSEL, 0, 0) as u32 != (5u32 << 16) {
        assert!(Instant::now() < deadline, "Select all did not select the editor text"); thread::sleep(Duration::from_millis(20));
    }
    stop(&mut app, &[main]);
}

#[test]
#[ntest::timeout(90000)]
fn formatting_menu_icons_expose_names_tooltips_and_real_clicks() {
    use windows::Win32::{Foundation::HWND as AutomationHwnd, System::Com::{CoCreateInstance, CoInitializeEx, CoUninitialize, CLSCTX_INPROC_SERVER, COINIT_MULTITHREADED}, UI::Accessibility::{CUIAutomation, IUIAutomation, TreeScope_Descendants}};
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::{keybd_event, mouse_event, KEYEVENTF_KEYUP, MOUSEEVENTF_LEFTDOWN, MOUSEEVENTF_LEFTUP, VK_CONTROL, VK_ESCAPE, VK_F10, VK_LEFT, VK_RETURN, VK_RIGHT};
    assert_eq!(std::env::var("NR_GUI_TEST").as_deref(), Ok("1"));
    let dir = tempfile::tempdir().unwrap();
    let session = dir.path().join("format-menu.sqlite");
    {
        let mut editor = Editor::open(&session).unwrap();
        let window = editor.new_window().unwrap();
        let (id, tab) = (window.id.clone(), window.tabs[0].id.clone());
        editor.edit(&id, &tab, "hello".into(), 0, 0).unwrap();
    }
    let mut app = start(&session);
    let main = wait_for_windows(&mut app, 1)[0];
    let menu = unsafe { GetMenu(main) };
    let menu_position = |id: u32| (0..unsafe { GetMenuItemCount(menu) }).find(|position| unsafe { GetMenuItemID(menu, *position) } == id).expect("formatting menu item missing") as u32;
    let edit = unsafe { GetDlgItem(main, 201) };
    let mut bounds = unsafe { std::mem::zeroed::<windows_sys::Win32::Foundation::RECT>() };
    assert_ne!(unsafe { GetWindowRect(main, &mut bounds) }, 0);
    assert_ne!(unsafe { SetCursorPos(bounds.left + 150, bounds.top + 12) }, 0);
    unsafe { mouse_event(MOUSEEVENTF_LEFTDOWN, 0, 0, 0, 0); mouse_event(MOUSEEVENTF_LEFTUP, 0, 0, 0, 0); }
    let deadline = Instant::now() + Duration::from_secs(10);
    while unsafe { GetForegroundWindow() } != main { assert!(Instant::now() < deadline, "editor did not become active"); thread::sleep(Duration::from_millis(20)); }
    let mut view = unsafe { std::mem::zeroed::<windows_sys::Win32::Foundation::RECT>() };
    assert_ne!(unsafe { GetMenuItemRect(main, menu, 4, &mut view) }, 0);
    for id in [208, 209, 205, 206, 207, 210, 211] {
        let position = menu_position(id);
        let mut rect = unsafe { std::mem::zeroed::<windows_sys::Win32::Foundation::RECT>() };
        assert_ne!(unsafe { GetMenuItemRect(main, menu, position, &mut rect) }, 0);
        assert_eq!(rect.top, view.top, "format item {id} is not on the menu row");
    }
    let mut first_format = unsafe { std::mem::zeroed::<windows_sys::Win32::Foundation::RECT>() };
    let mut last_format = unsafe { std::mem::zeroed::<windows_sys::Win32::Foundation::RECT>() };
    assert_ne!(unsafe { GetMenuItemRect(main, menu, menu_position(208), &mut first_format) }, 0);
    assert_ne!(unsafe { GetMenuItemRect(main, menu, menu_position(211), &mut last_format) }, 0);
    first_format.left = first_format.right - (last_format.right - last_format.left);
    assert!(first_format.left >= view.right, "formatting overlaps the menus");
    assert_ne!(unsafe { SetWindowPos(main, std::ptr::null_mut(), 0, 0, 1300, 700, SWP_NOMOVE | SWP_NOZORDER) }, 0);
    send(main, WM_NULL, 0, 0);
    assert_ne!(unsafe { GetWindowRect(main, &mut bounds) }, 0);
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        assert_ne!(unsafe { GetMenuItemRect(main, menu, menu_position(208), &mut first_format) }, 0);
        assert_ne!(unsafe { GetMenuItemRect(main, menu, menu_position(211), &mut last_format) }, 0);
        first_format.left = first_format.right - (last_format.right - last_format.left);
        if ((first_format.left + last_format.right) - (bounds.left + bounds.right)).abs() <= 20 { break; }
        if Instant::now() >= deadline {
            for position in 0..unsafe { GetMenuItemCount(menu) } { let mut r = unsafe { std::mem::zeroed::<windows_sys::Win32::Foundation::RECT>() }; unsafe { GetMenuItemRect(main, menu, position as u32, &mut r); } println!("wide menu {position}: {:?}", (r.left, r.right, r.top)); }
            panic!("formatting icons are not centered in a wide window: window=({}, {}), icons=({}, {})", bounds.left, bounds.right, first_format.left, last_format.right);
        }
        thread::sleep(Duration::from_millis(25));
    }
    let mut heading_hit = unsafe { std::mem::zeroed::<windows_sys::Win32::Foundation::RECT>() };
    assert_ne!(unsafe { GetMenuItemRect(main, menu, menu_position(208), &mut heading_hit) }, 0);
    assert!(heading_hit.left < first_format.left, "wide layout did not reserve a centered gap");
    assert_ne!(unsafe { SetCursorPos((heading_hit.left + first_format.left) / 2, (heading_hit.top + heading_hit.bottom) / 2) }, 0);
    unsafe { mouse_event(MOUSEEVENTF_LEFTDOWN, 0, 0, 0, 0); mouse_event(MOUSEEVENTF_LEFTUP, 0, 0, 0, 0); }
    send(main, WM_NULL, 0, 0);
    let mut info: GUITHREADINFO = unsafe { std::mem::zeroed() };
    info.cbSize = std::mem::size_of::<GUITHREADINFO>() as u32;
    assert_ne!(unsafe { GetGUIThreadInfo(GetWindowThreadProcessId(main, std::ptr::null_mut()), &mut info) }, 0);
    assert_eq!(info.flags & GUI_INMENUMODE, 0, "clicking the gap opened a menu");
    let mut edit_bounds = unsafe { std::mem::zeroed::<windows_sys::Win32::Foundation::RECT>() };
    assert_ne!(unsafe { GetWindowRect(edit, &mut edit_bounds) }, 0);
    assert_ne!(unsafe { SetCursorPos(edit_bounds.left + 25, edit_bounds.top + 15) }, 0);
    unsafe { mouse_event(MOUSEEVENTF_LEFTDOWN, 0, 0, 0, 0); mouse_event(MOUSEEVENTF_LEFTUP, 0, 0, 0, 0); }
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        let mut focus: GUITHREADINFO = unsafe { std::mem::zeroed() };
        focus.cbSize = std::mem::size_of::<GUITHREADINFO>() as u32;
        assert_ne!(unsafe { GetGUIThreadInfo(GetWindowThreadProcessId(main, std::ptr::null_mut()), &mut focus) }, 0);
        if unsafe { GetForegroundWindow() } == main && focus.hwndFocus == edit && focus.flags & GUI_INMENUMODE == 0 { break; }
        assert!(Instant::now() < deadline, "editor did not regain keyboard focus after clicking the centered gap");
        thread::sleep(Duration::from_millis(25));
    }
    let press_wide = |key: u16| unsafe { keybd_event(key as u8, 0, 0, 0); keybd_event(key as u8, 0, KEYEVENTF_KEYUP, 0); };
    unsafe { keybd_event(VK_CONTROL as u8, 0, 0, 0); keybd_event(b'A', 0, 0, 0); keybd_event(b'A', 0, KEYEVENTF_KEYUP, 0); keybd_event(VK_CONTROL as u8, 0, KEYEVENTF_KEYUP, 0); }
    press_wide(VK_F10);
    for _ in 0..7 { press_wide(VK_RIGHT); }
    press_wide(VK_RETURN);
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        let mut text = [0u16; 32];
        let length = send(edit, WM_GETTEXT, text.len(), text.as_mut_ptr() as isize) as usize;
        if String::from_utf16(&text[..length]).unwrap() == "**hello**" { break; }
        assert!(Instant::now() < deadline, "wide centered menu keyboard navigation did not invoke Bold; text={:?}, foreground={}", String::from_utf16_lossy(&text[..length]), unsafe { GetForegroundWindow() } == main);
        thread::sleep(Duration::from_millis(25));
    }
    assert_ne!(send(edit, EM_UNDO, 0, 0), 0);
    send(edit, EM_SETSEL, 0, 5);
    press_wide(VK_F10);
    for _ in 0..7 { press_wide(VK_RIGHT); }
    for _ in 0..3 { press_wide(VK_LEFT); }
    for _ in 0..3 { press_wide(VK_RIGHT); }
    press_wide(VK_RETURN);
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        let mut text = [0u16; 32];
        let length = send(edit, WM_GETTEXT, text.len(), text.as_mut_ptr() as isize) as usize;
        if String::from_utf16(&text[..length]).unwrap() == "**hello**" { break; }
        assert!(Instant::now() < deadline, "wide centered menu reverse navigation did not invoke Bold");
        thread::sleep(Duration::from_millis(25));
    }
    assert_ne!(send(edit, EM_UNDO, 0, 0), 0);
    unsafe { CoInitializeEx(None, COINIT_MULTITHREADED).ok().unwrap(); }
    let automation: IUIAutomation = unsafe { CoCreateInstance(&CUIAutomation, None, CLSCTX_INPROC_SERVER).unwrap() };
    assert_ne!(unsafe { SetWindowPos(main, std::ptr::null_mut(), 0, 0, 480, 500, SWP_NOMOVE | SWP_NOZORDER) }, 0);
    assert_ne!(unsafe { GetMenuItemRect(main, menu, 4, &mut view) }, 0);
    let mut last = unsafe { std::mem::zeroed::<windows_sys::Win32::Foundation::RECT>() };
    let count = unsafe { GetMenuItemCount(menu) };
    assert_ne!(unsafe { GetMenuItemRect(main, menu, (count - 1) as u32, &mut last) }, 0);
    assert_eq!(last.top, view.top, "format menu wrapped in a narrow window: view={:?}, last={:?}, count={count}", (view.left, view.right, view.top), (last.left, last.right, last.top));
    let overflow = unsafe { GetSubMenu(menu, count - 1) };
    assert!(!overflow.is_null(), "narrow window did not expose formatting overflow");
    let overflow_count = unsafe { GetMenuItemCount(overflow) };
    assert!(overflow_count >= 2);
    for index in 0..overflow_count as u32 {
        let mut item: MENUITEMINFOW = unsafe { std::mem::zeroed() };
        item.cbSize = std::mem::size_of::<MENUITEMINFOW>() as u32;
        item.fMask = MIIM_BITMAP;
        assert_ne!(unsafe { GetMenuItemInfoW(overflow, index, 1, &mut item) }, 0);
        assert!(!item.hbmpItem.is_null(), "overflow item {index} has no icon");
    }
    assert_eq!(unsafe { GetMenuItemID(overflow, overflow_count - 2) }, 210);
    assert_eq!(unsafe { GetMenuItemID(overflow, overflow_count - 1) }, 211);
    send(edit, EM_SETSEL, 0, 5);
    assert_ne!(unsafe { SetCursorPos((last.left + last.right) / 2, (last.top + last.bottom) / 2) }, 0);
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        let name = visible_windows(app.0.id()).into_iter()
            .find(|window| current_window_class(*window).eq_ignore_ascii_case("tooltips_class32"))
            .and_then(|window| unsafe { automation.ElementFromHandle(AutomationHwnd(window)).ok()?.CurrentName().ok().map(|name| name.to_string()) });
        if name.as_deref() == Some("More formatting options") { break; }
        assert!(Instant::now() < deadline, "overflow tooltip did not appear; observed {name:?}");
        thread::sleep(Duration::from_millis(25));
    }
    unsafe { mouse_event(MOUSEEVENTF_LEFTDOWN, 0, 0, 0, 0); mouse_event(MOUSEEVENTF_LEFTUP, 0, 0, 0, 0); }
    let deadline = Instant::now() + Duration::from_secs(10);
    while !visible_windows(app.0.id()).iter().any(|window| current_window_class(*window) == "#32768") {
        assert!(Instant::now() < deadline, "formatting overflow did not open"); thread::sleep(Duration::from_millis(20));
    }
    let mut link_rect = unsafe { std::mem::zeroed::<windows_sys::Win32::Foundation::RECT>() };
    assert_ne!(unsafe { GetMenuItemRect(main, overflow, (overflow_count - 2) as u32, &mut link_rect) }, 0);
    assert_ne!(unsafe { SetCursorPos((link_rect.left + link_rect.right) / 2, (link_rect.top + link_rect.bottom) / 2) }, 0);
    unsafe { mouse_event(MOUSEEVENTF_LEFTDOWN, 0, 0, 0, 0); mouse_event(MOUSEEVENTF_LEFTUP, 0, 0, 0, 0); }
    let deadline = Instant::now() + Duration::from_secs(10);
    let link = loop {
        if let Some(window) = visible_windows(app.0.id()).into_iter().find(|window| current_window_class(*window) == "RustNotepadLink") { break window; }
        assert!(Instant::now() < deadline, "link command in formatting overflow did not open"); thread::sleep(Duration::from_millis(20));
    };
    send(link, WM_COMMAND, IDCANCEL as usize, 0);
    assert_ne!(unsafe { SetCursorPos(bounds.left + 150, bounds.top + 12) }, 0);
    unsafe { mouse_event(MOUSEEVENTF_LEFTDOWN, 0, 0, 0, 0); mouse_event(MOUSEEVENTF_LEFTUP, 0, 0, 0, 0); }
    let deadline = Instant::now() + Duration::from_secs(10);
    while unsafe { GetForegroundWindow() } != main { assert!(Instant::now() < deadline, "editor did not reactivate after canceling link"); thread::sleep(Duration::from_millis(20)); }
    assert_ne!(unsafe { SetWindowPos(main, std::ptr::null_mut(), 0, 0, 360, 500, SWP_NOMOVE | SWP_NOZORDER) }, 0);
    let count = unsafe { GetMenuItemCount(menu) };
    assert_eq!(count, 5, "very narrow window should put formatting under View");
    let view_menu = unsafe { GetSubMenu(menu, 4) };
    let view_count = unsafe { GetMenuItemCount(view_menu) };
    let overflow = unsafe { GetSubMenu(view_menu, view_count - 1) };
    assert!(!overflow.is_null(), "very narrow window did not expose formatting in View");
    for index in 0..unsafe { GetMenuItemCount(overflow) } as u32 {
        let mut item: MENUITEMINFOW = unsafe { std::mem::zeroed() };
        item.cbSize = std::mem::size_of::<MENUITEMINFOW>() as u32;
        item.fMask = MIIM_BITMAP;
        assert_ne!(unsafe { GetMenuItemInfoW(overflow, index, 1, &mut item) }, 0);
        assert!(!item.hbmpItem.is_null(), "View formatting item {index} has no icon");
    }
    let heading_position = (0..unsafe { GetMenuItemCount(overflow) }).find(|index| unsafe { GetMenuItemID(overflow, *index) } == 208).expect("heading was not available in the overflow");
    assert_ne!(unsafe { GetMenuItemRect(main, menu, 4, &mut view) }, 0);
    assert_ne!(unsafe { GetMenuItemRect(main, menu, (count - 1) as u32, &mut last) }, 0);
    assert_eq!(last.top, view.top, "formatting overflow wrapped in a very narrow window");
    assert_ne!(unsafe { SetCursorPos((last.left + last.right) / 2, (last.top + last.bottom) / 2) }, 0);
    unsafe { mouse_event(MOUSEEVENTF_LEFTDOWN, 0, 0, 0, 0); mouse_event(MOUSEEVENTF_LEFTUP, 0, 0, 0, 0); }
    let deadline = Instant::now() + Duration::from_secs(10);
    while !visible_windows(app.0.id()).iter().any(|window| current_window_class(*window) == "#32768") { assert!(Instant::now() < deadline, "View menu did not open"); thread::sleep(Duration::from_millis(20)); }
    let mut formatting = unsafe { std::mem::zeroed::<windows_sys::Win32::Foundation::RECT>() };
    assert_ne!(unsafe { GetMenuItemRect(main, view_menu, (view_count - 1) as u32, &mut formatting) }, 0);
    assert_ne!(unsafe { SetCursorPos((formatting.left + formatting.right) / 2, (formatting.top + formatting.bottom) / 2) }, 0);
    unsafe { mouse_event(MOUSEEVENTF_LEFTDOWN, 0, 0, 0, 0); mouse_event(MOUSEEVENTF_LEFTUP, 0, 0, 0, 0); }
    let deadline = Instant::now() + Duration::from_secs(10);
    while visible_windows(app.0.id()).iter().filter(|window| current_window_class(**window) == "#32768").count() < 2 { assert!(Instant::now() < deadline, "formatting submenu did not open"); thread::sleep(Duration::from_millis(20)); }
    let mut heading = unsafe { std::mem::zeroed::<windows_sys::Win32::Foundation::RECT>() };
    assert_ne!(unsafe { GetMenuItemRect(main, overflow, heading_position as u32, &mut heading) }, 0);
    assert_ne!(unsafe { SetCursorPos((heading.left + heading.right) / 2, (heading.top + heading.bottom) / 2) }, 0);
    unsafe { mouse_event(MOUSEEVENTF_LEFTDOWN, 0, 0, 0, 0); mouse_event(MOUSEEVENTF_LEFTUP, 0, 0, 0, 0); }
    let deadline = Instant::now() + Duration::from_secs(10);
    while !visible_windows(app.0.id()).iter().any(|window| current_window_class(*window) == "#32768") { assert!(Instant::now() < deadline, "heading options did not open from the overflow"); thread::sleep(Duration::from_millis(20)); }
    unsafe { keybd_event(VK_ESCAPE as u8, 0, 0, 0); keybd_event(VK_ESCAPE as u8, 0, KEYEVENTF_KEYUP, 0); }
    assert_ne!(unsafe { SetWindowPos(main, std::ptr::null_mut(), 0, 0, 900, 700, SWP_NOMOVE | SWP_NOZORDER) }, 0);
    assert_ne!(unsafe { SetCursorPos(bounds.left + 150, bounds.top + 12) }, 0);
    unsafe { mouse_event(MOUSEEVENTF_LEFTDOWN, 0, 0, 0, 0); mouse_event(MOUSEEVENTF_LEFTUP, 0, 0, 0, 0); }
    let deadline = Instant::now() + Duration::from_secs(10);
    while unsafe { GetForegroundWindow() } != main { assert!(Instant::now() < deadline, "editor did not regain focus for tooltip checks"); thread::sleep(Duration::from_millis(25)); }
    let root = unsafe { automation.ElementFromHandle(AutomationHwnd(main)).unwrap() };
    let condition = unsafe { automation.CreateTrueCondition().unwrap() };
    let items = unsafe { root.FindAll(TreeScope_Descendants, &condition).unwrap() };
    let names: Vec<String> = (0..unsafe { items.Length().unwrap() }).filter_map(|index| unsafe { items.GetElement(index).ok()?.CurrentName().ok().map(|name| name.to_string()) }).collect();
    for expected in ["Heading", "List", "Bold (Ctrl+B)", "Italic (Ctrl+I)", "Strikethrough (Ctrl+Shift+X)", "Insert link", "Insert table"] {
        assert!(names.iter().any(|name| name == expected), "accessible formatting name {expected:?} missing from {names:?}");
    }
    for (id, expected) in [(208, "Heading"), (209, "List"), (205, "Bold (Ctrl+B)"), (206, "Italic (Ctrl+I)"), (207, "Strikethrough (Ctrl+Shift+X)"), (210, "Insert link"), (211, "Insert table")] {
        let mut rect = unsafe { std::mem::zeroed::<windows_sys::Win32::Foundation::RECT>() };
        assert_ne!(unsafe { GetMenuItemRect(main, menu, menu_position(id), &mut rect) }, 0);
        if id == 208 { let mut other = unsafe { std::mem::zeroed::<windows_sys::Win32::Foundation::RECT>() }; assert_ne!(unsafe { GetMenuItemRect(main, menu, menu_position(209), &mut other) }, 0); rect.left = rect.right - (other.right - other.left); }
        assert_ne!(unsafe { SetCursorPos((rect.left + rect.right) / 2, (rect.top + rect.bottom) / 2) }, 0);
        let deadline = Instant::now() + Duration::from_secs(5);
        loop {
            let name = visible_windows(app.0.id()).into_iter()
                .find(|window| current_window_class(*window).eq_ignore_ascii_case("tooltips_class32"))
                .and_then(|window| unsafe { automation.ElementFromHandle(AutomationHwnd(window)).ok()?.CurrentName().ok().map(|name| name.to_string()) });
            if name.as_deref() == Some(expected) { break; }
            assert!(Instant::now() < deadline, "tooltip for {expected:?} did not appear with that name; observed {name:?}");
            thread::sleep(Duration::from_millis(25));
        }
    }
    send(main, WM_COMMAND, 102, 0);
    let deadline = Instant::now() + Duration::from_secs(10);
    let second = loop {
        if let Some(window) = visible_windows(app.0.id()).into_iter().find(|window| *window != main && current_window_class(*window) == "RustNotepadWindow") { break window; }
        assert!(Instant::now() < deadline, "second NR window did not open"); thread::sleep(Duration::from_millis(20));
    };
    let deadline = Instant::now() + Duration::from_secs(10);
    while visible_windows(app.0.id()).iter().any(|window| current_window_class(*window).eq_ignore_ascii_case("tooltips_class32")) {
        assert!(Instant::now() < deadline, "formatting tooltip remained visible after another window activated");
        thread::sleep(Duration::from_millis(20));
    }
    send(second, WM_CLOSE, 0, 0);
    assert_ne!(unsafe { SetCursorPos(bounds.left + 150, bounds.top + 12) }, 0);
    unsafe { mouse_event(MOUSEEVENTF_LEFTDOWN, 0, 0, 0, 0); mouse_event(MOUSEEVENTF_LEFTUP, 0, 0, 0, 0); }
    let deadline = Instant::now() + Duration::from_secs(10);
    while unsafe { GetForegroundWindow() } != main { assert!(Instant::now() < deadline, "editor did not regain focus"); thread::sleep(Duration::from_millis(20)); }
    let mut table_tip = unsafe { std::mem::zeroed::<windows_sys::Win32::Foundation::RECT>() };
    assert_ne!(unsafe { GetMenuItemRect(main, menu, menu_position(211), &mut table_tip) }, 0);
    assert_ne!(unsafe { SetCursorPos((table_tip.left + table_tip.right) / 2, (table_tip.top + table_tip.bottom) / 2) }, 0);
    let deadline = Instant::now() + Duration::from_secs(5);
    while !visible_windows(app.0.id()).iter().any(|window| current_window_class(*window).eq_ignore_ascii_case("tooltips_class32")) {
        assert!(Instant::now() < deadline, "formatting tooltip did not reopen"); thread::sleep(Duration::from_millis(20));
    }
    send(main, WM_ACTIVATEAPP, 0, 0);
    assert!(!visible_windows(app.0.id()).iter().any(|window| current_window_class(*window).eq_ignore_ascii_case("tooltips_class32")), "application deactivation did not dismiss the tooltip");
    drop(items); drop(condition); drop(root); drop(automation); unsafe { CoUninitialize(); }
    let mut bold = unsafe { std::mem::zeroed::<windows_sys::Win32::Foundation::RECT>() };
    assert_ne!(unsafe { GetMenuItemRect(main, menu, menu_position(205), &mut bold) }, 0);
    assert_ne!(unsafe { SetCursorPos((bold.left + bold.right) / 2, (bold.top + bold.bottom) / 2) }, 0);
    let deadline = Instant::now() + Duration::from_secs(5);
    while !visible_windows(app.0.id()).iter().any(|window| current_window_class(*window).eq_ignore_ascii_case("tooltips_class32")) {
        assert!(Instant::now() < deadline, "formatting tooltip did not appear"); thread::sleep(Duration::from_millis(25));
    }
    send(edit, EM_SETSEL, 0, 5);
    unsafe { mouse_event(MOUSEEVENTF_LEFTDOWN, 0, 0, 0, 0); mouse_event(MOUSEEVENTF_LEFTUP, 0, 0, 0, 0); }
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        let mut text = [0u16; 32];
        let length = send(edit, WM_GETTEXT, text.len(), text.as_mut_ptr() as isize) as usize;
        if String::from_utf16(&text[..length]).unwrap() == "**hello**" { break; }
        assert!(Instant::now() < deadline, "clicking Bold did not format the selected text");
        thread::sleep(Duration::from_millis(25));
    }
    assert_ne!(send(edit, EM_UNDO, 0, 0), 0);
    for (id, expected) in [(206, "*hello*"), (207, "~~hello~~")] {
        send(edit, EM_SETSEL, 0, 5);
        let mut item = unsafe { std::mem::zeroed::<windows_sys::Win32::Foundation::RECT>() };
        assert_ne!(unsafe { GetMenuItemRect(main, menu, menu_position(id), &mut item) }, 0);
        assert_ne!(unsafe { SetCursorPos((item.left + item.right) / 2, (item.top + item.bottom) / 2) }, 0);
        unsafe { mouse_event(MOUSEEVENTF_LEFTDOWN, 0, 0, 0, 0); mouse_event(MOUSEEVENTF_LEFTUP, 0, 0, 0, 0); }
        let deadline = Instant::now() + Duration::from_secs(10);
        loop {
            let mut text = [0u16; 32];
            let length = send(edit, WM_GETTEXT, text.len(), text.as_mut_ptr() as isize) as usize;
            if String::from_utf16(&text[..length]).unwrap() == expected { break; }
            assert!(Instant::now() < deadline, "formatting icon {id} did not apply");
            thread::sleep(Duration::from_millis(25));
        }
        assert_ne!(send(edit, EM_UNDO, 0, 0), 0);
    }
    send(edit, EM_SETSEL, 0, 5);
    let mut link_icon = unsafe { std::mem::zeroed::<windows_sys::Win32::Foundation::RECT>() };
    assert_ne!(unsafe { GetMenuItemRect(main, menu, menu_position(210), &mut link_icon) }, 0);
    assert_ne!(unsafe { SetCursorPos((link_icon.left + link_icon.right) / 2, (link_icon.top + link_icon.bottom) / 2) }, 0);
    unsafe { mouse_event(MOUSEEVENTF_LEFTDOWN, 0, 0, 0, 0); mouse_event(MOUSEEVENTF_LEFTUP, 0, 0, 0, 0); }
    let deadline = Instant::now() + Duration::from_secs(10);
    let link = loop {
        if let Some(window) = visible_windows(app.0.id()).into_iter().find(|window| current_window_class(*window) == "RustNotepadLink") { break window; }
        assert!(Instant::now() < deadline, "link icon did not open its dialog"); thread::sleep(Duration::from_millis(20));
    };
    send(link, WM_COMMAND, IDCANCEL as usize, 0);
    send(edit, EM_SETSEL, 5, 5);
    send(edit, EM_REPLACESEL, 1, wide("\r\n\r\n").as_ptr() as isize);
    let mut table_icon = unsafe { std::mem::zeroed::<windows_sys::Win32::Foundation::RECT>() };
    assert_ne!(unsafe { GetMenuItemRect(main, menu, menu_position(211), &mut table_icon) }, 0);
    assert_ne!(unsafe { SetCursorPos((table_icon.left + table_icon.right) / 2, (table_icon.top + table_icon.bottom) / 2) }, 0);
    unsafe { mouse_event(MOUSEEVENTF_LEFTDOWN, 0, 0, 0, 0); mouse_event(MOUSEEVENTF_LEFTUP, 0, 0, 0, 0); }
    let deadline = Instant::now() + Duration::from_secs(10);
    let table = loop {
        if let Some(window) = visible_windows(app.0.id()).into_iter().find(|window| current_window_class(*window) == "RustNotepadTable") { break window; }
        assert!(Instant::now() < deadline, "table icon did not open its dialog"); thread::sleep(Duration::from_millis(20));
    };
    send(table, WM_COMMAND, IDCANCEL as usize, 0);
    assert_ne!(send(edit, EM_UNDO, 0, 0), 0);
    let mut edit_rect = unsafe { std::mem::zeroed::<windows_sys::Win32::Foundation::RECT>() };
    assert_ne!(unsafe { GetWindowRect(edit, &mut edit_rect) }, 0);
    assert_ne!(unsafe { SetCursorPos(edit_rect.left + 25, edit_rect.top + 15) }, 0);
    unsafe { mouse_event(MOUSEEVENTF_LEFTDOWN, 0, 0, 0, 0); mouse_event(MOUSEEVENTF_LEFTUP, 0, 0, 0, 0); }
    send(edit, EM_SETSEL, 0, 5);
    let press = |key: u16| unsafe { keybd_event(key as u8, 0, 0, 0); keybd_event(key as u8, 0, KEYEVENTF_KEYUP, 0); };
    press(VK_F10);
    for _ in 0..7 { press(VK_RIGHT); }
    press(VK_RETURN);
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        let mut text = [0u16; 32];
        let length = send(edit, WM_GETTEXT, text.len(), text.as_mut_ptr() as isize) as usize;
        if String::from_utf16(&text[..length]).unwrap() == "**hello**" { break; }
        assert!(Instant::now() < deadline, "keyboard menu navigation did not invoke Bold");
        thread::sleep(Duration::from_millis(25));
    }
    assert_ne!(send(edit, EM_UNDO, 0, 0), 0);
    send(edit, EM_SETSEL, 0, 5);
    press(VK_F10);
    for _ in 0..7 { press(VK_RIGHT); }
    for _ in 0..3 { press(VK_LEFT); }
    for _ in 0..3 { press(VK_RIGHT); }
    press(VK_RETURN);
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        let mut text = [0u16; 32];
        let length = send(edit, WM_GETTEXT, text.len(), text.as_mut_ptr() as isize) as usize;
        if String::from_utf16(&text[..length]).unwrap() == "**hello**" { break; }
        assert!(Instant::now() < deadline, "bidirectional keyboard navigation did not invoke Bold");
        thread::sleep(Duration::from_millis(25));
    }
    assert_ne!(send(edit, EM_UNDO, 0, 0), 0);
    stop(&mut app, &[main]);
}

#[test]
#[ntest::timeout(90000)]
fn markdown_inline_toolbar_preserves_text_undo_and_session() {
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::{keybd_event, mouse_event, KEYEVENTF_KEYUP, MOUSEEVENTF_LEFTDOWN, MOUSEEVENTF_LEFTUP, VK_CONTROL};
    assert_eq!(std::env::var("NR_GUI_TEST").as_deref(), Ok("1"));
    let dir = tempfile::tempdir().unwrap();
    let session = dir.path().join("markdown-toolbar.sqlite");
    let original = "🦀 word\r\nline\nend\r";
    {
        let mut editor = Editor::open(&session).unwrap();
        let window = editor.new_window().unwrap();
        let (id, first) = (window.id.clone(), window.tabs[0].id.clone());
        editor.edit(&id, &first, original.into(), 0, 0).unwrap();
        let second = editor.add_tab(&id).unwrap().id.clone();
        editor.edit(&id, &second, "other".into(), 0, 0).unwrap();
        editor.select_tab(&id, &first).unwrap();
    }
    let mut app = start(&session);
    let main = wait_for_windows(&mut app, 1)[0];
    let edit = unsafe { GetDlgItem(main, 201) };
    let tabs = unsafe { GetDlgItem(main, 202) };
    assert_eq!(unsafe { GetMenuItemID(GetMenu(main), 7) }, 205);
    let read = || {
        let mut text = [0u16; 128];
        let n = send(edit, WM_GETTEXT, text.len(), text.as_mut_ptr() as isize) as usize;
        String::from_utf16(&text[..n]).unwrap()
    };
    send(edit, EM_SETSEL, 3, 7);
    send(main, WM_COMMAND, 205, 0);
    let formatted = "🦀 **word**\r\nline\nend\r";
    assert_eq!(read(), formatted);
    assert_eq!(send(edit, EM_GETSEL, 0, 0) as u32, 5 | (9 << 16));
    assert_ne!(send(edit, EM_UNDO, 0, 0), 0);
    assert_eq!(read(), original);
    send(main, WM_COMMAND, 148, 0);
    assert_eq!(read(), formatted);
    let second = (10isize << 16) | 250;
    send(tabs, WM_LBUTTONDOWN, 1, second); send(tabs, WM_LBUTTONUP, 0, second);
    assert_eq!(read(), "other");
    let first = (10isize << 16) | 10;
    send(tabs, WM_LBUTTONDOWN, 1, first); send(tabs, WM_LBUTTONUP, 0, first);
    assert_eq!(read(), formatted);
    send(main, WM_COMMAND, 205, 0);
    assert_eq!(read(), original, "clicking bold again should remove the selected span");
    assert_ne!(send(edit, EM_UNDO, 0, 0), 0);
    assert_eq!(read(), formatted);
    let mut bounds = unsafe { std::mem::zeroed::<windows_sys::Win32::Foundation::RECT>() };
    assert_ne!(unsafe { GetWindowRect(main, &mut bounds) }, 0);
    assert_ne!(unsafe { SetCursorPos(bounds.left + 150, bounds.top + 12) }, 0);
    unsafe { mouse_event(MOUSEEVENTF_LEFTDOWN, 0, 0, 0, 0); mouse_event(MOUSEEVENTF_LEFTUP, 0, 0, 0, 0); }
    let deadline = Instant::now() + Duration::from_secs(10);
    while unsafe { GetForegroundWindow() } != main { assert!(Instant::now() < deadline); thread::sleep(Duration::from_millis(20)); }
    send(edit, EM_SETSEL, 5, 9);
    unsafe { keybd_event(VK_CONTROL as u8, 0, 0, 0); keybd_event(b'B', 0, 0, 0); keybd_event(b'B', 0, KEYEVENTF_KEYUP, 0); keybd_event(VK_CONTROL as u8, 0, KEYEVENTF_KEYUP, 0); }
    let deadline = Instant::now() + Duration::from_secs(10);
    while read() != original { assert!(Instant::now() < deadline, "Ctrl+B did not toggle formatting"); thread::sleep(Duration::from_millis(20)); }
    assert_ne!(send(edit, EM_UNDO, 0, 0), 0);
    assert_eq!(read(), formatted);
    stop(&mut app, &[main]);
    let editor = Editor::open(&session).unwrap();
    assert_eq!(editor.windows()[0].tabs[0].text, formatted);
    assert_eq!((editor.windows()[0].tabs[0].selection_start, editor.windows()[0].tabs[0].selection_end), (5, 9));
}

#[test]
#[ntest::timeout(90000)]
fn markdown_heading_toolbar_preserves_line_endings_and_undo() {
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::{keybd_event, mouse_event, KEYEVENTF_KEYUP, MOUSEEVENTF_LEFTDOWN, MOUSEEVENTF_LEFTUP, VK_DOWN, VK_RETURN};
    assert_eq!(std::env::var("NR_GUI_TEST").as_deref(), Ok("1"));
    let dir = tempfile::tempdir().unwrap();
    let session = dir.path().join("markdown-heading.sqlite");
    let original = "one\r\ntwo\nthree\r";
    {
        let mut editor = Editor::open(&session).unwrap();
        let window = editor.new_window().unwrap();
        let (id, tab) = (window.id.clone(), window.tabs[0].id.clone());
        editor.edit(&id, &tab, original.into(), 0, 0).unwrap();
    }
    let mut app = start(&session);
    let main = wait_for_windows(&mut app, 1)[0];
    let edit = unsafe { GetDlgItem(main, 201) };
    let menu = unsafe { GetMenu(main) };
    let read = || {
        let mut text = [0u16; 128];
        let n = send(edit, WM_GETTEXT, text.len(), text.as_mut_ptr() as isize) as usize;
        String::from_utf16(&text[..n]).unwrap()
    };
    send(edit, EM_SETSEL, 0, 9);
    let mut rect = unsafe { std::mem::zeroed::<windows_sys::Win32::Foundation::RECT>() };
    assert_ne!(unsafe { GetWindowRect(main, &mut rect) }, 0);
    assert_ne!(unsafe { SetCursorPos(rect.left + 150, rect.top + 12) }, 0);
    unsafe { mouse_event(MOUSEEVENTF_LEFTDOWN, 0, 0, 0, 0); mouse_event(MOUSEEVENTF_LEFTUP, 0, 0, 0, 0); }
    let deadline = Instant::now() + Duration::from_secs(10);
    while unsafe { GetForegroundWindow() } != main { assert!(Instant::now() < deadline); thread::sleep(Duration::from_millis(20)); }
    assert_ne!(unsafe { GetMenuItemRect(main, menu, 5, &mut rect) }, 0);
    assert_ne!(unsafe { SetCursorPos((rect.left + rect.right) / 2, (rect.top + rect.bottom) / 2) }, 0);
    unsafe { mouse_event(MOUSEEVENTF_LEFTDOWN, 0, 0, 0, 0); mouse_event(MOUSEEVENTF_LEFTUP, 0, 0, 0, 0); }
    let deadline = Instant::now() + Duration::from_secs(10);
    while !visible_windows(app.0.id()).iter().any(|h| current_window_class(*h) == "#32768") {
        assert!(Instant::now() < deadline, "heading menu did not open"); thread::sleep(Duration::from_millis(20));
    }
    thread::sleep(Duration::from_millis(300));
    for _ in 0..3 { unsafe { keybd_event(VK_DOWN as u8, 0, 0, 0); keybd_event(VK_DOWN as u8, 0, KEYEVENTF_KEYUP, 0); } thread::sleep(Duration::from_millis(40)); }
    unsafe { keybd_event(VK_RETURN as u8, 0, 0, 0); keybd_event(VK_RETURN as u8, 0, KEYEVENTF_KEYUP, 0); }
    let expected = "## one\r\n## two\nthree\r";
    let deadline = Instant::now() + Duration::from_secs(10);
    while read() != expected { assert!(Instant::now() < deadline, "heading action did not apply"); thread::sleep(Duration::from_millis(20)); }
    assert_ne!(send(edit, EM_UNDO, 0, 0), 0);
    assert_eq!(read(), original);
    send(main, WM_COMMAND, 148, 0);
    assert_eq!(read(), expected);
    stop(&mut app, &[main]);
    let editor = Editor::open(&session).unwrap();
    assert_eq!(editor.windows()[0].tabs[0].text, expected);
}

#[test]
#[ntest::timeout(90000)]
fn markdown_list_toolbar_preserves_line_endings_and_undo() {
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::{keybd_event, mouse_event, KEYEVENTF_KEYUP, MOUSEEVENTF_LEFTDOWN, MOUSEEVENTF_LEFTUP, VK_DOWN, VK_RETURN};
    assert_eq!(std::env::var("NR_GUI_TEST").as_deref(), Ok("1"));
    let dir = tempfile::tempdir().unwrap();
    let session = dir.path().join("markdown-list.sqlite");
    let original = "one\r\ntwo\nthree\r";
    {
        let mut editor = Editor::open(&session).unwrap();
        let window = editor.new_window().unwrap();
        let (id, tab) = (window.id.clone(), window.tabs[0].id.clone());
        editor.edit(&id, &tab, original.into(), 0, 0).unwrap();
    }
    let mut app = start(&session);
    let main = wait_for_windows(&mut app, 1)[0];
    let edit = unsafe { GetDlgItem(main, 201) };
    let menu = unsafe { GetMenu(main) };
    let read = || {
        let mut text = [0u16; 128];
        let n = send(edit, WM_GETTEXT, text.len(), text.as_mut_ptr() as isize) as usize;
        String::from_utf16(&text[..n]).unwrap()
    };
    send(edit, EM_SETSEL, 0, 9);
    let mut rect = unsafe { std::mem::zeroed::<windows_sys::Win32::Foundation::RECT>() };
    assert_ne!(unsafe { GetWindowRect(main, &mut rect) }, 0);
    assert_ne!(unsafe { SetCursorPos(rect.left + 150, rect.top + 12) }, 0);
    unsafe { mouse_event(MOUSEEVENTF_LEFTDOWN, 0, 0, 0, 0); mouse_event(MOUSEEVENTF_LEFTUP, 0, 0, 0, 0); }
    let deadline = Instant::now() + Duration::from_secs(10);
    while unsafe { GetForegroundWindow() } != main { assert!(Instant::now() < deadline); thread::sleep(Duration::from_millis(20)); }
    assert_ne!(unsafe { GetMenuItemRect(main, menu, 6, &mut rect) }, 0);
    assert_ne!(unsafe { SetCursorPos((rect.left + rect.right) / 2, (rect.top + rect.bottom) / 2) }, 0);
    unsafe { mouse_event(MOUSEEVENTF_LEFTDOWN, 0, 0, 0, 0); mouse_event(MOUSEEVENTF_LEFTUP, 0, 0, 0, 0); }
    let deadline = Instant::now() + Duration::from_secs(10);
    while !visible_windows(app.0.id()).iter().any(|h| current_window_class(*h) == "#32768") {
        assert!(Instant::now() < deadline, "list menu did not open"); thread::sleep(Duration::from_millis(20));
    }
    thread::sleep(Duration::from_millis(300));
    unsafe { keybd_event(VK_DOWN as u8, 0, 0, 0); keybd_event(VK_DOWN as u8, 0, KEYEVENTF_KEYUP, 0); }
    thread::sleep(Duration::from_millis(100));
    unsafe { keybd_event(VK_RETURN as u8, 0, 0, 0); keybd_event(VK_RETURN as u8, 0, KEYEVENTF_KEYUP, 0); }
    let expected = "- one\r\n- two\nthree\r";
    let deadline = Instant::now() + Duration::from_secs(10);
    while read() != expected { assert!(Instant::now() < deadline, "list action did not apply"); thread::sleep(Duration::from_millis(20)); }
    assert_ne!(send(edit, EM_UNDO, 0, 0), 0);
    assert_eq!(read(), original);
    send(main, WM_COMMAND, 148, 0);
    assert_eq!(read(), expected);
    stop(&mut app, &[main]);
    let editor = Editor::open(&session).unwrap();
    assert_eq!(editor.windows()[0].tabs[0].text, expected);
}

#[test]
#[ntest::timeout(90000)]
fn markdown_link_dialog_preserves_source_undo_and_session() {
    assert_eq!(std::env::var("NR_GUI_TEST").as_deref(), Ok("1"));
    let dir = tempfile::tempdir().unwrap();
    let session = dir.path().join("markdown-link.sqlite");
    let original = "😀 link\r\nnext\nlast\r";
    {
        let mut editor = Editor::open(&session).unwrap();
        let window = editor.new_window().unwrap();
        let (id, tab) = (window.id.clone(), window.tabs[0].id.clone());
        editor.edit(&id, &tab, original.into(), 0, 0).unwrap();
    }
    let mut app = start(&session);
    let main = wait_for_windows(&mut app, 1)[0];
    let edit = unsafe { GetDlgItem(main, 201) };
    assert_eq!(unsafe { GetMenuItemID(GetMenu(main), 10) }, 210);
    let read = || {
        let mut text = [0u16; 256];
        let n = send(edit, WM_GETTEXT, text.len(), text.as_mut_ptr() as isize) as usize;
        String::from_utf16(&text[..n]).unwrap()
    };
    let open = || {
        send(edit, EM_SETSEL, 3, 7);
        send(main, WM_COMMAND, 210, 0);
        let deadline = Instant::now() + Duration::from_secs(10);
        loop {
            if let Some(dialog) = visible_windows(app.0.id()).into_iter().find(|window| current_window_class(*window) == "RustNotepadLink") { break dialog; }
            assert!(Instant::now() < deadline, "link dialog did not open");
            thread::sleep(Duration::from_millis(25));
        }
    };
    let dialog = open();
    send(dialog, WM_COMMAND, IDCANCEL as usize, 0);
    assert_eq!(read(), original);
    let dialog = open();
    let destination = unsafe { GetDlgItem(dialog, 701) };
    send(destination, WM_SETTEXT, 0, wide("https://example.com/a b").as_ptr() as isize);
    send(dialog, WM_COMMAND, IDOK as usize, 0);
    let expected = "😀 [link](<https://example.com/a b>)\r\nnext\nlast\r";
    assert_eq!(read(), expected);
    assert_ne!(send(edit, EM_UNDO, 0, 0), 0);
    assert_eq!(read(), original);
    send(main, WM_COMMAND, 148, 0);
    assert_eq!(read(), expected);
    stop(&mut app, &[main]);
    let editor = Editor::open(&session).unwrap();
    assert_eq!(editor.windows()[0].tabs[0].text, expected);
}

#[test]
#[ntest::timeout(90000)]
fn markdown_table_dialog_preserves_source_undo_and_session() {
    assert_eq!(std::env::var("NR_GUI_TEST").as_deref(), Ok("1"));
    let dir = tempfile::tempdir().unwrap();
    let session = dir.path().join("markdown-table.sqlite");
    let original = "😀\r\n\r\nafter\nlast\r";
    {
        let mut editor = Editor::open(&session).unwrap();
        let window = editor.new_window().unwrap();
        let (id, tab) = (window.id.clone(), window.tabs[0].id.clone());
        editor.edit(&id, &tab, original.into(), 0, 0).unwrap();
    }
    let mut app = start(&session);
    let main = wait_for_windows(&mut app, 1)[0];
    let edit = unsafe { GetDlgItem(main, 201) };
    assert_eq!(unsafe { GetMenuItemID(GetMenu(main), 11) }, 211);
    let read = || {
        let mut text = [0u16; 256];
        let n = send(edit, WM_GETTEXT, text.len(), text.as_mut_ptr() as isize) as usize;
        String::from_utf16(&text[..n]).unwrap()
    };
    send(edit, EM_SETSEL, 4, 4);
    send(main, WM_COMMAND, 211, 0);
    let deadline = Instant::now() + Duration::from_secs(10);
    let dialog = loop {
        if let Some(window) = visible_windows(app.0.id()).into_iter().find(|window| current_window_class(*window) == "RustNotepadTable") { break window; }
        assert!(Instant::now() < deadline, "table dialog did not open");
        thread::sleep(Duration::from_millis(25));
    };
    let columns = unsafe { GetDlgItem(dialog, 702) };
    let rows = unsafe { GetDlgItem(dialog, 703) };
    send(columns, WM_SETTEXT, 0, wide("2").as_ptr() as isize);
    send(rows, WM_SETTEXT, 0, wide("1").as_ptr() as isize);
    send(dialog, WM_COMMAND, IDOK as usize, 0);
    let expected = "😀\r\n|   |   |\r\n| --- | --- |\r\n|   |   |\r\n\r\nafter\nlast\r";
    assert_eq!(read(), expected);
    assert_ne!(send(edit, EM_UNDO, 0, 0), 0);
    assert_eq!(read(), original);
    send(main, WM_COMMAND, 148, 0);
    assert_eq!(read(), expected);
    stop(&mut app, &[main]);
    let editor = Editor::open(&session).unwrap();
    assert_eq!(editor.windows()[0].tabs[0].text, expected);
}

#[test]
#[ntest::timeout(90000)]
fn formatting_dialogs_reject_stale_tab_edits() {
    assert_eq!(std::env::var("NR_GUI_TEST").as_deref(), Ok("1"));
    let dir = tempfile::tempdir().unwrap();
    let session = dir.path().join("stale-format-dialog.sqlite");
    let mut app = start(&session);
    let main = wait_for_windows(&mut app, 1)[0];
    let edit = unsafe { GetDlgItem(main, 201) };
    send(edit, WM_SETTEXT, 0, wide("hello\r\n\r\n").as_ptr() as isize);
    let open = |id, class: &str| {
        send(main, WM_COMMAND, id, 0);
        let deadline = Instant::now() + Duration::from_secs(10);
        loop {
            if let Some(window) = visible_windows(app.0.id()).into_iter().find(|window| current_window_class(*window) == class) { break window; }
            assert!(Instant::now() < deadline, "formatting dialog {class} did not open");
            thread::sleep(Duration::from_millis(20));
        }
    };
    let reject = |dialog: HWND| {
        assert_ne!(unsafe { PostMessageW(dialog, WM_COMMAND, IDOK as usize, 0) }, 0);
        let deadline = Instant::now() + Duration::from_secs(10);
        let alert = loop {
            if let Some(window) = visible_windows(app.0.id()).into_iter().find(|window| current_window_class(*window) == "#32770") { break window; }
            assert!(Instant::now() < deadline, "stale edit was not rejected");
            thread::sleep(Duration::from_millis(20));
        };
        assert!(dialog_text(alert).contains("changed"));
        send(alert, WM_COMMAND, IDOK as usize, 0);
        send(dialog, WM_CLOSE, 0, 0);
    };
    send(edit, EM_SETSEL, 0, 5);
    let link = open(210, "RustNotepadLink");
    send(unsafe { GetDlgItem(link, 701) }, WM_SETTEXT, 0, wide("https://example.com").as_ptr() as isize);
    send(edit, EM_SETSEL, 0, 0);
    send(edit, EM_REPLACESEL, 1, wide("X").as_ptr() as isize);
    reject(link);
    let mut text = [0u16; 128];
    let length = send(edit, WM_GETTEXT, text.len(), text.as_mut_ptr() as isize) as usize;
    assert_eq!(String::from_utf16(&text[..length]).unwrap(), "Xhello\r\n\r\n");
    send(edit, EM_SETSEL, 10, 10);
    let table = open(211, "RustNotepadTable");
    send(edit, EM_SETSEL, 0, 0);
    send(edit, EM_REPLACESEL, 1, wide("Y").as_ptr() as isize);
    reject(table);
    let length = send(edit, WM_GETTEXT, text.len(), text.as_mut_ptr() as isize) as usize;
    assert_eq!(String::from_utf16(&text[..length]).unwrap(), "YXhello\r\n\r\n");
    stop(&mut app, &[main]);
}

#[test]
#[ntest::timeout(90000)]
fn all_tabs_recovers_collapsed_widths_and_preserves_them_when_minimized() {
    use rust_notepad::workspace::AllTabsSettings;
    assert_eq!(std::env::var("NR_GUI_TEST").as_deref(), Ok("1"));
    let dir = tempfile::tempdir().unwrap();
    let session = dir.path().join("column-recovery.sqlite");
    {
        let mut editor = Editor::open(&session).unwrap();
        editor.set_resident_enabled(false).unwrap();
        editor.new_window().unwrap();
        editor.set_all_tabs_settings(AllTabsSettings { width: 1500, height: 735, columns: [18, 18, 20], keep_open: false }).unwrap();
    }
    let mut app = start(&session);
    let main = wait_for_windows(&mut app, 1)[0];
    let open = || {
        send(main, WM_COMMAND, 142, 0);
        let deadline = Instant::now() + Duration::from_secs(10);
        loop {
            if let Some(h) = visible_windows(app.0.id()).into_iter().find(|h| current_window_class(*h) == "RustNotepadTabSearch") { break h; }
            assert!(Instant::now() < deadline, "All Tabs did not open");
            thread::sleep(Duration::from_millis(20));
        }
    };
    let search = open();
    let list = unsafe { GetDlgItem(search, 302) };
    let widths = || [0, 1, 2].map(|column| send(list, LVM_GETCOLUMNWIDTH, column, 0) as i32);
    let recovered = widths();
    assert!(recovered[0] > 300 && recovered[1] > 300 && recovered[2] > 80, "collapsed columns were not recovered: {recovered:?}");
    for (column, width) in [350, 400, 140].into_iter().enumerate() { send(list, LVM_SETCOLUMNWIDTH, column, width as isize); }
    let chosen = widths();
    unsafe { ShowWindow(search, SW_MINIMIZE); }
    assert_ne!(unsafe { IsIconic(search) }, 0, "test desktop did not retain the minimized dialog");
    assert_eq!(widths(), chosen, "minimizing must not collapse the columns");
    send(search, WM_CLOSE, 0, 0);
    let search = open();
    let list = unsafe { GetDlgItem(search, 302) };
    let restored = [0, 1, 2].map(|column| send(list, LVM_GETCOLUMNWIDTH, column, 0) as i32);
    assert_eq!(restored, chosen, "minimized dialog did not preserve the selected widths");
    send(search, WM_CLOSE, 0, 0);
    stop(&mut app, &[main]);
    let editor = Editor::open(&session).unwrap();
    assert_eq!(editor.all_tabs_settings().unwrap().columns, chosen);
}

#[test]
#[ntest::timeout(90000)]
fn native_session_creates_initial_and_exit_snapshots() {
    assert_eq!(std::env::var("NR_GUI_TEST").as_deref(), Ok("1"));
    let dir = tempfile::tempdir().unwrap();
    let session = dir.path().join("backup-session.sqlite");
    let mut app = start(&session);
    let windows = wait_for_windows(&mut app, 1);
    let deadline = Instant::now() + Duration::from_secs(30);
    loop {
        if !rust_notepad::session_backup::scan(&session).unwrap().snapshots.is_empty() { break; }
        assert!(Instant::now() < deadline, "initial session snapshot did not appear");
        thread::sleep(Duration::from_millis(50));
    }
    let edit = unsafe { GetDlgItem(windows[0], 201) };
    let text = "Uncommitted to a file 🦀";
    send(edit, EM_SETSEL, 0, -1);
    send(edit, EM_REPLACESEL, 1, wide(text).as_ptr() as isize);
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        let db = rusqlite::Connection::open_with_flags(&session, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY).unwrap();
        let committed: String = db.query_row("SELECT text FROM tabs", [], |row| row.get(0)).unwrap();
        if committed == text { break; }
        assert!(Instant::now() < deadline, "editor did not commit its edit to the session");
        thread::sleep(Duration::from_millis(50));
    }
    stop(&mut app, &windows);
    let snapshots = rust_notepad::session_backup::scan(&session).unwrap();
    assert!(snapshots.failures.is_empty());
    assert!(snapshots.snapshots.len() >= 2);
    let latest = rusqlite::Connection::open_with_flags(&snapshots.snapshots[0].path, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY).unwrap();
    let restored: String = latest.query_row("SELECT text FROM tabs", [], |row| row.get(0)).unwrap();
    assert_eq!(restored, text);
}

#[test]
#[ntest::timeout(390000)]
fn native_session_periodically_snapshots_changed_content() {
    assert_eq!(std::env::var("NR_GUI_TEST").as_deref(), Ok("1"));
    let dir = tempfile::tempdir().unwrap();
    let session = dir.path().join("periodic-backup-session.sqlite");
    let mut app = start(&session);
    let windows = wait_for_windows(&mut app, 1);
    let deadline = Instant::now() + Duration::from_secs(30);
    loop {
        if !rust_notepad::session_backup::scan(&session).unwrap().snapshots.is_empty() { break; }
        assert!(Instant::now() < deadline, "initial snapshot did not appear");
        thread::sleep(Duration::from_millis(50));
    }
    let text = "periodic unsaved content 🦀";
    let edit = unsafe { GetDlgItem(windows[0], 201) };
    send(edit, EM_SETSEL, 0, -1);
    send(edit, EM_REPLACESEL, 1, wide(text).as_ptr() as isize);
    let commit_deadline = Instant::now() + Duration::from_secs(10);
    loop {
        let db = rusqlite::Connection::open_with_flags(&session, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY).unwrap();
        let committed: String = db.query_row("SELECT text FROM tabs", [], |row| row.get(0)).unwrap();
        if committed == text { break; }
        assert!(Instant::now() < commit_deadline, "editor did not commit its edit to the session");
        thread::sleep(Duration::from_millis(50));
    }
    let deadline = Instant::now() + Duration::from_secs(335);
    loop {
        let scan = rust_notepad::session_backup::scan(&session).unwrap();
        assert!(scan.failures.is_empty());
        if scan.snapshots.len() >= 2 {
            let latest = rusqlite::Connection::open_with_flags(&scan.snapshots[0].path, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY).unwrap();
            let content: String = latest.query_row("SELECT text FROM tabs", [], |row| row.get(0)).unwrap();
            if content == text { break; }
        }
        assert!(Instant::now() < deadline, "scheduled snapshot did not capture the edit");
        thread::sleep(Duration::from_secs(2));
    }
    stop(&mut app, &windows);
}

#[test]
#[ntest::timeout(90000)]
fn switching_applications_restores_editor_focus_and_caret() {
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::{keybd_event, mouse_event, KEYEVENTF_KEYUP, MOUSEEVENTF_LEFTDOWN, MOUSEEVENTF_LEFTUP};
    assert_eq!(std::env::var("NR_GUI_TEST").as_deref(), Ok("1"));
    let dir = tempfile::tempdir().unwrap();
    let session = dir.path().join("focus-session.sqlite");
    {
        let mut editor = Editor::open(&session).unwrap();
        editor.set_resident_enabled(false).unwrap();
        let window = editor.new_window().unwrap();
        let (window_id, tab_id) = (window.id.clone(), window.tabs[0].id.clone());
        editor.edit(&window_id, &tab_id, "abcdef".into(), 0, 0).unwrap();
    }
    let mut app = start(&session);
    let windows = wait_for_windows(&mut app, 1);
    let hwnd = windows[0];
    let edit = unsafe { GetDlgItem(hwnd, 201) };
    let click_title = |window: HWND| {
        let mut rectangle = unsafe { std::mem::zeroed() };
        assert_ne!(unsafe { GetWindowRect(window, &mut rectangle) }, 0);
        assert_ne!(unsafe { SetCursorPos(rectangle.left + 150, rectangle.top + 12) }, 0);
        unsafe { mouse_event(MOUSEEVENTF_LEFTDOWN, 0, 0, 0, 0); mouse_event(MOUSEEVENTF_LEFTUP, 0, 0, 0, 0); }
        let deadline = Instant::now() + Duration::from_secs(10);
        while unsafe { GetForegroundWindow() } != window {
            assert!(Instant::now() < deadline, "clicking the window did not activate it");
            thread::sleep(Duration::from_millis(25));
        }
    };
    click_title(hwnd);
    send(edit, EM_SETSEL, 3, 3);
    let instance = unsafe { windows_sys::Win32::System::LibraryLoader::GetModuleHandleW(std::ptr::null()) };
    let other = unsafe { CreateWindowExW(0, wide("STATIC").as_ptr(), wide("Other application").as_ptr(),
        WS_OVERLAPPEDWINDOW | WS_VISIBLE, 1050, 30, 300, 200, std::ptr::null_mut(), std::ptr::null_mut(), instance, std::ptr::null()) };
    assert!(!other.is_null());
    click_title(other);
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        let db = rusqlite::Connection::open_with_flags(&session, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY).unwrap();
        let selection: (u32, u32) = db.query_row("SELECT selection_start, selection_end FROM tabs", [], |row| Ok((row.get(0)?, row.get(1)?))).unwrap();
        if selection == (3, 3) { break; }
        assert!(Instant::now() < deadline, "caret was not persisted when leaving NR");
        thread::sleep(Duration::from_millis(25));
    }
    click_title(hwnd);
    let thread_id = unsafe { GetWindowThreadProcessId(hwnd, std::ptr::null_mut()) };
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        let mut info: GUITHREADINFO = unsafe { std::mem::zeroed() };
        info.cbSize = std::mem::size_of::<GUITHREADINFO>() as u32;
        assert_ne!(unsafe { GetGUIThreadInfo(thread_id, &mut info) }, 0);
        if info.hwndFocus == edit { break; }
        assert!(Instant::now() < deadline, "editor did not regain keyboard focus after switching applications");
        thread::sleep(Duration::from_millis(20));
    }
    let selection = send(edit, EM_GETSEL, 0, 0) as u32;
    assert_eq!((selection & 0xffff, selection >> 16), (3, 3));
    unsafe { keybd_event(b'X', 0, 0, 0); keybd_event(b'X', 0, KEYEVENTF_KEYUP, 0); }
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        let mut buffer = [0u16; 32];
        let n = send(edit, WM_GETTEXT, buffer.len(), buffer.as_mut_ptr() as isize) as usize;
        if String::from_utf16_lossy(&buffer[..n]) == "abcxdef" { break; }
        assert!(Instant::now() < deadline, "typing did not continue at the original caret");
        thread::sleep(Duration::from_millis(20));
    }
    unsafe { DestroyWindow(other); }
    stop(&mut app, &windows);
}

#[test]
#[ntest::timeout(90000)]
fn switching_tabs_keeps_each_caret_and_restores_it_after_restart() {
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::{keybd_event, mouse_event, KEYEVENTF_KEYUP, MOUSEEVENTF_LEFTDOWN, MOUSEEVENTF_LEFTUP};
    assert_eq!(std::env::var("NR_GUI_TEST").as_deref(), Ok("1"));
    let dir = tempfile::tempdir().unwrap();
    let database = dir.path().join("tab-carets.sqlite");
    {
        let mut editor = Editor::open(&database).unwrap();
        let window = editor.new_window().unwrap();
        let (window_id, first) = (window.id.clone(), window.tabs[0].id.clone());
        editor.edit(&window_id, &first, "abcdef".into(), 0, 0).unwrap();
        let second = editor.add_tab(&window_id).unwrap().id.clone();
        editor.edit(&window_id, &second, "123456".into(), 0, 0).unwrap();
        editor.select_tab(&window_id, &first).unwrap();
    }
    let mut app = start(&database);
    let windows = wait_for_windows(&mut app, 1);
    let edit = unsafe { GetDlgItem(windows[0], 201) };
    let tabs = unsafe { GetDlgItem(windows[0], 202) };
    let select = |index: usize| {
        let mut rect = unsafe { std::mem::zeroed() };
        assert_ne!(unsafe { GetWindowRect(tabs, &mut rect) }, 0);
        assert_ne!(unsafe { SetCursorPos(rect.left + 50 + 240 * index as i32, rect.top + 14) }, 0);
        unsafe { mouse_event(MOUSEEVENTF_LEFTDOWN, 0, 0, 0, 0); mouse_event(MOUSEEVENTF_LEFTUP, 0, 0, 0, 0); }
        let deadline = Instant::now() + Duration::from_secs(10);
        while send(tabs, TCM_GETCURSEL, 0, 0) != index as isize {
            assert!(Instant::now() < deadline, "tab {index} did not become active");
            thread::sleep(Duration::from_millis(25));
        }
    };
    send(edit, EM_SETSEL, 3, 3);
    select(1);
    send(edit, EM_SETSEL, 1, 1);
    select(0);
    let selection = send(edit, EM_GETSEL, 0, 0) as u32;
    assert_eq!((selection & 0xffff, selection >> 16), (3, 3));
    unsafe { keybd_event(b'X', 0, 0, 0); keybd_event(b'X', 0, KEYEVENTF_KEYUP, 0); }
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        let mut text = [0u16; 32];
        let n = send(edit, WM_GETTEXT, text.len(), text.as_mut_ptr() as isize) as usize;
        if String::from_utf16_lossy(&text[..n]) == "abcxdef" { break; }
        assert!(Instant::now() < deadline, "typing did not continue at the first tab's caret");
        thread::sleep(Duration::from_millis(25));
    }
    select(1);
    let selection = send(edit, EM_GETSEL, 0, 0) as u32;
    assert_eq!((selection & 0xffff, selection >> 16), (1, 1));
    stop(&mut app, &windows);
    let mut app = start(&database);
    let windows = wait_for_windows(&mut app, 1);
    let edit = unsafe { GetDlgItem(windows[0], 201) };
    let selection = send(edit, EM_GETSEL, 0, 0) as u32;
    assert_eq!((selection & 0xffff, selection >> 16), (1, 1));
    let tabs = unsafe { GetDlgItem(windows[0], 202) };
    let mut rect = unsafe { std::mem::zeroed() };
    assert_ne!(unsafe { GetWindowRect(tabs, &mut rect) }, 0);
    assert_ne!(unsafe { SetCursorPos(rect.left + 50, rect.top + 14) }, 0);
    unsafe { mouse_event(MOUSEEVENTF_LEFTDOWN, 0, 0, 0, 0); mouse_event(MOUSEEVENTF_LEFTUP, 0, 0, 0, 0); }
    let deadline = Instant::now() + Duration::from_secs(10);
    while send(tabs, TCM_GETCURSEL, 0, 0) != 0 { assert!(Instant::now() < deadline); thread::sleep(Duration::from_millis(25)); }
    let selection = send(edit, EM_GETSEL, 0, 0) as u32;
    assert_eq!((selection & 0xffff, selection >> 16), (4, 4));
    stop(&mut app, &windows);
}

#[test]
#[ntest::timeout(90000)]
fn restored_cursor_inside_surrogate_is_moved_to_character_boundary() {
    assert_eq!(std::env::var("NR_GUI_TEST").as_deref(), Ok("1"));
    let dir = tempfile::tempdir().unwrap();
    let database = dir.path().join("split-cursor.sqlite");
    {
        let mut editor = Editor::open(&database).unwrap();
        let window = editor.new_window().unwrap();
        let (window_id, tab_id) = (window.id.clone(), window.tabs[0].id.clone());
        editor.edit(&window_id, &tab_id, "A😀B".into(), 2, 2).unwrap();
    }
    let mut app = start(&database);
    let windows = wait_for_windows(&mut app, 1);
    let edit = unsafe { GetDlgItem(windows[0], 201) };
    assert!(!edit.is_null());
    assert_eq!(send(edit, EM_GETSEL, 0, 0) as u32, (1 << 16) | 1);
    send(edit, WM_CHAR, b'x' as usize, 0);
    let mut text = [0u16; 32];
    let length = send(edit, WM_GETTEXT, text.len(), text.as_mut_ptr() as isize) as usize;
    assert_eq!(String::from_utf16(&text[..length]).unwrap(), "Ax😀B");
    stop(&mut app, &windows);
}

#[test]
#[ntest::timeout(90000)]
fn editor_renders_color_emoji_and_preserves_mixed_endings_after_edit() {
    use windows_sys::Win32::System::{DataExchange::{OpenClipboard, CloseClipboard, EmptyClipboard, SetClipboardData}, Memory::{GlobalAlloc, GlobalLock, GlobalUnlock, GMEM_MOVEABLE}};
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::{keybd_event, mouse_event, KEYEVENTF_KEYUP, MOUSEEVENTF_LEFTDOWN, MOUSEEVENTF_LEFTUP, VK_CONTROL, VK_RETURN, VK_SHIFT, VK_MENU, VK_BACK};
    assert_eq!(std::env::var("NR_GUI_TEST").as_deref(), Ok("1"));
    let dir = tempfile::tempdir().unwrap();
    let database = dir.path().join("color-emoji.sqlite");
    let source = "✅ 🐞\r\nnext\nthird\rlast";
    {
        let mut editor = Editor::open(&database).unwrap();
        let window = editor.new_window().unwrap();
        let (id, tab) = (window.id.clone(), window.tabs[0].id.clone());
        editor.edit(&id, &tab, source.into(), 0, 0).unwrap();
    }
    let mut app = start(&database);
    let windows = wait_for_windows(&mut app, 1);
    let edit = unsafe { GetDlgItem(windows[0], 201) };
    assert!(!edit.is_null());
    send(edit, EM_SETSEL, 0, 0);
    send(edit, WM_CLEAR, 0, 0);
    let mut check = [0u16; 128];
    let length = send(edit, WM_GETTEXT, check.len(), check.as_mut_ptr() as isize) as usize;
    assert_eq!(String::from_utf16(&check[..length]).unwrap(), source, "Delete without a selection must not delete text");
    send(edit, EM_SETSEL, 0, 1);
    send(edit, WM_CLEAR, 0, 0);
    let length = send(edit, WM_GETTEXT, check.len(), check.as_mut_ptr() as isize) as usize;
    assert_eq!(String::from_utf16(&check[..length]).unwrap(), &source['✅'.len_utf8()..]);
    assert_ne!(send(edit, EM_UNDO, 0, 0), 0);
    unsafe { SetForegroundWindow(windows[0]); }
    for theme in [150usize, 151, 152] {
      send(windows[0], WM_COMMAND, theme, 0);
      let deadline = Instant::now() + Duration::from_secs(15);
      loop {
        let (mut red_pixels, mut green_pixels) = (0usize, 0usize);
        unsafe {
            let dc = GetDC(edit);
            assert!(!dc.is_null());
            let mut bounds = std::mem::zeroed();
            assert_ne!(GetClientRect(edit, &mut bounds), 0);
            for y in 0..bounds.bottom.min(60) {
                for x in 0..bounds.right.min(300) {
                    let pixel = GetPixel(dc, x, y);
                    if pixel == u32::MAX { continue; }
                    let r = (pixel & 255) as i32;
                    let g = ((pixel >> 8) & 255) as i32;
                    let b = ((pixel >> 16) & 255) as i32;
                    if r > 100 && r > g + 35 && r > b + 35 { red_pixels += 1; }
                    if g > 100 && g > r + 35 && g > b + 20 { green_pixels += 1; }
                }
            }
            ReleaseDC(edit, dc);
        }
        if red_pixels >= 3 && green_pixels >= 3 { break; }
        assert!(Instant::now() < deadline, "color emoji not visible in editor theme {theme}: red={red_pixels}, green={green_pixels}");
        thread::sleep(Duration::from_millis(100));
      }
    }
    let end = source.encode_utf16().count();
    send(edit, EM_SETSEL, end, end as isize);
    for unit in "🧩".encode_utf16() { send(edit, WM_CHAR, unit as usize, 0); }
    let mut buffer = [0u16; 128];
    let length = send(edit, WM_GETTEXT, buffer.len(), buffer.as_mut_ptr() as isize) as usize;
    assert_eq!(String::from_utf16(&buffer[..length]).unwrap(), format!("{source}🧩"));
    assert_ne!(send(edit, EM_UNDO, 0, 0), 0);
    let length = send(edit, WM_GETTEXT, buffer.len(), buffer.as_mut_ptr() as isize) as usize;
    assert_eq!(String::from_utf16(&buffer[..length]).unwrap(), source);
    let pasted = "🧩\r\nnext\nthird\rlast";
    let clipboard: Vec<u16> = pasted.encode_utf16().chain(Some(0)).collect();
    unsafe {
        assert_ne!(OpenClipboard(std::ptr::null_mut()), 0, "could not open the background clipboard");
        assert_ne!(EmptyClipboard(), 0);
        let memory = GlobalAlloc(GMEM_MOVEABLE, clipboard.len() * std::mem::size_of::<u16>());
        assert!(!memory.is_null());
        let destination = GlobalLock(memory) as *mut u16;
        assert!(!destination.is_null());
        std::ptr::copy_nonoverlapping(clipboard.as_ptr(), destination, clipboard.len());
        GlobalUnlock(memory);
        assert!(!SetClipboardData(13, memory).is_null()); // CF_UNICODETEXT; clipboard owns memory.
        assert_ne!(CloseClipboard(), 0);
    }
    let mut bounds = unsafe { std::mem::zeroed() };
    unsafe {
        assert_ne!(GetWindowRect(edit, &mut bounds), 0);
        assert_ne!(SetCursorPos(bounds.left + 15, bounds.top + 10), 0);
        mouse_event(MOUSEEVENTF_LEFTDOWN, 0, 0, 0, 0);
        mouse_event(MOUSEEVENTF_LEFTUP, 0, 0, 0, 0);
    }
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        let mut info: GUITHREADINFO = unsafe { std::mem::zeroed() };
        info.cbSize = std::mem::size_of::<GUITHREADINFO>() as u32;
        let thread_id = unsafe { GetWindowThreadProcessId(edit, std::ptr::null_mut()) };
        if unsafe { GetGUIThreadInfo(thread_id, &mut info) } != 0 && info.hwndFocus == edit { break; }
        assert!(Instant::now() < deadline, "the editor did not receive input focus");
        thread::sleep(Duration::from_millis(25));
    }
    thread::sleep(Duration::from_millis(100)); // Let the injected mouse-up finish before selecting.
    for (key, shift) in [(b'L', false), (b'L', true), (b'D', false), (b'U', false), (b'U', true), (b'T', true)] {
        send(edit, EM_SETSEL, 0, 1);
        unsafe {
            keybd_event(VK_CONTROL as u8, 0, 0, 0);
            if shift { keybd_event(VK_SHIFT as u8, 0, 0, 0); }
            keybd_event(key, 0, 0, 0);
            keybd_event(key, 0, KEYEVENTF_KEYUP, 0);
            if shift { keybd_event(VK_SHIFT as u8, 0, KEYEVENTF_KEYUP, 0); }
            keybd_event(VK_CONTROL as u8, 0, KEYEVENTF_KEYUP, 0);
        }
        thread::sleep(Duration::from_millis(100));
        let length = send(edit, WM_GETTEXT, buffer.len(), buffer.as_mut_ptr() as isize) as usize;
        assert_eq!(String::from_utf16(&buffer[..length]).unwrap(), source, "unexpected editing shortcut Ctrl+{}{}", if shift { "Shift+" } else { "" }, key as char);
    }
    send(edit, EM_SETSEL, end, end as isize);
    send(edit, WM_CHAR, b'x' as usize, 0);
    unsafe {
        keybd_event(VK_MENU as u8, 0, 0, 0);
        keybd_event(VK_BACK as u8, 0, 0, 0);
        keybd_event(VK_BACK as u8, 0, KEYEVENTF_KEYUP, 0);
        keybd_event(VK_MENU as u8, 0, KEYEVENTF_KEYUP, 0);
    }
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        let length = send(edit, WM_GETTEXT, buffer.len(), buffer.as_mut_ptr() as isize) as usize;
        if String::from_utf16(&buffer[..length]).unwrap() == source { break; }
        assert!(Instant::now() < deadline, "Alt+Backspace did not undo the edit");
        thread::sleep(Duration::from_millis(25));
    }
    send(edit, EM_SETSEL, 0, 1);
    assert_eq!(send(edit, EM_GETSEL, 0, 0) as u32, 1 << 16);
    unsafe {
        keybd_event(VK_CONTROL as u8, 0, 0, 0);
        keybd_event(b'V', 0, 0, 0);
        keybd_event(b'V', 0, KEYEVENTF_KEYUP, 0);
        keybd_event(VK_CONTROL as u8, 0, KEYEVENTF_KEYUP, 0);
    }
    let expected = format!("{pasted}{}", &source['✅'.len_utf8()..]);
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        let length = send(edit, WM_GETTEXT, buffer.len(), buffer.as_mut_ptr() as isize) as usize;
        let actual = String::from_utf16(&buffer[..length]).unwrap();
        if actual == expected { break; }
        assert!(Instant::now() < deadline, "keyboard paste did not preserve the clipboard text: {actual:?}");
        thread::sleep(Duration::from_millis(25));
    }
    assert_ne!(send(edit, EM_UNDO, 0, 0), 0);
    let length = send(edit, WM_GETTEXT, buffer.len(), buffer.as_mut_ptr() as isize) as usize;
    assert_eq!(String::from_utf16(&buffer[..length]).unwrap(), source, "keyboard paste must undo atomically");
    send(edit, EM_SETSEL, end, end as isize);
    unsafe { keybd_event(VK_RETURN as u8, 0, 0, 0); keybd_event(VK_RETURN as u8, 0, KEYEVENTF_KEYUP, 0); }
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        let length = send(edit, WM_GETTEXT, buffer.len(), buffer.as_mut_ptr() as isize) as usize;
        if String::from_utf16(&buffer[..length]).unwrap() == format!("{source}\r\n") { break; }
        assert!(Instant::now() < deadline, "keyboard Enter did not use the document's CRLF mode");
        thread::sleep(Duration::from_millis(25));
    }
    assert_ne!(send(edit, EM_UNDO, 0, 0), 0);
    send(edit, EM_SETSEL, end, end as isize);
    send(edit, WM_PASTE, 0, 0);
    let length = send(edit, WM_GETTEXT, buffer.len(), buffer.as_mut_ptr() as isize) as usize;
    assert_eq!(String::from_utf16(&buffer[..length]).unwrap(), format!("{source}{pasted}"));
    assert_ne!(send(edit, EM_UNDO, 0, 0), 0);
    let length = send(edit, WM_GETTEXT, buffer.len(), buffer.as_mut_ptr() as isize) as usize;
    assert_eq!(String::from_utf16(&buffer[..length]).unwrap(), source);
    stop(&mut app, &windows);
    let mut app = start(&database);
    let windows = wait_for_windows(&mut app, 1);
    let edit = unsafe { GetDlgItem(windows[0], 201) };
    let length = send(edit, WM_GETTEXT, buffer.len(), buffer.as_mut_ptr() as isize) as usize;
    assert_eq!(String::from_utf16(&buffer[..length]).unwrap(), source);
    stop(&mut app, &windows);
}

#[test]
#[ntest::timeout(60000)]
fn editor_renders_and_edits_mixed_hebrew_without_reversing_the_run() {
    use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
    assert_eq!(std::env::var("NR_GUI_TEST").as_deref(), Ok("1"));
    let dir = tempfile::tempdir().unwrap();
    let database = dir.path().join("rtl.sqlite");
    let source = "abc אבג def";
    {
        let mut editor = Editor::open(&database).unwrap();
        let window = editor.new_window().unwrap();
        let (id, tab) = (window.id.clone(), window.tabs[0].id.clone());
        editor.edit(&id, &tab, source.into(), 0, 0).unwrap();
    }
    let mut app = start(&database);
    let windows = wait_for_windows(&mut app, 1);
    let edit = unsafe { GetDlgItem(windows[0], 201) };
    let x = |offset| (send(edit, 0xd6, offset, 0) as u32 & 0xffff) as i16;
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        let (first, middle, last) = (x(4), x(5), x(6));
        if first > middle && middle > last { break; }
        assert!(Instant::now() < deadline, "Hebrew text was not rendered right to left: {first}, {middle}, {last}");
        thread::sleep(Duration::from_millis(25));
    }
    send(edit, EM_SETSEL, 5, 6);
    send(edit, EM_REPLACESEL, 1, wide("ש").as_ptr() as isize);
    let mut buffer = [0u16; 64];
    let length = send(edit, WM_GETTEXT, buffer.len(), buffer.as_mut_ptr() as isize) as usize;
    assert_eq!(String::from_utf16(&buffer[..length]).unwrap(), "abc אשג def");
    assert_ne!(send(edit, EM_UNDO, 0, 0), 0);
    let length = send(edit, WM_GETTEXT, buffer.len(), buffer.as_mut_ptr() as isize) as usize;
    assert_eq!(String::from_utf16(&buffer[..length]).unwrap(), source);
    let native = unsafe {
        CreateWindowExW(0, wide("EDIT").as_ptr(), wide(source).as_ptr(),
            WS_OVERLAPPEDWINDOW | WS_VISIBLE | ES_MULTILINE as u32,
            20, 20, 500, 200, std::ptr::null_mut(), std::ptr::null_mut(),
            GetModuleHandleW(std::ptr::null()), std::ptr::null())
    };
    assert!(!native.is_null());
    for start in 4..=7 {
        for key in [0x25usize, 0x27] { // Left and Right, using the previous Windows editor as reference.
            send(native, EM_SETSEL, start, start as isize);
            send(edit, EM_SETSEL, start, start as isize);
            send(native, WM_KEYDOWN, key, 0);
            send(edit, WM_KEYDOWN, key, 0);
            let native_selection = send(native, EM_GETSEL, 0, 0) as u32;
            let nr_selection = send(edit, EM_GETSEL, 0, 0) as u32;
            assert_eq!(nr_selection, native_selection, "keyboard navigation differs for caret {start}, key {key:#x}");
        }
    }
    let arabic = "abc مرحبا def";
    send(edit, WM_SETTEXT, 0, wide(arabic).as_ptr() as isize);
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        let (first, middle, last) = (x(4), x(5), x(6));
        if first > middle && middle > last { break; }
        assert!(Instant::now() < deadline, "Arabic text was not rendered right to left: {first}, {middle}, {last}");
        thread::sleep(Duration::from_millis(25));
    }
    unsafe { DestroyWindow(native); }
    stop(&mut app, &windows);
}

#[test]
#[ntest::timeout(120000)]
fn color_editor_restores_many_windows_and_remains_editable() {
    assert_eq!(std::env::var("NR_GUI_TEST").as_deref(), Ok("1"));
    let dir = tempfile::tempdir().unwrap();
    let database = dir.path().join("color-many-windows.sqlite");
    {
        let mut store = Store::open(&database).unwrap();
        store.set_resident_enabled(false).unwrap();
        for id in 0..100 {
            let tabs = (0..4).map(|index| Tab {
                id: format!("color-{id}-{index}"), path: None,
                text: format!("window {id} tab {index} ✅ 🐞"), encoding: Encoding::Utf8,
                dirty: true, baseline: None, label: None, selection_start: 0, selection_end: 0,
            }).collect();
            let mut window = Window { id: format!("color-{id}"), revision: 0,
                x: 100, y: 100, width: 600, height: 400, active_tab: 0,
                word_wrap: false, tabs };
            store.save_window(&mut window).unwrap();
        }
    }
    let mut app = start(&database);
    let windows = wait_for_windows(&mut app, 100);
    let edit = unsafe { GetDlgItem(windows[0], 201) };
    assert!(!edit.is_null());
    let end = send(edit, WM_GETTEXTLENGTH, 0, 0);
    send(edit, EM_SETSEL, end as usize, end);
    send(edit, WM_CHAR, 'X' as usize, 0);
    let mut buffer = [0u16; 128];
    let length = send(edit, WM_GETTEXT, buffer.len(), buffer.as_mut_ptr() as isize) as usize;
    assert!(String::from_utf16(&buffer[..length]).unwrap().ends_with('X'));
    stop(&mut app, &windows);
    let store = Store::open(&database).unwrap();
    assert_eq!(store.load().unwrap().len(), 100);
    assert!(store.load().unwrap().iter().flat_map(|window| &window.tabs).any(|tab| tab.text.ends_with('X')));
}

#[test]
#[ntest::timeout(60000)]
fn word_wrap_preserves_scrolled_view_when_caret_is_elsewhere() {
    assert_eq!(std::env::var("NR_GUI_TEST").as_deref(), Ok("1"));
    let dir = tempfile::tempdir().unwrap();
    let database = dir.path().join("wrap-scrolled.sqlite");
    {
        let mut editor = Editor::open(&database).unwrap();
        let window = editor.new_window().unwrap();
        let (id, tab) = (window.id.clone(), window.tabs[0].id.clone());
        let text = (0..500).map(|line| format!("{line:04} {}\r\n", "long words ".repeat(30))).collect();
        editor.edit(&id, &tab, text, 0, 0).unwrap();
    }
    let mut app = start(&database);
    let windows = wait_for_windows(&mut app, 1);
    let hwnd = windows[0];
    let edit = unsafe { GetDlgItem(hwnd, 201) };
    send(edit, 2168, 0, 250); // SCI_LINESCROLL
    let visible_line = || {
        let position = send(edit, 2023, 4, 2); // SCI_POSITIONFROMPOINTCLOSE
        if position < 0 { -1 } else { send(edit, 2166, position as usize, 0) } // SCI_LINEFROMPOSITION
    };
    let before = visible_line();
    assert!(before > 0, "could not scroll the editor");
    for enabled in [true, false] {
        send(hwnd, WM_COMMAND, 143, 0);
        let deadline = Instant::now() + Duration::from_secs(10);
        loop {
            let line = visible_line();
            if send(edit, 2269, 0, 0) == isize::from(enabled) && (line - before).abs() <= 1 { break; }
            assert!(Instant::now() < deadline, "wrap changed the visible text: before={before}, after={line}, enabled={enabled}");
            thread::sleep(Duration::from_millis(25));
        }
        assert_eq!(send(edit, EM_GETSEL, 0, 0), 0, "wrap moved the caret");
    }
    stop(&mut app, &windows);
}

#[test]
#[ntest::timeout(60000)]
fn color_editor_exposes_text_to_windows_accessibility() {
    use windows::{core::{BSTR, Interface}, Win32::{Foundation::HWND as AutomationHwnd, System::{Com::{CoInitializeEx, CoUninitialize, COINIT_MULTITHREADED}, Variant::VARIANT}, UI::Accessibility::{AccessibleObjectFromWindow, IAccessible}}};
    use windows_sys::Win32::UI::Accessibility::{SetWinEventHook, UnhookWinEvent, HWINEVENTHOOK};
    static EVENTS: std::sync::Mutex<Vec<(usize, u32, i32)>> = std::sync::Mutex::new(Vec::new());
    unsafe extern "system" fn observe(_: HWINEVENTHOOK, event: u32, hwnd: HWND, object: i32, _: i32, _: u32, _: u32) {
        if let Ok(mut events) = EVENTS.lock() { events.push((hwnd as usize, event, object)); }
    }
    assert_eq!(std::env::var("NR_GUI_TEST").as_deref(), Ok("1"));
    let dir = tempfile::tempdir().unwrap();
    let database = dir.path().join("color-accessibility.sqlite");
    let source = "Accessible ✅ text";
    {
        let mut editor = Editor::open(&database).unwrap();
        let window = editor.new_window().unwrap();
        let (id, tab) = (window.id.clone(), window.tabs[0].id.clone());
        editor.edit(&id, &tab, source.into(), 0, 0).unwrap();
    }
    let mut app = start(&database);
    let windows = wait_for_windows(&mut app, 1);
    let edit = unsafe { GetDlgItem(windows[0], 201) };
    unsafe {
        CoInitializeEx(None, COINIT_MULTITHREADED).ok().unwrap();
        let mut raw = std::ptr::null_mut();
        AccessibleObjectFromWindow(AutomationHwnd(edit), (-4i32) as u32, &IAccessible::IID, &mut raw).unwrap(); // OBJID_CLIENT
        let accessible = IAccessible::from_raw(raw);
        let content = accessible.get_accValue(&VARIANT::from(0i32)).expect("editor must expose its value through MSAA");
        assert_eq!(content.to_string(), source);
        let role = accessible.get_accRole(&VARIANT::from(0i32)).unwrap();
        assert_eq!(i32::try_from(&role).unwrap(), 42); // ROLE_SYSTEM_TEXT
        EVENTS.lock().unwrap().clear();
        let hook = SetWinEventHook(0x800e, 0x8014, std::ptr::null_mut(), Some(observe), app.0.id(), 0, WINEVENT_OUTOFCONTEXT);
        assert!(!hook.is_null(), "could not observe Windows accessibility events");
        let end = source.encode_utf16().count();
        send(edit, EM_SETSEL, end, end as isize);
        send(edit, WM_CHAR, 'X' as usize, 0);
        let changed = accessible.get_accValue(&VARIANT::from(0i32)).unwrap().to_string();
        assert_eq!(changed, format!("{source}X"));
        let deadline = Instant::now() + Duration::from_secs(10);
        loop {
            let mut message = std::mem::zeroed();
            while PeekMessageW(&mut message, std::ptr::null_mut(), 0, 0, PM_REMOVE) != 0 {
                TranslateMessage(&message);
                DispatchMessageW(&message);
            }
            let events = EVENTS.lock().unwrap();
            let value = events.iter().any(|entry| *entry == (edit as usize, 0x800e, -4));
            let selection = events.iter().any(|entry| *entry == (edit as usize, 0x8014, -4));
            if value && selection { break; }
            assert!(Instant::now() < deadline, "missing MSAA events: value={value}, selection={selection}");
            drop(events);
            thread::sleep(Duration::from_millis(25));
        }
        EVENTS.lock().unwrap().clear();
        assert_ne!(send(edit, EM_UNDO, 0, 0), 0);
        assert_eq!(accessible.get_accValue(&VARIANT::from(0i32)).unwrap().to_string(), source);
        let deadline = Instant::now() + Duration::from_secs(10);
        loop {
            let mut message = std::mem::zeroed();
            while PeekMessageW(&mut message, std::ptr::null_mut(), 0, 0, PM_REMOVE) != 0 {
                TranslateMessage(&message);
                DispatchMessageW(&message);
            }
            let events = EVENTS.lock().unwrap();
            let value = events.iter().any(|entry| *entry == (edit as usize, 0x800e, -4));
            let selection = events.iter().any(|entry| *entry == (edit as usize, 0x8014, -4));
            if value && selection { break; }
            assert!(Instant::now() < deadline, "missing undo MSAA events: value={value}, selection={selection}");
            drop(events);
            thread::sleep(Duration::from_millis(25));
        }
        EVENTS.lock().unwrap().clear();
        accessible.put_accValue(&VARIANT::from(0i32), &BSTR::from("Accessible new ✔"))
            .expect("MSAA clients must be able to update editor text");
        assert_eq!(accessible.get_accValue(&VARIANT::from(0i32)).unwrap().to_string(), "Accessible new ✔");
        let deadline = Instant::now() + Duration::from_secs(10);
        loop {
            let mut message = std::mem::zeroed();
            while PeekMessageW(&mut message, std::ptr::null_mut(), 0, 0, PM_REMOVE) != 0 {
                TranslateMessage(&message);
                DispatchMessageW(&message);
            }
            let events = EVENTS.lock().unwrap();
            if events.iter().any(|entry| *entry == (edit as usize, 0x800e, -4)) { break; }
            assert!(Instant::now() < deadline, "missing MSAA value-change event for accessible edit");
            drop(events);
            thread::sleep(Duration::from_millis(25));
        }
        assert_ne!(send(edit, EM_UNDO, 0, 0), 0);
        assert_eq!(accessible.get_accValue(&VARIANT::from(0i32)).unwrap().to_string(), source);
        assert_ne!(UnhookWinEvent(hook), 0);
        send(edit, 0x00cf, 1, 0); // EM_SETREADONLY
        let state = accessible.get_accState(&VARIANT::from(0i32)).unwrap();
        let state = i32::try_from(&state).unwrap();
        assert_ne!(state & 0x40, 0, "MSAA must report the editor's read-only state");
        send(edit, WM_CHAR, 'Y' as usize, 0);
        assert_eq!(accessible.get_accValue(&VARIANT::from(0i32)).unwrap().to_string(), source);
        send(edit, 0x00cf, 0, 0);
        drop(accessible);
        CoUninitialize();
    }
    stop(&mut app, &windows);
}

#[test]
#[ntest::timeout(120000)]
fn startup_recovers_missing_and_corrupt_sessions_from_selected_snapshots() {
    assert_eq!(std::env::var("NR_GUI_TEST").as_deref(), Ok("1"));
    for corrupt in [false, true] {
        let dir = tempfile::tempdir().unwrap();
        let database = dir.path().join("session.sqlite");
        {
            let mut editor = Editor::open(&database).unwrap();
            editor.set_resident_enabled(false).unwrap();
            let window = editor.new_window().unwrap();
            let (window_id, tab_id) = (window.id.clone(), window.tabs[0].id.clone());
            editor.edit(&window_id, &tab_id, "recovered unsaved 🦀".into(), 0, 0).unwrap();
            rust_notepad::session_backup::create(&database).unwrap();
        }
        if corrupt {
            std::fs::write(&database, b"damaged database").unwrap();
            std::fs::write(dir.path().join("session.sqlite-wal"), b"original wal").unwrap();
            std::fs::write(dir.path().join("session.sqlite-shm"), b"original shm").unwrap();
        } else { std::fs::remove_file(&database).unwrap(); }
        let mut app = start(&database);
        let wait_dialog = |process: u32| {
            let deadline = Instant::now() + Duration::from_secs(30);
            loop {
                if let Some(dialog) = visible_windows(process).into_iter().find(|hwnd| {
                    let mut class = [0u16; 64];
                    let n = unsafe { GetClassNameW(*hwnd, class.as_mut_ptr(), class.len() as i32) }.max(0) as usize;
                    String::from_utf16_lossy(&class[..n]) == "#32770"
                }) { break dialog; }
                assert!(Instant::now() < deadline, "recovery dialog did not appear");
                thread::sleep(Duration::from_millis(25));
            }
        };
        let choice = wait_dialog(app.0.id());
        assert!(dialog_text(choice).contains("NR recovery point 1 of"), "unexpected first prompt: {}", dialog_text(choice));
        assert_ne!(unsafe { PostMessageW(choice, WM_COMMAND, IDYES as usize, 0) }, 0);
        let deadline = Instant::now() + Duration::from_secs(30);
        while unsafe { IsWindow(choice) } != 0 { assert!(Instant::now() < deadline); thread::sleep(Duration::from_millis(25)); }
        let confirmation = wait_dialog(app.0.id());
        let deadline = Instant::now() + Duration::from_secs(10);
        while dialog_button(confirmation, "OK").is_null() {
            assert!(Instant::now() < deadline, "unexpected recovery confirmation dialog: {}", dialog_text(confirmation));
            thread::sleep(Duration::from_millis(25));
        }
        assert_ne!(unsafe { PostMessageW(dialog_button(confirmation, "OK"), BM_CLICK, 0, 0) }, 0);
        let deadline = Instant::now() + Duration::from_secs(30);
        while unsafe { IsWindow(confirmation) } != 0 { assert!(Instant::now() < deadline, "confirmation dialog remained open: {}", window_title(confirmation)); thread::sleep(Duration::from_millis(25)); }
        let windows = wait_for_windows(&mut app, 1);
        let edit = unsafe { GetDlgItem(windows[0], 201) };
        let mut buffer = [0u16; 128];
        let n = send(edit, WM_GETTEXT, buffer.len(), buffer.as_mut_ptr() as isize) as usize;
        assert_eq!(String::from_utf16_lossy(&buffer[..n]), "recovered unsaved 🦀");
        stop(&mut app, &windows);
        let evidence = std::fs::read_dir(dir.path()).unwrap().filter_map(Result::ok)
            .find(|entry| entry.file_name().to_string_lossy().starts_with("session.sqlite.recovery-evidence-"))
            .expect("recovery evidence directory was not created").path();
        if corrupt {
            assert_eq!(std::fs::read(evidence.join("original.sqlite")).unwrap(), b"damaged database");
            assert_eq!(std::fs::read(evidence.join("original.sqlite-wal")).unwrap(), b"original wal");
            assert_eq!(std::fs::read(evidence.join("original.sqlite-shm")).unwrap(), b"original shm");
        }
    }
}

#[test]
#[ntest::timeout(120000)]
fn startup_imports_read_only_notepad_candidates_when_no_snapshot_is_selected() {
    assert_eq!(std::env::var("NR_GUI_TEST").as_deref(), Ok("1"));
    let dir = tempfile::tempdir().unwrap();
    let database = dir.path().join("damaged.sqlite");
    std::fs::write(&database, b"damaged NR session").unwrap();
    let local = dir.path().join("LocalState");
    let tabs = local.join("TabState");
    let windows = local.join("WindowState");
    std::fs::create_dir_all(&tabs).unwrap();
    std::fs::create_dir_all(&windows).unwrap();
    let bytes = |hex: &str| hex.as_bytes().chunks_exact(2)
        .map(|pair| u8::from_str_radix(std::str::from_utf8(pair).unwrap(), 16).unwrap()).collect::<Vec<_>>();
    let record = bytes("4e50000001000001000000077200650063006f0076006500720001a9dece7f");
    let slot = bytes("4e50032c0001000102030405060708090a0b0c0d0e0f0064000000640000006400000064000000640000006400000000fa2e1689");
    let primary = tabs.join("03020100-0504-0706-0809-0a0b0c0d0e0f.bin");
    let window_record = windows.join("aaaaaaaa-aaaa-aaaa-aaaa-aaaaaaaaaaaa.0.bin");
    std::fs::write(&primary, &record).unwrap();
    std::fs::write(&window_record, &slot).unwrap();
    let binary = std::env::var_os("NR_GUI_TEST_BINARY").unwrap_or_else(|| env!("CARGO_BIN_EXE_rust-notepad").into());
    let mut app = OwnedChild(Command::new(binary).env("NR_SESSION_PATH", &database).env("NR_NOTEPAD_LOCALSTATE", &local)
        .env("NR_NOTEPAD_BACKUPS", dir.path().join("no-backups"))
        .stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).spawn().unwrap());
    let wait_dialog = |pid: u32| {
        let deadline = Instant::now() + Duration::from_secs(30);
        loop {
            if let Some(hwnd) = visible_windows(pid).into_iter().find(|hwnd| window_title(*hwnd) == "NR session recovery") { break hwnd; }
            assert!(Instant::now() < deadline, "recovery dialog did not appear");
            thread::sleep(Duration::from_millis(25));
        }
    };
    let choice = wait_dialog(app.0.id());
    assert!(dialog_text(choice).contains("Microsoft Notepad cache"));
    assert_ne!(unsafe { PostMessageW(choice, WM_COMMAND, IDYES as usize, 0) }, 0);
    let deadline = Instant::now() + Duration::from_secs(30);
    while unsafe { IsWindow(choice) } != 0 { assert!(Instant::now() < deadline); thread::sleep(Duration::from_millis(25)); }
    let confirmation = wait_dialog(app.0.id());
    let deadline = Instant::now() + Duration::from_secs(10);
    while dialog_button(confirmation, "OK").is_null() { assert!(Instant::now() < deadline); thread::sleep(Duration::from_millis(25)); }
    assert!(dialog_text(confirmation).contains("Imported 1 candidate tabs"));
    assert_ne!(unsafe { PostMessageW(dialog_button(confirmation, "OK"), BM_CLICK, 0, 0) }, 0);
    let deadline = Instant::now() + Duration::from_secs(30);
    while unsafe { IsWindow(confirmation) } != 0 { assert!(Instant::now() < deadline); thread::sleep(Duration::from_millis(25)); }
    let opened = wait_for_windows(&mut app, 1);
    let edit = unsafe { GetDlgItem(opened[0], 201) };
    let mut text = [0u16; 64];
    let n = send(edit, WM_GETTEXT, text.len(), text.as_mut_ptr() as isize) as usize;
    assert_eq!(String::from_utf16_lossy(&text[..n]), "recover");
    let host = unsafe { FindWindowW(wide("RustNotepadResident").as_ptr(), std::ptr::null()) };
    let mut owner = 0;
    unsafe { GetWindowThreadProcessId(host, &mut owner); }
    assert_eq!(owner, app.0.id());
    assert_ne!(unsafe { PostMessageW(host, WM_APP + 83, 0, 0) }, 0);
    let deadline = Instant::now() + Duration::from_secs(30);
    loop {
        if let Some(status) = app.0.try_wait().unwrap() { assert!(status.success()); break; }
        assert!(Instant::now() < deadline, "recovered NR did not exit");
        thread::sleep(Duration::from_millis(25));
    }
    assert_eq!(std::fs::read(&primary).unwrap(), record);
    assert_eq!(std::fs::read(&window_record).unwrap(), slot);
    let restored = Editor::open(&database).unwrap();
    assert!(restored.windows().iter().flat_map(|window| &window.tabs).any(|tab| tab.text == "recover"));
}

#[test]
#[ntest::timeout(90000)]
fn cancelling_recovery_preserves_database_and_sidecars_byte_for_byte() {
    assert_eq!(std::env::var("NR_GUI_TEST").as_deref(), Ok("1"));
    let dir = tempfile::tempdir().unwrap();
    let database = dir.path().join("damaged.sqlite");
    let wal = dir.path().join("damaged.sqlite-wal");
    let shm = dir.path().join("damaged.sqlite-shm");
    std::fs::write(&database, b"damaged database").unwrap();
    std::fs::write(&wal, b"unchanged wal").unwrap();
    std::fs::write(&shm, b"unchanged shm").unwrap();
    let mut app = start(&database);
    let deadline = Instant::now() + Duration::from_secs(30);
    let choice = loop {
        if let Some(hwnd) = visible_windows(app.0.id()).into_iter().find(|hwnd| window_title(*hwnd) == "NR session recovery") { break hwnd; }
        assert!(Instant::now() < deadline, "recovery choice did not appear");
        thread::sleep(Duration::from_millis(25));
    };
    assert_ne!(unsafe { PostMessageW(choice, WM_COMMAND, IDCANCEL as usize, 0) }, 0);
    let deadline = Instant::now() + Duration::from_secs(20);
    let error = loop {
        if let Some(hwnd) = visible_windows(app.0.id()).into_iter().find(|hwnd| current_window_title(*hwnd) == "NR") { break hwnd; }
        assert!(Instant::now() < deadline, "cancellation notification did not appear");
        thread::sleep(Duration::from_millis(25));
    };
    let deadline = Instant::now() + Duration::from_secs(10);
    while dialog_button(error, "OK").is_null() { assert!(Instant::now() < deadline); thread::sleep(Duration::from_millis(25)); }
    assert_ne!(unsafe { PostMessageW(dialog_button(error, "OK"), BM_CLICK, 0, 0) }, 0);
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        if let Some(status) = app.0.try_wait().unwrap() { assert!(!status.success()); break; }
        assert!(Instant::now() < deadline);
        thread::sleep(Duration::from_millis(25));
    }
    assert!(std::fs::read(&database).unwrap() == b"damaged database");
    assert!(std::fs::read(&wal).unwrap() == b"unchanged wal");
    assert!(std::fs::read(&shm).unwrap() == b"unchanged shm");
    assert!(!rust_notepad::session_recovery::pending_directory(&database).exists());
}

#[test]
#[ntest::timeout(90000)]
fn cancelling_logically_corrupt_old_session_does_not_migrate_original() {
    assert_eq!(std::env::var("NR_GUI_TEST").as_deref(), Ok("1"));
    let dir = tempfile::tempdir().unwrap();
    let database = dir.path().join("old-invalid.sqlite");
    {
        let mut editor = Editor::open(&database).unwrap();
        editor.new_window().unwrap();
    }
    {
        let db = rusqlite::Connection::open(&database).unwrap();
        db.execute_batch("DROP TABLE resident_settings; UPDATE windows SET active_tab=99; PRAGMA user_version=8;").unwrap();
    }
    let before = std::fs::read(&database).unwrap();
    let mut app = start(&database);
    let deadline = Instant::now() + Duration::from_secs(30);
    let choice = loop {
        if let Some(hwnd) = visible_windows(app.0.id()).into_iter().find(|hwnd| current_window_title(*hwnd) == "NR session recovery") { break hwnd; }
        assert!(Instant::now() < deadline, "invalid session did not offer recovery");
        thread::sleep(Duration::from_millis(25));
    };
    assert_ne!(unsafe { PostMessageW(choice, WM_COMMAND, IDCANCEL as usize, 0) }, 0);
    let deadline = Instant::now() + Duration::from_secs(15);
    let notice = loop {
        if let Some(hwnd) = visible_windows(app.0.id()).into_iter().find(|hwnd| current_window_title(*hwnd) == "NR") { break hwnd; }
        assert!(Instant::now() < deadline); thread::sleep(Duration::from_millis(25));
    };
    let deadline = Instant::now() + Duration::from_secs(10);
    while dialog_button(notice, "OK").is_null() { assert!(Instant::now() < deadline); thread::sleep(Duration::from_millis(25)); }
    assert_ne!(unsafe { PostMessageW(dialog_button(notice, "OK"), BM_CLICK, 0, 0) }, 0);
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        if let Some(status) = app.0.try_wait().unwrap() { assert!(!status.success()); break; }
        assert!(Instant::now() < deadline); thread::sleep(Duration::from_millis(25));
    }
    assert!(std::fs::read(&database).unwrap() == before, "cancelling recovery changed the original database");
    let db = rusqlite::Connection::open_with_flags(&database, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY).unwrap();
    assert_eq!(db.pragma_query_value::<i64, _>(None, "user_version", |row| row.get(0)).unwrap(), 8);
}

#[test]
#[ntest::timeout(90000)]
fn missing_initialized_session_offers_recovery_even_without_backup_directory() {
    assert_eq!(std::env::var("NR_GUI_TEST").as_deref(), Ok("1"));
    let dir = tempfile::tempdir().unwrap();
    let database = dir.path().join("missing.sqlite");
    rust_notepad::session_recovery::mark_initialized(&database).unwrap();
    let mut app = start(&database);
    let deadline = Instant::now() + Duration::from_secs(20);
    let choice = loop {
        if let Some(hwnd) = visible_windows(app.0.id()).into_iter().find(|hwnd| current_window_title(*hwnd) == "NR session recovery") { break hwnd; }
        assert!(Instant::now() < deadline, "missing initialized session did not offer recovery");
        thread::sleep(Duration::from_millis(25));
    };
    assert!(dialog_text(choice).contains("session database is missing"));
    assert_ne!(unsafe { PostMessageW(choice, WM_COMMAND, IDCANCEL as usize, 0) }, 0);
    let deadline = Instant::now() + Duration::from_secs(15);
    let notice = loop {
        if let Some(hwnd) = visible_windows(app.0.id()).into_iter().find(|hwnd| current_window_title(*hwnd) == "NR") { break hwnd; }
        assert!(Instant::now() < deadline); thread::sleep(Duration::from_millis(25));
    };
    let deadline = Instant::now() + Duration::from_secs(10);
    while dialog_button(notice, "OK").is_null() { assert!(Instant::now() < deadline); thread::sleep(Duration::from_millis(25)); }
    assert_ne!(unsafe { PostMessageW(dialog_button(notice, "OK"), BM_CLICK, 0, 0) }, 0);
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        if let Some(status) = app.0.try_wait().unwrap() { assert!(!status.success()); break; }
        assert!(Instant::now() < deadline); thread::sleep(Duration::from_millis(25));
    }
    assert!(!database.exists());
    assert!(rust_notepad::session_recovery::initialized_marker(&database).is_file());
}

#[test]
#[ntest::timeout(120000)]
fn real_tray_menu_closes_opens_and_exits_without_losing_session() {
    use windows_sys::Win32::{Foundation::RECT, UI::{Input::KeyboardAndMouse::{keybd_event, mouse_event, KEYEVENTF_KEYUP, MOUSEEVENTF_LEFTDOWN, MOUSEEVENTF_LEFTUP, MOUSEEVENTF_RIGHTDOWN, MOUSEEVENTF_RIGHTUP, VK_DOWN, VK_RETURN}, Shell::{Shell_NotifyIconGetRect, NOTIFYICONIDENTIFIER}}};
    use windows::Win32::{System::Com::{CoCreateInstance, CoInitializeEx, CoUninitialize, CLSCTX_INPROC_SERVER, COINIT_MULTITHREADED}, UI::Accessibility::{CUIAutomation, IUIAutomation, IUIAutomationInvokePattern, TreeScope_Descendants, UIA_InvokePatternId}};
    assert_eq!(std::env::var("NR_GUI_TEST").as_deref(), Ok("1"));
    assert!(!unsafe { FindWindowW(wide("Shell_TrayWnd").as_ptr(), std::ptr::null()) }.is_null(), "test requires a real Explorer taskbar");
    let dir = tempfile::tempdir().unwrap();
    let database = dir.path().join("resident.sqlite");
    {
        let mut editor = Editor::open(&database).unwrap();
        for text in ["first unsaved", "second unsaved"] {
            let window = editor.new_window().unwrap();
            let (window_id, tab_id) = (window.id.clone(), window.tabs[0].id.clone());
            editor.edit(&window_id, &tab_id, text.into(), 0, 0).unwrap();
        }
    }
    let mut app = start(&database);
    let windows = wait_for_windows(&mut app, 2);
    send(windows[0], WM_COMMAND, 175, 0);
    let deadline = Instant::now() + Duration::from_secs(15);
    while !visible_windows(app.0.id()).iter().any(|window| window_title(*window) == "Markdown preview - NR") {
        assert!(Instant::now() < deadline, "Markdown preview did not open before tray Close all");
        thread::sleep(Duration::from_millis(25));
    }
    unsafe extern "system" fn find_host(hwnd: HWND, parameter: LPARAM) -> i32 {
        let (pid, result) = unsafe { &mut *(parameter as *mut (u32, HWND)) };
        let mut owner = 0;
        unsafe { GetWindowThreadProcessId(hwnd, &mut owner); }
        let mut name = [0u16; 64];
        let n = unsafe { GetClassNameW(hwnd, name.as_mut_ptr(), name.len() as i32) }.max(0) as usize;
        if owner == *pid && String::from_utf16_lossy(&name[..n]) == "RustNotepadResident" { *result = hwnd; return 0; }
        1
    }
    let mut result: (u32, HWND) = (app.0.id(), std::ptr::null_mut());
    unsafe { EnumWindows(Some(find_host), &mut result as *mut _ as LPARAM); }
    let host = result.1;
    assert!(!host.is_null(), "resident host was not created");
    let mut identifier: NOTIFYICONIDENTIFIER = unsafe { std::mem::zeroed() };
    identifier.cbSize = std::mem::size_of::<NOTIFYICONIDENTIFIER>() as u32;
    identifier.hWnd = host;
    identifier.uID = 1;
    let mut rectangle: RECT = unsafe { std::mem::zeroed() };
    let deadline = Instant::now() + Duration::from_secs(15);
    while unsafe { Shell_NotifyIconGetRect(&identifier, &mut rectangle) } != 0 {
        assert!(Instant::now() < deadline, "Explorer did not register the NR notification icon");
        thread::sleep(Duration::from_millis(50));
    }
    println!("Explorer notification icon rectangle: {},{} {},{}", rectangle.left, rectangle.top, rectangle.right, rectangle.bottom);
    unsafe { CoInitializeEx(None, COINIT_MULTITHREADED).ok().unwrap(); }
    let automation: IUIAutomation = unsafe { CoCreateInstance(&CUIAutomation, None, CLSCTX_INPROC_SERVER).unwrap() };
    let find_element = |name: &str| unsafe {
        let root = automation.GetRootElement().ok()?;
        let condition = automation.CreateTrueCondition().ok()?;
        let items = root.FindAll(TreeScope_Descendants, &condition).ok()?;
        for index in 0..items.Length().ok()? {
            let Ok(item) = items.GetElement(index) else { continue; };
            if item.CurrentName().ok().is_some_and(|value| value.to_string() == name)
                && item.CurrentClassName().ok().is_some_and(|value| value.to_string() == "SystemTray.NormalButton")
                && item.CurrentIsOffscreen().ok().is_some_and(|value| !value.as_bool()) { return Some(item); }
        }
        None
    };
    let click_icon = |right: bool| unsafe {
        if find_element("NR").is_none() {
            let overflow = find_element("Show Hidden Icons").expect("Explorer's hidden-icons button was not found");
            overflow.GetCurrentPatternAs::<IUIAutomationInvokePattern>(UIA_InvokePatternId).unwrap().Invoke().unwrap();
        }
        let deadline = Instant::now() + Duration::from_secs(10);
        let icon = loop {
            if let Some(icon) = find_element("NR") { break icon; }
            assert!(Instant::now() < deadline, "Explorer did not expose the NR icon in its notification area");
            thread::sleep(Duration::from_millis(50));
        };
        let rect = icon.CurrentBoundingRectangle().unwrap();
        assert_ne!(SetCursorPos((rect.left + rect.right) / 2, (rect.top + rect.bottom) / 2), 0);
        if right { mouse_event(MOUSEEVENTF_RIGHTDOWN, 0, 0, 0, 0); mouse_event(MOUSEEVENTF_RIGHTUP, 0, 0, 0, 0); }
        else { mouse_event(MOUSEEVENTF_LEFTDOWN, 0, 0, 0, 0); mouse_event(MOUSEEVENTF_LEFTUP, 0, 0, 0, 0); }
    };
    let host_thread = unsafe { GetWindowThreadProcessId(host, std::ptr::null_mut()) };
    let open_menu = || {
        click_icon(true);
        let deadline = Instant::now() + Duration::from_secs(10);
        loop {
            let mut info: GUITHREADINFO = unsafe { std::mem::zeroed() };
            info.cbSize = std::mem::size_of::<GUITHREADINFO>() as u32;
            assert_ne!(unsafe { GetGUIThreadInfo(host_thread, &mut info) }, 0);
            if info.flags & GUI_INMENUMODE != 0 { break; }
            assert!(Instant::now() < deadline, "right-clicking Explorer's NR icon did not open its menu");
            thread::sleep(Duration::from_millis(25));
        }
    };
    let press = |key: u16| unsafe { keybd_event(key as u8, 0, 0, 0); keybd_event(key as u8, 0, KEYEVENTF_KEYUP, 0); };
    open_menu();
    press(VK_DOWN); press(VK_DOWN); press(VK_RETURN);
    let deadline = Instant::now() + Duration::from_secs(15);
    while !visible_windows(app.0.id()).is_empty() { assert!(Instant::now() < deadline, "tray Close all did not close the editors"); thread::sleep(Duration::from_millis(25)); }
    assert!(app.0.try_wait().unwrap().is_none(), "resident process exited after Close all");
    open_menu();
    press(VK_DOWN); press(VK_DOWN); press(VK_DOWN); press(VK_RETURN);
    let deadline = Instant::now() + Duration::from_secs(15);
    let new_edit = loop {
        let found = visible_windows(app.0.id()).into_iter()
            .filter(|window| current_window_class(*window) == "RustNotepadWindow")
            .map(|window| unsafe { GetDlgItem(window, 201) }).find(|edit| !edit.is_null());
        if let Some(edit) = found { break edit; }
        assert!(Instant::now() < deadline, "tray New window did not create an editor");
        thread::sleep(Duration::from_millis(25));
    };
    assert_eq!(send(new_edit, WM_GETTEXTLENGTH, 0, 0), 0, "tray New window was not blank");
    open_menu();
    press(VK_DOWN); press(VK_DOWN); press(VK_RETURN);
    let deadline = Instant::now() + Duration::from_secs(15);
    while !visible_windows(app.0.id()).is_empty() { assert!(Instant::now() < deadline, "tray Close all did not close the new editor"); thread::sleep(Duration::from_millis(25)); }
    let mut wake = start(&database);
    let deadline = Instant::now() + Duration::from_secs(15);
    loop {
        if let Some(status) = wake.0.try_wait().unwrap() { assert!(status.success(), "matching duplicate launch did not wake NR"); break; }
        assert!(Instant::now() < deadline, "matching duplicate launch did not finish");
        thread::sleep(Duration::from_millis(25));
    }
    wait_for_windows(&mut app, 3);
    open_menu();
    press(VK_DOWN); press(VK_DOWN); press(VK_RETURN);
    let deadline = Instant::now() + Duration::from_secs(15);
    while !visible_windows(app.0.id()).is_empty() { assert!(Instant::now() < deadline, "second tray Close all did not close the editors"); thread::sleep(Duration::from_millis(25)); }
    let script = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("scripts/start-nr.ps1");
    let mut command = Command::new("powershell.exe").arg("-NoProfile").arg("-File").arg(script)
        .env("NR_SESSION_PATH", &database).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).spawn().unwrap();
    let deadline = Instant::now() + Duration::from_secs(25);
    loop {
        if let Some(status) = command.try_wait().unwrap() { assert!(status.success(), "start-nr did not wake the matching resident session"); break; }
        assert!(Instant::now() < deadline, "start-nr did not finish");
        thread::sleep(Duration::from_millis(25));
    }
    wait_for_windows(&mut app, 3);
    open_menu();
    press(VK_DOWN); press(VK_DOWN); press(VK_RETURN);
    let deadline = Instant::now() + Duration::from_secs(15);
    while !visible_windows(app.0.id()).is_empty() { assert!(Instant::now() < deadline, "third tray Close all did not close the editors"); thread::sleep(Duration::from_millis(25)); }
    click_icon(false);
    let windows = wait_for_windows(&mut app, 3);
    let texts: HashSet<_> = windows.iter().map(|hwnd| {
        let edit = unsafe { GetDlgItem(*hwnd, 201) };
        let mut buffer = [0u16; 64];
        let n = send(edit, WM_GETTEXT, buffer.len(), buffer.as_mut_ptr() as isize) as usize;
        String::from_utf16_lossy(&buffer[..n])
    }).collect();
    assert_eq!(texts, HashSet::from(["first unsaved".to_string(), "second unsaved".to_string(), String::new()]));
    let dirty = windows.iter().copied().find(|window| window_title(*window).contains("first unsaved")).unwrap();
    assert_ne!(unsafe { PostMessageW(dirty, WM_COMMAND, 104, 0) }, 0);
    let deadline = Instant::now() + Duration::from_secs(15);
    let dialog = loop {
        if let Some(dialog) = visible_windows(app.0.id()).into_iter().find(|window| current_window_title(*window) == "Close tab") { break dialog; }
        assert!(Instant::now() < deadline, "Close tab confirmation did not appear");
        thread::sleep(Duration::from_millis(25));
    };
    open_menu();
    press(VK_DOWN); press(VK_DOWN); press(VK_DOWN); press(VK_RETURN);
    let deadline = Instant::now() + Duration::from_secs(15);
    loop {
        let editors = visible_windows(app.0.id()).into_iter().filter(|window| current_window_class(*window) == "RustNotepadWindow").count();
        if editors == 4 { break; }
        assert!(Instant::now() < deadline, "tray New window did not open while the confirmation remained open");
        thread::sleep(Duration::from_millis(25));
    }
    assert_ne!(unsafe { IsWindow(dialog) }, 0, "tray New window dismissed the confirmation");
    assert_ne!(unsafe { PostMessageW(dialog, WM_COMMAND, IDCANCEL as usize, 0) }, 0);
    let deadline = Instant::now() + Duration::from_secs(10);
    while unsafe { IsWindow(dialog) } != 0 { assert!(Instant::now() < deadline); thread::sleep(Duration::from_millis(25)); }
    open_menu();
    press(VK_DOWN); press(VK_DOWN); press(VK_DOWN); press(VK_DOWN); press(VK_RETURN);
    let deadline = Instant::now() + Duration::from_secs(30);
    loop {
        if let Some(status) = app.0.try_wait().unwrap() { assert!(status.success()); break; }
        assert!(Instant::now() < deadline, "tray Exit NR did not complete; windows: {:?}", visible_windows(app.0.id()).iter().map(|hwnd| window_title(*hwnd)).collect::<Vec<_>>());
        thread::sleep(Duration::from_millis(25));
    }
    let restored = Editor::open(&database).unwrap();
    assert_eq!(restored.windows().len(), 4);
    assert_eq!(restored.windows().iter().map(|window| window.tabs[0].text.clone()).collect::<HashSet<_>>(), texts);
    drop(automation);
    unsafe { CoUninitialize(); }
}

#[test]
#[ntest::timeout(90000)]
fn duplicate_launch_with_different_session_reports_error_without_opening_it() {
    assert_eq!(std::env::var("NR_GUI_TEST").as_deref(), Ok("1"));
    let dir = tempfile::tempdir().unwrap();
    let first = dir.path().join("first.sqlite");
    let second = dir.path().join("second.sqlite");
    {
        let mut editor = Editor::open(&first).unwrap();
        editor.set_resident_enabled(false).unwrap();
        editor.new_window().unwrap();
    }
    let mut app = start(&first);
    let windows = wait_for_windows(&mut app, 1);
    let mut duplicate = start(&second);
    let deadline = Instant::now() + Duration::from_secs(20);
    let dialog = loop {
        if let Some(dialog) = visible_windows(duplicate.0.id()).into_iter().find(|hwnd| window_title(*hwnd) == "NR") { break dialog; }
        assert!(Instant::now() < deadline, "mismatched session did not show an error");
        thread::sleep(Duration::from_millis(50));
    };
    let deadline = Instant::now() + Duration::from_secs(10);
    while dialog_button(dialog, "OK").is_null() { assert!(Instant::now() < deadline); thread::sleep(Duration::from_millis(25)); }
    assert!(dialog_text(dialog).contains("different session path"));
    assert_ne!(unsafe { PostMessageW(dialog_button(dialog, "OK"), BM_CLICK, 0, 0) }, 0);
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        if let Some(status) = duplicate.0.try_wait().unwrap() { assert!(!status.success()); break; }
        assert!(Instant::now() < deadline, "mismatched duplicate did not exit");
        thread::sleep(Duration::from_millis(25));
    }
    assert!(!second.exists());
    assert_eq!(visible_windows(app.0.id()).len(), 1);
    stop(&mut app, &windows);
}

#[test]
#[ntest::timeout(90000)]
fn duplicate_launch_accepts_request_with_open_dialog_and_preserves_note() {
    assert_eq!(std::env::var("NR_GUI_TEST").as_deref(), Ok("1"));
    let dir = tempfile::tempdir().unwrap();
    let database = dir.path().join("modal.sqlite");
    {
        let mut editor = Editor::open(&database).unwrap();
        editor.new_window().unwrap();
        editor.new_window().unwrap();
    }
    let mut app = start(&database);
    let windows = wait_for_windows(&mut app, 2);
    assert_ne!(unsafe { PostMessageW(windows[1], WM_CLOSE, 0, 0) }, 0);
    let deadline = Instant::now() + Duration::from_secs(10);
    while unsafe { IsWindow(windows[1]) } != 0 { assert!(Instant::now() < deadline); thread::sleep(Duration::from_millis(25)); }
    let edit = unsafe { GetDlgItem(windows[0], 201) };
    send(edit, EM_REPLACESEL, 1, wide("unsaved modal note").as_ptr() as isize);
    assert_ne!(unsafe { PostMessageW(windows[0], WM_COMMAND, 104, 0) }, 0);
    let deadline = Instant::now() + Duration::from_secs(15);
    let close_dialog = loop {
        if let Some(hwnd) = visible_windows(app.0.id()).into_iter().find(|hwnd| current_window_title(*hwnd) == "Close tab") { break hwnd; }
        assert!(Instant::now() < deadline, "Close tab dialog did not open");
        thread::sleep(Duration::from_millis(25));
    };
    let mut duplicate = start(&database);
    let deadline = Instant::now() + Duration::from_secs(15);
    loop {
        if let Some(status) = duplicate.0.try_wait().unwrap() { assert!(status.success()); break; }
        assert!(Instant::now() < deadline, "duplicate launch did not complete while the dialog remained open");
        thread::sleep(Duration::from_millis(25));
    }
    assert_ne!(unsafe { IsWindow(close_dialog) }, 0);
    let deadline = Instant::now() + Duration::from_secs(15);
    let restored = loop {
        let found = visible_windows(app.0.id()).into_iter().find(|window| *window != windows[0] && current_window_class(*window) == "RustNotepadWindow");
        if let Some(window) = found { break window; }
        assert!(Instant::now() < deadline, "the missing window was not restored while the dialog remained open");
        thread::sleep(Duration::from_millis(25));
    };
    let restored_edit = unsafe { GetDlgItem(restored, 201) };
    assert!(!restored_edit.is_null());
    assert_eq!(unsafe { IsWindowEnabled(windows[0]) }, 0, "the confirmation must guard its owning editor");
    assert_ne!(unsafe { IsWindowEnabled(restored) }, 0, "an unrelated editor was disabled by the confirmation");
    send(restored_edit, EM_REPLACESEL, 1, wide("editable while dialog is open").as_ptr() as isize);
    assert_eq!(send(restored_edit, WM_GETTEXTLENGTH, 0, 0), "editable while dialog is open".len() as isize);
    assert_ne!(unsafe { IsWindow(close_dialog) }, 0);
    assert_ne!(unsafe { PostMessageW(close_dialog, WM_COMMAND, IDCANCEL as usize, 0) }, 0);
    let deadline = Instant::now() + Duration::from_secs(10);
    while unsafe { IsWindow(close_dialog) } != 0 { assert!(Instant::now() < deadline); thread::sleep(Duration::from_millis(25)); }
    let mut text = [0u16; 64];
    let n = send(edit, WM_GETTEXT, text.len(), text.as_mut_ptr() as isize) as usize;
    assert_eq!(String::from_utf16_lossy(&text[..n]), "unsaved modal note");
    stop(&mut app, &[windows[0], restored]);
}

#[test]
#[ntest::timeout(90000)]
fn resident_setting_persists_and_controls_last_window_behavior() {
    assert_eq!(std::env::var("NR_GUI_TEST").as_deref(), Ok("1"));
    let dir = tempfile::tempdir().unwrap();
    let database = dir.path().join("setting.sqlite");
    let mut app = start(&database);
    let windows = wait_for_windows(&mut app, 1);
    let host = process_resident_host(app.0.id());
    assert!(!host.is_null());
    send(windows[0], WM_COMMAND, 121, 0);
    let state = rusqlite::Connection::open_with_flags(&database, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY).unwrap();
    let enabled: bool = state.query_row("SELECT enabled FROM resident_settings", [], |row| row.get(0)).unwrap();
    assert!(!enabled);
    drop(state);
    assert_ne!(unsafe { PostMessageW(windows[0], WM_CLOSE, 0, 0) }, 0);
    let deadline = Instant::now() + Duration::from_secs(30);
    loop {
        if let Some(status) = app.0.try_wait().unwrap() { assert!(status.success()); break; }
        assert!(Instant::now() < deadline, "NR remained resident after the setting was disabled");
        thread::sleep(Duration::from_millis(25));
    }
    let mut app = start(&database);
    let windows = wait_for_windows(&mut app, 1);
    let state = rusqlite::Connection::open_with_flags(&database, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY).unwrap();
    let enabled: bool = state.query_row("SELECT enabled FROM resident_settings", [], |row| row.get(0)).unwrap();
    assert!(!enabled);
    drop(state);
    send(windows[0], WM_COMMAND, 121, 0);
    assert_ne!(unsafe { PostMessageW(windows[0], WM_CLOSE, 0, 0) }, 0);
    let deadline = Instant::now() + Duration::from_secs(15);
    while !visible_windows(app.0.id()).is_empty() { assert!(Instant::now() < deadline); thread::sleep(Duration::from_millis(25)); }
    assert!(app.0.try_wait().unwrap().is_none(), "NR exited after the resident setting was enabled");
    stop(&mut app, &[]);
    assert!(Editor::open(&database).unwrap().resident_enabled().unwrap());
}

#[test]
#[ntest::timeout(90000)]
fn open_all_restores_each_minimized_editor() {
    assert_eq!(std::env::var("NR_GUI_TEST").as_deref(), Ok("1"));
    let dir = tempfile::tempdir().unwrap();
    let database = dir.path().join("minimized.sqlite");
    {
        let mut editor = Editor::open(&database).unwrap();
        editor.set_resident_enabled(false).unwrap();
        editor.new_window().unwrap();
        editor.new_window().unwrap();
    }
    let mut app = start(&database);
    let windows = wait_for_windows(&mut app, 2);
    let host = process_resident_host(app.0.id());
    for hwnd in &windows { unsafe { ShowWindow(*hwnd, SW_MINIMIZE); } }
    assert!(windows.iter().all(|hwnd| unsafe { IsIconic(*hwnd) } != 0), "test desktop did not retain minimized windows");
    assert_ne!(unsafe { PostMessageW(host, WM_APP + 81, 0, 0) }, 0);
    let deadline = Instant::now() + Duration::from_secs(10);
    while windows.iter().any(|hwnd| unsafe { IsIconic(*hwnd) } != 0) {
        assert!(Instant::now() < deadline, "Open all left an editor minimized");
        thread::sleep(Duration::from_millis(25));
    }
    stop(&mut app, &windows);
}

#[test]
#[ntest::timeout(120000)]
fn tray_icon_returns_after_background_explorer_restart() {
    use std::os::windows::process::CommandExt;
    use windows_sys::Win32::{Foundation::RECT, System::{RemoteDesktop::ProcessIdToSessionId, Threading::GetCurrentProcessId}, UI::{Input::KeyboardAndMouse::{mouse_event, MOUSEEVENTF_LEFTDOWN, MOUSEEVENTF_LEFTUP}, Shell::{Shell_NotifyIconGetRect, NOTIFYICONIDENTIFIER}}};
    assert_eq!(std::env::var("NR_GUI_TEST").as_deref(), Ok("1"));
    let expected_shell: u32 = std::env::var("NR_TEST_EXPLORER_PID").unwrap().parse().unwrap();
    let shell = unsafe { FindWindowW(wide("Shell_TrayWnd").as_ptr(), std::ptr::null()) };
    let mut shell_pid = 0;
    unsafe { GetWindowThreadProcessId(shell, &mut shell_pid); }
    assert_eq!(shell_pid, expected_shell, "refusing to restart an unexpected Explorer process");
    let mut test_session = 0;
    let mut shell_session = 0;
    assert_ne!(unsafe { ProcessIdToSessionId(GetCurrentProcessId(), &mut test_session) }, 0);
    assert_ne!(unsafe { ProcessIdToSessionId(shell_pid, &mut shell_session) }, 0);
    assert_eq!(shell_session, test_session, "Explorer is outside the test's Windows session");
    assert_ne!(shell_session, 1, "refusing to restart the main desktop Explorer");
    let dir = tempfile::tempdir().unwrap();
    let database = dir.path().join("shell-restart.sqlite");
    let mut app = start(&database);
    let windows = wait_for_windows(&mut app, 1);
    let edit = unsafe { GetDlgItem(windows[0], 201) };
    send(edit, EM_REPLACESEL, 1, wide("survives Explorer restart").as_ptr() as isize);
    let host = process_resident_host(app.0.id());
    let mut identifier: NOTIFYICONIDENTIFIER = unsafe { std::mem::zeroed() };
    identifier.cbSize = std::mem::size_of::<NOTIFYICONIDENTIFIER>() as u32;
    identifier.hWnd = host;
    identifier.uID = 1;
    let mut rect: RECT = unsafe { std::mem::zeroed() };
    let deadline = Instant::now() + Duration::from_secs(15);
    while unsafe { Shell_NotifyIconGetRect(&identifier, &mut rect) } != 0 { assert!(Instant::now() < deadline); thread::sleep(Duration::from_millis(50)); }
    assert_ne!(unsafe { PostMessageW(host, WM_APP + 82, 0, 0) }, 0);
    let deadline = Instant::now() + Duration::from_secs(15);
    while !visible_windows(app.0.id()).is_empty() { assert!(Instant::now() < deadline); thread::sleep(Duration::from_millis(25)); }
    let status = Command::new("taskkill.exe").args(["/PID", &shell_pid.to_string(), "/F"])
        .creation_flags(0x08000000).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).status().unwrap();
    assert!(status.success(), "could not stop the designated background Explorer process");
    let deadline = Instant::now() + Duration::from_secs(10);
    while !unsafe { FindWindowW(wide("Shell_TrayWnd").as_ptr(), std::ptr::null()) }.is_null() {
        assert!(Instant::now() < deadline, "background taskbar did not stop");
        thread::sleep(Duration::from_millis(25));
    }
    Command::new("explorer.exe").stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).spawn().unwrap();
    let deadline = Instant::now() + Duration::from_secs(30);
    loop {
        let shell = unsafe { FindWindowW(wide("Shell_TrayWnd").as_ptr(), std::ptr::null()) };
        if !shell.is_null() && unsafe { Shell_NotifyIconGetRect(&identifier, &mut rect) } == 0 { break; }
        assert!(Instant::now() < deadline, "Explorer restarted without restoring the NR notification icon");
        thread::sleep(Duration::from_millis(100));
    }
    if let Some(warning) = visible_windows(app.0.id()).into_iter().find(|hwnd| current_window_title(*hwnd) == "NR") {
        let deadline = Instant::now() + Duration::from_secs(10);
        while dialog_button(warning, "OK").is_null() { assert!(Instant::now() < deadline); thread::sleep(Duration::from_millis(25)); }
        assert!(dialog_text(warning).contains("notification icon"));
        let button = dialog_button(warning, "OK");
        let mut bounds: RECT = unsafe { std::mem::zeroed() };
        assert_ne!(unsafe { GetWindowRect(button, &mut bounds) }, 0);
        unsafe { SetForegroundWindow(warning); }
        assert_ne!(unsafe { SetCursorPos((bounds.left + bounds.right) / 2, (bounds.top + bounds.bottom) / 2) }, 0);
        unsafe { mouse_event(MOUSEEVENTF_LEFTDOWN, 0, 0, 0, 0); mouse_event(MOUSEEVENTF_LEFTUP, 0, 0, 0, 0); }
        let deadline = Instant::now() + Duration::from_secs(10);
        while unsafe { IsWindow(warning) } != 0 {
            if Instant::now() >= deadline {
                let mut result = 0usize;
                let responsive = unsafe { SendMessageTimeoutW(warning, WM_NULL, 0, 0, SMTO_ABORTIFHUNG, 1000, &mut result) };
                panic!("warning remains: class={} title={} visible={} responsive={} app windows={:?}",
                current_window_class(warning), current_window_title(warning), unsafe { IsWindowVisible(warning) },
                responsive, visible_windows(app.0.id()).iter().map(|h| (current_window_class(*h), current_window_title(*h))).collect::<Vec<_>>());
            }
            thread::sleep(Duration::from_millis(25));
        }
    }
    assert_ne!(unsafe { PostMessageW(host, WM_APP + 81, 0, 0) }, 0);
    let reopened = wait_for_windows(&mut app, 1);
    let edit = unsafe { GetDlgItem(reopened[0], 201) };
    let mut buffer = [0u16; 64];
    let n = send(edit, WM_GETTEXT, buffer.len(), buffer.as_mut_ptr() as isize) as usize;
    assert_eq!(String::from_utf16_lossy(&buffer[..n]), "survives Explorer restart");
    stop(&mut app, &reopened);
}

#[test]
#[ntest::timeout(90000)]
fn unavailable_notification_area_does_not_strand_the_last_editor() {
    assert_eq!(std::env::var("NR_GUI_TEST").as_deref(), Ok("1"));
    assert!(unsafe { FindWindowW(wide("Shell_TrayWnd").as_ptr(), std::ptr::null()) }.is_null(), "this test requires the background taskbar to be stopped");
    let dir = tempfile::tempdir().unwrap();
    let database = dir.path().join("no-shell.sqlite");
    let mut app = start(&database);
    let deadline = Instant::now() + Duration::from_secs(20);
    let warning = loop {
        if let Some(hwnd) = visible_windows(app.0.id()).into_iter().find(|hwnd| current_window_title(*hwnd) == "NR") { break hwnd; }
        assert!(Instant::now() < deadline, "NR did not warn about the unavailable notification area");
        thread::sleep(Duration::from_millis(25));
    };
    let deadline = Instant::now() + Duration::from_secs(10);
    while dialog_button(warning, "OK").is_null() { assert!(Instant::now() < deadline); thread::sleep(Duration::from_millis(25)); }
    assert!(dialog_text(warning).contains("could not create its notification icon"));
    assert_ne!(unsafe { PostMessageW(dialog_button(warning, "OK"), BM_CLICK, 0, 0) }, 0);
    let deadline = Instant::now() + Duration::from_secs(20);
    while unsafe { IsWindow(warning) } != 0 { assert!(Instant::now() < deadline); thread::sleep(Duration::from_millis(25)); }
    let windows = wait_for_windows(&mut app, 1);
    assert_ne!(unsafe { PostMessageW(windows[0], WM_CLOSE, 0, 0) }, 0);
    let deadline = Instant::now() + Duration::from_secs(30);
    loop {
        if let Some(status) = app.0.try_wait().unwrap() { assert!(status.success()); break; }
        assert!(Instant::now() < deadline, "NR remained resident without an accessible notification icon");
        thread::sleep(Duration::from_millis(25));
    }
}

#[test]
#[ntest::timeout(90000)]
fn losing_explorer_reopens_a_hidden_resident_session() {
    use std::os::windows::process::CommandExt;
    use windows_sys::Win32::System::{RemoteDesktop::ProcessIdToSessionId, Threading::GetCurrentProcessId};
    assert_eq!(std::env::var("NR_GUI_TEST").as_deref(), Ok("1"));
    let expected_shell: u32 = std::env::var("NR_TEST_EXPLORER_PID").unwrap().parse().unwrap();
    let shell = unsafe { FindWindowW(wide("Shell_TrayWnd").as_ptr(), std::ptr::null()) };
    let mut shell_pid = 0;
    unsafe { GetWindowThreadProcessId(shell, &mut shell_pid); }
    assert_eq!(shell_pid, expected_shell);
    let (mut ours, mut theirs) = (0, 0);
    assert_ne!(unsafe { ProcessIdToSessionId(GetCurrentProcessId(), &mut ours) }, 0);
    assert_ne!(unsafe { ProcessIdToSessionId(shell_pid, &mut theirs) }, 0);
    assert_eq!(ours, theirs);
    assert_ne!(ours, 1, "refusing to stop the main desktop Explorer");
    let dir = tempfile::tempdir().unwrap();
    let database = dir.path().join("shell-loss.sqlite");
    let mut app = start(&database);
    let windows = wait_for_windows(&mut app, 1);
    let edit = unsafe { GetDlgItem(windows[0], 201) };
    send(edit, EM_REPLACESEL, 1, wide("reachable after shell loss").as_ptr() as isize);
    let host = process_resident_host(app.0.id());
    assert_ne!(unsafe { PostMessageW(host, WM_APP + 82, 0, 0) }, 0);
    let deadline = Instant::now() + Duration::from_secs(15);
    while !visible_windows(app.0.id()).is_empty() { assert!(Instant::now() < deadline); thread::sleep(Duration::from_millis(25)); }
    assert!(Command::new("taskkill.exe").args(["/PID", &shell_pid.to_string(), "/F"]).creation_flags(0x08000000)
        .stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).status().unwrap().success());
    let deadline = Instant::now() + Duration::from_secs(15);
    let warning = loop {
        if let Some(hwnd) = visible_windows(app.0.id()).into_iter().find(|hwnd| current_window_title(*hwnd) == "NR") { break hwnd; }
        assert!(Instant::now() < deadline, "NR did not report the lost notification icon");
        thread::sleep(Duration::from_millis(25));
    };
    assert!(dialog_text(warning).contains("lost its notification icon"));
    let deadline = Instant::now() + Duration::from_secs(10);
    while dialog_button(warning, "OK").is_null() { assert!(Instant::now() < deadline); thread::sleep(Duration::from_millis(25)); }
    assert_ne!(unsafe { PostMessageW(dialog_button(warning, "OK"), BM_CLICK, 0, 0) }, 0);
    let deadline = Instant::now() + Duration::from_secs(10);
    while unsafe { IsWindow(warning) } != 0 { assert!(Instant::now() < deadline); thread::sleep(Duration::from_millis(25)); }
    let windows = wait_for_windows(&mut app, 1);
    let edit = unsafe { GetDlgItem(windows[0], 201) };
    let mut text = [0u16; 64];
    let n = send(edit, WM_GETTEXT, text.len(), text.as_mut_ptr() as isize) as usize;
    assert_eq!(String::from_utf16_lossy(&text[..n]), "reachable after shell loss");
    assert_ne!(unsafe { PostMessageW(windows[0], WM_CLOSE, 0, 0) }, 0);
    let deadline = Instant::now() + Duration::from_secs(30);
    loop {
        if let Some(status) = app.0.try_wait().unwrap() { assert!(status.success()); break; }
        assert!(Instant::now() < deadline, "NR stayed hidden after its icon disappeared");
        thread::sleep(Duration::from_millis(25));
    }
}

#[test]
#[ntest::timeout(90000)]
fn forced_process_stop_restores_last_committed_unsaved_edit() {
    assert_eq!(std::env::var("NR_GUI_TEST").as_deref(), Ok("1"));
    let dir = tempfile::tempdir().unwrap();
    let database = dir.path().join("forced-stop.sqlite");
    let mut app = start(&database);
    let windows = wait_for_windows(&mut app, 1);
    let edit = unsafe { GetDlgItem(windows[0], 201) };
    let content = "committed before forced stop 🦀";
    send(edit, EM_REPLACESEL, 1, wide(content).as_ptr() as isize);
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        let db = rusqlite::Connection::open_with_flags(&database, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY).unwrap();
        let text: String = db.query_row("SELECT text FROM tabs", [], |row| row.get(0)).unwrap();
        if text == content { break; }
        assert!(Instant::now() < deadline, "edit was not committed before the forced stop");
        thread::sleep(Duration::from_millis(25));
    }
    app.0.kill().unwrap();
    app.0.wait().unwrap();
    let mut restarted = start(&database);
    let windows = wait_for_windows(&mut restarted, 1);
    let edit = unsafe { GetDlgItem(windows[0], 201) };
    let mut text = [0u16; 128];
    let n = send(edit, WM_GETTEXT, text.len(), text.as_mut_ptr() as isize) as usize;
    assert_eq!(String::from_utf16_lossy(&text[..n]), content);
    stop(&mut restarted, &windows);
}

#[test]
#[ntest::timeout(600000)]
fn deploy_script_gracefully_replaces_a_resident_and_refuses_open_dialogs() {
    use windows_sys::Win32::System::Threading::{TerminateProcess, WaitForSingleObject, PROCESS_SYNCHRONIZE, PROCESS_TERMINATE};
    struct TestProcessGuard(windows_sys::Win32::Foundation::HANDLE);
    impl Drop for TestProcessGuard {
        fn drop(&mut self) { unsafe { if WaitForSingleObject(self.0, 0) != 0 { TerminateProcess(self.0, 1); } CloseHandle(self.0); } }
    }
    assert_eq!(std::env::var("NR_GUI_TEST").as_deref(), Ok("1"));
    let dir = tempfile::tempdir().unwrap();
    let database = dir.path().join("deploy-session.sqlite");
    let install = dir.path().join("install");
    {
        let mut editor = Editor::open(&database).unwrap();
        let window = editor.new_window().unwrap();
        let (window, tab) = (window.id.clone(), window.tabs[0].id.clone());
        editor.edit(&window, &tab, "keep unsaved during deployment".into(), 0, 0).unwrap();
    }
    let mut old = start(&database);
    let old_windows = wait_for_windows(&mut old, 1);
    let old_host = process_resident_host(old.0.id());
    assert_ne!(unsafe { PostMessageW(old_host, WM_APP + 82, 0, 0) }, 0);
    let deadline = Instant::now() + Duration::from_secs(15);
    while !visible_windows(old.0.id()).is_empty() { assert!(Instant::now() < deadline); thread::sleep(Duration::from_millis(25)); }
    let script = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("scripts/deploy-nr.ps1");
    let run_deploy = |label: &str, requested_session: &std::path::Path| {
        let log_path = dir.path().join(format!("{label}.log"));
        let log = std::fs::File::create(&log_path).unwrap();
        let mut process = Command::new("powershell.exe").arg("-NoProfile").arg("-File").arg(&script)
            .env("NR_SESSION_PATH", requested_session).env("NR_INSTALL_DIR", &install)
            .env("NR_STARTUP_VALUE_NAME", "RustNotepadDeployIntegrationTest")
            .env("CARGO_TARGET_DIR", std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("target"))
            .stdin(Stdio::null()).stdout(Stdio::from(log.try_clone().unwrap())).stderr(Stdio::from(log)).spawn().unwrap();
        let deadline = Instant::now() + Duration::from_secs(420);
        loop {
            if let Some(status) = process.try_wait().unwrap() { break (status, log_path); }
            assert!(Instant::now() < deadline, "deployment script did not finish");
            thread::sleep(Duration::from_millis(100));
        }
    };
    let (status, log) = run_deploy("first", &database);
    assert!(status.success(), "first deployment failed: {}", std::fs::read_to_string(log).unwrap_or_default());
    assert!(old.0.try_wait().unwrap().is_some(), "old resident did not exit during deployment");
    let deadline = Instant::now() + Duration::from_secs(45);
    let (host, pid, editor) = loop {
        let host = unsafe { FindWindowW(wide("RustNotepadResident").as_ptr(), std::ptr::null()) };
        let mut pid = 0;
        unsafe { GetWindowThreadProcessId(host, &mut pid); }
        if !host.is_null() && pid != old.0.id() {
            if let Some(window) = visible_windows(pid).into_iter().find(|hwnd| !unsafe { GetDlgItem(*hwnd, 201) }.is_null()) { break (host, pid, window); }
        }
        assert!(Instant::now() < deadline, "deployed NR did not reopen its session; visible windows: {:?}", visible_windows(pid).iter().map(|hwnd| (current_window_title(*hwnd), dialog_text(*hwnd))).collect::<Vec<_>>());
        thread::sleep(Duration::from_millis(50));
    };
    let handle = unsafe { OpenProcess(PROCESS_SYNCHRONIZE | PROCESS_TERMINATE, 0, pid) };
    assert!(!handle.is_null());
    let first_deployed_guard = TestProcessGuard(handle);
    let edit = unsafe { GetDlgItem(editor, 201) };
    let mut text = [0u16; 128];
    let n = send(edit, WM_GETTEXT, text.len(), text.as_mut_ptr() as isize) as usize;
    assert_eq!(String::from_utf16_lossy(&text[..n]), "keep unsaved during deployment");
    let read_deployed = || {
        let mut value = [0u16; 512];
        let length = send(edit, WM_GETTEXT, value.len(), value.as_mut_ptr() as isize) as usize;
        String::from_utf16(&value[..length]).unwrap()
    };
    send(edit, EM_SETSEL, 0, 4);
    send(editor, WM_COMMAND, 205, 0);
    assert_eq!(read_deployed(), "**keep** unsaved during deployment");
    assert_ne!(send(edit, EM_UNDO, 0, 0), 0);
    send(edit, EM_SETSEL, 0, 4);
    send(editor, WM_COMMAND, 210, 0);
    let deadline = Instant::now() + Duration::from_secs(10);
    let link = loop {
        if let Some(window) = visible_windows(pid).into_iter().find(|window| current_window_class(*window) == "RustNotepadLink") { break window; }
        assert!(Instant::now() < deadline, "deployed link dialog did not open");
        thread::sleep(Duration::from_millis(25));
    };
    send(unsafe { GetDlgItem(link, 701) }, WM_SETTEXT, 0, wide("https://example.com").as_ptr() as isize);
    send(link, WM_COMMAND, IDOK as usize, 0);
    assert_eq!(read_deployed(), "[keep](<https://example.com>) unsaved during deployment");
    assert_ne!(send(edit, EM_UNDO, 0, 0), 0);
    assert_eq!(read_deployed(), "keep unsaved during deployment");
    let end = read_deployed().encode_utf16().count();
    send(edit, EM_SETSEL, end, end as isize);
    send(edit, EM_REPLACESEL, 1, wide("\r\n\r\n").as_ptr() as isize);
    send(editor, WM_COMMAND, 211, 0);
    let deadline = Instant::now() + Duration::from_secs(10);
    let table = loop {
        if let Some(window) = visible_windows(pid).into_iter().find(|window| current_window_class(*window) == "RustNotepadTable") { break window; }
        assert!(Instant::now() < deadline, "deployed table dialog did not open");
        thread::sleep(Duration::from_millis(25));
    };
    send(table, WM_COMMAND, IDOK as usize, 0);
    assert!(read_deployed().contains("| --- | --- |"));
    assert_ne!(send(edit, EM_UNDO, 0, 0), 0);
    assert_ne!(send(edit, EM_UNDO, 0, 0), 0);
    assert_eq!(read_deployed(), "keep unsaved during deployment");
    send(editor, WM_COMMAND, 142, 0);
    let deadline = Instant::now() + Duration::from_secs(10);
    let dialog = loop {
        if let Some(hwnd) = visible_windows(pid).into_iter().find(|window| current_window_title(*window) == "All Tabs") { break hwnd; }
        assert!(Instant::now() < deadline, "All Tabs dialog did not open");
        thread::sleep(Duration::from_millis(25));
    };
    let (status, log) = run_deploy("dialog", &database);
    assert!(!status.success(), "deployment unexpectedly closed an active dialog: {}", std::fs::read_to_string(log).unwrap_or_default());
    assert_ne!(unsafe { IsWindow(dialog) }, 0);
    assert_ne!(unsafe { IsWindow(editor) }, 0);
    send(dialog, WM_CLOSE, 0, 0);
    let different = dir.path().join("different.sqlite");
    let (status, log) = run_deploy("mismatch", &different);
    assert!(!status.success(), "deployment unexpectedly replaced a different session: {}", std::fs::read_to_string(log).unwrap_or_default());
    assert_ne!(unsafe { IsWindow(editor) }, 0);
    assert!(!different.exists());
    assert_ne!(unsafe { PostMessageW(host, WM_APP + 82, 0, 0) }, 0);
    let deadline = Instant::now() + Duration::from_secs(15);
    while !visible_windows(pid).is_empty() {
        assert!(Instant::now() < deadline, "resident windows did not close: {:?}", visible_windows(pid).iter().map(|hwnd| (current_window_class(*hwnd), current_window_title(*hwnd), dialog_text(*hwnd))).collect::<Vec<_>>());
        thread::sleep(Duration::from_millis(25));
    }
    let (status, log) = run_deploy("resident", &database);
    assert!(status.success(), "resident deployment failed: {}", std::fs::read_to_string(log).unwrap_or_default());
    drop(first_deployed_guard);
    let deadline = Instant::now() + Duration::from_secs(45);
    let (host, pid) = loop {
        let host = unsafe { FindWindowW(wide("RustNotepadResident").as_ptr(), std::ptr::null()) };
        let mut next = 0;
        unsafe { GetWindowThreadProcessId(host, &mut next); }
        if !host.is_null() && next != pid && visible_windows(next).iter().any(|hwnd| !unsafe { GetDlgItem(*hwnd, 201) }.is_null()) { break (host, next); }
        assert!(Instant::now() < deadline, "redeployed NR did not reopen its session");
        thread::sleep(Duration::from_millis(50));
    };
    let handle = unsafe { OpenProcess(PROCESS_SYNCHRONIZE | PROCESS_TERMINATE, 0, pid) };
    assert!(!handle.is_null());
    let deployed_guard = TestProcessGuard(handle);
    let editor = visible_windows(pid).into_iter().find(|hwnd| !unsafe { GetDlgItem(*hwnd, 201) }.is_null()).unwrap();
    let edit = unsafe { GetDlgItem(editor, 201) };
    let mut text = [0u16; 128];
    let n = send(edit, WM_GETTEXT, text.len(), text.as_mut_ptr() as isize) as usize;
    assert_eq!(String::from_utf16_lossy(&text[..n]), "keep unsaved during deployment");
    assert_ne!(unsafe { PostMessageW(host, WM_APP + 83, 0, 0) }, 0);
    let deadline = Instant::now() + Duration::from_secs(30);
    while unsafe { IsWindow(host) } != 0 { assert!(Instant::now() < deadline, "test NR did not exit"); thread::sleep(Duration::from_millis(50)); }
    assert_eq!(unsafe { WaitForSingleObject(deployed_guard.0, 30000) }, 0, "deployed NR did not finish exiting");
    let final_session = Editor::open(&database).unwrap();
    assert_eq!(final_session.windows()[0].tabs[0].text, "keep unsaved during deployment");
    let _ = old_windows;
}

#[test]
#[ntest::timeout(90000)]
fn legacy_deploy_session_inspection_resolves_process_arguments_and_environment() {
    assert_eq!(std::env::var("NR_GUI_TEST").as_deref(), Ok("1"));
    let dir = tempfile::tempdir().unwrap();
    let helper = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("scripts/nr-process-session.ps1");
    let binary = std::env::var_os("NR_GUI_TEST_BINARY").unwrap_or_else(|| env!("CARGO_BIN_EXE_rust-notepad").into());
    let inspect = |pid: u32| {
        let result = Command::new("powershell.exe").arg("-NoProfile").arg("-Command")
            .arg(". $env:NR_TEST_HELPER; [NRLegacySession]::SessionPath([uint32]$env:NR_TEST_PID, $env:NR_TEST_DEFAULT)")
            .env("NR_TEST_HELPER", &helper).env("NR_TEST_PID", pid.to_string()).env("NR_TEST_DEFAULT", dir.path().join("default.sqlite"))
            .stdin(Stdio::null()).output().unwrap();
        assert!(result.status.success(), "legacy inspection failed: {}", String::from_utf8_lossy(&result.stderr));
        std::path::PathBuf::from(String::from_utf8(result.stdout).unwrap().trim())
    };
    let mut app = OwnedChild(Command::new(&binary).current_dir(dir.path()).env("NR_SESSION_PATH", "relative.sqlite")
        .stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).spawn().unwrap());
    let windows = wait_for_windows(&mut app, 1);
    assert_eq!(inspect(app.0.id()), dir.path().join("relative.sqlite"));
    stop(&mut app, &windows);
    let selected = dir.path().join("selected.sqlite");
    let mut app = OwnedChild(Command::new(&binary).current_dir(dir.path()).arg("--session-path").arg(&selected).env("NR_SESSION_PATH", "ignored.sqlite")
        .stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).spawn().unwrap());
    let windows = wait_for_windows(&mut app, 1);
    assert_eq!(inspect(app.0.id()), selected);
    assert!(!dir.path().join("ignored.sqlite").exists());
    stop(&mut app, &windows);
}

#[test]
#[ntest::timeout(90000)]
fn opens_log_file_adds_local_timestamp_and_preserves_it_across_restart() {
    assert_eq!(std::env::var("NR_GUI_TEST").as_deref(), Ok("1"));
    let dir = tempfile::tempdir().unwrap();
    let session = dir.path().join("log-session.sqlite");
    let file = dir.path().join("sample.txt");
    let original = ".LOG\r\nexisting 🦀\r\n";
    std::fs::write(&file, original).unwrap();
    let mut app = start(&session);
    let windows = wait_for_windows(&mut app, 1);
    let hwnd = windows[0];
    assert_ne!(unsafe { PostMessageW(hwnd, WM_COMMAND, 105, 0) }, 0);
    let deadline = Instant::now() + Duration::from_secs(15);
    let dialog = loop {
        if let Some(dialog) = visible_windows(app.0.id()).into_iter().find(|window| {
            let mut class = [0u16; 64];
            let n = unsafe { GetClassNameW(*window, class.as_mut_ptr(), class.len() as i32) } as usize;
            String::from_utf16_lossy(&class[..n]) == "#32770"
        }) { break dialog; }
        assert!(Instant::now() < deadline, "Open dialog did not appear");
        thread::sleep(Duration::from_millis(25));
    };
    unsafe extern "system" fn find_filename(window: HWND, data: LPARAM) -> i32 {
        let mut class = [0u16; 32];
        let n = unsafe { GetClassNameW(window, class.as_mut_ptr(), class.len() as i32) } as usize;
        let id = unsafe { GetDlgCtrlID(window) };
        let name = String::from_utf16_lossy(&class[..n]);
        if id == 0x47c && name == "Edit" {
            unsafe { *(data as *mut HWND) = window; }
            return 0;
        }
        1
    }
    let mut filename: HWND = std::ptr::null_mut();
    unsafe { EnumChildWindows(dialog, Some(find_filename), &mut filename as *mut _ as LPARAM); }
    assert!(!filename.is_null(), "Open dialog filename field was not found");
    send(filename, WM_SETTEXT, 0, wide(file.to_str().unwrap()).as_ptr() as isize);
    let before = rust_notepad::datetime::local_datetime().unwrap();
    assert_ne!(unsafe { PostMessageW(dialog, WM_COMMAND, IDOK as usize, 0) }, 0);
    let edit = unsafe { GetDlgItem(hwnd, 201) };
    let read = || {
        let len = send(edit, WM_GETTEXTLENGTH, 0, 0) as usize;
        let mut buffer = vec![0u16; len + 1];
        let n = send(edit, WM_GETTEXT, buffer.len(), buffer.as_mut_ptr() as isize) as usize;
        String::from_utf16(&buffer[..n]).unwrap()
    };
    let actual = loop {
        let text = read();
        if text.starts_with(original) { break text; }
        assert!(Instant::now() < deadline, "log file did not open");
        thread::sleep(Duration::from_millis(25));
    };
    let after = rust_notepad::datetime::local_datetime().unwrap();
    assert!(actual == format!("{original}{before}\r\n") || actual == format!("{original}{after}\r\n"));
    assert_eq!(std::fs::read_to_string(&file).unwrap(), original);
    let mut selection_start = 0u32; let mut selection_end = 0u32;
    send(edit, EM_GETSEL, &mut selection_start as *mut _ as usize, &mut selection_end as *mut _ as isize);
    assert_eq!((selection_start, selection_end), (actual.encode_utf16().count() as u32, actual.encode_utf16().count() as u32));
    send(hwnd, WM_COMMAND, 106, 0);
    assert_eq!(std::fs::read_to_string(&file).unwrap(), actual);
    stop(&mut app, &windows);
    let mut app = start(&session);
    let windows = wait_for_windows(&mut app, 1);
    let restored = unsafe { GetDlgItem(windows[0], 201) };
    let mut buffer = vec![0u16; actual.encode_utf16().count() + 1];
    let n = send(restored, WM_GETTEXT, buffer.len(), buffer.as_mut_ptr() as isize) as usize;
    assert_eq!(String::from_utf16(&buffer[..n]).unwrap(), actual);
    stop(&mut app, &windows);
}

#[test]
#[ntest::timeout(90000)]
fn spelling_an_empty_tab_then_typing_uses_the_actual_provider_and_recovers() {
    assert_eq!(std::env::var("NR_GUI_TEST").as_deref(), Ok("1"));
    let dir = tempfile::tempdir().unwrap();
    let session = dir.path().join("spelling-empty.sqlite");
    { let mut editor = Editor::open(&session).unwrap(); editor.new_window().unwrap(); }
    let mut app = start(&session);
    let windows = wait_for_windows(&mut app, 1);
    let hwnd = windows[0];
    let edit = unsafe { GetDlgItem(hwnd, 201) };
    send(hwnd, WM_COMMAND, 172, 0);
    let deadline = Instant::now() + Duration::from_secs(30);
    let dialog = loop {
        if let Some(dialog) = visible_windows(app.0.id()).into_iter().find(|window| {
            let mut class = [0u16; 64];
            let n = unsafe { GetClassNameW(*window, class.as_mut_ptr(), class.len() as i32) } as usize;
            String::from_utf16_lossy(&class[..n]) == "RustNotepadSpelling"
        }) { break dialog; }
        assert!(Instant::now() < deadline, "spelling dialog did not open");
        thread::sleep(Duration::from_millis(25));
    };
    let read = |window: HWND| {
        let len = send(window, WM_GETTEXTLENGTH, 0, 0) as usize;
        let mut text = vec![0u16; len + 1];
        let n = send(window, WM_GETTEXT, text.len(), text.as_mut_ptr() as isize) as usize;
        String::from_utf16(&text[..n]).unwrap()
    };
    let language = unsafe { GetDlgItem(dialog, 501) };
    let status = unsafe { GetDlgItem(dialog, 508) };
    while read(status).contains("Checking spelling") {
        assert!(Instant::now() < deadline, "initial spelling check did not finish");
        thread::sleep(Duration::from_millis(25));
    }
    send(unsafe { GetDlgItem(dialog, 511) }, BM_CLICK, 0, 0);
    assert!(read(status).contains("Select the word"));
    send(language, WM_SETTEXT, 0, wide("zxx-ZZ").as_ptr() as isize);
    send(dialog, WM_COMMAND, 505, 0);
    while !read(status).contains("no spelling provider") {
        assert!(Instant::now() < deadline, "unsupported language was not reported: {}", read(status));
        thread::sleep(Duration::from_millis(25));
    }
    send(language, WM_SETTEXT, 0, wide("en-US").as_ptr() as isize);
    send(dialog, WM_COMMAND, 505, 0);
    while !read(status).contains("No more spelling issues") {
        assert!(Instant::now() < deadline, "blank tab did not complete: {}", read(status));
        thread::sleep(Duration::from_millis(25));
    }
    for character in "spelinggg".chars() { send(edit, WM_CHAR, character as usize, 0); }
    send(edit, EM_SETSEL, 0, 0);
    send(dialog, WM_COMMAND, 505, 0);
    while read(unsafe { GetDlgItem(dialog, 502) }) != "spelinggg" {
        assert!(Instant::now() < deadline, "new text was not checked: {}", read(status));
        thread::sleep(Duration::from_millis(25));
    }
    send(dialog, WM_COMMAND, IDCANCEL as usize, 0);
    stop(&mut app, &windows);
    let mut app = start(&session);
    let windows = wait_for_windows(&mut app, 1);
    assert_eq!(read(unsafe { GetDlgItem(windows[0], 201) }), "spelinggg");
    stop(&mut app, &windows);
}

#[test]
#[ntest::timeout(90000)]
fn temporary_notepad_snapshots_open_as_reviewable_unsaved_copies() {
    assert_eq!(std::env::var("NR_GUI_TEST").as_deref(), Ok("1"));
    let dir = tempfile::tempdir().unwrap();
    let local = dir.path().join("LocalState");
    let cache = local.join("TabState");
    std::fs::create_dir_all(&cache).unwrap();
    let source = cache.join("03020100-0504-0706-0809-0a0b0c0d0e0f.bin.tmp");
    let record: Vec<u8> = "4e50000001000001000000077200650063006f0076006500720001a9dece7f".as_bytes()
        .chunks_exact(2).map(|pair| u8::from_str_radix(std::str::from_utf8(pair).unwrap(), 16).unwrap()).collect();
    std::fs::write(&source, &record).unwrap();
    std::fs::write(cache.join("aaaaaaaa-aaaa-aaaa-aaaa-aaaaaaaaaaaa.bin.tmp"), []).unwrap();
    let session = dir.path().join("recovery.sqlite");
    {
        let mut editor = Editor::open(&session).unwrap();
        let window = editor.new_window().unwrap();
        let id = window.id.clone(); let tab = window.tabs[0].id.clone();
        editor.edit(&id, &tab, "existing note".into(), 0, 0).unwrap();
    }
    let binary = std::env::var_os("NR_GUI_TEST_BINARY").unwrap_or_else(|| env!("CARGO_BIN_EXE_rust-notepad").into());
    let mut app = OwnedChild(Command::new(binary).env("NR_SESSION_PATH", &session).env("NR_NOTEPAD_LOCALSTATE", &local)
        .stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).spawn().unwrap());
    let original = wait_for_windows(&mut app, 1)[0];
    send(original, WM_COMMAND, 176, 0);
    let deadline = Instant::now() + Duration::from_secs(15);
    let report = loop {
        if let Some(report) = visible_windows(app.0.id()).into_iter().find(|window| {
            let mut class = [0u16; 64];
            let n = unsafe { GetClassNameW(*window, class.as_mut_ptr(), class.len() as i32) } as usize;
            String::from_utf16_lossy(&class[..n]) == "RustNotepadImportReport"
        }) { break report; }
        assert!(Instant::now() < deadline, "recovery report did not open");
        thread::sleep(Duration::from_millis(25));
    };
    let report_edit = unsafe { GetDlgItem(report, 1) };
    let mut report_text = vec![0u16; 2048];
    let n = send(report_edit, WM_GETTEXT, report_text.len(), report_text.as_mut_ptr() as isize) as usize;
    let report_text = String::from_utf16(&report_text[..n]).unwrap();
    assert!(report_text.contains("Imported 1 window and 1 tab"));
    assert!(report_text.contains("may be stale, incomplete, or duplicates"));
    send(report, WM_CLOSE, 0, 0);
    let windows = wait_for_windows(&mut app, 2);
    let recovered = *windows.iter().find(|window| **window != original).unwrap();
    let edit = unsafe { GetDlgItem(recovered, 201) };
    let mut text = [0u16; 64];
    let n = send(edit, WM_GETTEXT, text.len(), text.as_mut_ptr() as isize) as usize;
    assert_eq!(String::from_utf16(&text[..n]).unwrap(), "recover");
    let end = send(edit, WM_GETTEXTLENGTH, 0, 0);
    send(edit, EM_SETSEL, end as usize, end);
    send(edit, WM_CHAR, 'X' as usize, 0);
    assert_ne!(unsafe { PostMessageW(recovered, WM_COMMAND, 106, 0) }, 0);
    let deadline = Instant::now() + Duration::from_secs(15);
    let save_dialog = loop {
        if let Some(dialog) = visible_windows(app.0.id()).into_iter().find(|window| {
            let mut class = [0u16; 64];
            let n = unsafe { GetClassNameW(*window, class.as_mut_ptr(), class.len() as i32) } as usize;
            String::from_utf16_lossy(&class[..n]) == "#32770"
        }) { break dialog; }
        assert!(Instant::now() < deadline, "recovery copy did not request a save path");
        thread::sleep(Duration::from_millis(25));
    };
    send(save_dialog, WM_COMMAND, IDCANCEL as usize, 0);
    send(original, WM_COMMAND, 176, 0);
    let deadline = Instant::now() + Duration::from_secs(15);
    let second_report = loop {
        if let Some(report) = visible_windows(app.0.id()).into_iter().find(|window| {
            let mut class = [0u16; 64];
            let n = unsafe { GetClassNameW(*window, class.as_mut_ptr(), class.len() as i32) } as usize;
            String::from_utf16_lossy(&class[..n]) == "RustNotepadImportReport"
        }) { break report; }
        assert!(Instant::now() < deadline, "second recovery report did not open");
        thread::sleep(Duration::from_millis(25));
    };
    let mut report_text = vec![0u16; 2048];
    let n = send(unsafe { GetDlgItem(second_report, 1) }, WM_GETTEXT, report_text.len(), report_text.as_mut_ptr() as isize) as usize;
    let report_text = String::from_utf16(&report_text[..n]).unwrap();
    assert!(report_text.contains("Imported 0 windows and 0 tabs"));
    assert!(report_text.contains("already open"));
    send(second_report, WM_CLOSE, 0, 0);
    assert_eq!(wait_for_windows(&mut app, 2).len(), 2);
    stop(&mut app, &windows);
    assert_eq!(std::fs::read(&source).unwrap(), record);
    let editor = Editor::open(&session).unwrap();
    assert!(editor.windows().iter().flat_map(|window| &window.tabs).any(|tab| tab.text == "recoverX" && tab.path.is_none() && tab.dirty));
    drop(editor);
    let mut app = start(&session);
    let windows = wait_for_windows(&mut app, 2);
    let contents: HashSet<_> = windows.iter().map(|window| {
        let edit = unsafe { GetDlgItem(*window, 201) };
        let mut text = [0u16; 64];
        let n = send(edit, WM_GETTEXT, text.len(), text.as_mut_ptr() as isize) as usize;
        String::from_utf16(&text[..n]).unwrap()
    }).collect();
    assert_eq!(contents, HashSet::from(["existing note".into(), "recoverX".into()]));
    stop(&mut app, &windows);
}

#[test]
#[ntest::timeout(120000)]
fn closed_tabs_stay_closed_after_restart_while_notepad_cache_remains_read_only() {
    assert_eq!(std::env::var("NR_GUI_TEST").as_deref(), Ok("1"));
    let dir = tempfile::tempdir().unwrap();
    let local = dir.path().join("LocalState");
    let tabs_dir = local.join("TabState");
    let windows_dir = local.join("WindowState");
    std::fs::create_dir_all(&tabs_dir).unwrap();
    std::fs::create_dir_all(&windows_dir).unwrap();
    let bytes = |hex: &str| hex.as_bytes().chunks_exact(2)
        .map(|pair| u8::from_str_radix(std::str::from_utf8(pair).unwrap(), 16).unwrap()).collect::<Vec<_>>();
    let record = bytes("4e50000001000001000000077200650063006f0076006500720001a9dece7f");
    let slot = bytes("4e50032c0001000102030405060708090a0b0c0d0e0f0064000000640000006400000064000000640000006400000000fa2e1689");
    let primary = tabs_dir.join("03020100-0504-0706-0809-0a0b0c0d0e0f.bin");
    let temporary = tabs_dir.join("bbbbbbbb-bbbb-bbbb-bbbb-bbbbbbbbbbbb.bin.tmp");
    let window_record = windows_dir.join("aaaaaaaa-aaaa-aaaa-aaaa-aaaaaaaaaaaa.0.bin");
    std::fs::write(&primary, &record).unwrap();
    std::fs::write(&temporary, &record).unwrap();
    std::fs::write(&window_record, &slot).unwrap();
    let session = dir.path().join("session.sqlite");
    {
        let mut editor = Editor::open(&session).unwrap();
        let window = editor.new_window().unwrap();
        let id = window.id.clone();
        let tab = window.tabs[0].id.clone();
        editor.edit(&id, &tab, "keep this note".into(), 0, 0).unwrap();
    }
    let launch = || {
        let binary = std::env::var_os("NR_GUI_TEST_BINARY").unwrap_or_else(|| env!("CARGO_BIN_EXE_rust-notepad").into());
        OwnedChild(Command::new(binary).env("NR_SESSION_PATH", &session).env("NR_NOTEPAD_LOCALSTATE", &local)
            .env("NR_NOTEPAD_BACKUPS", dir.path().join("no-backups"))
            .stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).spawn().unwrap())
    };
    let wait_class = |pid, expected: &str| {
        let deadline = Instant::now() + Duration::from_secs(15);
        loop {
            if let Some(window) = visible_windows(pid).into_iter().find(|window| {
                let mut class = [0u16; 64];
                let n = unsafe { GetClassNameW(*window, class.as_mut_ptr(), class.len() as i32) } as usize;
                String::from_utf16_lossy(&class[..n]) == expected
            }) { break window; }
            assert!(Instant::now() < deadline, "window class {expected} did not appear");
            thread::sleep(Duration::from_millis(25));
        }
    };
    let mut app = launch();
    let main = wait_for_windows(&mut app, 1)[0];
    let tabs = unsafe { GetDlgItem(main, 202) };
    send(main, WM_COMMAND, 101, 0);
    let edit = unsafe { GetDlgItem(main, 201) };
    for character in "discard this untitled".chars() { send(edit, WM_CHAR, character as usize, 0); }
    unsafe { assert_ne!(PostMessageW(main, WM_COMMAND, 104, 0), 0); }
    send(wait_class(app.0.id(), "#32770"), WM_COMMAND, IDCANCEL as usize, 0);
    assert_eq!(send(tabs, TCM_GETITEMCOUNT, 0, 0), 2, "cancel must keep the tab");
    unsafe { assert_ne!(PostMessageW(main, WM_COMMAND, 104, 0), 0); }
    send(wait_class(app.0.id(), "#32770"), WM_COMMAND, IDNO as usize, 0);
    assert_eq!(send(tabs, TCM_GETITEMCOUNT, 0, 0), 1);
    for command in [103, 176] {
        send(main, WM_COMMAND, command, 0);
        let report = wait_class(app.0.id(), "RustNotepadImportReport");
        send(report, WM_CLOSE, 0, 0);
        let windows = wait_for_windows(&mut app, 2);
        let imported = *windows.iter().find(|window| **window != main).unwrap();
        unsafe { assert_ne!(PostMessageW(imported, WM_COMMAND, 104, 0), 0); }
        send(wait_class(app.0.id(), "#32770"), WM_COMMAND, IDNO as usize, 0);
        assert_eq!(wait_for_windows(&mut app, 1), vec![main]);
    }
    let connection = rusqlite::Connection::open_with_flags(&session, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY).unwrap();
    let count: i64 = connection.query_row("SELECT COUNT(*) FROM tabs", [], |row| row.get(0)).unwrap();
    assert_eq!(count, 1, "closed tabs must be absent from NR's current session");
    drop(connection);
    stop(&mut app, &[main]);
    assert_eq!(std::fs::read(&primary).unwrap(), record);
    assert_eq!(std::fs::read(&temporary).unwrap(), record);
    assert_eq!(std::fs::read(&window_record).unwrap(), slot);
    let mut app = launch();
    let windows = wait_for_windows(&mut app, 1);
    let main = windows[0];
    let edit = unsafe { GetDlgItem(main, 201) };
    let mut text = [0u16; 64];
    let n = send(edit, WM_GETTEXT, text.len(), text.as_mut_ptr() as isize) as usize;
    assert_eq!(String::from_utf16(&text[..n]).unwrap(), "keep this note");
    assert_eq!(send(unsafe { GetDlgItem(main, 202) }, TCM_GETITEMCOUNT, 0, 0), 1);
    send(main, WM_COMMAND, 103, 0);
    send(wait_class(app.0.id(), "RustNotepadImportReport"), WM_CLOSE, 0, 0);
    let windows = wait_for_windows(&mut app, 2);
    assert!(windows.iter().any(|window| *window != main), "an explicit re-import may reopen the unchanged source cache");
    stop(&mut app, &windows);
}

#[test]
#[ntest::timeout(90000)]
fn spelling_adds_a_unique_word_to_windows_dictionary_and_removes_it_afterward() {
    use windows::{core::{Interface, PCWSTR}, Win32::{Globalization::{ISpellChecker2, ISpellCheckerFactory, SpellCheckerFactory},
        System::Com::{CoCreateInstance, CoInitializeEx, CoUninitialize, CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED}}};
    assert_eq!(std::env::var("NR_GUI_TEST").as_deref(), Ok("1"));
    assert_eq!(std::env::var("NR_DICTIONARY_TEST").as_deref(), Ok("1"), "this test changes the current Windows user's dictionary temporarily");
    fn dictionary(word: Option<&str>) -> Result<(), String> {
        unsafe {
            CoInitializeEx(None, COINIT_APARTMENTTHREADED).ok().map_err(|error| error.to_string())?;
            let result = (|| -> Result<(), String> {
                let factory: ISpellCheckerFactory = CoCreateInstance(&SpellCheckerFactory, None, CLSCTX_INPROC_SERVER).map_err(|error| error.to_string())?;
                let language = wide("en-US");
                let checker = factory.CreateSpellChecker(PCWSTR(language.as_ptr())).map_err(|error| error.to_string())?;
                let checker: ISpellChecker2 = checker.cast().map_err(|error| error.to_string())?;
                if let Some(word) = word { checker.Remove(PCWSTR(wide(word).as_ptr())).map_err(|error| error.to_string())?; }
                Ok(())
            })();
            CoUninitialize();
            result
        }
    }
    struct Cleanup { word: String, armed: bool }
    impl Drop for Cleanup {
        fn drop(&mut self) {
            if self.armed { if let Err(error) = dictionary(Some(&self.word)) { eprintln!("Failed to remove synthetic test word {}: {error}", self.word); } }
        }
    }
    dictionary(None).expect("Windows dictionary removal support is required before testing addition");
    let number = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos();
    let suffix: String = (0..24).map(|shift| (b'a' + ((number >> (shift * 4)) & 15) as u8) as char).collect();
    let word = format!("nrspelltest{suffix}");
    let flagged = || rust_notepad::spellcheck::check("en-US", &word).unwrap().iter()
        .any(|issue| issue.start == 0 && issue.length as usize == word.encode_utf16().count());
    assert!(flagged(), "the unique synthetic word must not already be in the dictionary");
    let mut cleanup = Cleanup { word: word.clone(), armed: true };
    let dir = tempfile::tempdir().unwrap();
    let session = dir.path().join("dictionary.sqlite");
    {
        let mut editor = Editor::open(&session).unwrap();
        let window = editor.new_window().unwrap();
        let id = window.id.clone(); let tab = window.tabs[0].id.clone();
        editor.edit(&id, &tab, word.clone(), 0, 0).unwrap();
    }
    let mut app = start(&session);
    let windows = wait_for_windows(&mut app, 1);
    let edit = unsafe { GetDlgItem(windows[0], 201) };
    let end = send(edit, WM_GETTEXTLENGTH, 0, 0);
    send(edit, EM_SETSEL, end as usize, end);
    send(edit, WM_CHAR, ' ' as usize, 0);
    let underline_deadline = Instant::now() + Duration::from_secs(30);
    while send(edit, 2507, 8, 0) == 0 {
        assert!(Instant::now() < underline_deadline, "synthetic word was not underlined");
        thread::sleep(Duration::from_millis(25));
    }
    send(windows[0], WM_COMMAND, 172, 0);
    let deadline = Instant::now() + Duration::from_secs(30);
    let dialog = loop {
        if let Some(dialog) = visible_windows(app.0.id()).into_iter().find(|window| {
            let mut class = [0u16; 64];
            let n = unsafe { GetClassNameW(*window, class.as_mut_ptr(), class.len() as i32) } as usize;
            String::from_utf16_lossy(&class[..n]) == "RustNotepadSpelling"
        }) { break dialog; }
        assert!(Instant::now() < deadline, "spelling dialog did not open");
        thread::sleep(Duration::from_millis(25));
    };
    let language = unsafe { GetDlgItem(dialog, 501) };
    let result = unsafe { GetDlgItem(dialog, 502) };
    let add = unsafe { GetDlgItem(dialog, 510) };
    assert!(!add.is_null());
    send(language, WM_SETTEXT, 0, wide("en-US").as_ptr() as isize);
    send(dialog, WM_COMMAND, 505, 0);
    loop {
        let mut text = [0u16; 128];
        let n = send(result, WM_GETTEXT, text.len(), text.as_mut_ptr() as isize) as usize;
        if String::from_utf16(&text[..n]).unwrap() == word { break; }
        assert!(Instant::now() < deadline, "synthetic word was not identified");
        thread::sleep(Duration::from_millis(25));
    }
    send(add, BM_CLICK, 0, 0);
    while flagged() {
        assert!(Instant::now() < deadline, "Windows did not retain the added word");
        thread::sleep(Duration::from_millis(100));
    }
    let status = unsafe { GetDlgItem(dialog, 508) };
    loop {
        let mut text = [0u16; 256];
        let n = send(status, WM_GETTEXT, text.len(), text.as_mut_ptr() as isize) as usize;
        if String::from_utf16(&text[..n]).unwrap().contains("Added to the Windows dictionary") { break; }
        assert!(Instant::now() < deadline, "the dictionary update was not confirmed in the dialog");
        thread::sleep(Duration::from_millis(25));
    }
    assert_eq!(send(edit, 2507, 8, 0), 0, "adding the word should remove its underline");
    send(edit, EM_SETSEL, 0, word.encode_utf16().count() as isize);
    let remove = unsafe { GetDlgItem(dialog, 511) };
    assert!(!remove.is_null());
    send(remove, BM_CLICK, 0, 0);
    let deadline = Instant::now() + Duration::from_secs(15);
    while !flagged() {
        assert!(Instant::now() < deadline, "the synthetic word still appears in the Windows dictionary after removal: {word}");
        thread::sleep(Duration::from_millis(100));
    }
    loop {
        let mut text = [0u16; 256];
        let n = send(status, WM_GETTEXT, text.len(), text.as_mut_ptr() as isize) as usize;
        if String::from_utf16(&text[..n]).unwrap().contains("Removed from the Windows dictionary") { break; }
        assert!(Instant::now() < deadline, "the dictionary removal was not confirmed in the dialog");
        thread::sleep(Duration::from_millis(25));
    }
    cleanup.armed = false;
    send(dialog, WM_COMMAND, IDCANCEL as usize, 0);
    stop(&mut app, &windows);
}

#[test]
#[ntest::timeout(90000)]
fn spelling_ignore_all_uses_windows_provider_without_changing_document_or_dictionary() {
    assert_eq!(std::env::var("NR_GUI_TEST").as_deref(), Ok("1"));
    let dir = tempfile::tempdir().unwrap();
    let session = dir.path().join("spelling-ignore.sqlite");
    let source = "spelinggg and spelinggg";
    {
        let mut editor = Editor::open(&session).unwrap();
        let window = editor.new_window().unwrap();
        let id = window.id.clone(); let tab = window.tabs[0].id.clone();
        editor.edit(&id, &tab, source.into(), 0, 0).unwrap();
        let other = editor.add_tab(&id).unwrap().id.clone();
        editor.edit(&id, &other, format!("{source} second"), 0, 0).unwrap();
        editor.select_tab(&id, &tab).unwrap();
    }
    let mut app = start(&session);
    let windows = wait_for_windows(&mut app, 1);
    let hwnd = windows[0];
    let edit = unsafe { GetDlgItem(hwnd, 201) };
    let open = || {
        send(hwnd, WM_COMMAND, 172, 0);
        let deadline = Instant::now() + Duration::from_secs(20);
        loop {
            if let Some(dialog) = visible_windows(app.0.id()).into_iter().find(|window| {
                let mut class = [0u16; 64];
                let n = unsafe { GetClassNameW(*window, class.as_mut_ptr(), class.len() as i32) } as usize;
                String::from_utf16_lossy(&class[..n]) == "RustNotepadSpelling"
            }) { return dialog; }
            assert!(Instant::now() < deadline, "spelling dialog did not open");
            thread::sleep(Duration::from_millis(25));
        }
    };
    let read = |window: HWND| {
        let length = send(window, WM_GETTEXTLENGTH, 0, 0) as usize;
        let mut text = vec![0u16; length + 1];
        let count = send(window, WM_GETTEXT, text.len(), text.as_mut_ptr() as isize) as usize;
        String::from_utf16(&text[..count]).unwrap()
    };
    let check = |dialog: HWND, expected: &str, control: i32| {
        send(unsafe { GetDlgItem(dialog, 501) }, WM_SETTEXT, 0, wide("en-US").as_ptr() as isize);
        send(dialog, WM_COMMAND, 505, 0);
        let deadline = Instant::now() + Duration::from_secs(30);
        loop {
            if read(unsafe { GetDlgItem(dialog, control) }).contains(expected) { break; }
            assert!(Instant::now() < deadline, "spelling result did not appear: {}", read(unsafe { GetDlgItem(dialog, 508) }));
            thread::sleep(Duration::from_millis(25));
        }
    };
    let dialog = open();
    check(dialog, "spelinggg", 502);
    send(dialog, WM_COMMAND, 509, 0);
    let deadline = Instant::now() + Duration::from_secs(30);
    while !read(unsafe { GetDlgItem(dialog, 508) }).contains("No more spelling issues") {
        assert!(Instant::now() < deadline, "ignore all did not advance: {}", read(unsafe { GetDlgItem(dialog, 508) }));
        thread::sleep(Duration::from_millis(25));
    }
    check(dialog, "No more spelling issues", 508);
    assert_eq!(read(edit), source);
    send(dialog, WM_COMMAND, IDCANCEL as usize, 0);
    let dialog = open();
    check(dialog, "No more spelling issues", 508);
    send(dialog, WM_COMMAND, IDCANCEL as usize, 0);
    let tabs = unsafe { GetDlgItem(hwnd, 202) };
    let select_tab = |x: isize, expected: &str| {
        let point = (12isize << 16) | x;
        unsafe { assert_ne!(PostMessageW(tabs, WM_LBUTTONDOWN, 1, point), 0); assert_ne!(PostMessageW(tabs, WM_LBUTTONUP, 0, point), 0); }
        let deadline = Instant::now() + Duration::from_secs(10);
        while read(edit) != expected {
            assert!(Instant::now() < deadline, "tab did not become active");
            thread::sleep(Duration::from_millis(25));
        }
    };
    select_tab(300, &format!("{source} second"));
    let dialog = open();
    check(dialog, "spelinggg", 502);
    send(dialog, WM_COMMAND, IDCANCEL as usize, 0);
    select_tab(80, source);
    let dialog = open();
    check(dialog, "No more spelling issues", 508);
    send(dialog, WM_COMMAND, IDCANCEL as usize, 0);
    stop(&mut app, &windows);
    let restored = Editor::open(&session).unwrap();
    assert_eq!(restored.windows()[0].tabs[0].text, source);
    assert_eq!(restored.windows()[0].tabs[1].text, format!("{source} second"));
    drop(restored);
    let mut app = start(&session);
    let windows = wait_for_windows(&mut app, 1);
    let hwnd = windows[0];
    send(hwnd, WM_COMMAND, 172, 0);
    let deadline = Instant::now() + Duration::from_secs(15);
    let dialog = loop {
        if let Some(dialog) = visible_windows(app.0.id()).into_iter().find(|window| {
            let mut class = [0u16; 64];
            let n = unsafe { GetClassNameW(*window, class.as_mut_ptr(), class.len() as i32) } as usize;
            String::from_utf16_lossy(&class[..n]) == "RustNotepadSpelling"
        }) { break dialog; }
        assert!(Instant::now() < deadline, "spelling dialog did not reopen after restart");
        thread::sleep(Duration::from_millis(25));
    };
    check(dialog, "spelinggg", 502);
    send(dialog, WM_COMMAND, IDCANCEL as usize, 0);
    stop(&mut app, &windows);
}

#[test]
#[ntest::timeout(90000)]
fn completed_words_are_underlined_without_changing_text_or_undo() {
    assert_eq!(std::env::var("NR_GUI_TEST").as_deref(), Ok("1"));
    let dir = tempfile::tempdir().unwrap();
    let session = dir.path().join("spelling-typing.sqlite");
    {
        let mut editor = Editor::open(&session).unwrap();
        editor.set_resident_enabled(false).unwrap();
        let window = editor.new_window().unwrap();
        let id = window.id.clone(); let first = window.tabs[0].id.clone();
        let other = editor.add_tab(&id).unwrap().id.clone();
        editor.edit(&id, &other, "other tab".into(), 0, 0).unwrap();
        editor.select_tab(&id, &first).unwrap();
    }
    let mut app = start(&session);
    let windows = wait_for_windows(&mut app, 1);
    let edit = unsafe { GetDlgItem(windows[0], 201) };
    let read = |window: HWND| {
        let length = send(window, WM_GETTEXTLENGTH, 0, 0) as usize;
        let mut text = vec![0u16; length + 1];
        let n = send(window, WM_GETTEXT, text.len(), text.as_mut_ptr() as isize) as usize;
        String::from_utf16(&text[..n]).unwrap()
    };
    let indicator = |position| send(edit, 2507, 8, position); // SCI_INDICATORVALUEAT
    for ch in "Prodiction".chars() { send(edit, WM_CHAR, ch as usize, 0); }
    thread::sleep(Duration::from_millis(600));
    assert_eq!(indicator(0), 0, "an unfinished word should not be checked");
    send(edit, WM_CHAR, ',' as usize, 0);
    for ch in " spelling ".chars() { send(edit, WM_CHAR, ch as usize, 0); }
    for ch in "spelinggg\t".chars() { send(edit, WM_CHAR, ch as usize, 0); }
    let deadline = Instant::now() + Duration::from_secs(30);
    while indicator(0) == 0 || indicator(21) == 0 {
        assert!(Instant::now() < deadline, "completed misspellings were not underlined: {} / {}", indicator(0), indicator(21));
        thread::sleep(Duration::from_millis(25));
    }
    assert_eq!(indicator(12), 0, "a correctly spelled word should not be underlined");
    assert_eq!(read(edit), "Prodiction, spelling spelinggg\t");
    let tabs = unsafe { GetDlgItem(windows[0], 202) };
    let select_tab = |x: isize, expected: &str| {
        let point = (12isize << 16) | x;
        unsafe { assert_ne!(PostMessageW(tabs, WM_LBUTTONDOWN, 1, point), 0); assert_ne!(PostMessageW(tabs, WM_LBUTTONUP, 0, point), 0); }
        while read(edit) != expected {
            assert!(Instant::now() < deadline, "tab did not become active");
            thread::sleep(Duration::from_millis(25));
        }
    };
    select_tab(300, "other tab");
    assert_eq!(indicator(0), 0, "underlines should not leak into another tab");
    select_tab(80, "Prodiction, spelling spelinggg\t");
    assert_ne!(indicator(0), 0, "returning to the tab should restore its underline");
    assert_ne!(indicator(21), 0, "returning to the tab should restore its other underline");
    send(windows[0], WM_COMMAND, 172, 0);
    let dialog = loop {
        if let Some(dialog) = visible_windows(app.0.id()).into_iter().find(|window| {
            let mut class = [0u16; 64];
            let n = unsafe { GetClassNameW(*window, class.as_mut_ptr(), class.len() as i32) } as usize;
            String::from_utf16_lossy(&class[..n]) == "RustNotepadSpelling"
        }) { break dialog; }
        assert!(Instant::now() < deadline, "spelling dialog did not open");
        thread::sleep(Duration::from_millis(25));
    };
    let word = unsafe { GetDlgItem(dialog, 502) };
    while read(word) != "Prodiction" {
        assert!(Instant::now() < deadline, "the first issue did not appear");
        thread::sleep(Duration::from_millis(25));
    }
    send(dialog, WM_COMMAND, 506, 0);
    while read(word) != "spelinggg" {
        assert!(Instant::now() < deadline, "the next issue did not appear");
        thread::sleep(Duration::from_millis(25));
    }
    send(dialog, WM_COMMAND, 509, 0);
    assert_eq!(indicator(21), 0, "ignoring a word should remove its underline");
    assert_ne!(indicator(0), 0, "ignoring one word should retain other underlines");
    send(dialog, WM_COMMAND, IDCANCEL as usize, 0);
    send(edit, EM_SETSEL, 0, 10);
    send(edit, EM_REPLACESEL, 1, wide("Prediction").as_ptr() as isize);
    assert_eq!(indicator(0), 0, "editing a marked word should clear its old underline");
    assert_eq!(read(edit), "Prediction, spelling spelinggg\t");
    assert_ne!(send(edit, EM_UNDO, 0, 0), 0);
    assert_eq!(read(edit), "Prodiction, spelling spelinggg\t");
    let end = send(edit, WM_GETTEXTLENGTH, 0, 0);
    send(edit, EM_SETSEL, end as usize, end);
    for ch in " Prodiction ".chars() { send(edit, WM_CHAR, ch as usize, 0); }
    let end = send(edit, WM_GETTEXTLENGTH, 0, 0);
    send(edit, EM_SETSEL, (end - 1) as usize, end);
    send(edit, WM_CLEAR, 0, 0);
    thread::sleep(Duration::from_millis(1200));
    assert_eq!(indicator(32), 0, "a word made unfinished before the result arrives should not be underlined");
    stop(&mut app, &windows);
}

#[test]
#[ntest::timeout(90000)]
fn spelling_skips_paths_and_identifiers_but_checks_adjacent_prose() {
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::{mouse_event, MOUSEEVENTF_LEFTDOWN, MOUSEEVENTF_LEFTUP};
    #[link(name = "kernel32")]
    unsafe extern "system" { fn ProcessIdToSessionId(pid: u32, session: *mut u32) -> i32; }
    assert_eq!(std::env::var("NR_GUI_TEST").as_deref(), Ok("1"));
    assert_eq!(std::env::var("NR_GUI_BACKGROUND").as_deref(), Ok("1"));
    let mut session_id = 0;
    unsafe { assert_ne!(ProcessIdToSessionId(std::process::id(), &mut session_id), 0); }
    assert_ne!(session_id, 1);
    let initial = "🦀 spelinggg D:/test/enteros/hlc.java sql_stats senderx\n\"C:\\Progrm Filles\\Baddd Folder\\file.txt\"";
    let typed = " spelinggg sql_analysis /D:/test/queuemodel/file.txt senderx \"C:\\Progrm Filles Baddd\\file.txt\" ";
    let dir = tempfile::tempdir().unwrap();
    let session = dir.path().join("spelling-technical.sqlite");
    {
        let mut editor = Editor::open(&session).unwrap();
        editor.set_resident_enabled(false).unwrap();
        let window = editor.new_window().unwrap();
        let id = window.id.clone(); let tab = window.tabs[0].id.clone();
        editor.edit(&id, &tab, initial.into(), 0, 0).unwrap();
    }
    let mut app = start(&session);
    let windows = wait_for_windows(&mut app, 1);
    let hwnd = windows[0];
    let edit = unsafe { GetDlgItem(hwnd, 201) };
    thread::sleep(Duration::from_secs(1));
    unsafe {
        let mut point = windows_sys::Win32::Foundation::POINT { x: 5, y: 6 };
        assert_ne!(ClientToScreen(edit, &mut point), 0);
        assert_ne!(SetCursorPos(point.x, point.y), 0);
        mouse_event(MOUSEEVENTF_LEFTDOWN, 0, 0, 0, 0);
        mouse_event(MOUSEEVENTF_LEFTUP, 0, 0, 0, 0);
    }
    let deadline = Instant::now() + Duration::from_secs(45);
    let wait_mark = |position: usize| {
        while send(edit, 2507, 8, position as isize) == 0 {
            assert!(Instant::now() < deadline, "expected a prose underline at byte {position}");
            thread::sleep(Duration::from_millis(25));
        }
    };
    wait_mark(initial.find("spelinggg").unwrap());
    wait_mark(initial.find("senderx").unwrap());
    let end = send(edit, WM_GETTEXTLENGTH, 0, 0);
    send(edit, EM_SETSEL, end as usize, end);
    let split = typed.find("Filles ").unwrap() + "Filles ".len();
    for ch in typed[..split].chars() { send(edit, WM_CHAR, ch as usize, 0); }
    thread::sleep(Duration::from_secs(1)); // A paused, unfinished quoted path can temporarily resemble prose.
    for ch in typed[split..].chars() { send(edit, WM_CHAR, ch as usize, 0); }
    let full = format!("{initial}{typed}");
    wait_mark(initial.len() + typed.find("spelinggg").unwrap());
    wait_mark(initial.len() + typed.find("senderx").unwrap());
    thread::sleep(Duration::from_secs(2));
    for token in ["D:/test/enteros/hlc.java", "sql_stats", "sql_analysis", "/D:/test/queuemodel/file.txt", "C:\\Progrm Filles\\Baddd Folder\\file.txt", "C:\\Progrm Filles Baddd\\file.txt"] {
        let start = full.find(token).unwrap();
        for position in start..start + token.len() {
            assert_eq!(send(edit, 2507, 8, position as isize), 0, "technical token {token:?} was underlined at byte {position}");
        }
    }
    send(edit, EM_SETSEL, 0, 0);
    send(hwnd, WM_COMMAND, 172, 0);
    let dialog = loop {
        if let Some(dialog) = visible_windows(app.0.id()).into_iter().find(|window| current_window_class(*window) == "RustNotepadSpelling") { break dialog; }
        assert!(Instant::now() < deadline, "spelling dialog did not open");
        thread::sleep(Duration::from_millis(25));
    };
    let read = |id| {
        let control = unsafe { GetDlgItem(dialog, id) };
        let len = send(control, WM_GETTEXTLENGTH, 0, 0) as usize;
        let mut text = vec![0u16; len + 1];
        let count = send(control, WM_GETTEXT, text.len(), text.as_mut_ptr() as isize) as usize;
        String::from_utf16(&text[..count]).unwrap()
    };
    for (index, expected) in ["spelinggg", "senderx", "spelinggg", "senderx"].iter().enumerate() {
        if index > 0 { send(dialog, WM_COMMAND, 506, 0); }
        while read(502) != *expected {
            assert!(Instant::now() < deadline, "expected prose {expected}, got {:?}; status {:?}", read(502), read(508));
            thread::sleep(Duration::from_millis(25));
        }
    }
    send(dialog, WM_COMMAND, IDCANCEL as usize, 0);
    stop(&mut app, &windows);
}

#[test]
#[ntest::timeout(90000)]
fn restored_visible_text_is_checked_when_its_tab_is_active_and_scrolled() {
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::{mouse_event, MOUSEEVENTF_LEFTDOWN, MOUSEEVENTF_LEFTUP};
    #[link(name = "kernel32")]
    unsafe extern "system" { fn ProcessIdToSessionId(pid: u32, session: *mut u32) -> i32; }
    assert_eq!(std::env::var("NR_GUI_TEST").as_deref(), Ok("1"));
    assert_eq!(std::env::var("NR_GUI_BACKGROUND").as_deref(), Ok("1"));
    let mut session_id = 0;
    unsafe { assert_ne!(ProcessIdToSessionId(std::process::id(), &mut session_id), 0); }
    assert_ne!(session_id, 1, "refusing to inject input on the user's desktop");
    let dir = tempfile::tempdir().unwrap();
    let session = dir.path().join("visible-spelling.sqlite");
    let first = format!("🦀 arethe twocomplementary\n{}spelinggg\n", "ordinary text\n".repeat(100));
    let bottom = first.find("spelinggg").unwrap();
    {
        let mut editor = Editor::open(&session).unwrap();
        editor.set_resident_enabled(false).unwrap();
        let window = editor.new_window().unwrap();
        let id = window.id.clone(); let tab = window.tabs[0].id.clone();
        editor.edit(&id, &tab, first.clone(), 0, 0).unwrap();
        let other = editor.add_tab(&id).unwrap().id.clone();
        editor.edit(&id, &other, "senderx and text".into(), 0, 0).unwrap();
        editor.select_tab(&id, &tab).unwrap();
    }
    let mut app = start(&session);
    let windows = wait_for_windows(&mut app, 1);
    let hwnd = windows[0];
    let edit = unsafe { GetDlgItem(hwnd, 201) };
    let mut point = windows_sys::Win32::Foundation::POINT { x: 20, y: 8 };
    thread::sleep(Duration::from_secs(1)); // Allow session restoration to finish before activating the editor.
    unsafe {
        SetForegroundWindow(hwnd);
        assert_ne!(ClientToScreen(edit, &mut point), 0); assert_ne!(SetCursorPos(point.x, point.y), 0);
        mouse_event(MOUSEEVENTF_LEFTDOWN, 0, 0, 0, 0); mouse_event(MOUSEEVENTF_LEFTUP, 0, 0, 0, 0);
    }
    let deadline = Instant::now() + Duration::from_secs(30);
    let wait_mark = |position: usize| {
        while send(edit, 2507, 8, position as isize) == 0 {
            assert!(Instant::now() < deadline, "expected a spelling underline at byte {position}");
            thread::sleep(Duration::from_millis(25));
        }
    };
    wait_mark(first.find("arethe").unwrap());
    wait_mark(first.find("twocomplementary").unwrap());
    assert_eq!(send(edit, 2507, 8, bottom as isize), 0, "offscreen text should not be scanned on activation");
    let tabs = unsafe { GetDlgItem(hwnd, 202) };
    let read = || {
        let len = send(edit, WM_GETTEXTLENGTH, 0, 0) as usize;
        let mut text = vec![0u16; len + 1];
        let count = send(edit, WM_GETTEXT, text.len(), text.as_mut_ptr() as isize) as usize;
        String::from_utf16(&text[..count]).unwrap()
    };
    let select = |x: isize, expected: &str| {
        let mut point = windows_sys::Win32::Foundation::POINT { x: x as i32, y: 12 };
        unsafe {
            assert_ne!(ClientToScreen(tabs, &mut point), 0);
            assert_ne!(SetCursorPos(point.x, point.y), 0);
            mouse_event(MOUSEEVENTF_LEFTDOWN, 0, 0, 0, 0);
            mouse_event(MOUSEEVENTF_LEFTUP, 0, 0, 0, 0);
        }
        while read() != expected {
            assert!(Instant::now() < deadline, "tab did not become active");
            thread::sleep(Duration::from_millis(25));
        }
    };
    select(300, "senderx and text");
    wait_mark(0);
    select(80, &first);
    wait_mark(first.find("arethe").unwrap());
    send(edit, 2168, 0, 100); // SCI_LINESCROLL: move to the bottom of the test document.
    send(edit, WM_MOUSEWHEEL, (-120i16 as u16 as usize) << 16, 0);
    wait_mark(bottom);
    assert_eq!(read(), first, "background checking must not change document text");
    stop(&mut app, &windows);
}

#[test]
#[ntest::timeout(90000)]
fn ctrl_v_checks_pasted_text_in_bounded_background_batches() {
    use windows_sys::Win32::System::{DataExchange::{CloseClipboard, CountClipboardFormats, EmptyClipboard, GetClipboardSequenceNumber, OpenClipboard, SetClipboardData},
        Memory::{GlobalAlloc, GlobalLock, GlobalUnlock, GMEM_MOVEABLE}};
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::{keybd_event, mouse_event, KEYEVENTF_KEYUP, MOUSEEVENTF_LEFTDOWN, MOUSEEVENTF_LEFTUP};
    #[link(name = "kernel32")]
    unsafe extern "system" { fn ProcessIdToSessionId(pid: u32, session: *mut u32) -> i32; }
    assert_eq!(std::env::var("NR_GUI_TEST").as_deref(), Ok("1"));
    assert_eq!(std::env::var("NR_GUI_BACKGROUND").as_deref(), Ok("1"));
    let mut session_id = 0;
    unsafe { assert_ne!(ProcessIdToSessionId(std::process::id(), &mut session_id), 0); }
    assert_ne!(session_id, 1, "refusing to modify the user's desktop clipboard");
    let dir = tempfile::tempdir().unwrap();
    let session = dir.path().join("paste-spelling.sqlite");
    { let mut editor = Editor::open(&session).unwrap(); editor.set_resident_enabled(false).unwrap(); editor.new_window().unwrap(); }
    let mut app = start(&session);
    let windows = wait_for_windows(&mut app, 1);
    let edit = unsafe { GetDlgItem(windows[0], 201) };
    let mut point = windows_sys::Win32::Foundation::POINT { x: 20, y: 8 };
    unsafe {
        assert_ne!(ClientToScreen(edit, &mut point), 0); assert_ne!(SetCursorPos(point.x, point.y), 0);
        mouse_event(MOUSEEVENTF_LEFTDOWN, 0, 0, 0, 0); mouse_event(MOUSEEVENTF_LEFTUP, 0, 0, 0, 0);
    }
    let payload = format!("arethe {} twocomplementary ", "correct ".repeat(2200));
    let data = wide(&payload);
    unsafe {
        assert_ne!(OpenClipboard(edit), 0, "background clipboard is unavailable");
        if CountClipboardFormats() != 0 { CloseClipboard(); panic!("background clipboard is not empty; refusing to overwrite it"); }
        assert_ne!(EmptyClipboard(), 0);
        let memory = GlobalAlloc(GMEM_MOVEABLE, data.len() * std::mem::size_of::<u16>());
        assert!(!memory.is_null());
        let pointer = GlobalLock(memory) as *mut u16;
        assert!(!pointer.is_null());
        std::ptr::copy_nonoverlapping(data.as_ptr(), pointer, data.len());
        GlobalUnlock(memory);
        assert!(!SetClipboardData(13, memory).is_null(), "could not set background CF_UNICODETEXT");
        CloseClipboard();
    }
    struct ClipboardGuard(u32);
    impl Drop for ClipboardGuard {
        fn drop(&mut self) { unsafe {
            if GetClipboardSequenceNumber() == self.0 && OpenClipboard(std::ptr::null_mut()) != 0 {
                EmptyClipboard(); CloseClipboard();
            }
        } }
    }
    let _clipboard = ClipboardGuard(unsafe { GetClipboardSequenceNumber() });
    unsafe {
        keybd_event(0x11, 0, 0, 0); keybd_event(b'V', 0, 0, 0);
        keybd_event(b'V', 0, KEYEVENTF_KEYUP, 0); keybd_event(0x11, 0, KEYEVENTF_KEYUP, 0);
    }
    let deadline = Instant::now() + Duration::from_secs(60);
    let end_word = payload.find("twocomplementary").unwrap();
    while send(edit, WM_GETTEXTLENGTH, 0, 0) as usize != payload.encode_utf16().count() {
        assert!(Instant::now() < deadline, "Ctrl+V did not paste the expected text");
        thread::sleep(Duration::from_millis(25));
    }
    while send(edit, 2507, 8, 0) == 0 || send(edit, 2507, 8, end_word as isize) == 0 {
        assert!(Instant::now() < deadline, "pasted errors were not underlined in both the offscreen and visible batches");
        thread::sleep(Duration::from_millis(50));
    }
    assert_ne!(send(edit, EM_UNDO, 0, 0), 0, "paste remains undoable");
    assert_eq!(send(edit, WM_GETTEXTLENGTH, 0, 0), 0);
    stop(&mut app, &windows);
}

#[test]
#[ntest::timeout(90000)]
fn hovering_a_misspelling_offers_a_clickable_undoable_correction() {
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::{mouse_event, MOUSEEVENTF_LEFTDOWN, MOUSEEVENTF_LEFTUP};
    assert_eq!(std::env::var("NR_GUI_TEST").as_deref(), Ok("1"));
    assert_eq!(std::env::var("NR_GUI_BACKGROUND").as_deref(), Ok("1"), "this test moves the background desktop pointer");
    let suggestion = rust_notepad::spellcheck::suggestions("en-US", "senderx").unwrap().into_iter().next().unwrap();
    for (input, suggestion) in [("senderx ", suggestion), ("manu alcommercial ", "manual commercial".to_owned())] {
    let dir = tempfile::tempdir().unwrap();
    let session = dir.path().join("spelling-tip.sqlite");
    {
        let mut editor = Editor::open(&session).unwrap();
        editor.set_resident_enabled(false).unwrap();
        let window = editor.new_window().unwrap();
        let id = window.id.clone(); let tab = window.tabs[0].id.clone();
        editor.edit(&id, &tab, "🦀 ".into(), 0, 0).unwrap();
    }
    let mut app = start(&session);
    let windows = wait_for_windows(&mut app, 1);
    let edit = unsafe { GetDlgItem(windows[0], 201) };
    thread::sleep(Duration::from_secs(1));
    unsafe {
        let mut point = windows_sys::Win32::Foundation::POINT { x: 5, y: 6 };
        assert_ne!(ClientToScreen(edit, &mut point), 0);
        assert_ne!(SetCursorPos(point.x, point.y), 0);
        mouse_event(MOUSEEVENTF_LEFTDOWN, 0, 0, 0, 0);
        mouse_event(MOUSEEVENTF_LEFTUP, 0, 0, 0, 0);
    }
    let end = send(edit, WM_GETTEXTLENGTH, 0, 0);
    send(edit, EM_SETSEL, end as usize, end);
    for ch in input.chars() { send(edit, WM_CHAR, ch as usize, 0); }
    let deadline = Instant::now() + Duration::from_secs(30);
    while send(edit, 2507, 8, 5) == 0 {
        assert!(Instant::now() < deadline, "the test word was not underlined");
        thread::sleep(Duration::from_millis(25));
    }
    let x = send(edit, 2164, 0, 5) as i32 + 5; // SCI_POINTXFROMPOSITION
    let y = send(edit, 2165, 0, 5) as i32 + 6; // SCI_POINTYFROMPOSITION
    let mut point = windows_sys::Win32::Foundation::POINT { x, y };
    unsafe { assert_ne!(ClientToScreen(edit, &mut point), 0); assert_ne!(SetCursorPos(point.x, point.y), 0); }
    send(edit, WM_MOUSEMOVE, 0, ((y as isize) << 16) | x as isize);
    let calltip = loop {
        if let Some(window) = visible_windows(app.0.id()).into_iter().find(|window| {
            let mut class = [0u16; 64];
            let n = unsafe { GetClassNameW(*window, class.as_mut_ptr(), class.len() as i32) } as usize;
            String::from_utf16_lossy(&class[..n]) == "CallTip"
        }) { break window; }
        assert!(Instant::now() < deadline, "hovering did not show the spelling suggestion");
        thread::sleep(Duration::from_millis(25));
    };
    let mut rect = unsafe { std::mem::zeroed() };
    unsafe { assert_ne!(GetWindowRect(calltip, &mut rect), 0); assert_ne!(SetCursorPos(rect.left + 10, rect.top + 5), 0); }
    send(calltip, WM_LBUTTONDOWN, 1, (5 << 16) | 10);
    let read = || {
        let len = send(edit, WM_GETTEXTLENGTH, 0, 0) as usize;
        let mut text = vec![0u16; len + 1];
        let count = send(edit, WM_GETTEXT, text.len(), text.as_mut_ptr() as isize) as usize;
        String::from_utf16(&text[..count]).unwrap()
    };
    assert_eq!(read(), format!("🦀 {suggestion} "));
    assert_ne!(send(edit, EM_UNDO, 0, 0), 0);
    assert_eq!(read(), format!("🦀 {input}"));
    assert_ne!(send(edit, 2507, 8, 5), 0, "undo should restore the misspelling underline");
    stop(&mut app, &windows);
    }
}

#[test]
#[ntest::timeout(90000)]
fn spelling_context_menu_offers_split_word_and_provider_suggestions() {
    use windows::{core::Interface, Win32::{Foundation::HWND as AutomationHwnd,
        System::{Com::{CoInitializeEx, CoUninitialize, COINIT_MULTITHREADED}, Variant::VARIANT},
        UI::Accessibility::{AccessibleObjectFromWindow, IAccessible}}};
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::{mouse_event, MOUSEEVENTF_LEFTDOWN, MOUSEEVENTF_LEFTUP, MOUSEEVENTF_RIGHTDOWN, MOUSEEVENTF_RIGHTUP};
    #[link(name = "kernel32")]
    unsafe extern "system" { fn ProcessIdToSessionId(pid: u32, session: *mut u32) -> i32; }
    assert_eq!(std::env::var("NR_GUI_TEST").as_deref(), Ok("1"));
    assert_eq!(std::env::var("NR_GUI_BACKGROUND").as_deref(), Ok("1"), "this test moves the background desktop pointer");
    let mut session_id = 0;
    unsafe { assert_ne!(ProcessIdToSessionId(std::process::id(), &mut session_id), 0); }
    assert_ne!(session_id, 1, "refusing to inject input on the user's desktop");
    for (input, expected) in [("founda tion ", "foundation"), ("manu alcommercial ", "manual commercial")] {
    let provider_choices = rust_notepad::spellcheck::suggestions("en-US", input.split_whitespace().next().unwrap()).unwrap();
    assert!(!provider_choices.is_empty(), "the Windows provider must supply a normal suggestion");
    let dir = tempfile::tempdir().unwrap();
    let session = dir.path().join("spelling-context.sqlite");
    {
        let mut editor = Editor::open(&session).unwrap();
        editor.set_resident_enabled(false).unwrap();
        let window = editor.new_window().unwrap();
        let id = window.id.clone(); let tab = window.tabs[0].id.clone();
        editor.edit(&id, &tab, "🦀 --".into(), 0, 0).unwrap();
    }
    let mut app = start(&session);
    let windows = wait_for_windows(&mut app, 1);
    let edit = unsafe { GetDlgItem(windows[0], 201) };
    thread::sleep(Duration::from_secs(1));
    unsafe {
        let mut point = windows_sys::Win32::Foundation::POINT { x: 5, y: 6 };
        assert_ne!(ClientToScreen(edit, &mut point), 0);
        assert_ne!(SetCursorPos(point.x, point.y), 0);
        mouse_event(MOUSEEVENTF_LEFTDOWN, 0, 0, 0, 0);
        mouse_event(MOUSEEVENTF_LEFTUP, 0, 0, 0, 0);
    }
    let end = send(edit, WM_GETTEXTLENGTH, 0, 0);
    send(edit, EM_SETSEL, end as usize, end);
    for ch in input.chars() { send(edit, WM_CHAR, ch as usize, 0); }
    let deadline = Instant::now() + Duration::from_secs(30);
    while send(edit, 2507, 8, 7) == 0 {
        assert!(Instant::now() < deadline, "the test word was not underlined");
        thread::sleep(Duration::from_millis(25));
    }
    let x = send(edit, 2164, 0, 7) as i32 + 5;
    let y = send(edit, 2165, 0, 7) as i32 + 6;
    let mut point = windows_sys::Win32::Foundation::POINT { x, y };
    unsafe {
        assert_ne!(ClientToScreen(edit, &mut point), 0);
        assert_ne!(SetCursorPos(point.x, point.y), 0);
        mouse_event(MOUSEEVENTF_RIGHTDOWN, 0, 0, 0, 0);
        mouse_event(MOUSEEVENTF_RIGHTUP, 0, 0, 0, 0);
    }
    let popup = loop {
        if let Some(window) = visible_windows(app.0.id()).into_iter().find(|window| {
            let mut class = [0u16; 64];
            let n = unsafe { GetClassNameW(*window, class.as_mut_ptr(), class.len() as i32) } as usize;
            String::from_utf16_lossy(&class[..n]) == "#32768"
        }) { break window; }
        assert!(Instant::now() < deadline, "spelling context menu did not appear");
        thread::sleep(Duration::from_millis(25));
    };
    unsafe {
        CoInitializeEx(None, COINIT_MULTITHREADED).ok().unwrap();
        let mut raw = std::ptr::null_mut();
        AccessibleObjectFromWindow(AutomationHwnd(popup), (-4i32) as u32, &IAccessible::IID, &mut raw).unwrap();
        let accessible = IAccessible::from_raw(raw);
        let count = accessible.accChildCount().unwrap();
        let names: Vec<(i32, String)> = (1..=count).filter_map(|index| accessible.get_accName(&VARIANT::from(index)).ok().map(|name| (index, name.to_string()))).collect();
        assert!(names.iter().any(|(_, name)| name == expected), "missing contextual suggestion: {names:?}");
        assert!(names.iter().any(|(_, name)| provider_choices.contains(name)), "missing Windows provider suggestion: {names:?}");
        assert!(names.iter().any(|(_, name)| name == "Add to Windows dictionary"), "missing dictionary action: {names:?}");
        assert!(names.iter().any(|(_, name)| name.contains("Undo")), "the usual editing commands must remain available: {names:?}");
        let index = names.iter().find(|(_, name)| name == expected).unwrap().0;
        accessible.accDoDefaultAction(&VARIANT::from(index)).unwrap();
        drop(accessible);
        CoUninitialize();
    }
    let read = || {
        let len = send(edit, WM_GETTEXTLENGTH, 0, 0) as usize;
        let mut text = vec![0u16; len + 1];
        let count = send(edit, WM_GETTEXT, text.len(), text.as_mut_ptr() as isize) as usize;
        String::from_utf16(&text[..count]).unwrap()
    };
    while read() != format!("🦀 --{expected} ") {
        assert!(Instant::now() < deadline, "the selected correction was not applied: {:?}", read());
        thread::sleep(Duration::from_millis(25));
    }
    assert_ne!(send(edit, EM_UNDO, 0, 0), 0);
    assert_eq!(read(), format!("🦀 --{input}"));
    assert_ne!(send(edit, 2507, 8, 7), 0, "undo should restore the original spelling marker");
    stop(&mut app, &windows);
    }
}

#[test]
#[ntest::timeout(90000)]
fn spelling_context_menu_adds_word_to_windows_dictionary() {
    use windows::{core::Interface, Win32::{Foundation::HWND as AutomationHwnd,
        System::{Com::{CoInitializeEx, CoUninitialize, COINIT_MULTITHREADED}, Variant::VARIANT},
        UI::Accessibility::{AccessibleObjectFromWindow, IAccessible}}};
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::{mouse_event, MOUSEEVENTF_LEFTDOWN, MOUSEEVENTF_LEFTUP, MOUSEEVENTF_RIGHTDOWN, MOUSEEVENTF_RIGHTUP};
    #[link(name = "kernel32")]
    unsafe extern "system" { fn ProcessIdToSessionId(pid: u32, session: *mut u32) -> i32; }
    assert_eq!(std::env::var("NR_GUI_TEST").as_deref(), Ok("1"));
    assert_eq!(std::env::var("NR_GUI_BACKGROUND").as_deref(), Ok("1"));
    assert_eq!(std::env::var("NR_DICTIONARY_TEST").as_deref(), Ok("1"));
    let mut session_id = 0;
    unsafe { assert_ne!(ProcessIdToSessionId(std::process::id(), &mut session_id), 0); }
    assert_ne!(session_id, 1, "refusing to inject input on the user's desktop");
    let number = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos();
    let suffix: String = (0..24).map(|shift| (b'a' + ((number >> (shift * 4)) & 15) as u8) as char).collect();
    let word = format!("nrcontexttest{suffix}");
    let flagged = || rust_notepad::spellcheck::check("en-US", &word).unwrap().iter().any(|issue| issue.start == 0 && issue.length as usize == word.len());
    assert!(flagged(), "the test word must not already exist in the dictionary");
    struct Cleanup(String);
    impl Drop for Cleanup {
        fn drop(&mut self) {
            if let Err(error) = rust_notepad::spellcheck::remove_from_dictionary("en-US", &self.0) {
                eprintln!("Could not remove the temporary dictionary entry: {error}");
            }
        }
    }
    let cleanup = Cleanup(word.clone());
    let dir = tempfile::tempdir().unwrap();
    let session = dir.path().join("context-dictionary.sqlite");
    {
        let mut editor = Editor::open(&session).unwrap();
        editor.set_resident_enabled(false).unwrap();
        let window = editor.new_window().unwrap();
        let id = window.id.clone(); let tab = window.tabs[0].id.clone();
        editor.edit(&id, &tab, word.clone(), 0, 0).unwrap();
    }
    let mut app = start(&session);
    let windows = wait_for_windows(&mut app, 1);
    let edit = unsafe { GetDlgItem(windows[0], 201) };
    thread::sleep(Duration::from_secs(1));
    unsafe {
        SetForegroundWindow(windows[0]);
        let mut point = windows_sys::Win32::Foundation::POINT { x: 5, y: 6 };
        assert_ne!(ClientToScreen(edit, &mut point), 0);
        assert_ne!(SetCursorPos(point.x, point.y), 0);
        mouse_event(MOUSEEVENTF_LEFTDOWN, 0, 0, 0, 0);
        mouse_event(MOUSEEVENTF_LEFTUP, 0, 0, 0, 0);
    }
    send(edit, EM_SETSEL, word.len(), word.len() as isize);
    send(edit, WM_CHAR, ' ' as usize, 0);
    let deadline = Instant::now() + Duration::from_secs(30);
    while send(edit, 2507, 8, 0) == 0 {
        assert!(Instant::now() < deadline, "test word was not underlined");
        thread::sleep(Duration::from_millis(25));
    }
    let x = send(edit, 2164, 0, 0) as i32 + 5;
    let y = send(edit, 2165, 0, 0) as i32 + 6;
    let mut point = windows_sys::Win32::Foundation::POINT { x, y };
    unsafe {
        assert_ne!(ClientToScreen(edit, &mut point), 0);
        assert_ne!(SetCursorPos(point.x, point.y), 0);
        mouse_event(MOUSEEVENTF_RIGHTDOWN, 0, 0, 0, 0);
        mouse_event(MOUSEEVENTF_RIGHTUP, 0, 0, 0, 0);
    }
    let popup = loop {
        if let Some(window) = visible_windows(app.0.id()).into_iter().find(|window| {
            let mut class = [0u16; 64];
            let n = unsafe { GetClassNameW(*window, class.as_mut_ptr(), class.len() as i32) } as usize;
            String::from_utf16_lossy(&class[..n]) == "#32768"
        }) { break window; }
        assert!(Instant::now() < deadline, "spelling context menu did not appear");
        thread::sleep(Duration::from_millis(25));
    };
    unsafe {
        CoInitializeEx(None, COINIT_MULTITHREADED).ok().unwrap();
        let mut raw = std::ptr::null_mut();
        AccessibleObjectFromWindow(AutomationHwnd(popup), (-4i32) as u32, &IAccessible::IID, &mut raw).unwrap();
        let accessible = IAccessible::from_raw(raw);
        let index = (1..=accessible.accChildCount().unwrap())
            .find(|index| accessible.get_accName(&VARIANT::from(*index)).ok().is_some_and(|name| name.to_string() == "Add to Windows dictionary"))
            .expect("dictionary action is missing");
        accessible.accDoDefaultAction(&VARIANT::from(index)).unwrap();
        drop(accessible); CoUninitialize();
    }
    while flagged() || send(edit, 2507, 8, 0) != 0 {
        assert!(Instant::now() < deadline, "word was not added or its underline remained");
        thread::sleep(Duration::from_millis(50));
    }
    assert_eq!(send(edit, WM_GETTEXTLENGTH, 0, 0), (word.len() + 1) as isize, "dictionary action must not edit text");
    stop(&mut app, &windows);
    rust_notepad::spellcheck::remove_from_dictionary("en-US", &word).expect("could not remove temporary dictionary entry");
    std::mem::forget(cleanup);
    assert!(flagged(), "temporary dictionary entry was not removed");
}

#[test]
#[ntest::timeout(90000)]
fn spelling_dialog_navigates_next_and_previous_across_document_boundaries() {
    assert_eq!(std::env::var("NR_GUI_TEST").as_deref(), Ok("1"));
    let dir = tempfile::tempdir().unwrap();
    let session = dir.path().join("spelling-navigation.sqlite");
    {
        let mut editor = Editor::open(&session).unwrap();
        editor.set_resident_enabled(false).unwrap();
        let window = editor.new_window().unwrap();
        let id = window.id.clone(); let tab = window.tabs[0].id.clone();
        editor.edit(&id, &tab, "senderx and spelinggg".into(), 0, 0).unwrap();
    }
    let mut app = start(&session);
    let windows = wait_for_windows(&mut app, 1);
    send(windows[0], WM_COMMAND, 172, 0);
    let deadline = Instant::now() + Duration::from_secs(30);
    let dialog = loop {
        if let Some(dialog) = visible_windows(app.0.id()).into_iter().find(|window| {
            let mut class = [0u16; 64];
            let n = unsafe { GetClassNameW(*window, class.as_mut_ptr(), class.len() as i32) } as usize;
            String::from_utf16_lossy(&class[..n]) == "RustNotepadSpelling"
        }) { break dialog; }
        assert!(Instant::now() < deadline, "spelling dialog did not open");
        thread::sleep(Duration::from_millis(25));
    };
    let read = |id| {
        let control = unsafe { GetDlgItem(dialog, id) };
        let len = send(control, WM_GETTEXTLENGTH, 0, 0) as usize;
        let mut text = vec![0u16; len + 1];
        let count = send(control, WM_GETTEXT, text.len(), text.as_mut_ptr() as isize) as usize;
        String::from_utf16(&text[..count]).unwrap()
    };
    let wait_for = |id, expected: &str| {
        while !read(id).contains(expected) {
            assert!(Instant::now() < deadline, "expected {expected}, got word {:?} and status {:?}", read(502), read(508));
            thread::sleep(Duration::from_millis(25));
        }
    };
    wait_for(502, "senderx");
    send(dialog, WM_COMMAND, 506, 0); // Next
    wait_for(502, "spelinggg");
    send(dialog, WM_COMMAND, 512, 0); // Previous
    wait_for(502, "senderx");
    send(dialog, WM_COMMAND, 506, 0);
    wait_for(502, "spelinggg");
    send(dialog, WM_COMMAND, 506, 0);
    wait_for(508, "No more spelling issues");
    send(dialog, WM_COMMAND, 512, 0);
    wait_for(502, "spelinggg");
    send(dialog, WM_COMMAND, IDCANCEL as usize, 0);
    stop(&mut app, &windows);
}

#[test]
#[ntest::timeout(90000)]
fn spelling_dialog_automatically_finds_and_corrects_the_reported_word() {
    assert_eq!(std::env::var("NR_GUI_TEST").as_deref(), Ok("1"));
    let dir = tempfile::tempdir().unwrap();
    let session = dir.path().join("spelling-auto.sqlite");
    {
        let mut editor = Editor::open(&session).unwrap();
        let window = editor.new_window().unwrap();
        let id = window.id.clone(); let tab = window.tabs[0].id.clone();
        editor.edit(&id, &tab, "🦀 Prodiction".into(), 0, 0).unwrap();
    }
    let mut app = start(&session);
    let windows = wait_for_windows(&mut app, 1);
    let hwnd = windows[0];
    let edit = unsafe { GetDlgItem(hwnd, 201) };
    send(hwnd, WM_COMMAND, 172, 0);
    let deadline = Instant::now() + Duration::from_secs(30);
    let dialog = loop {
        if let Some(dialog) = visible_windows(app.0.id()).into_iter().find(|window| {
            let mut class = [0u16; 64];
            let n = unsafe { GetClassNameW(*window, class.as_mut_ptr(), class.len() as i32) } as usize;
            String::from_utf16_lossy(&class[..n]) == "RustNotepadSpelling"
        }) { break dialog; }
        assert!(Instant::now() < deadline, "spelling dialog did not open");
        thread::sleep(Duration::from_millis(25));
    };
    let control = |id| unsafe { GetDlgItem(dialog, id) };
    let read = |window: HWND| {
        let length = send(window, WM_GETTEXTLENGTH, 0, 0) as usize;
        let mut text = vec![0u16; length + 1];
        let n = send(window, WM_GETTEXT, text.len(), text.as_mut_ptr() as isize) as usize;
        String::from_utf16(&text[..n]).unwrap()
    };
    assert_eq!(read(control(501)), "en-US", "this runtime case requires the en-US default locale");
    while read(control(502)) != "Prodiction" {
        assert!(Instant::now() < deadline, "opening the dialog did not check the word: {}", read(control(508)));
        thread::sleep(Duration::from_millis(25));
    }
    assert!(send(control(503), LB_GETCOUNT, 0, 0) > 0, "Windows should supply suggestions");
    assert_eq!(send(edit, EM_GETSEL, 0, 0), (13 << 16) | 3, "the misspelling should be selected using UTF-16 offsets");
    send(control(504), WM_SETTEXT, 0, wide("Prediction").as_ptr() as isize);
    send(dialog, WM_COMMAND, 507, 0);
    assert_eq!(read(edit), "🦀 Prediction");
    assert_ne!(send(edit, EM_UNDO, 0, 0), 0);
    assert_eq!(read(edit), "🦀 Prodiction");
    send(dialog, WM_COMMAND, IDCANCEL as usize, 0);
    stop(&mut app, &windows);
}

#[test]
#[ntest::timeout(90000)]
fn native_spelling_dialog_checks_replaces_and_undoes_without_overwriting_stale_text() {
    assert_eq!(std::env::var("NR_GUI_TEST").as_deref(), Ok("1"));
    let dir = tempfile::tempdir().unwrap();
    let session = dir.path().join("spelling.sqlite");
    {
        let mut editor = Editor::open(&session).unwrap();
        let window = editor.new_window().unwrap();
        let id = window.id.clone(); let tab = window.tabs[0].id.clone();
        editor.edit(&id, &tab, "🦀 spelinggg".into(), 0, 0).unwrap();
    }
    let mut app = start(&session);
    let windows = wait_for_windows(&mut app, 1);
    let hwnd = windows[0];
    let edit = unsafe { GetDlgItem(hwnd, 201) };
    send(hwnd, WM_COMMAND, 172, 0);
    let deadline = Instant::now() + Duration::from_secs(30);
    let dialog = loop {
        if let Some(dialog) = visible_windows(app.0.id()).into_iter().find(|window| {
            let mut class = [0u16; 64];
            let n = unsafe { GetClassNameW(*window, class.as_mut_ptr(), class.len() as i32) } as usize;
            String::from_utf16_lossy(&class[..n]) == "RustNotepadSpelling"
        }) { break dialog; }
        assert!(Instant::now() < deadline, "spelling dialog did not open");
        thread::sleep(Duration::from_millis(25));
    };
    let control = |id| unsafe { GetDlgItem(dialog, id) };
    let read = |window: HWND| {
        let length = send(window, WM_GETTEXTLENGTH, 0, 0) as usize;
        let mut text = vec![0u16; length + 1];
        let n = send(window, WM_GETTEXT, text.len(), text.as_mut_ptr() as isize) as usize;
        String::from_utf16(&text[..n]).unwrap()
    };
    while read(control(508)).contains("Checking spelling") {
        assert!(Instant::now() < deadline, "initial spelling check did not finish");
        thread::sleep(Duration::from_millis(25));
    }
    for (command, color) in [(151, 0x00251f1c), (152, 0x0059534e), (150, 0x00ece7e3)] {
        send(hwnd, WM_COMMAND, command, 0);
        loop {
            let dc = unsafe { GetDC(dialog) };
            assert!(!dc.is_null());
            let actual = unsafe { GetPixel(dc, 5, 5) };
            unsafe { ReleaseDC(dialog, dc); }
            if actual == color { break; }
            assert!(Instant::now() < deadline, "spelling dialog did not apply theme {command}: {actual:#x}");
            thread::sleep(Duration::from_millis(25));
        }
    }
    send(control(501), WM_SETTEXT, 0, wide("zxx-ZZ").as_ptr() as isize);
    send(dialog, WM_COMMAND, 505, 0);
    loop {
        if read(control(508)).contains("no spelling provider") { break; }
        assert!(Instant::now() < deadline, "unsupported language was not reported: {}", read(control(508)));
        thread::sleep(Duration::from_millis(25));
    }
    send(control(501), WM_SETTEXT, 0, wide("en-US").as_ptr() as isize);
    let end = send(edit, WM_GETTEXTLENGTH, 0, 0);
    send(edit, EM_SETSEL, end as usize, end);
    let check = || {
        send(dialog, WM_COMMAND, 505, 0);
        loop {
            if read(control(502)) == "spelinggg" { break; }
            assert!(Instant::now() < deadline, "spelling check failed: {}", read(control(508)));
            thread::sleep(Duration::from_millis(25));
        }
        assert!(send(control(503), LB_GETCOUNT, 0, 0) > 0, "Windows should supply suggestions");
    };
    check();
    send(dialog, WM_COMMAND, 506, 0);
    loop {
        if read(control(508)).contains("No more spelling issues") { break; }
        assert!(Instant::now() < deadline, "skipping did not advance: {}", read(control(508)));
        thread::sleep(Duration::from_millis(25));
    }
    send(edit, EM_SETSEL, 0, 0);
    check();
    send(control(503), LB_SETCURSEL, 0, 0);
    send(dialog, WM_COMMAND, (LBN_SELCHANGE as usize) << 16 | 503, control(503) as isize);
    assert!(!read(control(504)).is_empty(), "selecting a suggestion should fill the replacement");
    send(edit, EM_SETSEL, 0, 0);
    send(edit, WM_CHAR, '!' as usize, 0);
    send(control(504), WM_SETTEXT, 0, wide("spelling").as_ptr() as isize);
    send(dialog, WM_COMMAND, 507, 0);
    assert_eq!(read(edit), "!🦀 spelinggg");
    assert!(read(control(508)).contains("changed"));
    assert_ne!(send(edit, EM_UNDO, 0, 0), 0);
    send(edit, EM_SETSEL, 0, 0);
    check();
    send(control(504), WM_SETTEXT, 0, wide("spelling").as_ptr() as isize);
    send(dialog, WM_COMMAND, 507, 0);
    assert_eq!(read(edit), "🦀 spelling");
    assert_ne!(send(edit, EM_UNDO, 0, 0), 0);
    assert_eq!(read(edit), "🦀 spelinggg");
    send(hwnd, WM_COMMAND, 148, 0);
    assert_eq!(read(edit), "🦀 spelling");
    send(dialog, WM_COMMAND, 505, 0);
    send(dialog, WM_COMMAND, IDCANCEL as usize, 0);
    let end = send(edit, WM_GETTEXTLENGTH, 0, 0);
    send(edit, EM_SETSEL, end as usize, end);
    send(edit, WM_CHAR, '!' as usize, 0);
    assert_eq!(read(edit), "🦀 spelling!");
    stop(&mut app, &windows);
    let mut app = start(&session);
    let windows = wait_for_windows(&mut app, 1);
    assert_eq!(read(unsafe { GetDlgItem(windows[0], 201) }), "🦀 spelling!");
    stop(&mut app, &windows);
}

#[test]
#[ntest::timeout(90000)]
fn dragging_tabs_reorders_them_without_losing_text_selection_or_undo() {
    assert_eq!(std::env::var("NR_GUI_TEST").as_deref(), Ok("1"));
    let dir = tempfile::tempdir().unwrap();
    let session = dir.path().join("drag.sqlite");
    let first_id;
    {
        let mut editor = Editor::open(&session).unwrap();
        let window = editor.new_window().unwrap();
        let id = window.id.clone(); first_id = window.tabs[0].id.clone();
        editor.edit(&id, &first_id, "first 🦀".into(), 0, 0).unwrap();
        let second = editor.add_tab(&id).unwrap().id.clone();
        editor.edit(&id, &second, "second".into(), 0, 0).unwrap();
        let third = editor.add_tab(&id).unwrap().id.clone();
        editor.edit(&id, &third, "third".into(), 0, 0).unwrap();
        editor.select_tab(&id, &first_id).unwrap();
    }
    let mut app = start(&session);
    let windows = wait_for_windows(&mut app, 1);
    let hwnd = windows[0];
    let edit = unsafe { GetDlgItem(hwnd, 201) };
    let tabs = unsafe { GetDlgItem(hwnd, 202) };
    let read = |window: HWND| {
        let mut text = [0u16; 64];
        let n = send(window, WM_GETTEXT, text.len(), text.as_mut_ptr() as isize) as usize;
        String::from_utf16(&text[..n]).unwrap()
    };
    let end = send(edit, WM_GETTEXTLENGTH, 0, 0);
    send(edit, EM_SETSEL, end as usize, end);
    send(edit, WM_CHAR, 'X' as usize, 0);
    assert_eq!(read(edit), "first 🦀X");
    let first = (10isize << 16) | 10;
    let third = (10isize << 16) | 490;
    send(tabs, WM_LBUTTONDOWN, 1, first);
    send(tabs, WM_MOUSEMOVE, 1, third);
    send(tabs, WM_LBUTTONUP, 0, third);
    assert_eq!(send(tabs, TCM_GETCURSEL, 0, 0), 2);
    assert_eq!(read(edit), "first 🦀X");
    assert_ne!(send(edit, EM_UNDO, 0, 0), 0);
    assert_eq!(read(edit), "first 🦀");
    send(hwnd, WM_COMMAND, 148, 0);
    assert_eq!(read(edit), "first 🦀X");
    stop(&mut app, &windows);
    let restored = Editor::open(&session).unwrap();
    assert_eq!(restored.windows()[0].tabs.iter().map(|tab| tab.text.as_str()).collect::<Vec<_>>(), vec!["second", "third", "first 🦀X"]);
    assert_eq!(restored.windows()[0].tabs[restored.windows()[0].active_tab].id, first_id);
    drop(restored);
    let mut app = start(&session);
    let windows = wait_for_windows(&mut app, 1);
    assert_eq!(read(unsafe { GetDlgItem(windows[0], 201) }), "first 🦀X");
    stop(&mut app, &windows);
}

#[test]
#[ntest::timeout(90000)]
fn dragging_selected_tab_into_editor_detaches_and_preserves_unsaved_text() {
    assert_eq!(std::env::var("NR_GUI_TEST").as_deref(), Ok("1"));
    let dir = tempfile::tempdir().unwrap();
    let session = dir.path().join("detach-inside.sqlite");
    {
        let mut editor = Editor::open(&session).unwrap();
        let window = editor.new_window().unwrap();
        let id = window.id.clone(); let first = window.tabs[0].id.clone();
        editor.edit(&id, &first, "first".into(), 0, 0).unwrap();
        let second = editor.add_tab(&id).unwrap().id.clone();
        editor.edit(&id, &second, "second 🦀".into(), 0, 0).unwrap();
    }
    let mut app = start(&session);
    let windows = wait_for_windows(&mut app, 1);
    let source = windows[0];
    unsafe { ShowWindow(source, SW_MAXIMIZE); }
    let tabs = unsafe { GetDlgItem(source, 202) };
    let edit = unsafe { GetDlgItem(source, 201) };
    let read = |window: HWND| {
        let mut text = [0u16; 64];
        let n = send(window, WM_GETTEXT, text.len(), text.as_mut_ptr() as isize) as usize;
        String::from_utf16(&text[..n]).unwrap()
    };
    let end = send(edit, WM_GETTEXTLENGTH, 0, 0);
    send(edit, EM_SETSEL, end as usize, end);
    send(edit, WM_CHAR, 'X' as usize, 0);
    let selected = (10isize << 16) | 300;
    let empty_strip = (10isize << 16) | 700;
    send(tabs, WM_LBUTTONDOWN, 1, selected);
    send(tabs, WM_MOUSEMOVE, 1, empty_strip);
    send(tabs, WM_LBUTTONUP, 0, empty_strip);
    assert_eq!(visible_windows(app.0.id()).len(), 1, "a drop in the empty tab strip must not detach");
    assert_eq!(send(tabs, TCM_GETITEMCOUNT, 0, 0), 2);
    let drop_in_editor = (140isize << 16) | 310;
    let mut point = windows_sys::Win32::Foundation::POINT { x: 310, y: 140 };
    let mut outer = unsafe { std::mem::zeroed() };
    assert_ne!(unsafe { ClientToScreen(tabs, &mut point) }, 0);
    assert_ne!(unsafe { GetWindowRect(source, &mut outer) }, 0);
    assert!(point.x >= outer.left && point.x < outer.right && point.y >= outer.top && point.y < outer.bottom);
    send(tabs, WM_LBUTTONDOWN, 1, selected);
    send(tabs, WM_MOUSEMOVE, 1, drop_in_editor);
    send(tabs, WM_LBUTTONUP, 0, drop_in_editor);
    let windows = wait_for_windows(&mut app, 2);
    let detached = *windows.iter().find(|window| **window != source).unwrap();
    let detached_edit = unsafe { GetDlgItem(detached, 201) };
    assert_eq!(send(tabs, TCM_GETITEMCOUNT, 0, 0), 1);
    assert_eq!(read(edit), "first");
    assert_eq!(read(detached_edit), "second 🦀X");
    assert_ne!(send(detached_edit, EM_UNDO, 0, 0), 0);
    assert_eq!(read(detached_edit), "second 🦀");
    send(detached, WM_COMMAND, 148, 0);
    assert_eq!(read(detached_edit), "second 🦀X");
    stop(&mut app, &windows);
    let mut app = start(&session);
    let windows = wait_for_windows(&mut app, 2);
    let contents: HashSet<_> = windows.iter().map(|window| read(unsafe { GetDlgItem(*window, 201) })).collect();
    assert_eq!(contents, HashSet::from(["first".into(), "second 🦀X".into()]));
    stop(&mut app, &windows);
}

#[test]
#[ntest::timeout(90000)]
fn dragging_tab_out_creates_window_and_preserves_undo_and_recovery() {
    assert_eq!(std::env::var("NR_GUI_TEST").as_deref(), Ok("1"));
    let dir = tempfile::tempdir().unwrap();
    let session = dir.path().join("detach.sqlite");
    let first_id;
    {
        let mut editor = Editor::open(&session).unwrap();
        let window = editor.new_window().unwrap();
        let id = window.id.clone(); first_id = window.tabs[0].id.clone();
        editor.edit(&id, &first_id, "first 🦀".into(), 0, 0).unwrap();
        let second = editor.add_tab(&id).unwrap().id.clone();
        editor.edit(&id, &second, "second".into(), 0, 0).unwrap();
        let third = editor.add_tab(&id).unwrap().id.clone();
        editor.edit(&id, &third, "third".into(), 0, 0).unwrap();
        editor.select_tab(&id, &first_id).unwrap();
    }
    let mut app = start(&session);
    let windows = wait_for_windows(&mut app, 1);
    let source = windows[0];
    let edit = unsafe { GetDlgItem(source, 201) };
    let tabs = unsafe { GetDlgItem(source, 202) };
    let read = |window: HWND| {
        let mut text = [0u16; 64];
        let n = send(window, WM_GETTEXT, text.len(), text.as_mut_ptr() as isize) as usize;
        String::from_utf16(&text[..n]).unwrap()
    };
    let end = send(edit, WM_GETTEXTLENGTH, 0, 0);
    send(edit, EM_SETSEL, end as usize, end);
    send(edit, WM_CHAR, 'X' as usize, 0);
    let first = (10isize << 16) | 10;
    let outside = (10isize << 16) | 1100;
    send(tabs, WM_LBUTTONDOWN, 1, first);
    send(tabs, WM_MOUSEMOVE, 1, outside);
    send(tabs, WM_LBUTTONUP, 0, outside);
    let windows = wait_for_windows(&mut app, 2);
    let detached = *windows.iter().find(|window| **window != source).unwrap();
    let detached_edit = unsafe { GetDlgItem(detached, 201) };
    assert_eq!(send(tabs, TCM_GETITEMCOUNT, 0, 0), 2);
    assert_eq!(send(unsafe { GetDlgItem(detached, 202) }, TCM_GETITEMCOUNT, 0, 0), 1);
    assert_eq!(read(detached_edit), "first 🦀X");
    assert_ne!(send(detached_edit, EM_UNDO, 0, 0), 0);
    assert_eq!(read(detached_edit), "first 🦀");
    send(detached, WM_COMMAND, 148, 0);
    assert_eq!(read(detached_edit), "first 🦀X");
    stop(&mut app, &windows);
    let restored = Editor::open(&session).unwrap();
    assert_eq!(restored.windows().len(), 2);
    let moved = restored.windows().iter().find(|window| window.tabs.iter().any(|tab| tab.id == first_id)).unwrap();
    assert_eq!(moved.tabs.len(), 1);
    assert_eq!(moved.tabs[0].text, "first 🦀X");
    let remaining = restored.windows().iter().find(|window| window.tabs.len() == 2).unwrap();
    assert_eq!(remaining.tabs.iter().map(|tab| tab.text.as_str()).collect::<Vec<_>>(), vec!["second", "third"]);
    drop(restored);
    let mut app = start(&session);
    let windows = wait_for_windows(&mut app, 2);
    let contents: HashSet<_> = windows.iter().map(|window| read(unsafe { GetDlgItem(*window, 201) })).collect();
    assert!(contents.contains("first 🦀X"));
    assert!(contents.contains("second") || contents.contains("third"));
    stop(&mut app, &windows);
}

#[test]
#[ntest::timeout(90000)]
fn dragging_between_windows_moves_tabs_and_closes_empty_source() {
    assert_eq!(std::env::var("NR_GUI_TEST").as_deref(), Ok("1"));
    let dir = tempfile::tempdir().unwrap();
    let session = dir.path().join("transfer.sqlite");
    {
        let mut editor = Editor::open(&session).unwrap();
        let source = editor.new_window().unwrap();
        let source_id = source.id.clone(); let first = source.tabs[0].id.clone();
        editor.set_bounds(&source_id, 100, 100, 520, 400).unwrap();
        editor.edit(&source_id, &first, "source one".into(), 0, 0).unwrap();
        let second = editor.add_tab(&source_id).unwrap().id.clone();
        editor.edit(&source_id, &second, "source two".into(), 0, 0).unwrap();
        editor.select_tab(&source_id, &first).unwrap();
        let destination = editor.new_window().unwrap();
        let destination_id = destination.id.clone(); let existing = destination.tabs[0].id.clone();
        editor.set_bounds(&destination_id, 700, 100, 520, 400).unwrap();
        editor.edit(&destination_id, &existing, "destination".into(), 0, 0).unwrap();
    }
    let mut app = start(&session);
    let windows = wait_for_windows(&mut app, 2);
    let read = |window: HWND| {
        let mut text = [0u16; 64];
        let n = send(window, WM_GETTEXT, text.len(), text.as_mut_ptr() as isize) as usize;
        String::from_utf16(&text[..n]).unwrap()
    };
    let source = *windows.iter().find(|window| read(unsafe { GetDlgItem(**window, 201) }) == "source one").unwrap();
    let destination = *windows.iter().find(|window| **window != source).unwrap();
    let source_edit = unsafe { GetDlgItem(source, 201) };
    let source_tabs = unsafe { GetDlgItem(source, 202) };
    let destination_tabs = unsafe { GetDlgItem(destination, 202) };
    let end = send(source_edit, WM_GETTEXTLENGTH, 0, 0);
    send(source_edit, EM_SETSEL, end as usize, end);
    send(source_edit, WM_CHAR, 'X' as usize, 0);
    let drag_to_destination = || {
        let mut src = unsafe { std::mem::zeroed() };
        let mut dst = unsafe { std::mem::zeroed() };
        assert_ne!(unsafe { GetWindowRect(source_tabs, &mut src) }, 0);
        assert_ne!(unsafe { GetWindowRect(destination_tabs, &mut dst) }, 0);
        let x = dst.left + 10 - src.left;
        let y = dst.top + 10 - src.top;
        let target = ((y as u16 as isize) << 16) | x as u16 as isize;
        let start = (10isize << 16) | 10;
        send(source_tabs, WM_LBUTTONDOWN, 1, start);
        send(source_tabs, WM_MOUSEMOVE, 1, target);
        send(source_tabs, WM_LBUTTONUP, 0, target);
    };
    drag_to_destination();
    assert_eq!(send(source_tabs, TCM_GETITEMCOUNT, 0, 0), 1);
    assert_eq!(send(destination_tabs, TCM_GETITEMCOUNT, 0, 0), 2);
    let destination_edit = unsafe { GetDlgItem(destination, 201) };
    assert_eq!(read(destination_edit), "source oneX");
    assert_ne!(send(destination_edit, EM_UNDO, 0, 0), 0);
    assert_eq!(read(destination_edit), "source one");
    send(destination, WM_COMMAND, 148, 0);
    assert_eq!(read(destination_edit), "source oneX");
    drag_to_destination();
    let windows = wait_for_windows(&mut app, 1);
    assert_eq!(windows[0], destination);
    assert_eq!(send(destination_tabs, TCM_GETITEMCOUNT, 0, 0), 3);
    assert_eq!(read(destination_edit), "source two");
    stop(&mut app, &windows);
    let restored = Editor::open(&session).unwrap();
    assert_eq!(restored.windows().len(), 1);
    assert_eq!(restored.windows()[0].tabs.iter().map(|tab| tab.text.as_str()).collect::<Vec<_>>(),
        vec!["source two", "source oneX", "destination"]);
    drop(restored);
    let mut app = start(&session);
    let windows = wait_for_windows(&mut app, 1);
    assert_eq!(read(unsafe { GetDlgItem(windows[0], 201) }), "source two");
    stop(&mut app, &windows);
}

#[test]
#[ntest::timeout(90000)]
fn dragging_overflow_tabs_scrolls_in_both_directions_and_preserves_session() {
    assert_eq!(std::env::var("NR_GUI_TEST").as_deref(), Ok("1"));
    let dir = tempfile::tempdir().unwrap();
    let session = dir.path().join("overflow.sqlite");
    let first_id;
    {
        let mut editor = Editor::open(&session).unwrap();
        let window = editor.new_window().unwrap();
        let id = window.id.clone(); first_id = window.tabs[0].id.clone();
        editor.edit(&id, &first_id, "tab 0".into(), 0, 0).unwrap();
        for index in 1..100 {
            let tab = editor.add_tab(&id).unwrap().id.clone();
            editor.edit(&id, &tab, format!("tab {index}"), 0, 0).unwrap();
        }
        editor.select_tab(&id, &first_id).unwrap();
    }
    let mut app = start(&session);
    let windows = wait_for_windows(&mut app, 1);
    let tabs = unsafe { GetDlgItem(windows[0], 202) };
    let updown = unsafe { FindWindowExW(tabs, std::ptr::null_mut(), wide("msctls_updown32").as_ptr(), std::ptr::null()) };
    assert!(!updown.is_null(), "overflowing tabs must have a scroll control");
    let mut rect = unsafe { std::mem::zeroed() };
    assert_ne!(unsafe { GetClientRect(tabs, &mut rect) }, 0);
    let process = unsafe { OpenProcess(PROCESS_VM_OPERATION | PROCESS_VM_READ, 0, app.0.id()) };
    assert!(!process.is_null());
    let remote = unsafe { VirtualAllocEx(process, std::ptr::null(), std::mem::size_of::<windows_sys::Win32::Foundation::RECT>(), MEM_COMMIT | MEM_RESERVE, PAGE_READWRITE) };
    assert!(!remote.is_null());
    assert_ne!(send(tabs, 4874, 0, remote as isize), 0);
    let mut selected_rect: windows_sys::Win32::Foundation::RECT = unsafe { std::mem::zeroed() };
    assert_ne!(unsafe { ReadProcessMemory(process, remote, (&mut selected_rect as *mut windows_sys::Win32::Foundation::RECT).cast(), std::mem::size_of_val(&selected_rect), std::ptr::null_mut()) }, 0);
    unsafe { VirtualFreeEx(process, remote, 0, MEM_RELEASE); CloseHandle(process); }
    assert!(selected_rect.right > 0 && selected_rect.left < rect.right, "the restored selected tab must be visible");
    send(updown, 1137, 0, 0);
    send(tabs, WM_HSCROLL, SB_THUMBPOSITION as usize, updown as isize);
    let start = (10isize << 16) | 10;
    let right = (10isize << 16) | (rect.right - 3) as isize;
    let middle = (10isize << 16) | 300;
    let move_cursor = |x: i32, y: i32| {
        let mut bounds = unsafe { std::mem::zeroed() };
        assert_ne!(unsafe { GetWindowRect(tabs, &mut bounds) }, 0);
        assert_ne!(unsafe { SetCursorPos(bounds.left + x, bounds.top + y) }, 0);
    };
    let before = send(updown, 1138, 0, 0);
    move_cursor(10, 10);
    send(tabs, WM_LBUTTONDOWN, 1, start);
    move_cursor(rect.right - 3, 10);
    send(tabs, WM_MOUSEMOVE, 1, right);
    thread::sleep(Duration::from_millis(1500));
    assert!(send(updown, 1138, 0, 0) >= before + 2, "dragging near the right edge did not scroll");
    move_cursor(300, 10);
    send(tabs, WM_MOUSEMOVE, 1, middle);
    send(tabs, WM_LBUTTONUP, 0, middle);
    let after = send(updown, 1138, 0, 0);
    assert!(after > before);
    send(updown, 1137, 0, 3);
    send(tabs, WM_HSCROLL, SB_THUMBPOSITION as usize | (3 << 16), updown as isize);
    let left = (10isize << 16) | 1;
    move_cursor(10, 10);
    send(tabs, WM_LBUTTONDOWN, 1, start);
    let left_start = send(updown, 1138, 0, 0);
    assert!(left_start > 0, "leftward drag must start with tabs scrolled right");
    move_cursor(1, 10);
    send(tabs, WM_MOUSEMOVE, 1, left);
    thread::sleep(Duration::from_millis(1500));
    assert!(send(updown, 1138, 0, 0) < left_start, "dragging near the left edge did not scroll: started {left_start}, now {}", send(updown, 1138, 0, 0));
    move_cursor(300, 10);
    send(tabs, WM_MOUSEMOVE, 1, middle);
    send(tabs, WM_LBUTTONUP, 0, middle);
    let settled = send(updown, 1138, 0, 0);
    thread::sleep(Duration::from_millis(400));
    assert_eq!(send(updown, 1138, 0, 0), settled, "scrolling must stop after release");
    stop(&mut app, &windows);
    let restored = Editor::open(&session).unwrap();
    let tabs = &restored.windows()[0].tabs;
    assert_eq!(tabs.len(), 100);
    assert_ne!(tabs.iter().position(|tab| tab.id == first_id), Some(0));
    let contents: HashSet<_> = tabs.iter().map(|tab| tab.text.clone()).collect();
    assert_eq!(contents, (0..100).map(|index| format!("tab {index}")).collect());
}

#[test]
#[ntest::timeout(90000)]
fn recent_files_dialog_searches_opens_removes_and_clears_without_deleting_files() {
    assert_eq!(std::env::var("NR_GUI_TEST").as_deref(), Ok("1"));
    let dir = tempfile::tempdir().unwrap();
    let session = dir.path().join("recent.sqlite");
    let first = dir.path().join("first.txt");
    let second = dir.path().join("тест.txt");
    let missing = dir.path().join("missing.txt");
    std::fs::write(&first, "first content").unwrap();
    std::fs::write(&second, "второй документ").unwrap();
    std::fs::write(&missing, "previously available").unwrap();
    {
        let mut editor = Editor::open(&session).unwrap();
        let id = editor.new_window().unwrap().id.clone();
        editor.open_file(&id, &first).unwrap();
        editor.open_file(&id, &second).unwrap();
        editor.open_file(&id, &missing).unwrap();
    }
    std::fs::remove_file(&missing).unwrap();
    let mut app = start(&session);
    let windows = wait_for_windows(&mut app, 1);
    let hwnd = windows[0];
    let app_id = app.0.id();
    let recent = || {
        send(hwnd, WM_COMMAND, 174, 0);
        let deadline = Instant::now() + Duration::from_secs(10);
        loop {
            if let Some(window) = visible_windows(app_id).into_iter().find(|window| !unsafe { GetDlgItem(*window, 801) }.is_null()) { return window; }
            assert!(Instant::now() < deadline, "recent files window did not open");
            thread::sleep(Duration::from_millis(25));
        }
    };
    let dialog = recent();
    let search = unsafe { GetDlgItem(dialog, 801) };
    let list = unsafe { GetDlgItem(dialog, 802) };
    assert_eq!(send(list, LB_GETCOUNT, 0, 0), 3);
    for (command, color) in [(151, 0x00251f1c), (152, 0x0059534e), (150, 0x00ece7e3)] {
        send(hwnd, WM_COMMAND, command, 0);
        let deadline = Instant::now() + Duration::from_secs(10);
        loop {
            let dc = unsafe { GetDC(dialog) }; assert!(!dc.is_null());
            let actual = unsafe { GetPixel(dc, 5, 5) }; unsafe { ReleaseDC(dialog, dc); }
            if actual == color { break; }
            assert!(Instant::now() < deadline, "recent files did not apply theme {command}: {actual:#x}");
            thread::sleep(Duration::from_millis(25));
        }
    }
    send(search, WM_SETTEXT, 0, wide("missing.txt").as_ptr() as isize);
    assert_eq!(send(list, LB_GETCOUNT, 0, 0), 1);
    assert_eq!(send(list, LB_GETCURSEL, 0, 0), 0);
    assert_ne!(unsafe { PostMessageW(GetDlgItem(dialog, 804), BM_CLICK, 0, 0) }, 0);
    let deadline = Instant::now() + Duration::from_secs(30);
    let missing_alert = loop {
        if let Some(window) = visible_windows(app.0.id()).into_iter().find(|window| {
            let mut class = [0u16; 64];
            let n = unsafe { GetClassNameW(*window, class.as_mut_ptr(), class.len() as i32) } as usize;
            String::from_utf16_lossy(&class[..n]) == "#32770"
        }) { break window; }
        assert!(app.0.try_wait().unwrap().is_none(), "application exited while opening the missing file");
        if Instant::now() >= deadline {
            let windows = visible_windows(app.0.id()).into_iter().map(|window| {
                let mut class = [0u16; 64];
                let n = unsafe { GetClassNameW(window, class.as_mut_ptr(), class.len() as i32) } as usize;
                (window as usize, String::from_utf16_lossy(&class[..n]), window_title(window), unsafe { GetDlgItem(window, IDOK) } as usize)
            }).collect::<Vec<_>>();
            panic!("missing file did not show an error; visible windows: {windows:?}");
        }
        thread::sleep(Duration::from_millis(25));
    };
    send(missing_alert, WM_CLOSE, 0, 0);
    assert_eq!(send(list, LB_GETCOUNT, 0, 0), 1, "a failed open must retain the history entry");
    send(search, WM_SETTEXT, 0, wide("ТЕСТ").as_ptr() as isize);
    assert_eq!(send(list, LB_GETCOUNT, 0, 0), 1);
    send(dialog, WM_COMMAND, (LBN_DBLCLK as usize) << 16 | 802, list as isize);
    assert_eq!(unsafe { IsWindow(dialog) }, 0);
    let edit = unsafe { GetDlgItem(hwnd, 201) };
    let mut buffer = [0u16; 128];
    let n = send(edit, WM_GETTEXT, buffer.len(), buffer.as_mut_ptr() as isize) as usize;
    assert_eq!(String::from_utf16(&buffer[..n]).unwrap(), "второй документ");
    assert_eq!(send(unsafe { GetDlgItem(hwnd, 202) }, TCM_GETITEMCOUNT, 0, 0), 5);
    let dialog = recent();
    let search = unsafe { GetDlgItem(dialog, 801) };
    let list = unsafe { GetDlgItem(dialog, 802) };
    send(search, WM_SETTEXT, 0, wide("first.txt").as_ptr() as isize);
    assert_eq!(send(list, LB_GETCOUNT, 0, 0), 1);
    send(dialog, WM_COMMAND, 805, 0);
    assert_eq!(send(list, LB_GETCOUNT, 0, 0), 0);
    send(search, WM_SETTEXT, 0, wide("").as_ptr() as isize);
    assert_eq!(send(list, LB_GETCOUNT, 0, 0), 2);
    let confirm = |choice: usize| {
        assert_ne!(unsafe { PostMessageW(dialog, WM_COMMAND, 806, 0) }, 0);
        let deadline = Instant::now() + Duration::from_secs(10);
        let prompt = loop {
            if let Some(window) = visible_windows(app.0.id()).into_iter().find(|window| {
                let mut class = [0u16; 64];
                let n = unsafe { GetClassNameW(*window, class.as_mut_ptr(), class.len() as i32) } as usize;
                String::from_utf16_lossy(&class[..n]) == "#32770" && !unsafe { GetDlgItem(*window, choice as i32) }.is_null()
            }) { break window; }
            assert!(Instant::now() < deadline, "clear-history confirmation did not open");
            thread::sleep(Duration::from_millis(25));
        };
        send(unsafe { GetDlgItem(prompt, choice as i32) }, BM_CLICK, 0, 0);
    };
    confirm(IDNO as usize);
    assert_eq!(send(list, LB_GETCOUNT, 0, 0), 2, "cancel must retain history");
    confirm(IDYES as usize);
    assert_eq!(send(list, LB_GETCOUNT, 0, 0), 0);
    send(dialog, WM_COMMAND, IDCANCEL as usize, 0);
    assert_eq!(std::fs::read_to_string(&first).unwrap(), "first content");
    assert_eq!(std::fs::read_to_string(&second).unwrap(), "второй документ");
    stop(&mut app, &windows);
    let restored = Editor::open(&session).unwrap();
    assert!(restored.recent_files().unwrap().is_empty());
    assert_eq!(restored.windows()[0].tabs.len(), 5);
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
    let edit = unsafe { GetDlgItem(hwnd, 201) };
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
        let edit = unsafe { GetDlgItem(windows[0], 201) };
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
        let edit = unsafe { GetDlgItem(windows[0], 201) };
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
    let edit = unsafe { GetDlgItem(windows[0], 201) };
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
    send(windows[0], WM_COMMAND, 140, 0);
    send(windows[0], WM_COMMAND, 145, 0);
    assert_eq!(pos(edit), before, "reset should restore the original zoom");
    let length = send(edit, WM_GETTEXTLENGTH, 0, 0);
    send(edit, EM_SETSEL, length as usize, length);
    send(edit, WM_CHAR, '!' as usize, 0);
    send(windows[0], WM_COMMAND, 109, 0);
    let windows = wait_for_windows(&mut app, 3);
    let read_windows = |windows: &[HWND]| {
        let mut values = HashSet::new();
        for hwnd in windows {
            let tabs = unsafe { FindWindowExW(*hwnd, std::ptr::null_mut(), wide("SysTabControl32").as_ptr(), std::ptr::null()) };
            let edit = unsafe { GetDlgItem(*hwnd, 201) };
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
fn font_choice_updates_all_windows_and_survives_restart() {
    assert_eq!(std::env::var("NR_GUI_TEST").as_deref(), Ok("1"));
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("font.sqlite");
    {
        let mut editor = Editor::open(&path).unwrap();
        for (index, x) in [50, 600].into_iter().enumerate() {
            let window = editor.new_window().unwrap();
            let id = window.id.clone();
            let tab = window.tabs[0].id.clone();
            editor.set_bounds(&id, x, 80, 500, 500).unwrap();
            editor.edit(&id, &tab, format!("WWWWWWWWWW note {index}"), 0, 0).unwrap();
        }
    }
    let mut app = start(&path);
    let windows = wait_for_windows(&mut app, 2);
    let edits: Vec<_> = windows.iter().map(|window| unsafe { GetDlgItem(*window, 201) }).collect();
    let width = |edit| (send(edit, 0xd6, 10, 0) as u32 & 0xffff) as i32;
    let length = send(edits[0], WM_GETTEXTLENGTH, 0, 0);
    send(edits[0], EM_SETSEL, length as usize, length);
    send(edits[0], WM_CHAR, '!' as usize, 0);
    assert_ne!(send(edits[0], EM_CANUNDO, 0, 0), 0);
    send(edits[0], EM_SETSEL, 1, 3);
    let before: Vec<_> = edits.iter().map(|edit| width(*edit)).collect();
    unsafe { assert_ne!(PostMessageW(windows[0], WM_COMMAND, 153, 0), 0); }
    let deadline = Instant::now() + Duration::from_secs(10);
    let dialog = loop {
        if let Some(window) = visible_windows(app.0.id()).into_iter().find(|window| !unsafe { GetDlgItem(*window, 0x472) }.is_null()) { break window; }
        assert!(Instant::now() < deadline, "font chooser did not open");
        thread::sleep(Duration::from_millis(25));
    };
    let select_combo = |id, label: &str| {
        let combo = unsafe { GetDlgItem(dialog, id) };
        assert!(!combo.is_null());
        let selection = send(combo, CB_FINDSTRINGEXACT, usize::MAX, wide(label).as_ptr() as isize);
        assert!(selection >= 0, "{label} unavailable in font chooser");
        send(combo, CB_SETCURSEL, selection as usize, 0);
        send(dialog, WM_COMMAND, (1usize << 16) | id as usize, combo as isize);
    };
    select_combo(0x470, "Segoe UI");
    select_combo(0x471, "Bold");
    let sizes = unsafe { GetDlgItem(dialog, 0x472) };
    let selection = send(sizes, CB_FINDSTRINGEXACT, usize::MAX, wide("18").as_ptr() as isize);
    assert!(selection >= 0, "18 point size unavailable in font chooser");
    send(sizes, CB_SETCURSEL, selection as usize, 0);
    send(dialog, WM_COMMAND, (1usize << 16) | 0x472, sizes as isize); // CBN_SELCHANGE
    send(unsafe { GetDlgItem(dialog, IDOK) }, BM_CLICK, 0, 0);
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        if edits.iter().zip(&before).all(|(edit, old)| width(*edit) > *old) { break; }
        assert!(Instant::now() < deadline, "font change was not applied to both windows");
        thread::sleep(Duration::from_millis(25));
    }
    let selection = send(edits[0], EM_GETSEL, 0, 0) as u32;
    assert_eq!((selection & 0xffff, selection >> 16), (1, 3));
    let text_of = |edit| {
        let mut buffer = [0u16; 128];
        let n = send(edit, WM_GETTEXT, buffer.len(), buffer.as_mut_ptr() as isize) as usize;
        String::from_utf16(&buffer[..n]).unwrap()
    };
    assert_ne!(send(edits[0], EM_UNDO, 0, 0), 0, "font change must retain undo");
    assert!(!text_of(edits[0]).ends_with('!'));
    send(windows[0], WM_COMMAND, 148, 0); // Redo
    assert!(text_of(edits[0]).ends_with('!'));
    stop(&mut app, &windows);
    let mut app = start(&path);
    let windows = wait_for_windows(&mut app, 2);
    for (window, old) in windows.iter().zip(&before) {
        let actual = width(unsafe { GetDlgItem(*window, 201) });
        assert!(actual > *old, "font size should survive restart: before={old}, after={actual}");
    }
    stop(&mut app, &windows);
    let saved = Store::open(&path).unwrap().font().unwrap();
    assert_eq!((saved.family.as_str(), saved.size_tenths, saved.weight), ("Segoe UI", 180, 700));
}

#[test]
#[ntest::timeout(90000)]
fn hovering_file_tab_shows_full_path_and_untitled_keeps_its_label() {
    use windows::Win32::{Foundation::HWND as AutomationHwnd, System::Com::{CoCreateInstance, CoInitializeEx, CoUninitialize, CLSCTX_INPROC_SERVER, COINIT_MULTITHREADED}, UI::Accessibility::{CUIAutomation, IUIAutomation}};
    assert_eq!(std::env::var("NR_GUI_TEST").as_deref(), Ok("1"));
    let dir = tempfile::tempdir().unwrap();
    let session = dir.path().join("tooltip.sqlite");
    let file = dir.path().join("notes-🦀.txt");
    std::fs::write(&file, "file content").unwrap();
    {
        let mut editor = Editor::open(&session).unwrap();
        let id = editor.new_window().unwrap().id.clone();
        editor.set_bounds(&id, 80, 80, 1000, 500).unwrap();
        editor.open_file(&id, &file).unwrap();
    }
    let mut app = start(&session);
    let windows = wait_for_windows(&mut app, 1);
    let hwnd = windows[0];
    let tabs = unsafe { GetDlgItem(hwnd, 202) };
    let tooltip = send(tabs, 0x132d, 0, 0) as HWND; // TCM_GETTOOLTIPS
    assert!(!tooltip.is_null());
    let process = unsafe { OpenProcess(PROCESS_VM_OPERATION | PROCESS_VM_READ | PROCESS_VM_WRITE, 0, app.0.id()) };
    assert!(!process.is_null());
    let remote = unsafe { VirtualAllocEx(process, std::ptr::null(), std::mem::size_of::<windows_sys::Win32::Foundation::RECT>(), MEM_COMMIT | MEM_RESERVE, PAGE_READWRITE) };
    assert!(!remote.is_null());
    unsafe { CoInitializeEx(None, COINIT_MULTITHREADED).ok().unwrap(); }
    let automation: IUIAutomation = unsafe { CoCreateInstance(&CUIAutomation, None, CLSCTX_INPROC_SERVER).unwrap() };
    for (index, expected) in [(1, file.to_string_lossy().into_owned()), (0, "Untitled".to_string())] {
        assert_ne!(send(tabs, 0x130a, index, remote as isize), 0); // TCM_GETITEMRECT
        let mut rect = unsafe { std::mem::zeroed::<windows_sys::Win32::Foundation::RECT>() };
        assert_ne!(unsafe { ReadProcessMemory(process, remote, (&mut rect as *mut windows_sys::Win32::Foundation::RECT).cast(), std::mem::size_of_val(&rect), std::ptr::null_mut()) }, 0);
        let mut point = windows_sys::Win32::Foundation::POINT { x: (rect.left + rect.right) / 2, y: (rect.top + rect.bottom) / 2 };
        assert_ne!(unsafe { ClientToScreen(tabs, &mut point) }, 0);
        assert_ne!(unsafe { SetCursorPos(point.x, point.y + 100) }, 0);
        thread::sleep(Duration::from_millis(200));
        assert_ne!(unsafe { SetCursorPos(point.x, point.y) }, 0);
        let deadline = Instant::now() + Duration::from_secs(10);
        loop {
            let name = unsafe { automation.ElementFromHandle(AutomationHwnd(tooltip)).ok().and_then(|element| element.CurrentName().ok()).map(|name| name.to_string()).unwrap_or_default() };
            if unsafe { IsWindowVisible(tooltip) } != 0 && name.contains(&expected) { break; }
            assert!(Instant::now() < deadline, "tooltip did not show {expected:?}; observed {name:?}");
            thread::sleep(Duration::from_millis(50));
        }
    }
    drop(automation);
    unsafe { CoUninitialize(); VirtualFreeEx(process, remote, 0, MEM_RELEASE); CloseHandle(process); }
    stop(&mut app, &windows);
}

#[test]
#[ntest::timeout(90000)]
fn selected_tab_uses_blue_text_in_each_theme() {
    assert_eq!(std::env::var("NR_GUI_TEST").as_deref(), Ok("1"));
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("tab-colors.sqlite");
    {
        let mut editor = Editor::open(&path).unwrap();
        let id = editor.new_window().unwrap().id.clone();
        editor.set_bounds(&id, 80, 80, 1000, 500).unwrap();
        let tab = editor.add_tab(&id).unwrap().id.clone();
        editor.edit(&id, &tab, "Selected document".into(), 0, 0).unwrap();
    }
    let mut app = start(&path);
    let windows = wait_for_windows(&mut app, 1);
    let hwnd = windows[0];
    let tabs = unsafe { GetDlgItem(hwnd, 202) };
    assert!(!tabs.is_null());
    let process = unsafe { OpenProcess(PROCESS_VM_OPERATION | PROCESS_VM_READ | PROCESS_VM_WRITE, 0, app.0.id()) };
    assert!(!process.is_null());
    let remote = unsafe { VirtualAllocEx(process, std::ptr::null(), std::mem::size_of::<windows_sys::Win32::Foundation::RECT>(), MEM_COMMIT | MEM_RESERVE, PAGE_READWRITE) };
    assert!(!remote.is_null());
    let tab_rect = |index| {
        assert_ne!(send(tabs, 0x130a, index, remote as isize), 0);
        let mut rect = unsafe { std::mem::zeroed::<windows_sys::Win32::Foundation::RECT>() };
        assert_ne!(unsafe { ReadProcessMemory(process, remote, (&mut rect as *mut windows_sys::Win32::Foundation::RECT).cast(), std::mem::size_of_val(&rect), std::ptr::null_mut()) }, 0);
        rect
    };
    for (theme, selected_color) in [(150, 0x00aa4d00), (151, 0x00ffd7a5), (152, 0x00ffe1be)] {
        send(hwnd, WM_COMMAND, theme, 0);
        for selected in [0, 1] {
            let rect = tab_rect(selected);
            let point = (((rect.top + rect.bottom) / 2) as isize) << 16 | ((rect.left + rect.right) / 2) as isize;
            send(tabs, WM_LBUTTONDOWN, 1, point);
            send(tabs, WM_LBUTTONUP, 0, point);
            assert_eq!(send(tabs, TCM_GETCURSEL, 0, 0), selected as isize);
            let deadline = Instant::now() + Duration::from_secs(10);
            loop {
                let count = unsafe {
                let dc = GetDC(tabs);
                assert!(!dc.is_null());
                let mut count = 0;
                for y in rect.top..rect.bottom { for x in rect.left..rect.right {
                    if GetPixel(dc, x, y) == selected_color { count += 1; }
                }}
                ReleaseDC(tabs, dc);
                count
                };
                if count >= 3 { break; }
                assert!(Instant::now() < deadline, "selected tab {selected} text color {selected_color:#x} was not painted");
                thread::sleep(Duration::from_millis(50));
            }
        }
    }
    unsafe { VirtualFreeEx(process, remote, 0, MEM_RELEASE); CloseHandle(process); }
    stop(&mut app, &windows);
}

#[test]
#[ntest::timeout(90000)]
fn word_wrap_shortcut_toggles_without_closing_the_tab() {
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::{keybd_event, mouse_event, KEYEVENTF_KEYUP, MOUSEEVENTF_LEFTDOWN, MOUSEEVENTF_LEFTUP, VK_CONTROL, VK_SHIFT};
    assert_eq!(std::env::var("NR_GUI_TEST").as_deref(), Ok("1"));
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("wrap-shortcut.sqlite");
    let mut app = start(&path);
    let windows = wait_for_windows(&mut app, 1);
    let hwnd = windows[0];
    let tabs = unsafe { GetDlgItem(hwnd, 202) };
    let edit = unsafe { GetDlgItem(hwnd, 201) };
    send(edit, WM_SETTEXT, 0, wide(&"long line ".repeat(200)).as_ptr() as isize);
    let unwrapped = send(edit, EM_GETLINECOUNT, 0, 0);
    let mut bounds = unsafe { std::mem::zeroed() };
    assert_ne!(unsafe { GetWindowRect(hwnd, &mut bounds) }, 0);
    assert_ne!(unsafe { SetCursorPos(bounds.left + 100, bounds.top + 120) }, 0);
    unsafe { mouse_event(MOUSEEVENTF_LEFTDOWN, 0, 0, 0, 0); mouse_event(MOUSEEVENTF_LEFTUP, 0, 0, 0, 0); }
    let deadline = Instant::now() + Duration::from_secs(10);
    while unsafe { GetForegroundWindow() } != hwnd {
        assert!(Instant::now() < deadline, "editor window did not receive foreground input");
        thread::sleep(Duration::from_millis(25));
    }
    let toggle = || unsafe {
        keybd_event(VK_CONTROL as u8, 0, 0, 0);
        keybd_event(VK_SHIFT as u8, 0, 0, 0);
        keybd_event(b'W', 0, 0, 0);
        keybd_event(b'W', 0, KEYEVENTF_KEYUP, 0);
        keybd_event(VK_SHIFT as u8, 0, KEYEVENTF_KEYUP, 0);
        keybd_event(VK_CONTROL as u8, 0, KEYEVENTF_KEYUP, 0);
    };
    for wrapped in [true, false] {
        toggle();
        let deadline = Instant::now() + Duration::from_secs(10);
        loop {
            let mode = send(edit, 2269, 0, 0);
            let lines = send(edit, EM_GETLINECOUNT, 0, 0);
            if mode == isize::from(wrapped) && (lines > unwrapped) == wrapped { break; }
            assert!(Instant::now() < deadline, "wrap shortcut did not update the editor: wanted={wrapped}, mode={mode}, lines={lines}, initial={unwrapped}");
            thread::sleep(Duration::from_millis(25));
        }
        assert_eq!(send(tabs, TCM_GETITEMCOUNT, 0, 0), 1);
        assert_eq!(send(edit, EM_GETLINECOUNT, 0, 0) > unwrapped, wrapped);
    }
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
        let edit = GetDlgItem(hwnd, 201);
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
    let edit = unsafe { GetDlgItem(windows[0], 201) };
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
    let edit = unsafe { GetDlgItem(windows[0], 201) };
    let mut buffer = [0u16; 128];
    let length = send(edit, WM_GETTEXT, buffer.len(), buffer.as_mut_ptr() as isize) as usize;
    assert_eq!(String::from_utf16(&buffer[..length]).unwrap(), expected);
    stop(&mut app, &windows);
}

#[test]
#[ntest::timeout(90000)]
fn saving_an_imported_file_with_unknown_baseline_offers_safe_choices() {
    assert_eq!(std::env::var("NR_GUI_TEST").as_deref(), Ok("1"));
    let dir = tempfile::tempdir().unwrap();
    let session = dir.path().join("unknown-baseline.sqlite");
    let file = dir.path().join("recovered.cmd");
    std::fs::write(&file, b"original on disk").unwrap();
    {
        let mut store = Store::open(&session).unwrap();
        let mut window = Window { id: "w".into(), revision: 0, x: 80, y: 80, width: 900, height: 500,
            active_tab: 0, word_wrap: false, tabs: vec![Tab { id: "t".into(), path: Some(file.clone()),
                text: "recovered changes".into(), encoding: Encoding::Utf8, dirty: true, baseline: None,
                label: None, selection_start: 0, selection_end: 0 }] };
        store.save_window(&mut window).unwrap();
    }
    let mut app = start(&session);
    let windows = wait_for_windows(&mut app, 1);
    let hwnd = windows[0];
    let wait_dialog = |excluding: HWND| {
        let deadline = Instant::now() + Duration::from_secs(15);
        loop {
            if let Some(dialog) = visible_windows(app.0.id()).into_iter().find(|window| {
                let mut class = [0u16; 64];
                let n = unsafe { GetClassNameW(*window, class.as_mut_ptr(), class.len() as i32) } as usize;
                *window != excluding && String::from_utf16_lossy(&class[..n]) == "#32770"
            }) { break dialog; }
            assert!(Instant::now() < deadline, "expected save dialog did not appear");
            thread::sleep(Duration::from_millis(25));
        }
    };
    let prompt = || {
        assert_ne!(unsafe { PostMessageW(hwnd, WM_COMMAND, 106, 0) }, 0);
        let dialog = wait_dialog(std::ptr::null_mut());
        let mut label = std::ptr::null_mut();
        let mut message = String::new();
        loop {
            label = unsafe { FindWindowExW(dialog, label, wide("STATIC").as_ptr(), std::ptr::null()) };
            if label.is_null() { break; }
            let mut text = [0u16; 1024];
            let n = send(label, WM_GETTEXT, text.len(), text.as_mut_ptr() as isize) as usize;
            message.push_str(&String::from_utf16_lossy(&text[..n]));
        }
        assert!(message.contains("cannot verify") && message.contains(&file.to_string_lossy().to_string()) && message.contains("Replace the file"), "unexpected warning: {message}");
        dialog
    };
    send(prompt(), WM_COMMAND, IDCANCEL as usize, 0);
    assert_eq!(std::fs::read(&file).unwrap(), b"original on disk");
    let confirmation = prompt();
    send(confirmation, WM_COMMAND, IDNO as usize, 0);
    let save_as = wait_dialog(confirmation);
    send(save_as, WM_COMMAND, IDCANCEL as usize, 0);
    assert_eq!(std::fs::read(&file).unwrap(), b"original on disk");
    send(prompt(), WM_COMMAND, IDYES as usize, 0);
    let deadline = Instant::now() + Duration::from_secs(15);
    while std::fs::read(&file).unwrap() != b"recovered changes" {
        assert!(Instant::now() < deadline, "confirmed replacement did not finish");
        thread::sleep(Duration::from_millis(25));
    }
    let edit = unsafe { GetDlgItem(hwnd, 201) };
    let end = send(edit, WM_GETTEXTLENGTH, 0, 0);
    send(edit, EM_SETSEL, end as usize, end);
    send(edit, WM_CHAR, '!' as usize, 0);
    send(hwnd, WM_COMMAND, 106, 0);
    assert_eq!(std::fs::read(&file).unwrap(), b"recovered changes!");
    std::fs::write(&file, b"external change").unwrap();
    send(edit, WM_CHAR, '?' as usize, 0);
    assert_ne!(unsafe { PostMessageW(hwnd, WM_COMMAND, 106, 0) }, 0);
    let alert = wait_dialog(std::ptr::null_mut());
    send(alert, WM_COMMAND, IDOK as usize, 0);
    assert_eq!(std::fs::read(&file).unwrap(), b"external change");
    stop(&mut app, &windows);
    let editor = Editor::open(&session).unwrap();
    assert_eq!(editor.windows()[0].tabs[0].text, "recovered changes!?");
    assert!(editor.windows()[0].tabs[0].dirty);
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
    let edit = unsafe { GetDlgItem(hwnd, 201) };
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
    let edit = unsafe { GetDlgItem(windows[0], 201) };
    let mut buffer = [0u16; 128];
    let length = send(edit, WM_GETTEXT, buffer.len(), buffer.as_mut_ptr() as isize) as usize;
    assert_eq!(String::from_utf16(&buffer[..length]).unwrap(), "keep this note");
    stop(&mut saving, &windows);
}

#[test]
#[ntest::timeout(90000)]
fn all_tabs_resizes_remembers_layout_and_pins_opened_results() {
    assert_eq!(std::env::var("NR_GUI_TEST").as_deref(), Ok("1"));
    let dir = tempfile::tempdir().unwrap();
    let session = dir.path().join("search-layout.sqlite");
    {
        let mut editor = Editor::open(&session).unwrap();
        let window = editor.new_window().unwrap();
        let id = window.id.clone();
        let first = window.tabs[0].id.clone();
        editor.edit(&id, &first, "first note".into(), 0, 0).unwrap();
        let second = editor.add_tab(&id).unwrap().id.clone();
        editor.edit(&id, &second, "second note".into(), 0, 0).unwrap();
    }
    let mut app = start(&session);
    let main = wait_for_windows(&mut app, 1)[0];
    let open_search = |pid| {
        send(main, WM_COMMAND, 142, 0);
        let deadline = Instant::now() + Duration::from_secs(10);
        loop {
            if let Some(window) = visible_windows(pid).into_iter().find(|window| {
                let mut class = [0u16; 64];
                let n = unsafe { GetClassNameW(*window, class.as_mut_ptr(), class.len() as i32) } as usize;
                String::from_utf16_lossy(&class[..n]) == "RustNotepadTabSearch"
            }) { break window; }
            assert!(Instant::now() < deadline, "All Tabs did not open");
            thread::sleep(Duration::from_millis(25));
        }
    };
    let search = open_search(app.0.id());
    let list = unsafe { GetDlgItem(search, 302) };
    let pin = unsafe { GetDlgItem(search, 305) };
    assert!(!list.is_null() && !pin.is_null());
    let widths = |list| [0, 1, 2].map(|column| send(list, LVM_GETCOLUMNWIDTH, column, 0) as i32);
    let before = widths(list);
    let mut rect = unsafe { std::mem::zeroed::<windows_sys::Win32::Foundation::RECT>() };
    assert_ne!(unsafe { GetWindowRect(search, &mut rect) }, 0);
    assert_ne!(unsafe { SetWindowPos(search, std::ptr::null_mut(), 0, 0, rect.right - rect.left + 300, rect.bottom - rect.top + 120, SWP_NOMOVE | SWP_NOZORDER | SWP_NOACTIVATE) }, 0);
    let enlarged = widths(list);
    assert!(enlarged.iter().sum::<i32>() > before.iter().sum::<i32>() + 250, "columns did not follow dialog resizing");
    for (column, width) in [350, 400, 140].into_iter().enumerate() { send(list, LVM_SETCOLUMNWIDTH, column, width as isize); }
    let wanted = widths(list);
    send(pin, BM_CLICK, 0, 0);
    assert_eq!(send(pin, BM_GETCHECK, 0, 0), 1);
    assert_ne!(unsafe { GetWindowLongPtrW(search, GWL_EXSTYLE) } & WS_EX_TOPMOST as isize, 0);
    let header = send(list, LVM_GETHEADER, 0, 0) as HWND;
    let mut header_rect = unsafe { std::mem::zeroed() };
    assert_ne!(unsafe { GetClientRect(header, &mut header_rect) }, 0);
    let point = (((header_rect.bottom + 8) as isize) << 16) | 10;
    unsafe { assert_ne!(PostMessageW(list, WM_LBUTTONDOWN, 1, point), 0); assert_ne!(PostMessageW(list, WM_LBUTTONUP, 0, point), 0); assert_ne!(PostMessageW(list, WM_LBUTTONDBLCLK, 1, point), 0); assert_ne!(PostMessageW(list, WM_LBUTTONUP, 0, point), 0); }
    let deadline = Instant::now() + Duration::from_secs(10);
    let edit = unsafe { GetDlgItem(main, 201) };
    loop {
        let mut buffer = [0u16; 64];
        let n = send(edit, WM_GETTEXT, buffer.len(), buffer.as_mut_ptr() as isize) as usize;
        if String::from_utf16_lossy(&buffer[..n]) == "first note" { break; }
        assert!(Instant::now() < deadline, "double-click did not open the selected tab");
        thread::sleep(Duration::from_millis(25));
    }
    assert_ne!(unsafe { IsWindowVisible(search) }, 0, "pinned All Tabs must remain open");
    assert_ne!(unsafe { GetWindowRect(search, &mut rect) }, 0);
    let saved_size = (rect.right - rect.left, rect.bottom - rect.top);
    send(search, WM_CLOSE, 0, 0);
    let reopened = open_search(app.0.id());
    let list = unsafe { GetDlgItem(reopened, 302) };
    let pin = unsafe { GetDlgItem(reopened, 305) };
    assert_ne!(unsafe { GetWindowRect(reopened, &mut rect) }, 0);
    assert_eq!((rect.right - rect.left, rect.bottom - rect.top), saved_size);
    let restored = widths(list);
    for (actual, expected) in restored.into_iter().zip(wanted) {
        assert!((actual - expected).abs() <= 2, "column widths not restored: {actual} versus {expected}");
    }
    assert_eq!(send(pin, BM_GETCHECK, 0, 0), 1);
    assert_ne!(unsafe { GetWindowLongPtrW(reopened, GWL_EXSTYLE) } & WS_EX_TOPMOST as isize, 0);
    send(pin, BM_CLICK, 0, 0);
    send(reopened, WM_COMMAND, IDOK as usize, 0);
    assert_eq!(unsafe { IsWindow(reopened) }, 0, "un-pinned All Tabs should close after opening a result");
    stop(&mut app, &[main]);
    let mut app = start(&session);
    let main = wait_for_windows(&mut app, 1)[0];
    send(main, WM_COMMAND, 142, 0);
    let search = visible_windows(app.0.id()).into_iter().find(|window| window_title(*window) == "All Tabs").unwrap();
    assert_ne!(unsafe { GetWindowRect(search, &mut rect) }, 0);
    assert_eq!((rect.right - rect.left, rect.bottom - rect.top), saved_size);
    let pin = unsafe { GetDlgItem(search, 305) };
    assert_eq!(send(pin, BM_GETCHECK, 0, 0), 0);
    send(pin, BM_CLICK, 0, 0);
    // Close the owner as a user would. The resident host stays alive, so
    // request its exit only after its owned All Tabs window has closed.
    send(main, WM_CLOSE, 0, 0);
    let deadline = Instant::now() + Duration::from_secs(10);
    while unsafe { IsWindow(search) } != 0 { assert!(Instant::now() < deadline, "owner did not close All Tabs"); thread::sleep(Duration::from_millis(25)); }
    stop(&mut app, &[]);
    let mut app = start(&session);
    let main = wait_for_windows(&mut app, 1)[0];
    send(main, WM_COMMAND, 142, 0);
    let search = visible_windows(app.0.id()).into_iter().find(|window| window_title(*window) == "All Tabs").unwrap();
    assert_eq!(send(unsafe { GetDlgItem(search, 305) }, BM_GETCHECK, 0, 0), 1, "pin setting should survive restart even if the owner closes");
    send(search, WM_CLOSE, 0, 0);
    stop(&mut app, &[main]);
}

#[test]
#[ntest::timeout(90000)]
fn pinned_all_tabs_does_not_hide_close_confirmation_and_refreshes_after_close() {
    assert_eq!(std::env::var("NR_GUI_TEST").as_deref(), Ok("1"));
    let dir = tempfile::tempdir().unwrap();
    let session = dir.path().join("pinned-close.sqlite");
    {
        let mut editor = Editor::open(&session).unwrap();
        let window = editor.new_window().unwrap();
        let id = window.id.clone();
        let first = window.tabs[0].id.clone();
        editor.set_bounds(&id, 100, 100, 900, 1000).unwrap();
        editor.edit(&id, &first, "selected to close".into(), 0, 0).unwrap();
        let second = editor.add_tab(&id).unwrap().id.clone();
        editor.edit(&id, &second, "keep note".into(), 0, 0).unwrap();
    }
    let mut app = start(&session);
    let main = wait_for_windows(&mut app, 1)[0];
    send(main, WM_COMMAND, 142, 0);
    let search = visible_windows(app.0.id()).into_iter().find(|window| window_title(*window) == "All Tabs").unwrap();
    let initial_tabs = unsafe { GetDlgItem(main, 202) };
    let mut initial_bounds = unsafe { std::mem::zeroed::<windows_sys::Win32::Foundation::RECT>() };
    assert_ne!(unsafe { GetWindowRect(initial_tabs, &mut initial_bounds) }, 0);
    assert_ne!(unsafe { SetWindowPos(search, std::ptr::null_mut(), 80, initial_bounds.top + 120, 1200, 850, SWP_NOZORDER | SWP_NOACTIVATE) }, 0);
    let pin = unsafe { GetDlgItem(search, 305) };
    send(pin, BM_CLICK, 0, 0);
    let filter = unsafe { GetDlgItem(search, 301) };
    send(filter, WM_SETTEXT, 0, wide("selected to close").as_ptr() as isize);
    let list = unsafe { GetDlgItem(search, 302) };
    assert_eq!(send(list, LVM_GETITEMCOUNT, 0, 0), 1);
    let header = send(list, LVM_GETHEADER, 0, 0) as HWND;
    let mut header_rect = unsafe { std::mem::zeroed() };
    assert_ne!(unsafe { GetClientRect(header, &mut header_rect) }, 0);
    let point = (((header_rect.bottom + 8) as isize) << 16) | 10;
    unsafe { assert_ne!(PostMessageW(list, WM_LBUTTONDOWN, 1, point), 0); assert_ne!(PostMessageW(list, WM_LBUTTONUP, 0, point), 0); assert_ne!(PostMessageW(list, WM_LBUTTONDBLCLK, 1, point), 0); assert_ne!(PostMessageW(list, WM_LBUTTONUP, 0, point), 0); }
    let deadline = Instant::now() + Duration::from_secs(10);
    let edit = unsafe { GetDlgItem(main, 201) };
    loop {
        let mut buffer = [0u16; 64];
        let n = send(edit, WM_GETTEXT, buffer.len(), buffer.as_mut_ptr() as isize) as usize;
        if String::from_utf16_lossy(&buffer[..n]) == "selected to close" { break; }
        assert!(Instant::now() < deadline, "the selected tab did not open");
        thread::sleep(Duration::from_millis(25));
    }
    let tabs = unsafe { GetDlgItem(main, 202) };
    let mut tab_bounds = unsafe { std::mem::zeroed::<windows_sys::Win32::Foundation::RECT>() };
    assert_ne!(unsafe { GetWindowRect(tabs, &mut tab_bounds) }, 0);
    let close = windows_sys::Win32::Foundation::POINT { x: tab_bounds.left + 230, y: tab_bounds.top + 12 };
    assert_ne!(unsafe { SetWindowPos(search, std::ptr::null_mut(), 80, tab_bounds.top + 120, 1200, 850, SWP_NOZORDER | SWP_NOACTIVATE) }, 0);
    let deadline = Instant::now() + Duration::from_secs(10);
    while unsafe { GetAncestor(WindowFromPoint(close), GA_ROOT) } != main {
        assert!(Instant::now() < deadline, "tab close button must be reachable");
        thread::sleep(Duration::from_millis(25));
    }
    let point = (12isize << 16) | 230;
    unsafe { assert_ne!(PostMessageW(tabs, WM_LBUTTONDOWN, 1, point), 0); assert_ne!(PostMessageW(tabs, WM_LBUTTONUP, 0, point), 0); }
    let deadline = Instant::now() + Duration::from_secs(10);
    let dialog = loop {
        if let Some(window) = visible_windows(app.0.id()).into_iter().find(|window| {
            let mut class = [0u16; 64];
            let n = unsafe { GetClassNameW(*window, class.as_mut_ptr(), class.len() as i32) } as usize;
            String::from_utf16_lossy(&class[..n]) == "#32770"
        }) { break window; }
        assert!(Instant::now() < deadline, "close confirmation did not appear");
        thread::sleep(Duration::from_millis(25));
    };
    let mut rect = unsafe { std::mem::zeroed::<windows_sys::Win32::Foundation::RECT>() };
    assert_ne!(unsafe { GetWindowRect(dialog, &mut rect) }, 0);
    let center = windows_sys::Win32::Foundation::POINT { x: (rect.left + rect.right) / 2, y: (rect.top + rect.bottom) / 2 };
    let hit = unsafe { WindowFromPoint(center) };
    assert_eq!(unsafe { GetAncestor(hit, GA_ROOT) }, dialog, "the pinned All Tabs window must not cover the confirmation");
    send(dialog, WM_COMMAND, IDNO as usize, 0);
    assert_eq!(send(tabs, TCM_GETITEMCOUNT, 0, 0), 1);
    assert_ne!(unsafe { IsWindowVisible(search) }, 0);
    unsafe { SetForegroundWindow(search); }
    let deadline = Instant::now() + Duration::from_secs(10);
    while send(list, LVM_GETITEMCOUNT, 0, 0) != 0 {
        assert!(Instant::now() < deadline, "All Tabs still lists the closed tab");
        thread::sleep(Duration::from_millis(25));
    }
    send(search, WM_CLOSE, 0, 0);
    stop(&mut app, &[main]);
}

#[test]
#[ntest::timeout(90000)]
fn all_tabs_closes_selected_tabs_with_confirmation_and_keeps_pinned_list_alive() {
    assert_eq!(std::env::var("NR_GUI_TEST").as_deref(), Ok("1"));
    let dir = tempfile::tempdir().unwrap();
    let session = dir.path().join("close-from-search.sqlite");
    let file = dir.path().join("saved-note.txt");
    std::fs::write(&file, b"saved file stays").unwrap();
    let target_id;
    {
        let mut editor = Editor::open(&session).unwrap();
        let window = editor.new_window().unwrap();
        let owner = window.id.clone();
        let tab = window.tabs[0].id.clone();
        editor.set_bounds(&owner, 100, 100, 900, 650).unwrap();
        editor.edit(&owner, &tab, "owner keep".into(), 0, 0).unwrap();
        let window = editor.new_window().unwrap();
        target_id = window.id.clone();
        let tab = window.tabs[0].id.clone();
        editor.set_bounds(&target_id, 100, 100, 900, 650).unwrap();
        editor.edit(&target_id, &tab, "selected to close".into(), 0, 0).unwrap();
        let keep = editor.add_tab(&target_id).unwrap().id.clone();
        editor.edit(&target_id, &keep, "target keep".into(), 0, 0).unwrap();
        editor.open_file(&target_id, &file).unwrap();
    }
    let mut app = start(&session);
    let windows = wait_for_windows(&mut app, 2);
    let owner = *windows.iter().find(|window| window_title(**window).contains("owner keep")).unwrap();
    let target = *windows.iter().find(|window| window_title(**window).contains("saved-note.txt")).unwrap();
    send(owner, WM_COMMAND, 142, 0);
    let search = visible_windows(app.0.id()).into_iter().find(|window| window_title(*window) == "All Tabs").unwrap();
    assert_ne!(unsafe { SetWindowPos(search, std::ptr::null_mut(), 80, 200, 1200, 850, SWP_NOZORDER | SWP_NOACTIVATE) }, 0);
    send(unsafe { GetDlgItem(search, 305) }, BM_CLICK, 0, 0);
    let list = unsafe { GetDlgItem(search, 302) };
    let filter = unsafe { GetDlgItem(search, 301) };
    let close_tab = unsafe { GetDlgItem(search, 306) };
    assert!(!close_tab.is_null());
    let search_for = |text: &str| {
        send(filter, WM_SETTEXT, 0, wide(text).as_ptr() as isize);
        assert_eq!(send(list, LVM_GETITEMCOUNT, 0, 0), 1);
    };
    let wait_dialog = || {
        let deadline = Instant::now() + Duration::from_secs(10);
        loop {
            if let Some(window) = visible_windows(app.0.id()).into_iter().find(|window| {
                let mut class = [0u16; 64];
                let n = unsafe { GetClassNameW(*window, class.as_mut_ptr(), class.len() as i32) } as usize;
                String::from_utf16_lossy(&class[..n]) == "#32770"
            }) { break window; }
            assert!(Instant::now() < deadline, "close confirmation did not appear");
            thread::sleep(Duration::from_millis(25));
        }
    };
    let click = || unsafe { assert_ne!(PostMessageW(search, WM_COMMAND, 306, close_tab as isize), 0); };
    let wait_empty = |stage: &str| {
        let deadline = Instant::now() + Duration::from_secs(10);
        while send(list, LVM_GETITEMCOUNT, 0, 0) != 0 {
            assert!(Instant::now() < deadline, "closed tab remained in All Tabs after {stage}; selected={}, enabled={}, foreground={}, target_tabs={}", send(list, LVM_GETNEXTITEM, usize::MAX, LVNI_SELECTED as isize), unsafe { IsWindowEnabled(close_tab) }, unsafe { GetForegroundWindow() == search }, send(unsafe { GetDlgItem(target, 202) }, TCM_GETITEMCOUNT, 0, 0));
            thread::sleep(Duration::from_millis(25));
        }
    };
    search_for("selected to close");
    click();
    let dialog = wait_dialog();
    let mut rect = unsafe { std::mem::zeroed::<windows_sys::Win32::Foundation::RECT>() };
    assert_ne!(unsafe { GetWindowRect(dialog, &mut rect) }, 0);
    let point = windows_sys::Win32::Foundation::POINT { x: (rect.left + rect.right) / 2, y: (rect.top + rect.bottom) / 2 };
    assert_eq!(unsafe { GetAncestor(WindowFromPoint(point), GA_ROOT) }, dialog, "close confirmation must be above the pinned list");
    send(dialog, WM_COMMAND, IDCANCEL as usize, 0);
    assert_eq!(send(list, LVM_GETITEMCOUNT, 0, 0), 1, "cancel must keep the selected tab");
    click();
    send(wait_dialog(), WM_COMMAND, IDNO as usize, 0);
    wait_empty("discard");
    assert_ne!(unsafe { IsWindowVisible(search) }, 0);
    assert_ne!(unsafe { GetWindowLongPtrW(search, GWL_EXSTYLE) } & WS_EX_TOPMOST as isize, 0);
    search_for("saved-note.txt");
    click();
    wait_empty("closing the saved file");
    assert_eq!(std::fs::read(&file).unwrap(), b"saved file stays");
    search_for("owner keep");
    click();
    send(wait_dialog(), WM_COMMAND, IDNO as usize, 0);
    wait_empty("closing the owner");
    assert_ne!(unsafe { IsWindowVisible(search) }, 0, "the pinned list must survive closing its owner's last tab");
    assert_eq!(unsafe { GetWindow(search, GW_OWNER) }, target);
    send(search, WM_CLOSE, 0, 0);
    stop(&mut app, &[target]);
    let editor = Editor::open(&session).unwrap();
    assert_eq!(editor.windows().len(), 1);
    assert_eq!(editor.windows()[0].id, target_id);
    assert_eq!(editor.windows()[0].tabs.len(), 1);
    assert_eq!(editor.windows()[0].tabs[0].text, "target keep");
}

#[test]
#[ntest::timeout(90000)]
fn all_tabs_keeps_position_when_selected_tab_closes() {
    use windows_sys::Win32::UI::Controls::{LVM_ENSUREVISIBLE, LVM_GETTOPINDEX};
    assert_eq!(std::env::var("NR_GUI_TEST").as_deref(), Ok("1"));
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("list-position.sqlite");
    {
        let mut store = Store::open(&path).unwrap();
        let tabs = (0..80).map(|i| Tab { id: format!("position-tab-{i}"), path: None,
            text: format!("note {i}"), encoding: Encoding::Utf8, dirty: false, baseline: None,
            label: Some(format!("note {i:02}")), selection_start: 0, selection_end: 0 }).collect();
        let mut window = Window { id: "position-window".into(), revision: 0, x: 100, y: 100,
            width: 800, height: 600, active_tab: 0, word_wrap: false, tabs };
        store.save_window(&mut window).unwrap();
    }
    let mut app = start(&path);
    let main = wait_for_windows(&mut app, 1)[0];
    send(main, WM_COMMAND, 142, 0);
    let search = visible_windows(app.0.id()).into_iter().find(|h| current_window_class(*h) == "RustNotepadTabSearch").unwrap();
    let list = unsafe { GetDlgItem(search, 302) };
    let process = unsafe { OpenProcess(PROCESS_VM_OPERATION | PROCESS_VM_WRITE, 0, app.0.id()) };
    assert!(!process.is_null());
    let memory = unsafe { VirtualAllocEx(process, std::ptr::null(), std::mem::size_of::<LVITEMW>(), MEM_RESERVE | MEM_COMMIT, PAGE_READWRITE) };
    assert!(!memory.is_null());
    let select = |index: usize| {
        let mut item: LVITEMW = unsafe { std::mem::zeroed() };
        item.stateMask = LVIS_SELECTED | LVIS_FOCUSED;
        item.state = LVIS_SELECTED | LVIS_FOCUSED;
        assert_ne!(unsafe { WriteProcessMemory(process, memory, (&item as *const LVITEMW).cast(), std::mem::size_of::<LVITEMW>(), std::ptr::null_mut()) }, 0);
        send(list, LVM_SETITEMSTATE, index, memory as isize);
        send(list, LVM_ENSUREVISIBLE, index, 0);
        assert_eq!(send(list, LVM_GETNEXTITEM, usize::MAX, LVNI_SELECTED as isize), index as isize);
    };
    let close = |remaining| {
        send(search, WM_COMMAND, 306, unsafe { GetDlgItem(search, 306) } as isize);
        let deadline = Instant::now() + Duration::from_secs(10);
        while send(list, LVM_GETITEMCOUNT, 0, 0) != remaining {
            assert!(Instant::now() < deadline, "closed tab remained in All Tabs");
            thread::sleep(Duration::from_millis(20));
        }
    };
    select(40);
    let top = send(list, LVM_GETTOPINDEX, 0, 0);
    assert!(top > 0, "test must scroll away from the first row");
    close(79);
    assert_eq!(send(list, LVM_GETNEXTITEM, usize::MAX, LVNI_SELECTED as isize), 40, "the next tab should stay selected");
    assert_eq!(send(list, LVM_GETTOPINDEX, 0, 0), top, "the list should stay at the same scroll position");
    select(78);
    close(78);
    assert_eq!(send(list, LVM_GETNEXTITEM, usize::MAX, LVNI_SELECTED as isize), 77, "closing the last row should select its predecessor");
    unsafe { VirtualFreeEx(process, memory, 0, MEM_RELEASE); CloseHandle(process); }
    send(search, WM_CLOSE, 0, 0);
    stop(&mut app, &[main]);
    let editor = Editor::open(&path).unwrap();
    let tabs = &editor.windows()[0].tabs;
    assert_eq!(tabs.len(), 78);
    assert!(!tabs.iter().any(|t| t.id == "position-tab-40" || t.id == "position-tab-79"));
    assert!(tabs.iter().any(|t| t.id == "position-tab-41"));
}

#[test]
#[ntest::timeout(90000)]
fn window_tab_dropdown_selects_a_tab_and_preserves_the_previous_edit() {
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::{keybd_event, mouse_event, KEYEVENTF_KEYUP, MOUSEEVENTF_LEFTDOWN, MOUSEEVENTF_LEFTUP, VK_DOWN, VK_RETURN};
    assert_eq!(std::env::var("NR_GUI_TEST").as_deref(), Ok("1"));
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("window-tab-dropdown.sqlite");
    {
        let mut store = Store::open(&path).unwrap();
        let tabs = (0..30).map(|i| Tab { id: format!("dropdown-tab-{i}"), path: None,
            text: format!("note {i:02}"), encoding: Encoding::Utf8, dirty: true, baseline: None,
            label: Some(format!("note {i:02}")), selection_start: 0, selection_end: 0 }).collect();
        let mut window = Window { id: "dropdown-window".into(), revision: 0, x: 100, y: 100,
            width: 800, height: 600, active_tab: 0, word_wrap: false, tabs };
        store.save_window(&mut window).unwrap();
        let mut other = Window { id: "other-window".into(), revision: 0, x: 950, y: 100,
            width: 600, height: 500, active_tab: 0, word_wrap: false, tabs: vec![Tab { id: "other-tab".into(), path: None,
                text: "other window".into(), encoding: Encoding::Utf8, dirty: true, baseline: None,
                label: Some("other window".into()), selection_start: 0, selection_end: 0 }] };
        store.save_window(&mut other).unwrap();
    }
    let mut app = start(&path);
    let windows = wait_for_windows(&mut app, 2);
    let main = *windows.iter().find(|h| window_title(**h).contains("note 00")).unwrap();
    let button = unsafe { GetDlgItem(main, 204) };
    let edit = unsafe { GetDlgItem(main, 201) };
    assert!(!button.is_null() && unsafe { IsWindowVisible(button) } != 0);
    send(edit, EM_SETSEL, 4, 4);
    send(edit, EM_REPLACESEL, 1, wide(" changed").as_ptr() as isize);
    let mut bounds = unsafe { std::mem::zeroed::<windows_sys::Win32::Foundation::RECT>() };
    assert_ne!(unsafe { GetWindowRect(main, &mut bounds) }, 0);
    assert_ne!(unsafe { SetCursorPos(bounds.left + 150, bounds.top + 12) }, 0);
    unsafe { mouse_event(MOUSEEVENTF_LEFTDOWN, 0, 0, 0, 0); mouse_event(MOUSEEVENTF_LEFTUP, 0, 0, 0, 0); }
    let deadline = Instant::now() + Duration::from_secs(10);
    while unsafe { GetForegroundWindow() } != main { assert!(Instant::now() < deadline, "could not activate the editor"); thread::sleep(Duration::from_millis(20)); }
    let mut button_bounds = unsafe { std::mem::zeroed::<windows_sys::Win32::Foundation::RECT>() };
    assert_ne!(unsafe { GetWindowRect(button, &mut button_bounds) }, 0);
    assert_ne!(unsafe { SetCursorPos((button_bounds.left + button_bounds.right) / 2, (button_bounds.top + button_bounds.bottom) / 2) }, 0);
    unsafe { mouse_event(MOUSEEVENTF_LEFTDOWN, 0, 0, 0, 0); mouse_event(MOUSEEVENTF_LEFTUP, 0, 0, 0, 0); }
    let deadline = Instant::now() + Duration::from_secs(10);
    let menu = loop {
        if let Some(h) = visible_windows(app.0.id()).into_iter().find(|h| current_window_class(*h) == "#32768") { break h; }
        assert!(Instant::now() < deadline, "tab dropdown did not open");
        thread::sleep(Duration::from_millis(20));
    };
    thread::sleep(Duration::from_millis(300));
    let mut menu_bounds = unsafe { std::mem::zeroed::<windows_sys::Win32::Foundation::RECT>() };
    assert_ne!(unsafe { GetWindowRect(menu, &mut menu_bounds) }, 0);
    assert_ne!(unsafe { SetCursorPos((menu_bounds.left + menu_bounds.right) / 2, menu_bounds.bottom - 12) }, 0);
    unsafe { mouse_event(MOUSEEVENTF_LEFTDOWN, 0, 0, 0, 0); mouse_event(MOUSEEVENTF_LEFTUP, 0, 0, 0, 0); }
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        let mut text = [0u16; 64];
        let n = send(edit, WM_GETTEXT, text.len(), text.as_mut_ptr() as isize) as usize;
        if String::from_utf16_lossy(&text[..n]) == "note 29" { break; }
        assert!(Instant::now() < deadline, "dropdown did not select the final tab in this window: editor={:?}, foreground={}, menu_visible={}",
            String::from_utf16_lossy(&text[..n]), current_window_class(unsafe { GetForegroundWindow() }),
            visible_windows(app.0.id()).iter().any(|h| current_window_class(*h) == "#32768"));
        thread::sleep(Duration::from_millis(20));
    }
    assert_ne!(unsafe { PostMessageW(main, WM_COMMAND, 204, button as isize) }, 0);
    let deadline = Instant::now() + Duration::from_secs(10);
    while !visible_windows(app.0.id()).iter().any(|h| current_window_class(*h) == "#32768") {
        assert!(Instant::now() < deadline, "tab dropdown did not reopen");
        thread::sleep(Duration::from_millis(20));
    }
    thread::sleep(Duration::from_millis(300));
    unsafe { keybd_event(VK_DOWN as u8, 0, 0, 0); keybd_event(VK_DOWN as u8, 0, KEYEVENTF_KEYUP, 0); }
    thread::sleep(Duration::from_millis(100));
    unsafe { keybd_event(VK_RETURN as u8, 0, 0, 0); keybd_event(VK_RETURN as u8, 0, KEYEVENTF_KEYUP, 0); }
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        let mut text = [0u16; 64];
        let n = send(edit, WM_GETTEXT, text.len(), text.as_mut_ptr() as isize) as usize;
        if String::from_utf16_lossy(&text[..n]) == "note changed 00" { break; }
        assert!(Instant::now() < deadline, "keyboard navigation did not select the first tab");
        thread::sleep(Duration::from_millis(20));
    }
    stop(&mut app, &windows);
    let editor = Editor::open(&path).unwrap();
    let window = editor.windows().iter().find(|w| w.id == "dropdown-window").unwrap();
    assert_eq!(window.active_tab, 0);
    assert_eq!(window.tabs[0].text, "note changed 00");
}

#[test]
#[ntest::timeout(90000)]
fn window_tab_dropdown_navigates_more_than_one_hundred_tabs() {
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::{keybd_event, mouse_event, KEYEVENTF_KEYUP, MOUSEEVENTF_LEFTDOWN, MOUSEEVENTF_LEFTUP, VK_UP, VK_RETURN};
    assert_eq!(std::env::var("NR_GUI_TEST").as_deref(), Ok("1"));
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("overflow-tab-dropdown.sqlite");
    {
        let mut store = Store::open(&path).unwrap();
        let tabs = (0..120).map(|i| Tab { id: format!("overflow-{i}"), path: None,
            text: format!("overflow note {i:03}"), encoding: Encoding::Utf8, dirty: true, baseline: None,
            label: Some(format!("overflow note {i:03}")), selection_start: 0, selection_end: 0 }).collect();
        let mut window = Window { id: "overflow-window".into(), revision: 0, x: 100, y: 100,
            width: 800, height: 600, active_tab: 0, word_wrap: false, tabs };
        store.save_window(&mut window).unwrap();
    }
    let mut app = start(&path);
    let main = wait_for_windows(&mut app, 1)[0];
    let button = unsafe { GetDlgItem(main, 204) };
    let edit = unsafe { GetDlgItem(main, 201) };
    let mut rect = unsafe { std::mem::zeroed::<windows_sys::Win32::Foundation::RECT>() };
    assert_ne!(unsafe { GetWindowRect(main, &mut rect) }, 0);
    assert_ne!(unsafe { SetCursorPos(rect.left + 150, rect.top + 12) }, 0);
    unsafe { mouse_event(MOUSEEVENTF_LEFTDOWN, 0, 0, 0, 0); mouse_event(MOUSEEVENTF_LEFTUP, 0, 0, 0, 0); }
    let deadline = Instant::now() + Duration::from_secs(10);
    while unsafe { GetForegroundWindow() } != main { assert!(Instant::now() < deadline); thread::sleep(Duration::from_millis(20)); }
    assert_ne!(unsafe { GetWindowRect(button, &mut rect) }, 0);
    assert_ne!(unsafe { SetCursorPos((rect.left + rect.right) / 2, (rect.top + rect.bottom) / 2) }, 0);
    unsafe { mouse_event(MOUSEEVENTF_LEFTDOWN, 0, 0, 0, 0); mouse_event(MOUSEEVENTF_LEFTUP, 0, 0, 0, 0); }
    let deadline = Instant::now() + Duration::from_secs(10);
    while !visible_windows(app.0.id()).iter().any(|h| current_window_class(*h) == "#32768") {
        assert!(Instant::now() < deadline, "tab dropdown did not open"); thread::sleep(Duration::from_millis(20));
    }
    thread::sleep(Duration::from_millis(300));
    unsafe { keybd_event(VK_UP as u8, 0, 0, 0); keybd_event(VK_UP as u8, 0, KEYEVENTF_KEYUP, 0); }
    thread::sleep(Duration::from_millis(100));
    unsafe { keybd_event(VK_RETURN as u8, 0, 0, 0); keybd_event(VK_RETURN as u8, 0, KEYEVENTF_KEYUP, 0); }
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        let mut text = [0u16; 64];
        let n = send(edit, WM_GETTEXT, text.len(), text.as_mut_ptr() as isize) as usize;
        if String::from_utf16_lossy(&text[..n]) == "overflow note 119" { break; }
        assert!(Instant::now() < deadline, "keyboard navigation did not reach the last of 120 tabs");
        thread::sleep(Duration::from_millis(20));
    }
    stop(&mut app, &[main]);
}

#[test]
#[ntest::timeout(90000)]
fn all_tabs_sorts_columns_preserves_selection_and_opens_filtered_row() {
    assert_eq!(std::env::var("NR_GUI_TEST").as_deref(), Ok("1"));
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("sortable-search.sqlite");
    let alpha = dir.path().join("alpha.txt");
    let zeta = dir.path().join("zeta.txt");
    std::fs::write(&alpha, "content 2").unwrap();
    std::fs::write(&zeta, "content 1").unwrap();
    {
        let mut store = Store::open(&path).unwrap();
        for id in 1..=12 {
            let (name, file, dirty) = match id {
                1 => ("alpha".to_owned(), Some(zeta.clone()), true),
                2 => ("Alpha".to_owned(), Some(alpha.clone()), false),
                3 => ("zulu".to_owned(), None, true),
                _ => (format!("note {id:02}"), None, true),
            };
            let tab = Tab { id: format!("sort-tab-{id}"), path: file, text: format!("content {id}"),
                encoding: Encoding::Utf8, dirty, baseline: None, label: Some(name), selection_start: 0, selection_end: 0 };
            let mut tabs = vec![tab];
            if id == 3 { tabs.push(Tab { id: "sort-tab-3-other".into(), path: None,
                text: "other content".into(), encoding: Encoding::Utf8, dirty: true, baseline: None,
                label: Some("middle".into()), selection_start: 0, selection_end: 0 }); }
            let mut window = Window { id: format!("sort-window-{id}"), revision: 0, x: 100, y: 100,
                width: 800, height: 600, active_tab: usize::from(id == 3), word_wrap: false, tabs };
            store.save_window(&mut window).unwrap();
        }
    }
    let mut app = start(&path);
    let windows = wait_for_windows(&mut app, 12);
    send(windows[0], WM_COMMAND, 142, 0);
    let search = visible_windows(app.0.id()).into_iter().find(|window| {
        let mut class = [0u16; 64];
        let n = unsafe { GetClassNameW(*window, class.as_mut_ptr(), class.len() as i32) } as usize;
        String::from_utf16_lossy(&class[..n]) == "RustNotepadTabSearch"
    }).expect("All Tabs did not open");
    let list = unsafe { GetDlgItem(search, 302) };
    let filter = unsafe { GetDlgItem(search, 301) };
    let header = send(list, LVM_GETHEADER, 0, 0) as HWND;
    assert!(!header.is_null());
    assert_eq!(send(list, LVM_GETITEMCOUNT, 0, 0), 13);
    struct Remote { process: windows_sys::Win32::Foundation::HANDLE, memory: *mut std::ffi::c_void }
    impl Drop for Remote { fn drop(&mut self) { unsafe { VirtualFreeEx(self.process, self.memory, 0, MEM_RELEASE); CloseHandle(self.process); } } }
    let process = unsafe { OpenProcess(PROCESS_VM_OPERATION | PROCESS_VM_READ | PROCESS_VM_WRITE, 0, app.0.id()) };
    assert!(!process.is_null());
    let memory = unsafe { VirtualAllocEx(process, std::ptr::null(), 4096, MEM_RESERVE | MEM_COMMIT, PAGE_READWRITE) };
    assert!(!memory.is_null());
    let remote = Remote { process, memory };
    let cell = |index: usize, column: i32| -> String {
        let mut item: LVITEMW = unsafe { std::mem::zeroed() };
        item.mask = LVIF_TEXT; item.iItem = index as i32; item.iSubItem = column;
        item.cchTextMax = 1024;
        item.pszText = unsafe { remote.memory.cast::<u8>().add(512).cast() };
        assert_ne!(unsafe { WriteProcessMemory(remote.process, remote.memory, (&item as *const LVITEMW).cast(), std::mem::size_of::<LVITEMW>(), std::ptr::null_mut()) }, 0);
        assert_ne!(send(list, LVM_GETITEMW, 0, remote.memory as isize), 0, "could not read table cell");
        let mut text = [0u16; 1024];
        assert_ne!(unsafe { ReadProcessMemory(remote.process, item.pszText.cast(), text.as_mut_ptr().cast(), text.len() * 2, std::ptr::null_mut()) }, 0);
        let end = text.iter().position(|unit| *unit == 0).unwrap();
        String::from_utf16(&text[..end]).unwrap()
    };
    let click_header = |x: isize, row: usize, column: i32, expected: &str| {
        let point = (8isize << 16) | x;
        send(header, WM_LBUTTONDOWN, 1, point);
        send(header, WM_LBUTTONUP, 0, point);
        let deadline = Instant::now() + Duration::from_secs(10);
        while cell(row, column) != expected {
            assert!(Instant::now() < deadline, "column click did not produce the expected order");
            thread::sleep(Duration::from_millis(20));
        }
    };
    assert_eq!(cell(1, 2), "2");
    assert_eq!(cell(10, 2), "10");
    click_header(100, 0, 0, "● alpha");
    assert_eq!(cell(0, 0), "● alpha");
    assert_eq!(cell(1, 0), "Alpha");
    click_header(100, 0, 0, "● zulu");
    assert_eq!(cell(0, 0), "● zulu");
    let selected = send(list, LVM_GETNEXTITEM, usize::MAX, LVNI_SELECTED as isize);
    assert!(selected >= 0);
    assert_eq!(cell(selected as usize, 2), "1", "sorting changed the selected tab");
    click_header(350, 12, 1, zeta.to_str().unwrap());
    assert!(cell(12, 1).ends_with("zeta.txt"));
    click_header(350, 0, 1, zeta.to_str().unwrap());
    assert!(cell(0, 1).ends_with("zeta.txt"));
    let window_x = (0..2).map(|column| send(list, LVM_GETCOLUMNWIDTH, column, 0)).sum::<isize>() + 10;
    click_header(window_x, 0, 2, "1");
    assert_eq!(cell(1, 2), "2");
    assert_eq!(cell(10, 2), "10");
    click_header(window_x, 0, 2, "12");
    assert_eq!(cell(0, 2), "12");
    let size_x = (0..3).map(|column| send(list, LVM_GETCOLUMNWIDTH, column, 0)).sum::<isize>() + 10;
    click_header(size_x, 0, 3, "9 B");
    assert_eq!(cell(12, 3), "13 B", "size sorting must compare byte counts");
    click_header(size_x, 0, 3, "13 B");
    assert_eq!(cell(12, 3), "9 B");
    send(filter, WM_SETTEXT, 0, wide("no matching tab or path").as_ptr() as isize);
    assert_eq!(send(list, LVM_GETITEMCOUNT, 0, 0), 0);
    let count = unsafe { GetDlgItem(search, 303) };
    let mut count_text = [0u16; 64];
    let n = send(count, WM_GETTEXT, count_text.len(), count_text.as_mut_ptr() as isize) as usize;
    assert_eq!(String::from_utf16(&count_text[..n]).unwrap(), "0 tabs");
    send(filter, WM_SETTEXT, 0, wide("alpha.txt").as_ptr() as isize);
    assert_eq!(send(list, LVM_GETITEMCOUNT, 0, 0), 1);
    assert_eq!(cell(0, 2), "2");
    send(filter, WM_SETTEXT, 0, wide("zulu").as_ptr() as isize);
    assert_eq!(send(list, LVM_GETITEMCOUNT, 0, 0), 1);
    assert_eq!(cell(0, 2), "3");
    let mut rect = unsafe { std::mem::zeroed() };
    assert_ne!(unsafe { GetClientRect(header, &mut rect) }, 0);
    let point = (((rect.bottom + 8) as isize) << 16) | 300;
    unsafe { assert_ne!(PostMessageW(list, WM_LBUTTONDOWN, 1, point), 0); assert_ne!(PostMessageW(list, WM_LBUTTONUP, 0, point), 0); assert_ne!(PostMessageW(list, WM_LBUTTONDBLCLK, 1, point), 0); assert_ne!(PostMessageW(list, WM_LBUTTONUP, 0, point), 0); }
    let deadline = Instant::now() + Duration::from_secs(10);
    while unsafe { IsWindow(search) } != 0 {
        assert!(Instant::now() < deadline, "double-click did not open the filtered row");
        thread::sleep(Duration::from_millis(20));
    }
    let values: Vec<_> = windows.iter().map(|window| {
        let edit = unsafe { GetDlgItem(*window, 201) };
        let mut text = [0u16; 64];
        let n = send(edit, WM_GETTEXT, text.len(), text.as_mut_ptr() as isize) as usize;
        String::from_utf16(&text[..n]).unwrap()
    }).collect();
    assert!(values.contains(&"content 3".to_owned()), "double-click did not select the requested tab");
    assert!(!values.contains(&"other content".to_owned()));
    stop(&mut app, &windows);
}

#[test]
#[ntest::timeout(90000)]
fn all_tabs_previews_mouse_and_keyboard_without_losing_focus() {
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::{VK_DOWN, VK_END, VK_HOME, VK_NEXT, VK_PRIOR, VK_UP};
    assert_eq!(std::env::var("NR_GUI_TEST").as_deref(), Ok("1"));
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("preview.sqlite");
    {
        let mut editor = Editor::open(&path).unwrap();
        let window = editor.new_window().unwrap();
        let id = window.id.clone();
        let first = window.tabs[0].id.clone();
        editor.edit(&id, &first, "preview 0".into(), 0, 0).unwrap();
        for index in 1..8 {
            let tab = editor.add_tab(&id).unwrap().id.clone();
            editor.edit(&id, &tab, format!("preview {index}"), 0, 0).unwrap();
        }
        editor.select_tab(&id, &first).unwrap();
    }
    let mut app = start(&path);
    let main = wait_for_windows(&mut app, 1)[0];
    let tabs = unsafe { GetDlgItem(main, 202) };
    send(main, WM_COMMAND, 142, 0);
    let search = visible_windows(app.0.id()).into_iter().find(|window| window_title(*window) == "All Tabs").unwrap();
    let list = unsafe { GetDlgItem(search, 302) };
    assert_eq!(send(list, LVM_GETITEMCOUNT, 0, 0), 8);
    assert_ne!(unsafe { SetForegroundWindow(search) }, 0);
    let process = unsafe { OpenProcess(PROCESS_VM_OPERATION | PROCESS_VM_READ | PROCESS_VM_WRITE, 0, app.0.id()) };
    assert!(!process.is_null());
    let memory = unsafe { VirtualAllocEx(process, std::ptr::null(), 256, MEM_RESERVE | MEM_COMMIT, PAGE_READWRITE) };
    assert!(!memory.is_null());
    let rect = unsafe { std::mem::zeroed::<windows_sys::Win32::Foundation::RECT>() };
    assert_ne!(unsafe { WriteProcessMemory(process, memory, &rect as *const _ as *const std::ffi::c_void, std::mem::size_of_val(&rect), std::ptr::null_mut()) }, 0);
    assert_ne!(send(list, 0x100e, 1, memory as isize), 0); // LVM_GETITEMRECT
    let mut rect = rect;
    assert_ne!(unsafe { ReadProcessMemory(process, memory, &mut rect as *mut _ as *mut std::ffi::c_void, std::mem::size_of_val(&rect), std::ptr::null_mut()) }, 0);
    unsafe { VirtualFreeEx(process, memory, 0, MEM_RELEASE); CloseHandle(process); }
    let point = (((rect.top + rect.bottom) / 2) as isize) << 16 | (rect.left + 12) as isize;
    unsafe { assert_ne!(PostMessageW(list, WM_LBUTTONDOWN, 1, point), 0); assert_ne!(PostMessageW(list, WM_LBUTTONUP, 0, point), 0); }
    let wait_tab = |index: isize| {
        let deadline = Instant::now() + Duration::from_secs(10);
        while send(tabs, TCM_GETCURSEL, 0, 0) != index {
            let mut info: GUITHREADINFO = unsafe { std::mem::zeroed() };
            info.cbSize = std::mem::size_of::<GUITHREADINFO>() as u32;
            unsafe { GetGUIThreadInfo(GetWindowThreadProcessId(main, std::ptr::null_mut()), &mut info); }
            assert!(Instant::now() < deadline, "preview did not activate tab {index}; selected={}, active={}, focus_is_list={}, foreground_is_search={}", send(list, LVM_GETNEXTITEM, usize::MAX, LVNI_SELECTED as isize), send(tabs, TCM_GETCURSEL, 0, 0), info.hwndFocus == list, unsafe { GetForegroundWindow() } == search);
            thread::sleep(Duration::from_millis(20));
        }
        let mut info: GUITHREADINFO = unsafe { std::mem::zeroed() };
        info.cbSize = std::mem::size_of::<GUITHREADINFO>() as u32;
        assert_ne!(unsafe { GetGUIThreadInfo(GetWindowThreadProcessId(main, std::ptr::null_mut()), &mut info) }, 0);
        assert_eq!(info.hwndFocus, list, "preview must keep keyboard focus in All Tabs");
        assert_eq!(unsafe { GetForegroundWindow() }, search, "preview must keep All Tabs in the foreground");
    };
    assert_eq!(send(tabs, TCM_GETCURSEL, 0, 0), 0, "single click should be debounced");
    wait_tab(1);
    unsafe { assert_ne!(PostMessageW(list, WM_KEYDOWN, VK_DOWN as usize, 0), 0); assert_ne!(PostMessageW(list, WM_KEYDOWN, VK_DOWN as usize, 0), 0); }
    assert_eq!(send(tabs, TCM_GETCURSEL, 0, 0), 1, "rapid navigation should not activate intermediate tabs");
    wait_tab(3);
    for (key, expected) in [(VK_HOME, 0), (VK_END, 7), (VK_UP, 6), (VK_PRIOR, 0), (VK_NEXT, 7)] {
        println!("navigation key {key}, expected {expected}");
        assert_ne!(unsafe { PostMessageW(list, WM_KEYDOWN, key as usize, 0) }, 0);
        wait_tab(expected);
    }
    let query = unsafe { GetDlgItem(search, 301) };
    send(list, WM_KEYDOWN, VK_HOME as usize, 0);
    send(query, WM_SETTEXT, 0, wide("preview 0").as_ptr() as isize);
    thread::sleep(Duration::from_millis(300));
    assert_eq!(send(tabs, TCM_GETCURSEL, 0, 0), 7, "filtering must cancel a pending preview and not preview a newly selected row");
    unsafe { assert_ne!(PostMessageW(list, WM_KEYDOWN, 0x0d, 0), 0); assert_ne!(PostMessageW(list, WM_KEYUP, 0x0d, 0), 0); }
    let deadline = Instant::now() + Duration::from_secs(10);
    while unsafe { IsWindow(search) } != 0 {
        assert!(Instant::now() < deadline, "Enter should open the selected tab and close unpinned All Tabs");
        thread::sleep(Duration::from_millis(20));
    }
    assert_eq!(send(tabs, TCM_GETCURSEL, 0, 0), 0);
    stop(&mut app, &[main]);
}

#[test]
#[ntest::timeout(90000)]
fn all_tabs_previews_other_window_without_moving_it() {
    assert_eq!(std::env::var("NR_GUI_TEST").as_deref(), Ok("1"));
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("preview-other.sqlite");
    {
        let mut editor = Editor::open(&path).unwrap();
        for index in 0..2 {
            let window = editor.new_window().unwrap();
            let id = window.id.clone();
            let tab = window.tabs[0].id.clone();
            editor.set_bounds(&id, 100 + index * 80, 100 + index * 60, 800, 600).unwrap();
            editor.edit(&id, &tab, format!("preview window {index}"), 0, 0).unwrap();
        }
    }
    let mut app = start(&path);
    let windows = wait_for_windows(&mut app, 2);
    let main = *windows.iter().find(|window| window_title(**window).contains("preview window 0")).unwrap();
    let other = *windows.iter().find(|window| window_title(**window).contains("preview window 1")).unwrap();
    let mut before = unsafe { std::mem::zeroed::<windows_sys::Win32::Foundation::RECT>() };
    assert_ne!(unsafe { GetWindowRect(other, &mut before) }, 0);
    unsafe { SetForegroundWindow(main); }
    send(main, WM_COMMAND, 142, 0);
    let search = visible_windows(app.0.id()).into_iter().find(|window| window_title(*window) == "All Tabs").unwrap();
    let list = unsafe { GetDlgItem(search, 302) };
    assert_ne!(unsafe { SetForegroundWindow(search) }, 0);
    let process = unsafe { OpenProcess(PROCESS_VM_OPERATION | PROCESS_VM_READ | PROCESS_VM_WRITE, 0, app.0.id()) };
    assert!(!process.is_null());
    let memory = unsafe { VirtualAllocEx(process, std::ptr::null(), 256, MEM_RESERVE | MEM_COMMIT, PAGE_READWRITE) };
    assert!(!memory.is_null());
    let mut rect = unsafe { std::mem::zeroed::<windows_sys::Win32::Foundation::RECT>() };
    assert_ne!(unsafe { WriteProcessMemory(process, memory, (&rect as *const windows_sys::Win32::Foundation::RECT).cast(), std::mem::size_of_val(&rect), std::ptr::null_mut()) }, 0);
    assert_ne!(send(list, 0x100e, 1, memory as isize), 0);
    assert_ne!(unsafe { ReadProcessMemory(process, memory, (&mut rect as *mut windows_sys::Win32::Foundation::RECT).cast(), std::mem::size_of_val(&rect), std::ptr::null_mut()) }, 0);
    unsafe { VirtualFreeEx(process, memory, 0, MEM_RELEASE); CloseHandle(process); }
    let point = (((rect.top + rect.bottom) / 2) as isize) << 16 | (rect.left + 12) as isize;
    unsafe { assert_ne!(PostMessageW(list, WM_LBUTTONDOWN, 1, point), 0); assert_ne!(PostMessageW(list, WM_LBUTTONUP, 0, point), 0); }
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        let mut next = unsafe { GetWindow(search, GW_HWNDNEXT) };
        while !next.is_null() && next != other && next != main { next = unsafe { GetWindow(next, GW_HWNDNEXT) }; }
        if next == other { break; }
        assert!(Instant::now() < deadline, "the selected editor was not brought behind All Tabs");
        thread::sleep(Duration::from_millis(20));
    }
    let mut after = unsafe { std::mem::zeroed::<windows_sys::Win32::Foundation::RECT>() };
    assert_ne!(unsafe { GetWindowRect(other, &mut after) }, 0);
    assert_eq!((after.left, after.top, after.right, after.bottom), (before.left, before.top, before.right, before.bottom));
    assert_eq!(unsafe { GetForegroundWindow() }, search);
    let mut info: GUITHREADINFO = unsafe { std::mem::zeroed() };
    info.cbSize = std::mem::size_of::<GUITHREADINFO>() as u32;
    assert_ne!(unsafe { GetGUIThreadInfo(GetWindowThreadProcessId(main, std::ptr::null_mut()), &mut info) }, 0);
    assert_eq!(info.hwndFocus, list);
    let pin = unsafe { GetDlgItem(search, 305) };
    send(pin, BM_CLICK, 0, 0);
    assert_eq!(send(pin, BM_GETCHECK, 0, 0), 1);
    unsafe { assert_ne!(PostMessageW(list, WM_LBUTTONDOWN, 1, point), 0); assert_ne!(PostMessageW(list, WM_LBUTTONUP, 0, point), 0); }
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        assert_ne!(unsafe { GetGUIThreadInfo(GetWindowThreadProcessId(main, std::ptr::null_mut()), &mut info) }, 0);
        if info.hwndFocus == list { break; }
        assert!(Instant::now() < deadline, "clicking the list did not restore keyboard focus");
        thread::sleep(Duration::from_millis(20));
    }
    let front_editor = || {
        let mut next = unsafe { GetWindow(search, GW_HWNDNEXT) };
        while !next.is_null() && next != other && next != main { next = unsafe { GetWindow(next, GW_HWNDNEXT) }; }
        next
    };
    assert_ne!(unsafe { PostMessageW(list, WM_KEYDOWN, 0x24, 0) }, 0); // Home
    let deadline = Instant::now() + Duration::from_secs(10);
    while front_editor() != main { assert!(Instant::now() < deadline); thread::sleep(Duration::from_millis(20)); }
    assert_ne!(unsafe { PostMessageW(list, WM_KEYDOWN, 0x28, 0) }, 0); // Down
    let deadline = Instant::now() + Duration::from_secs(10);
    while front_editor() != other {
        unsafe { GetGUIThreadInfo(GetWindowThreadProcessId(main, std::ptr::null_mut()), &mut info); }
        assert!(Instant::now() < deadline, "pinned preview: selected={}, foreground_is_search={}, focus_is_list={}, main_topmost={}, other_topmost={}, front_is_main={}",
            send(list, LVM_GETNEXTITEM, usize::MAX, LVNI_SELECTED as isize), unsafe { GetForegroundWindow() } == search,
            info.hwndFocus == list,
            unsafe { GetWindowLongPtrW(main, GWL_EXSTYLE) } & WS_EX_TOPMOST as isize != 0,
            unsafe { GetWindowLongPtrW(other, GWL_EXSTYLE) } & WS_EX_TOPMOST as isize != 0, front_editor() == main);
        thread::sleep(Duration::from_millis(20));
    }
    assert_ne!(unsafe { GetWindowLongPtrW(search, GWL_EXSTYLE) } & WS_EX_TOPMOST as isize, 0);
    assert_eq!(unsafe { GetWindowLongPtrW(other, GWL_EXSTYLE) } & WS_EX_TOPMOST as isize, 0, "preview must not make the editor topmost");
    assert_eq!(unsafe { GetForegroundWindow() }, search);
    send(search, WM_CLOSE, 0, 0);
    stop(&mut app, &windows);
}

#[test]
#[ntest::timeout(90000)]
fn all_tabs_size_tracks_unsaved_utf8_edits() {
    assert_eq!(std::env::var("NR_GUI_TEST").as_deref(), Ok("1"));
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("tab-sizes.sqlite");
    {
        let mut editor = Editor::open(&path).unwrap();
        let window = editor.new_window().unwrap();
        let id = window.id.clone();
        let first = window.tabs[0].id.clone();
        editor.edit(&id, &first, "é".into(), 0, 0).unwrap();
        let second = editor.add_tab(&id).unwrap().id.clone();
        editor.edit(&id, &second, "1234567890".into(), 0, 0).unwrap();
        let third = editor.add_tab(&id).unwrap().id.clone();
        editor.edit(&id, &third, "x".repeat(1200), 0, 0).unwrap();
        editor.select_tab(&id, &first).unwrap();
    }
    let mut app = start(&path);
    let main = wait_for_windows(&mut app, 1)[0];
    send(main, WM_COMMAND, 142, 0);
    let search = visible_windows(app.0.id()).into_iter().find(|window| window_title(*window) == "All Tabs").unwrap();
    let list = unsafe { GetDlgItem(search, 302) };
    let process = unsafe { OpenProcess(PROCESS_VM_OPERATION | PROCESS_VM_READ | PROCESS_VM_WRITE, 0, app.0.id()) };
    assert!(!process.is_null());
    let memory = unsafe { VirtualAllocEx(process, std::ptr::null(), 4096, MEM_RESERVE | MEM_COMMIT, PAGE_READWRITE) };
    assert!(!memory.is_null());
    let cell = |index: usize, column: i32| -> String {
        let mut item: LVITEMW = unsafe { std::mem::zeroed() };
        item.mask = LVIF_TEXT; item.iItem = index as i32; item.iSubItem = column;
        item.cchTextMax = 1024;
        item.pszText = unsafe { memory.cast::<u8>().add(512).cast() };
        assert_ne!(unsafe { WriteProcessMemory(process, memory, (&item as *const LVITEMW).cast(), std::mem::size_of::<LVITEMW>(), std::ptr::null_mut()) }, 0);
        assert_ne!(send(list, LVM_GETITEMW, 0, memory as isize), 0);
        let mut text = [0u16; 1024];
        assert_ne!(unsafe { ReadProcessMemory(process, item.pszText.cast(), text.as_mut_ptr().cast(), text.len() * 2, std::ptr::null_mut()) }, 0);
        let end = text.iter().position(|unit| *unit == 0).unwrap();
        String::from_utf16(&text[..end]).unwrap()
    };
    assert_eq!([cell(0, 3), cell(1, 3), cell(2, 3)], ["2 B", "10 B", "1.2 KB"]);
    let header = send(list, LVM_GETHEADER, 0, 0) as HWND;
    let x = (0..3).map(|column| send(list, LVM_GETCOLUMNWIDTH, column, 0)).sum::<isize>() + 10;
    let point = (8isize << 16) | x;
    send(header, WM_LBUTTONDOWN, 1, point); send(header, WM_LBUTTONUP, 0, point);
    send(header, WM_LBUTTONDOWN, 1, point); send(header, WM_LBUTTONUP, 0, point);
    let deadline = Instant::now() + Duration::from_secs(10);
    while cell(0, 3) != "1.2 KB" { assert!(Instant::now() < deadline); thread::sleep(Duration::from_millis(20)); }
    send(header, WM_LBUTTONDOWN, 1, point); send(header, WM_LBUTTONUP, 0, point);
    let deadline = Instant::now() + Duration::from_secs(10);
    while cell(0, 3) != "2 B" { assert!(Instant::now() < deadline); thread::sleep(Duration::from_millis(20)); }
    let edit = unsafe { GetDlgItem(main, 201) };
    send(edit, WM_SETTEXT, 0, wide("éééééé").as_ptr() as isize);
    let deadline = Instant::now() + Duration::from_secs(10);
    while cell(0, 3) != "10 B" || cell(1, 3) != "12 B" {
        assert!(Instant::now() < deadline, "size column did not update and re-sort after an unsaved Unicode edit");
        thread::sleep(Duration::from_millis(20));
    }
    unsafe { VirtualFreeEx(process, memory, 0, MEM_RELEASE); CloseHandle(process); }
    send(search, WM_CLOSE, 0, 0);
    stop(&mut app, &[main]);
}

#[test]
#[ntest::timeout(120000)]
fn real_taskbar_limits_windows_and_all_tabs_opens_older_window() {
    use windows::Win32::{Foundation::HWND as AutomationHwnd, System::Com::{CoCreateInstance, CoInitializeEx, CoUninitialize, CLSCTX_INPROC_SERVER, COINIT_MULTITHREADED}, UI::Accessibility::{CUIAutomation, IUIAutomation, TreeScope_Descendants}};
    assert_eq!(std::env::var("NR_GUI_TEST").as_deref(), Ok("1"));
    let tray = unsafe { FindWindowW(wide("Shell_TrayWnd").as_ptr(), std::ptr::null()) };
    assert!(!tray.is_null(), "test requires the real Explorer taskbar");
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("taskbar-cap.sqlite");
    {
        let mut store = Store::open(&path).unwrap();
        store.set_resident_enabled(false).unwrap();
        for n in 0..225 {
            let tab = Tab { id: format!("taskbar-tab-{n}"), path: None,
                text: format!("taskbar-probe-{n:02}"), encoding: Encoding::Utf8,
                dirty: true, baseline: None, label: None, selection_start: 0, selection_end: 0 };
            let mut window = Window { id: format!("taskbar-window-{n}"), revision: 0,
                x: 100, y: 100, width: 600, height: 400, active_tab: 0, word_wrap: false, tabs: vec![tab] };
            store.save_window(&mut window).unwrap();
        }
    }
    let mut app = start(&path);
    let windows = wait_for_windows(&mut app, 225);
    unsafe { CoInitializeEx(None, COINIT_MULTITHREADED).ok().unwrap(); }
    let automation: IUIAutomation = unsafe { CoCreateInstance(&CUIAutomation, None, CLSCTX_INPROC_SERVER).unwrap() };
    let group_name = || unsafe {
        let tray = automation.ElementFromHandle(AutomationHwnd(tray)).ok()?;
        let condition = automation.CreateTrueCondition().ok()?;
        let items = tray.FindAll(TreeScope_Descendants, &condition).ok()?;
        for index in 0..items.Length().ok()? {
            let Ok(item) = items.GetElement(index) else { continue; };
            let Ok(class) = item.CurrentClassName() else { continue; };
            let Ok(id) = item.CurrentAutomationId() else { continue; };
            let class = class.to_string();
            let id = id.to_string();
            if class == "Taskbar.TaskListButtonAutomationPeer" && id.to_lowercase().contains("rust-notepad") {
                return item.CurrentName().ok().map(|name| name.to_string());
            }
        }
        None
    };
    let wait_group = |expected: &str| {
        let deadline = Instant::now() + Duration::from_secs(25);
        loop {
            let name = group_name();
            if name.as_deref().is_some_and(|name| name.contains(expected)) { return; }
            assert!(Instant::now() < deadline, "Explorer taskbar group did not show {expected:?}: {name:?}");
            thread::sleep(Duration::from_millis(100));
        }
    };
    wait_group("20 running windows");
    let stable_until = Instant::now() + Duration::from_secs(2);
    while Instant::now() < stable_until {
        assert!(group_name().as_deref().is_some_and(|name| name.contains("20 running windows")), "taskbar group changed after becoming ready");
        thread::sleep(Duration::from_millis(100));
    }
    send(windows[0], WM_COMMAND, 142, 0);
    let search = visible_windows(app.0.id()).into_iter().find(|window| current_window_class(*window) == "RustNotepadTabSearch").expect("All Tabs should open");
    let list = unsafe { GetDlgItem(search, 302) };
    let query = unsafe { GetDlgItem(search, 301) };
    assert_eq!(send(list, LVM_GETITEMCOUNT, 0, 0), 225);
    send(query, WM_SETTEXT, 0, wide("taskbar-probe-24").as_ptr() as isize);
    assert_eq!(send(list, LVM_GETITEMCOUNT, 0, 0), 1);
    send(search, WM_COMMAND, IDOK as usize, 0);
    let deadline = Instant::now() + Duration::from_secs(10);
    let older = loop {
        let selected = unsafe { GetForegroundWindow() };
        if windows.contains(&selected) && current_window_title(selected).contains("taskbar-probe-24") { break selected; }
        assert!(Instant::now() < deadline, "All Tabs did not activate the selected older window");
        thread::sleep(Duration::from_millis(25));
    };
    wait_group("20 running windows");
    unsafe { ShowWindow(older, SW_MINIMIZE); ShowWindow(older, SW_RESTORE); }
    wait_group("20 running windows");
    assert_ne!(unsafe { PostMessageW(older, WM_CLOSE, 0, 0) }, 0);
    let remaining = wait_for_windows(&mut app, 224);
    wait_group("20 running windows");
    send(remaining[0], WM_COMMAND, 142, 0);
    let search = visible_windows(app.0.id()).into_iter().find(|window| current_window_class(*window) == "RustNotepadTabSearch").expect("All Tabs should reopen");
    let query = unsafe { GetDlgItem(search, 301) };
    let list = unsafe { GetDlgItem(search, 302) };
    assert_eq!(send(list, LVM_GETITEMCOUNT, 0, 0), 225);
    send(query, WM_SETTEXT, 0, wide("taskbar-probe-24").as_ptr() as isize);
    assert_eq!(send(list, LVM_GETITEMCOUNT, 0, 0), 1);
    send(search, WM_COMMAND, IDOK as usize, 0);
    let windows = wait_for_windows(&mut app, 225);
    wait_group("20 running windows");
    let stable_until = Instant::now() + Duration::from_secs(2);
    while Instant::now() < stable_until {
        assert!(group_name().as_deref().is_some_and(|name| name.contains("20 running windows")), "taskbar group changed after reopening the older window");
        thread::sleep(Duration::from_millis(100));
    }
    stop(&mut app, &windows);
    let editor = Editor::open(&path).unwrap();
    assert_eq!(editor.windows().len(), 225);
    assert_eq!(editor.windows().iter().map(|window| window.tabs.len()).sum::<usize>(), 225);
    for n in 0..225 {
        assert!(editor.windows().iter().flat_map(|window| &window.tabs).any(|tab| tab.text == format!("taskbar-probe-{n:02}") && tab.dirty));
    }
    drop(editor);
    let mut app = start(&path);
    let windows = wait_for_windows(&mut app, 225);
    wait_group("20 running windows");
    drop(automation);
    unsafe { CoUninitialize(); }
    stop(&mut app, &windows);
}

#[test]
#[ntest::timeout(180000)]
fn all_tabs_content_search_remains_usable_with_110_windows() {
    assert_eq!(std::env::var("NR_GUI_TEST").as_deref(), Ok("1"));
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("content-scale.sqlite");
    {
        let mut store = Store::open(&path).unwrap();
        store.set_resident_enabled(false).unwrap();
        for id in 0..110 {
            let tabs = (0..3).map(|n| Tab {
                id: format!("content-scale-{id}-{n}"), path: None,
                text: format!("Window {id} tab {n}\n{}{}", "ordinary text ".repeat(150), if id == 109 && n == 1 { " DISTINCTSEARCHMARKER" } else { "" }),
                encoding: Encoding::Utf8, dirty: true, baseline: None, label: None,
                selection_start: 0, selection_end: 0,
            }).collect();
            let mut window = Window { id: format!("content-scale-{id}"), revision: 0,
                x: 100, y: 100, width: 800, height: 600, active_tab: 0, word_wrap: false, tabs };
            store.save_window(&mut window).unwrap();
        }
    }
    let start_time = Instant::now();
    let mut app = start(&path);
    let windows = wait_for_windows(&mut app, 110);
    println!("110 windows and 330 tabs restored in {:?}", start_time.elapsed());
    let edit = unsafe { GetDlgItem(windows[0], 201) };
    let typing = Instant::now();
    send(edit, WM_CHAR, 'X' as usize, 0);
    println!("One edit message: {:?}", typing.elapsed());
    let opening = Instant::now();
    send(windows[0], WM_COMMAND, 142, 0);
    let search = visible_windows(app.0.id()).into_iter().find(|window| current_window_class(*window) == "RustNotepadTabSearch").unwrap();
    let query = unsafe { GetDlgItem(search, 301) };
    let list = unsafe { GetDlgItem(search, 302) };
    assert_eq!(send(list, LVM_GETITEMCOUNT, 0, 0), 330);
    println!("Open All Tabs with 330 rows: {:?}", opening.elapsed());
    let typing_with_list = Instant::now();
    send(edit, WM_CHAR, 'Y' as usize, 0);
    println!("One edit message with All Tabs open: {:?}", typing_with_list.elapsed());
    let content = unsafe { GetDlgItem(search, 307) };
    send(content, BM_CLICK, 0, 0);
    let searching = Instant::now();
    send(query, WM_SETTEXT, 0, wide("distinctsearchmarker").as_ptr() as isize);
    let deadline = Instant::now() + Duration::from_secs(15);
    while send(list, LVM_GETITEMCOUNT, 0, 0) != 1 {
        assert!(Instant::now() < deadline, "content search did not finish with the expected result");
        thread::sleep(Duration::from_millis(25));
    }
    println!("Search across 330 tab bodies (including debounce): {:?}", searching.elapsed());
    let target = *windows.iter().find(|window| window_title(**window).contains("Window 109 tab 0")).expect("target window not found");
    let target_tabs = unsafe { GetDlgItem(target, 202) };
    let header = send(list, LVM_GETHEADER, 0, 0) as HWND;
    let mut bounds = unsafe { std::mem::zeroed::<windows_sys::Win32::Foundation::RECT>() };
    assert_ne!(unsafe { GetClientRect(header, &mut bounds) }, 0);
    let point = (((bounds.bottom + 8) as isize) << 16) | 10;
    unsafe { assert_ne!(SetForegroundWindow(search), 0); assert_ne!(PostMessageW(list, WM_LBUTTONDOWN, 1, point), 0); assert_ne!(PostMessageW(list, WM_LBUTTONUP, 0, point), 0); }
    let preview = Instant::now();
    let deadline = preview + Duration::from_secs(10);
    while send(target_tabs, TCM_GETCURSEL, 0, 0) != 1 {
        assert!(Instant::now() < deadline, "filtered result did not preview in the 330-tab session");
        thread::sleep(Duration::from_millis(20));
    }
    println!("Filtered preview across 330 tabs (including debounce): {:?}", preview.elapsed());
    assert_eq!(unsafe { GetForegroundWindow() }, search);
    send(search, WM_COMMAND, IDOK as usize, 0);
    assert_eq!(send(unsafe { GetDlgItem(windows[109], 202) }, TCM_GETITEMCOUNT, 0, 0), 3);
    stop(&mut app, &windows);
}

#[test]
#[ntest::timeout(90000)]
fn all_tabs_option_searches_current_content_across_windows() {
    assert_eq!(std::env::var("NR_GUI_TEST").as_deref(), Ok("1"));
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("content-search.sqlite");
    {
        let mut editor = Editor::open(&path).unwrap();
        let first = editor.new_window().unwrap();
        let first_id = first.id.clone();
        let tab_id = first.tabs[0].id.clone();
        editor.edit(&first_id, &tab_id, "First title\nbody has hidden needle".into(), 0, 0).unwrap();
        let second = editor.new_window().unwrap();
        let second_id = second.id.clone();
        let tab_id = second.tabs[0].id.clone();
        editor.edit(&second_id, &tab_id, "Second title\nСекретный текст".into(), 0, 0).unwrap();
        let other = editor.add_tab(&second_id).unwrap().id.clone();
        editor.edit(&second_id, &other, "Other title".into(), 0, 0).unwrap();
    }
    let mut app = start(&path);
    let windows = wait_for_windows(&mut app, 2);
    let text_of = |window| {
        let edit = unsafe { GetDlgItem(window, 201) };
        let mut buffer = [0u16; 128];
        let length = send(edit, WM_GETTEXT, buffer.len(), buffer.as_mut_ptr() as isize) as usize;
        String::from_utf16(&buffer[..length]).unwrap()
    };
    let first = *windows.iter().find(|window| text_of(**window).starts_with("First title")).unwrap();
    let second = *windows.iter().find(|window| text_of(**window) == "Other title").unwrap();
    let edit = unsafe { GetDlgItem(first, 201) };
    let end = send(edit, WM_GETTEXTLENGTH, 0, 0);
    send(edit, EM_SETSEL, end as usize, end);
    for unit in " freshmark".encode_utf16() { send(edit, WM_CHAR, unit as usize, 0); }
    send(first, WM_COMMAND, 142, 0);
    let search = visible_windows(app.0.id()).into_iter().find(|window| current_window_class(*window) == "RustNotepadTabSearch").unwrap();
    let query = unsafe { GetDlgItem(search, 301) };
    let list = unsafe { GetDlgItem(search, 302) };
    let content = unsafe { GetDlgItem(search, 307) };
    assert!(!content.is_null());
    let wait_count = |expected| {
        let deadline = Instant::now() + Duration::from_secs(10);
        while send(list, LVM_GETITEMCOUNT, 0, 0) != expected {
            assert!(Instant::now() < deadline, "content search did not reach {expected} results");
            thread::sleep(Duration::from_millis(25));
        }
    };
    send(query, WM_SETTEXT, 0, wide("FRESHMARK").as_ptr() as isize);
    wait_count(0);
    send(content, BM_CLICK, 0, 0);
    wait_count(1);
    send(query, WM_SETTEXT, 0, wide("сЕкРеТнЫй").as_ptr() as isize);
    // Force the pending search through the same Enter path a user can take.
    send(search, WM_COMMAND, IDOK as usize, 0);
    let deadline = Instant::now() + Duration::from_secs(10);
    while unsafe { IsWindow(search) } != 0 {
        assert!(Instant::now() < deadline, "opening a content result did not close search");
        thread::sleep(Duration::from_millis(25));
    }
    assert_eq!(text_of(second), "Second title\nСекретный текст");
    stop(&mut app, &windows);
    let editor = Editor::open(&path).unwrap();
    assert!(editor.windows().iter().flat_map(|window| &window.tabs).any(|tab| tab.text.ends_with(" freshmark")));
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
    let edit_of = |hwnd| unsafe { GetDlgItem(hwnd, 201) };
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
        assert_eq!(send(list, LVM_GETITEMCOUNT, 0, 0), 3);
        for unit in query.encode_utf16() { send(edit, WM_CHAR, unit as usize, 0); }
        assert_eq!(send(list, LVM_GETITEMCOUNT, 0, 0), expected_count);
        let header = send(list, LVM_GETHEADER, 0, 0) as HWND;
        let mut rect = unsafe { std::mem::zeroed() };
        assert_ne!(unsafe { GetClientRect(header, &mut rect) }, 0);
        let point = (((rect.bottom + 8) as isize) << 16) | 300;
        unsafe { assert_ne!(PostMessageW(list, WM_LBUTTONDOWN, 1, point), 0); assert_ne!(PostMessageW(list, WM_LBUTTONUP, 0, point), 0); assert_ne!(PostMessageW(list, WM_LBUTTONDBLCLK, 1, point), 0); assert_ne!(PostMessageW(list, WM_LBUTTONUP, 0, point), 0); }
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
fn undo_history_preserves_large_document_during_repeated_edits() {
    assert_eq!(std::env::var("NR_GUI_TEST").as_deref(), Ok("1"));
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("large-undo.sqlite");
    let original = "a".repeat(1024 * 1024);
    {
        let mut editor = Editor::open(&path).unwrap();
        let window = editor.new_window().unwrap();
        let id = window.id.clone(); let tab = window.tabs[0].id.clone();
        editor.edit(&id, &tab, original.clone(), original.len() as u32, original.len() as u32).unwrap();
    }
    let mut app = start(&path);
    let windows = wait_for_windows(&mut app, 1);
    let edit = unsafe { GetDlgItem(windows[0], 201) };
    let started = Instant::now();
    for _ in 0..20 { send(edit, WM_CHAR, 'x' as usize, 0); }
    println!("20 edits in a 1 MiB document: {:?}", started.elapsed());
    for _ in 0..20 { assert_ne!(send(edit, EM_UNDO, 0, 0), 0); }
    let mut buffer = vec![0u16; original.len() + 32];
    let n = send(edit, WM_GETTEXT, buffer.len(), buffer.as_mut_ptr() as isize) as usize;
    assert_eq!(String::from_utf16(&buffer[..n]).unwrap(), original);
    stop(&mut app, &windows);
    let mut app = start(&path);
    let windows = wait_for_windows(&mut app, 1);
    let edit = unsafe { GetDlgItem(windows[0], 201) };
    let n = send(edit, WM_GETTEXT, buffer.len(), buffer.as_mut_ptr() as isize) as usize;
    assert_eq!(String::from_utf16(&buffer[..n]).unwrap(), original);
    stop(&mut app, &windows);
}

#[test]
#[ntest::timeout(90000)]
fn multi_level_undo_redo_survives_tab_switch_wrap_and_split() {
    assert_eq!(std::env::var("NR_GUI_TEST").as_deref(), Ok("1"));
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("undo.sqlite");
    let base = "base\r\n🦀";
    {
        let mut editor = Editor::open(&path).unwrap();
        let window = editor.new_window().unwrap();
        let id = window.id.clone(); let first = window.tabs[0].id.clone();
        editor.edit(&id, &first, base.into(), 0, 0).unwrap();
        let second = editor.add_tab(&id).unwrap().id.clone();
        editor.edit(&id, &second, "second".into(), 0, 0).unwrap();
        editor.select_tab(&id, &first).unwrap();
    }
    let mut app = start(&path);
    let windows = wait_for_windows(&mut app, 1);
    let hwnd = windows[0];
    let mut edit = unsafe { GetDlgItem(hwnd, 201) };
    let tabs = unsafe { GetDlgItem(hwnd, 202) };
    let read = |edit| {
        let mut buffer = [0u16; 128];
        let n = send(edit, WM_GETTEXT, buffer.len(), buffer.as_mut_ptr() as isize) as usize;
        String::from_utf16(&buffer[..n]).unwrap()
    };
    let end = send(edit, WM_GETTEXTLENGTH, 0, 0);
    send(edit, EM_SETSEL, end as usize, end);
    for unit in "123🐈".encode_utf16() { send(edit, WM_CHAR, unit as usize, 0); }
    assert_eq!(read(edit), format!("{base}123🐈"));
    for expected in [format!("{base}123"), format!("{base}12"), format!("{base}1"), base.to_owned()] {
        assert_ne!(send(edit, EM_UNDO, 0, 0), 0);
        assert_eq!(read(edit), expected);
    }
    assert_eq!(send(edit, EM_CANUNDO, 0, 0), 0);
    for expected in [format!("{base}1"), format!("{base}12"), format!("{base}123"), format!("{base}123🐈")] {
        send(hwnd, WM_COMMAND, 148, 0);
        assert_eq!(read(edit), expected);
    }
    let point = (10isize << 16) | 250;
    send(tabs, WM_LBUTTONDOWN, 1, point); send(tabs, WM_LBUTTONUP, 0, point);
    assert_eq!(read(edit), "second");
    let end = send(edit, WM_GETTEXTLENGTH, 0, 0);
    send(edit, EM_SETSEL, end as usize, end);
    send(edit, WM_CHAR, 'q' as usize, 0);
    assert_ne!(send(edit, EM_UNDO, 0, 0), 0);
    assert_eq!(read(edit), "second");
    let point = (10isize << 16) | 10;
    send(tabs, WM_LBUTTONDOWN, 1, point); send(tabs, WM_LBUTTONUP, 0, point);
    assert_eq!(read(edit), format!("{base}123🐈"));
    assert_ne!(send(edit, EM_UNDO, 0, 0), 0);
    assert_eq!(read(edit), format!("{base}123"));
    send(edit, WM_CHAR, 'X' as usize, 0);
    assert_eq!(read(edit), format!("{base}123X"));
    send(hwnd, WM_COMMAND, 148, 0);
    assert_eq!(read(edit), format!("{base}123X"), "new edits must clear redo");
    let previous_wrap = send(edit, 2269, 0, 0); // SCI_GETWRAPMODE
    unsafe { assert_ne!(PostMessageW(hwnd, WM_COMMAND, 143, 0), 0); }
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        edit = unsafe { GetDlgItem(hwnd, 201) };
        if !edit.is_null() && send(edit, 2269, 0, 0) != previous_wrap { break; }
        assert!(Instant::now() < deadline); thread::sleep(Duration::from_millis(25));
    }
    assert_ne!(send(edit, EM_UNDO, 0, 0), 0);
    assert_eq!(read(edit), format!("{base}123"));
    assert_ne!(send(edit, EM_UNDO, 0, 0), 0);
    assert_eq!(read(edit), format!("{base}12"));
    send(hwnd, WM_COMMAND, 148, 0); send(hwnd, WM_COMMAND, 148, 0);
    assert_eq!(read(edit), format!("{base}123X"));
    send(hwnd, WM_COMMAND, 109, 0);
    let windows = wait_for_windows(&mut app, 2);
    let second_window = *windows.iter().find(|window| **window != hwnd).unwrap();
    let second_edit = unsafe { GetDlgItem(second_window, 201) };
    assert_eq!(read(second_edit), "second");
    send(second_window, WM_COMMAND, 148, 0);
    assert_eq!(read(second_edit), "secondq");
    stop(&mut app, &windows);
    let mut app = start(&path);
    let windows = wait_for_windows(&mut app, 2);
    let restored: HashSet<_> = windows.iter().map(|window| read(unsafe { GetDlgItem(*window, 201) })).collect();
    assert_eq!(restored, HashSet::from([format!("{base}123X"), "secondq".to_owned()]));
    stop(&mut app, &windows);
}

#[test]
#[ntest::timeout(90000)]
fn print_to_real_pdf_preserves_content_selection_and_page_ranges() {
    assert_eq!(std::env::var("NR_GUI_TEST").as_deref(), Ok("1"));
    struct ChildSearch { class: &'static str, id: Option<i32>, result: HWND }
    unsafe extern "system" fn find_child(hwnd: HWND, param: LPARAM) -> i32 {
        unsafe {
            let request = &mut *(param as *mut ChildSearch);
            let mut class = [0u16; 64];
            let len = GetClassNameW(hwnd, class.as_mut_ptr(), class.len() as i32) as usize;
            if String::from_utf16_lossy(&class[..len]) == request.class && request.id.is_none_or(|id| GetDlgCtrlID(hwnd) == id) {
                request.result = hwnd; return 0;
            }
            1
        }
    }
    let child = |parent, class, id| {
        let mut request = ChildSearch { class, id, result: std::ptr::null_mut() };
        unsafe { EnumChildWindows(parent, Some(find_child), &mut request as *mut _ as isize); }
        request.result
    };
    struct Remote { process: windows_sys::Win32::Foundation::HANDLE, memory: *mut std::ffi::c_void }
    impl Drop for Remote { fn drop(&mut self) { unsafe { VirtualFreeEx(self.process, self.memory, 0, MEM_RELEASE); CloseHandle(self.process); } } }
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("print.sqlite");
    let text = (0..240).map(|line| format!("MARKER{line:03} — a sample line\r\n")).collect::<String>();
    {
        let mut editor = Editor::open(&path).unwrap();
        let window = editor.new_window().unwrap();
        let id = window.id.clone(); let tab = window.tabs[0].id.clone();
        editor.edit(&id, &tab, text.clone(), 0, 0).unwrap();
    }
    let mut app = start(&path);
    let windows = wait_for_windows(&mut app, 1);
    let hwnd = windows[0];
    let edit = unsafe { GetDlgItem(hwnd, 201) };
    let process = unsafe { OpenProcess(PROCESS_VM_OPERATION | PROCESS_VM_READ | PROCESS_VM_WRITE, 0, app.0.id()) };
    assert!(!process.is_null(), "could not access the test application's list view");
    let memory = unsafe { VirtualAllocEx(process, std::ptr::null(), 4096, MEM_COMMIT | MEM_RESERVE, PAGE_READWRITE) };
    assert!(!memory.is_null(), "could not allocate a list-view request in the test application");
    let remote = Remote { process, memory };
    let printer_item = |list: HWND, index: usize| {
        let mut item: LVITEMW = unsafe { std::mem::zeroed() };
        item.iSubItem = 0; item.cchTextMax = 512;
        item.pszText = unsafe { remote.memory.cast::<u8>().add(512).cast() };
        assert_ne!(unsafe { WriteProcessMemory(remote.process, remote.memory, (&item as *const LVITEMW).cast(), std::mem::size_of::<LVITEMW>(), std::ptr::null_mut()) }, 0);
        let count = send(list, LVM_GETITEMTEXTW, index, remote.memory as isize) as usize;
        let mut buffer = [0u16; 512];
        assert!(count < buffer.len());
        if count == 0 { return String::new(); }
        assert_ne!(unsafe { ReadProcessMemory(remote.process, item.pszText.cast(), buffer.as_mut_ptr().cast(), count * 2, std::ptr::null_mut()) }, 0);
        String::from_utf16(&buffer[..count]).unwrap()
    };
    let print_pdf = |filename: &std::path::Path, mode: u8| {
        unsafe { assert_ne!(PostMessageW(hwnd, WM_COMMAND, 170, 0), 0); }
        let deadline = Instant::now() + Duration::from_secs(20);
        let dialog = loop {
            if let Some(window) = visible_windows(app.0.id()).into_iter().find(|window| {
                let mut title = [0u16; 128]; let n = unsafe { GetWindowTextW(*window, title.as_mut_ptr(), title.len() as i32) } as usize;
                String::from_utf16_lossy(&title[..n]) == "Print" && !child(*window, "SysListView32", None).is_null()
            }) { break window; }
            assert!(Instant::now() < deadline, "print dialog did not appear"); thread::sleep(Duration::from_millis(25));
        };
        let list = child(dialog, "SysListView32", None);
        let deadline = Instant::now() + Duration::from_secs(20);
        let pdf = loop {
            let count = send(list, LVM_GETITEMCOUNT, 0, 0) as usize;
            if let Some(index) = (0..count).find(|&index| printer_item(list, index) == "Microsoft Print to PDF") { break index; }
            assert!(Instant::now() < deadline, "Microsoft Print to PDF is unavailable"); thread::sleep(Duration::from_millis(50));
        };
        let mut item: LVITEMW = unsafe { std::mem::zeroed() };
        item.stateMask = LVIS_SELECTED | LVIS_FOCUSED;
        assert_ne!(unsafe { WriteProcessMemory(remote.process, remote.memory, (&item as *const LVITEMW).cast(), std::mem::size_of::<LVITEMW>(), std::ptr::null_mut()) }, 0);
        send(list, LVM_SETITEMSTATE, usize::MAX, remote.memory as isize);
        item.state = LVIS_SELECTED | LVIS_FOCUSED;
        assert_ne!(unsafe { WriteProcessMemory(remote.process, remote.memory, (&item as *const LVITEMW).cast(), std::mem::size_of::<LVITEMW>(), std::ptr::null_mut()) }, 0);
        assert_ne!(send(list, LVM_SETITEMSTATE, pdf, remote.memory as isize), 0);
        let selected = send(list, LVM_GETNEXTITEM, usize::MAX, LVNI_SELECTED as isize) as i32;
        assert_eq!(selected, pdf as i32, "refusing to print to any other printer");
        assert_eq!(printer_item(list, selected as usize), "Microsoft Print to PDF");
        if mode == 1 {
            let radio = child(dialog, "Button", Some(1057)); assert!(!radio.is_null()); send(radio, BM_CLICK, 0, 0);
        } else if mode == 2 {
            let radio = child(dialog, "Button", Some(1059)); assert!(!radio.is_null()); send(radio, BM_CLICK, 0, 0);
            let range = child(dialog, "Edit", Some(1152)); assert!(!range.is_null());
            send(range, WM_SETTEXT, 0, wide("2").as_ptr() as isize);
        }
        let print_button = child(dialog, "Button", Some(IDOK)); assert!(!print_button.is_null());
        unsafe { assert_ne!(PostMessageW(print_button, BM_CLICK, 0, 0), 0); }
        let deadline = Instant::now() + Duration::from_secs(30);
        let save = loop {
            if let Some(window) = visible_windows(app.0.id()).into_iter().find(|window| {
                let mut title = [0u16; 128]; let n = unsafe { GetWindowTextW(*window, title.as_mut_ptr(), title.len() as i32) } as usize;
                String::from_utf16_lossy(&title[..n]) == "Save Print Output As" && !child(*window, "Edit", Some(1001)).is_null()
            }) { break window; }
            assert!(Instant::now() < deadline, "PDF output dialog did not appear"); thread::sleep(Duration::from_millis(25));
        };
        let progress = visible_windows(app.0.id()).into_iter()
            .find(|window| !unsafe { GetDlgItem(*window, 701) }.is_null()).expect("print progress window must be visible");
        if mode == 3 {
            let cancel = child(save, "Button", Some(IDCANCEL)); assert!(!cancel.is_null());
            unsafe { assert_ne!(PostMessageW(cancel, BM_CLICK, 0, 0), 0); }
            let deadline = Instant::now() + Duration::from_secs(10);
            while unsafe { IsWindow(save) } != 0 {
                assert!(Instant::now() < deadline, "PDF output dialog did not close after cancellation");
                thread::sleep(Duration::from_millis(25));
            }
            while unsafe { IsWindow(progress) } != 0 {
                assert!(Instant::now() < deadline, "cancelled print job did not finish");
                thread::sleep(Duration::from_millis(25));
            }
            let deadline = Instant::now() + Duration::from_secs(3);
            while Instant::now() < deadline {
                for window in visible_windows(app.0.id()) {
                    let mut title = [0u16; 128];
                    let n = unsafe { GetWindowTextW(window, title.as_mut_ptr(), title.len() as i32) } as usize;
                    if String::from_utf16_lossy(&title[..n]) == "NR" {
                        let message = child(window, "Static", Some(65535));
                        let mut buffer = [0u16; 512];
                        let n = if message.is_null() { 0 } else { send(message, WM_GETTEXT, buffer.len(), buffer.as_mut_ptr() as isize) as usize };
                        if n > 0 { panic!("cancelling PDF output showed an error: {}", String::from_utf16_lossy(&buffer[..n])); }
                    }
                }
                thread::sleep(Duration::from_millis(50));
            }
            assert!(!filename.exists(), "cancelling must not create the output file");
            return String::new();
        }
        let name = child(save, "Edit", Some(1001));
        send(name, WM_SETTEXT, 0, wide(&filename.to_string_lossy()).as_ptr() as isize);
        let save_button = child(save, "Button", Some(IDOK)); assert!(!save_button.is_null());
        unsafe { assert_ne!(PostMessageW(save_button, BM_CLICK, 0, 0), 0); }
        let deadline = Instant::now() + Duration::from_secs(30);
        if mode == 4 || mode == 5 {
            let status = unsafe { GetDlgItem(progress, 702) };
            loop {
                assert_ne!(unsafe { IsWindow(progress) }, 0, "print job finished before cancellation could be tested");
                let mut buffer = [0u16; 128];
                let n = send(status, WM_GETTEXT, buffer.len(), buffer.as_mut_ptr() as isize) as usize;
                let status = String::from_utf16(&buffer[..n]).unwrap();
                if status.starts_with("Preparing pages") || status.starts_with("Printing page") { break; }
                assert!(Instant::now() < deadline, "the real print job did not start");
                thread::sleep(Duration::from_millis(25));
            }
            if mode == 4 {
                let end = send(edit, WM_GETTEXTLENGTH, 0, 0);
                send(edit, EM_SETSEL, end as usize, end);
                send(edit, WM_CHAR, '!' as usize, 0);
                assert_eq!(send(edit, WM_GETTEXTLENGTH, 0, 0), end + 1, "editing must remain responsive while printing");
            } else {
                assert_ne!(unsafe { PostMessageW(hwnd, WM_CLOSE, 0, 0) }, 0);
                while unsafe { IsWindow(hwnd) } != 0 {
                    assert!(Instant::now() < deadline, "the editor did not close while printing");
                    thread::sleep(Duration::from_millis(25));
                }
                assert_ne!(unsafe { IsWindow(progress) }, 0, "print progress must remain available after closing the editor");
            }
            if mode == 5 { assert_ne!(unsafe { PostMessageW(progress, WM_KEYDOWN, 0x1b, 0) }, 0); }
            else { send(progress, WM_COMMAND, 701, 0); }
            while unsafe { IsWindow(progress) } != 0 {
                assert!(Instant::now() < deadline, "the active print job did not respond to cancellation");
                thread::sleep(Duration::from_millis(25));
            }
            return String::new();
        }
        loop {
            if filename.is_file() {
                if let Ok(output) = Command::new("pdftotext").args(["-enc", "UTF-8", "-layout"]).arg(filename).arg("-").output() {
                    if output.status.success() {
                        while unsafe { IsWindow(progress) } != 0 {
                            assert!(Instant::now() < deadline, "the completed PDF job did not close its progress window");
                            thread::sleep(Duration::from_millis(25));
                        }
                        return String::from_utf8(output.stdout).unwrap();
                    }
                }
            }
            assert!(Instant::now() < deadline, "PDF output was not readable"); thread::sleep(Duration::from_millis(100));
        }
    };
    let all = print_pdf(&dir.path().join("all.pdf"), 0);
    for line in 0..240 { assert_eq!(all.matches(&format!("MARKER{line:03}")).count(), 1, "printed document lost or duplicated line {line}"); }
    let pages: Vec<_> = all.split('\u{c}').filter(|page| !page.trim().is_empty()).collect();
    assert!(pages.len() >= 2, "the long sample must span multiple pages");
    for (index, page) in pages.iter().enumerate() {
        assert!(page.contains("Untitled"), "default header must identify the document");
        assert!(page.contains(&format!("Page {}", index + 1)), "default footer must show the page number");
    }
    let page_two = print_pdf(&dir.path().join("page-two.pdf"), 2);
    assert_eq!(page_two.trim(), pages[1].trim());
    send(edit, EM_SETSEL, 0, 9);
    let selected = print_pdf(&dir.path().join("selection.pdf"), 1);
    assert_eq!(selected.matches("MARKER000").count(), 1);
    assert!(!selected.contains("MARKER001"));
    assert!(selected.contains("Untitled") && selected.contains("Page 1"));
    let fields_dialog = || {
        assert_ne!(unsafe { PostMessageW(hwnd, WM_COMMAND, 173, 0) }, 0);
        let deadline = Instant::now() + Duration::from_secs(10);
        loop {
            if let Some(window) = visible_windows(app.0.id()).into_iter().find(|window| !unsafe { GetDlgItem(*window, 601) }.is_null()) { return window; }
            if let Some(alert) = visible_windows(app.0.id()).into_iter().find(|window| {
                let message = child(*window, "Static", None);
                if message.is_null() { return false; }
                let mut text = [0u16; 256];
                let n = send(message, WM_GETTEXT, text.len(), text.as_mut_ptr() as isize) as usize;
                String::from_utf16_lossy(&text[..n]).contains("Another print dialog is already open")
            }) {
                send(child(alert, "Button", Some(IDOK)), BM_CLICK, 0, 0);
                thread::sleep(Duration::from_millis(100));
                assert_ne!(unsafe { PostMessageW(hwnd, WM_COMMAND, 173, 0) }, 0);
            }
            assert!(Instant::now() < deadline, "headers and footers did not open");
            thread::sleep(Duration::from_millis(25));
        }
    };
    let fields = fields_dialog();
    let header = unsafe { GetDlgItem(fields, 601) };
    let footer = unsafe { GetDlgItem(fields, 602) };
    let field_text = |control: HWND| {
        let mut buffer = [0u16; 256];
        let n = send(control, WM_GETTEXT, buffer.len(), buffer.as_mut_ptr() as isize) as usize;
        String::from_utf16(&buffer[..n]).unwrap()
    };
    assert_eq!(field_text(header), "&f");
    assert_eq!(field_text(footer), "Page &p");
    for (command, color) in [(151, 0x00251f1c), (152, 0x0059534e), (150, 0x00ece7e3)] {
        send(hwnd, WM_COMMAND, command, 0);
        let deadline = Instant::now() + Duration::from_secs(10);
        loop {
            let dc = unsafe { GetDC(fields) };
            assert!(!dc.is_null());
            let actual = unsafe { GetPixel(dc, 5, 5) };
            unsafe { ReleaseDC(fields, dc); }
            if actual == color { break; }
            assert!(Instant::now() < deadline, "header and footer dialog did not apply theme {command}: {actual:#x}");
            thread::sleep(Duration::from_millis(25));
        }
    }
    send(header, WM_SETTEXT, 0, wide("discarded").as_ptr() as isize);
    send(fields, WM_COMMAND, IDCANCEL as usize, 0);
    let fields = fields_dialog();
    let header = unsafe { GetDlgItem(fields, 601) };
    let footer = unsafe { GetDlgItem(fields, 602) };
    assert_eq!(field_text(header), "&f", "cancelling must not apply the draft");
    send(header, WM_SETTEXT, 0, wide("&lHEADER &f&cCENTER&rNo &p").as_ptr() as isize);
    send(footer, WM_SETTEXT, 0, wide("&lEND &p &d &t").as_ptr() as isize);
    send(fields, WM_COMMAND, IDOK as usize, 0);
    let (before_time, before_date) = rust_notepad::datetime::local_time_and_date().unwrap();
    let customized = print_pdf(&dir.path().join("custom-header.pdf"), 0);
    let (after_time, after_date) = rust_notepad::datetime::local_time_and_date().unwrap();
    let customized_pages: Vec<_> = customized.split('\u{c}').filter(|page| !page.trim().is_empty()).collect();
    assert!(customized_pages.len() >= 2);
    for (index, page) in customized_pages.iter().enumerate() {
        assert!(page.contains("HEADER Untitled") && page.contains("CENTER"));
        assert!(page.contains(&format!("No {}", index + 1)) && page.contains(&format!("END {}", index + 1)));
        assert!(page.contains(&before_date) || page.contains(&after_date));
        assert!(page.contains(&before_time) || page.contains(&after_time));
    }
    let fields = fields_dialog();
    send(unsafe { GetDlgItem(fields, 601) }, WM_SETTEXT, 0, wide("&lТест").as_ptr() as isize);
    send(unsafe { GetDlgItem(fields, 602) }, WM_SETTEXT, 0, wide("").as_ptr() as isize);
    send(fields, WM_COMMAND, IDOK as usize, 0);
    let verify_fields = fields_dialog();
    assert_eq!(field_text(unsafe { GetDlgItem(verify_fields, 601) }), "&lТест");
    send(verify_fields, WM_COMMAND, IDCANCEL as usize, 0);
    let unicode_header = print_pdf(&dir.path().join("unicode-header.pdf"), 1);
    assert!(unicode_header.contains("Тест") && unicode_header.contains("MARKER000"), "unexpected Unicode PDF text: {unicode_header:?}");
    assert!(!unicode_header.contains("END 1"));
    let fields = fields_dialog();
    send(unsafe { GetDlgItem(fields, 601) }, WM_SETTEXT, 0, wide("").as_ptr() as isize);
    send(unsafe { GetDlgItem(fields, 602) }, WM_SETTEXT, 0, wide("").as_ptr() as isize);
    send(fields, WM_COMMAND, IDOK as usize, 0);
    let plain_selection = print_pdf(&dir.path().join("plain-selection.pdf"), 1);
    assert_eq!(plain_selection.trim(), "MARKER000", "empty fields must print no header or footer");
    let setup_dialog = || {
        unsafe { assert_ne!(PostMessageW(hwnd, WM_COMMAND, 171, 0), 0); }
        let deadline = Instant::now() + Duration::from_secs(20);
        loop {
            if let Some(window) = visible_windows(app.0.id()).into_iter().find(|window| {
                let mut title = [0u16; 128]; let n = unsafe { GetWindowTextW(*window, title.as_mut_ptr(), title.len() as i32) } as usize;
                String::from_utf16_lossy(&title[..n]) == "Page Setup" && !child(*window, "Edit", Some(1155)).is_null()
            }) { return window; }
            assert!(Instant::now() < deadline, "page setup did not open"); thread::sleep(Duration::from_millis(25));
        }
    };
    let setup = setup_dialog();
    let landscape = child(setup, "Button", Some(1057));
    let left_margin = child(setup, "Edit", Some(1155));
    assert!(!landscape.is_null());
    send(landscape, BM_CLICK, 0, 0);
    send(left_margin, WM_SETTEXT, 0, wide("12.7").as_ptr() as isize);
    send(child(setup, "Button", Some(IDOK)), BM_CLICK, 0, 0);
    let setup = setup_dialog();
    assert_eq!(send(child(setup, "Button", Some(1057)), BM_GETCHECK, 0, 0), 1);
    let mut margin = [0u16; 32];
    let n = send(child(setup, "Edit", Some(1155)), WM_GETTEXT, margin.len(), margin.as_mut_ptr() as isize) as usize;
    assert_eq!(String::from_utf16(&margin[..n]).unwrap(), "12.7");
    send(child(setup, "Button", Some(IDOK)), BM_CLICK, 0, 0);
    let landscape_file = dir.path().join("landscape.pdf");
    let landscape_text = print_pdf(&landscape_file, 0);
    assert!(landscape_text.contains("MARKER000") && landscape_text.contains("MARKER239"));
    let bytes = std::fs::read(&landscape_file).unwrap();
    let document = String::from_utf8_lossy(&bytes);
    let media = document.split("/MediaBox [").nth(1).expect("PDF must contain a page box").split(']').next().unwrap();
    let box_values: Vec<f64> = media.split_whitespace().map(|value| value.parse().unwrap()).collect();
    assert_eq!(box_values.len(), 4);
    assert!(box_values[2] > box_values[3], "page setup landscape must affect the PDF page size");
    print_pdf(&dir.path().join("cancelled.pdf"), 3);
    let large = (0..20000).map(|line| format!("CANCEL{line:05} — a line for the active print job\r\n")).collect::<String>();
    send(edit, EM_SETSEL, 0, -1);
    send(edit, 0x00c2, 1, wide(&large).as_ptr() as isize);
    assert_eq!(send(edit, WM_GETTEXTLENGTH, 0, 0) as usize, large.encode_utf16().count());
    print_pdf(&dir.path().join("cancelled-active.pdf"), 4);
    let mut large_buffer = vec![0u16; large.encode_utf16().count() + 2];
    let large_n = send(edit, WM_GETTEXT, large_buffer.len(), large_buffer.as_mut_ptr() as isize) as usize;
    assert_eq!(String::from_utf16(&large_buffer[..large_n]).unwrap(), format!("{large}!"), "cancelling must preserve the edited document");
    assert_ne!(send(edit, EM_UNDO, 0, 0), 0);
    assert_ne!(send(edit, EM_UNDO, 0, 0), 0);
    let mut buffer = vec![0u16; text.encode_utf16().count() + 1];
    let n = send(edit, WM_GETTEXT, buffer.len(), buffer.as_mut_ptr() as isize) as usize;
    assert_eq!(String::from_utf16(&buffer[..n]).unwrap(), text);
    send(hwnd, WM_COMMAND, 148, 0);
    assert_eq!(send(edit, WM_GETTEXTLENGTH, 0, 0) as usize, large.encode_utf16().count());
    print_pdf(&dir.path().join("cancelled-after-close.pdf"), 5);
    let deadline = Instant::now() + Duration::from_secs(30);
    loop {
        if let Some(status) = app.0.try_wait().unwrap() { assert!(status.success()); break; }
        assert!(Instant::now() < deadline, "NR did not exit after the final print job ended");
        thread::sleep(Duration::from_millis(25));
    }
    let mut app = start(&path);
    let windows = wait_for_windows(&mut app, 1);
    let restored = unsafe { GetDlgItem(windows[0], 201) };
    let mut restored_buffer = vec![0u16; large.encode_utf16().count() + 1];
    let n = send(restored, WM_GETTEXT, restored_buffer.len(), restored_buffer.as_mut_ptr() as isize) as usize;
    assert_eq!(String::from_utf16(&restored_buffer[..n]).unwrap(), large);
    stop(&mut app, &windows);
}

#[test]
#[ntest::timeout(90000)]
fn converts_real_file_line_endings_with_undo_and_restart() {
    assert_eq!(std::env::var("NR_GUI_TEST").as_deref(), Ok("1"));
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("endings.sqlite");
    let file = dir.path().join("mixed.txt");
    let original = "one\r\n🦀two\nthree\rfour";
    std::fs::write(&file, original).unwrap();
    {
        let mut editor = Editor::open(&path).unwrap();
        let id = editor.new_window().unwrap().id.clone();
        editor.open_file(&id, &file).unwrap();
    }
    let mut app = start(&path);
    let windows = wait_for_windows(&mut app, 1);
    let hwnd = windows[0];
    let edit = unsafe { GetDlgItem(hwnd, 201) };
    let read = |edit| {
        let mut buffer = [0u16; 128];
        let n = send(edit, WM_GETTEXT, buffer.len(), buffer.as_mut_ptr() as isize) as usize;
        String::from_utf16(&buffer[..n]).unwrap()
    };
    send(edit, EM_SETSEL, 7, 10);
    send(hwnd, WM_COMMAND, 161, 0);
    let unix = "one\n🦀two\nthree\nfour";
    assert_eq!(read(edit), unix);
    assert_eq!(std::fs::read(&file).unwrap(), original.as_bytes());
    let selection = send(edit, EM_GETSEL, 0, 0) as u32;
    assert_eq!((selection & 0xffff, selection >> 16), (6, 9));
    assert_ne!(send(edit, EM_UNDO, 0, 0), 0);
    assert_eq!(read(edit), original);
    assert!(!window_title(hwnd).starts_with('●'), "undo to saved bytes must clear the modified marker");
    send(hwnd, WM_COMMAND, 148, 0);
    assert_eq!(read(edit), unix);
    assert!(window_title(hwnd).starts_with('●'));
    send(hwnd, WM_COMMAND, 106, 0);
    assert_eq!(std::fs::read(&file).unwrap(), unix.as_bytes());
    send(hwnd, WM_COMMAND, 162, 0);
    let mac = "one\r🦀two\rthree\rfour";
    assert_eq!(read(edit), mac);
    send(hwnd, WM_COMMAND, 160, 0);
    let windows_text = "one\r\n🦀two\r\nthree\r\nfour";
    assert_eq!(read(edit), windows_text);
    send(hwnd, WM_COMMAND, 160, 0); // An already-normalized document is a no-op.
    assert_ne!(send(edit, EM_UNDO, 0, 0), 0);
    assert_eq!(read(edit), mac);
    send(hwnd, WM_COMMAND, 148, 0);
    assert_eq!(read(edit), windows_text);
    send(hwnd, WM_COMMAND, 106, 0);
    assert_eq!(std::fs::read(&file).unwrap(), windows_text.as_bytes());
    stop(&mut app, &windows);
    let mut app = start(&path);
    let windows = wait_for_windows(&mut app, 1);
    assert_eq!(read(unsafe { GetDlgItem(windows[0], 201) }), windows_text);
    stop(&mut app, &windows);
}

#[test]
#[ntest::timeout(90000)]
fn goto_line_navigates_logical_lines_and_rejects_invalid_input() {
    assert_eq!(std::env::var("NR_GUI_TEST").as_deref(), Ok("1"));
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("goto.sqlite");
    let original = "first\r\n🦀second\nthird\rfourth";
    {
        let mut editor = Editor::open(&path).unwrap();
        let window = editor.new_window().unwrap();
        let id = window.id.clone();
        let tab = window.tabs[0].id.clone();
        editor.edit(&id, &tab, original.into(), 0, 0).unwrap();
        editor.set_word_wrap(&id, true).unwrap();
    }
    let mut app = start(&path);
    let windows = wait_for_windows(&mut app, 1);
    let hwnd = windows[0];
    let edit = unsafe { GetDlgItem(hwnd, 201) };
    send(hwnd, WM_COMMAND, 147, 0);
    let deadline = Instant::now() + Duration::from_secs(10);
    let goto = loop {
        if let Some(window) = visible_windows(app.0.id()).into_iter().find(|window| !unsafe { GetDlgItem(*window, 401) }.is_null()) { break window; }
        assert!(Instant::now() < deadline, "Go to line did not open");
        thread::sleep(Duration::from_millis(25));
    };
    let input = unsafe { GetDlgItem(goto, 401) };
    send(input, WM_SETTEXT, 0, wide("99").as_ptr() as isize);
    unsafe { assert_ne!(PostMessageW(GetDlgItem(goto, IDOK), BM_CLICK, 0, 0), 0); }
    let deadline = Instant::now() + Duration::from_secs(10);
    let alert = loop {
        if let Some(window) = visible_windows(app.0.id()).into_iter().find(|window| {
            let mut class = [0u16; 64];
            let n = unsafe { GetClassNameW(*window, class.as_mut_ptr(), class.len() as i32) } as usize;
            String::from_utf16_lossy(&class[..n]) == "#32770" && !unsafe { FindWindowExW(*window, std::ptr::null_mut(), wide("Button").as_ptr(), std::ptr::null()) }.is_null()
        }) { break window; }
        assert!(Instant::now() < deadline, "invalid line did not show an error");
        thread::sleep(Duration::from_millis(25));
    };
    let ok = unsafe { FindWindowExW(alert, std::ptr::null_mut(), wide("Button").as_ptr(), std::ptr::null()) };
    send(ok, BM_CLICK, 0, 0);
    let deadline = Instant::now() + Duration::from_secs(10);
    while unsafe { IsWindow(alert) } != 0 {
        assert!(Instant::now() < deadline, "error dialog did not close");
        thread::sleep(Duration::from_millis(25));
    }
    assert_ne!(unsafe { IsWindow(goto) }, 0, "invalid input must keep the dialog open");
    send(input, WM_SETTEXT, 0, wide("3").as_ptr() as isize);
    send(unsafe { GetDlgItem(goto, IDOK) }, BM_CLICK, 0, 0);
    let selection = send(edit, EM_GETSEL, 0, 0) as u32;
    assert_eq!((selection & 0xffff, selection >> 16), (16, 16));
    let mut buffer = [0u16; 128];
    let n = send(edit, WM_GETTEXT, buffer.len(), buffer.as_mut_ptr() as isize) as usize;
    assert_eq!(String::from_utf16(&buffer[..n]).unwrap(), original);
    stop(&mut app, &windows);
    let mut app = start(&path);
    let windows = wait_for_windows(&mut app, 1);
    let edit = unsafe { GetDlgItem(windows[0], 201) };
    let selection = send(edit, EM_GETSEL, 0, 0) as u32;
    assert_eq!((selection & 0xffff, selection >> 16), (16, 16));
    stop(&mut app, &windows);
}

#[test]
#[ntest::timeout(90000)]
fn insert_local_datetime_replaces_selection_and_survives_restart() {
    use windows_sys::Win32::{Globalization::{GetDateFormatEx, GetTimeFormatEx, DATE_SHORTDATE, TIME_NOSECONDS}, System::SystemInformation::GetLocalTime};
    assert_eq!(std::env::var("NR_GUI_TEST").as_deref(), Ok("1"));
    let local_timestamp = || unsafe {
        let mut now = std::mem::zeroed();
        GetLocalTime(&mut now);
        let mut time = [0u16; 256];
        let mut date = [0u16; 256];
        let t = GetTimeFormatEx(std::ptr::null(), TIME_NOSECONDS, &now, std::ptr::null(), time.as_mut_ptr(), time.len() as i32);
        let d = GetDateFormatEx(std::ptr::null(), DATE_SHORTDATE, &now, std::ptr::null(), date.as_mut_ptr(), date.len() as i32, std::ptr::null());
        assert!(t > 0 && d > 0);
        format!("{} {}", String::from_utf16(&time[..t as usize - 1]).unwrap(), String::from_utf16(&date[..d as usize - 1]).unwrap())
    };
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("datetime.sqlite");
    {
        let mut editor = Editor::open(&path).unwrap();
        let window = editor.new_window().unwrap();
        let window_id = window.id.clone();
        let tab_id = window.tabs[0].id.clone();
        editor.edit(&window_id, &tab_id, "A🦀B".into(), 1, 3).unwrap();
    }
    let mut app = start(&path);
    let windows = wait_for_windows(&mut app, 1);
    let edit = unsafe { GetDlgItem(windows[0], 201) };
    let read = |edit| {
        let mut buffer = [0u16; 512];
        let n = send(edit, WM_GETTEXT, buffer.len(), buffer.as_mut_ptr() as isize) as usize;
        String::from_utf16(&buffer[..n]).unwrap()
    };
    let before = local_timestamp();
    send(windows[0], WM_COMMAND, 146, 0);
    let after = local_timestamp();
    let inserted = read(edit);
    assert!(inserted == format!("A{before}B") || inserted == format!("A{after}B"));
    assert_ne!(send(edit, EM_UNDO, 0, 0), 0);
    assert_eq!(read(edit), "A🦀B");
    send(windows[0], WM_COMMAND, 148, 0);
    assert_eq!(read(edit), inserted);
    stop(&mut app, &windows);
    let mut app = start(&path);
    let windows = wait_for_windows(&mut app, 1);
    assert_eq!(read(unsafe { GetDlgItem(windows[0], 201) }), inserted);
    stop(&mut app, &windows);
}

#[test]
#[ntest::timeout(90000)]
fn document_find_and_replace_use_native_dialog_and_preserve_session() {
    assert_eq!(std::env::var("NR_GUI_TEST").as_deref(), Ok("1"));
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("find.sqlite");
    let original = "Alpha 🦀 alpha\r\nALPHA";
    {
        let mut editor = Editor::open(&path).unwrap();
        let window = editor.new_window().unwrap();
        let window_id = window.id.clone();
        let tab_id = window.tabs[0].id.clone();
        editor.edit(&window_id, &tab_id, original.into(), 0, 0).unwrap();
    }
    let mut app = start(&path);
    let windows = wait_for_windows(&mut app, 1);
    let hwnd = windows[0];
    let edit = unsafe { GetDlgItem(hwnd, 201) };
    let dialog = || {
        let deadline = Instant::now() + Duration::from_secs(10);
        loop {
            let candidates = visible_windows(app.0.id());
            for window in candidates {
                let mut class = [0u16; 64];
                let n = unsafe { GetClassNameW(window, class.as_mut_ptr(), class.len() as i32) } as usize;
                if String::from_utf16_lossy(&class[..n]) == "#32770" && !unsafe { GetDlgItem(window, 0x480) }.is_null() {
                    return window;
                }
            }
            assert!(Instant::now() < deadline, "Find/Replace dialog did not open");
            thread::sleep(Duration::from_millis(25));
        }
    };
    let wait_selection = |expected: (u32, u32)| {
        let deadline = Instant::now() + Duration::from_secs(10);
        loop {
            let selected = send(edit, EM_GETSEL, 0, 0) as u32;
            if (selected & 0xffff, selected >> 16) == expected { break; }
            assert!(Instant::now() < deadline, "selection did not reach {expected:?}; got {:?}", (selected & 0xffff, selected >> 16));
            thread::sleep(Duration::from_millis(25));
        }
    };
    let text_of = || {
        let len = send(edit, WM_GETTEXTLENGTH, 0, 0) as usize;
        let mut buffer = vec![0u16; len + 1];
        let copied = send(edit, WM_GETTEXT, buffer.len(), buffer.as_mut_ptr() as isize) as usize;
        String::from_utf16(&buffer[..copied]).unwrap()
    };
    send(hwnd, WM_COMMAND, 136, 0);
    let find = dialog();
    let search = unsafe { GetDlgItem(find, 0x480) };
    send(search, WM_SETTEXT, 0, wide("alpha").as_ptr() as isize);
    send(unsafe { GetDlgItem(find, IDOK) }, BM_CLICK, 0, 0);
    wait_selection((0, 5));
    send(unsafe { GetDlgItem(find, IDOK) }, BM_CLICK, 0, 0);
    wait_selection((9, 14));
    send(hwnd, WM_COMMAND, 139, 0);
    wait_selection((0, 5));
    send(edit, EM_SETSEL, 21, 21);
    send(hwnd, WM_COMMAND, 138, 0);
    wait_selection((0, 5));
    send(hwnd, WM_COMMAND, 137, 0);
    let replace = dialog();
    let replacement = unsafe { GetDlgItem(replace, 0x481) };
    assert!(!replacement.is_null());
    send(replacement, WM_SETTEXT, 0, wide("note").as_ptr() as isize);
    send(unsafe { GetDlgItem(replace, 0x400) }, BM_CLICK, 0, 0);
    assert_eq!(text_of(), "note 🦀 alpha\r\nALPHA");
    wait_selection((8, 13));
    assert_ne!(send(edit, EM_UNDO, 0, 0), 0);
    assert_eq!(text_of(), original);
    send(hwnd, WM_COMMAND, 148, 0);
    assert_eq!(text_of(), "note 🦀 alpha\r\nALPHA");
    send(unsafe { GetDlgItem(replace, 0x401) }, BM_CLICK, 0, 0);
    assert_eq!(text_of(), "note 🦀 note\r\nnote");
    assert_ne!(send(edit, EM_UNDO, 0, 0), 0);
    assert_eq!(text_of(), "note 🦀 alpha\r\nALPHA");
    send(hwnd, WM_COMMAND, 148, 0);
    assert_eq!(text_of(), "note 🦀 note\r\nnote");
    send(unsafe { GetDlgItem(replace, IDCANCEL) }, BM_CLICK, 0, 0);
    stop(&mut app, &windows);
    let mut app = start(&path);
    let windows = wait_for_windows(&mut app, 1);
    let edit = unsafe { GetDlgItem(windows[0], 201) };
    let mut buffer = [0u16; 128];
    let n = send(edit, WM_GETTEXT, buffer.len(), buffer.as_mut_ptr() as isize) as usize;
    assert_eq!(String::from_utf16(&buffer[..n]).unwrap(), "note 🦀 note\r\nnote");
    stop(&mut app, &windows);
}

#[test]
#[ntest::timeout(90000)]
fn document_replace_handles_composed_and_decomposed_unicode() {
    assert_eq!(std::env::var("NR_GUI_TEST").as_deref(), Ok("1"));
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("unicode-find.sqlite");
    {
        let mut editor = Editor::open(&path).unwrap();
        let window = editor.new_window().unwrap();
        let id = window.id.clone();
        let tab = window.tabs[0].id.clone();
        editor.edit(&id, &tab, "A\u{30a} Å".into(), 0, 0).unwrap();
    }
    let mut app = start(&path);
    let windows = wait_for_windows(&mut app, 1);
    let hwnd = windows[0];
    let edit = unsafe { GetDlgItem(hwnd, 201) };
    send(hwnd, WM_COMMAND, 137, 0);
    let deadline = Instant::now() + Duration::from_secs(10);
    let dialog = loop {
        if let Some(window) = visible_windows(app.0.id()).into_iter().find(|window| !unsafe { GetDlgItem(*window, 0x481) }.is_null()) { break window; }
        assert!(Instant::now() < deadline, "replace dialog did not open");
        thread::sleep(Duration::from_millis(25));
    };
    send(unsafe { GetDlgItem(dialog, 0x480) }, WM_SETTEXT, 0, wide("Å").as_ptr() as isize);
    send(unsafe { GetDlgItem(dialog, 0x481) }, WM_SETTEXT, 0, wide("X").as_ptr() as isize);
    send(unsafe { GetDlgItem(dialog, 0x401) }, BM_CLICK, 0, 0);
    let mut buffer = [0u16; 128];
    let read = |buffer: &mut [u16; 128]| {
        let n = send(edit, WM_GETTEXT, buffer.len(), buffer.as_mut_ptr() as isize) as usize;
        String::from_utf16(&buffer[..n]).unwrap()
    };
    assert_eq!(read(&mut buffer), "X X");
    assert_ne!(send(edit, EM_UNDO, 0, 0), 0);
    assert_eq!(read(&mut buffer), "A\u{30a} Å");
    send(hwnd, WM_COMMAND, 148, 0);
    assert_eq!(read(&mut buffer), "X X");
    send(unsafe { GetDlgItem(dialog, IDCANCEL) }, BM_CLICK, 0, 0);
    stop(&mut app, &windows);
    let mut app = start(&path);
    let windows = wait_for_windows(&mut app, 1);
    let edit = unsafe { GetDlgItem(windows[0], 201) };
    let n = send(edit, WM_GETTEXT, buffer.len(), buffer.as_mut_ptr() as isize) as usize;
    assert_eq!(String::from_utf16(&buffer[..n]).unwrap(), "X X");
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
            if actual.trim().starts_with(expected) { break; }
            assert!(Instant::now() < deadline, "expected {expected}, got {actual:?}");
            thread::sleep(Duration::from_millis(25));
        }
    };
    wait_text("Ln 2, Col 2");
    let status_text = || {
        let mut buffer = [0u16; 256];
        let n = send(status, WM_GETTEXT, buffer.len(), buffer.as_mut_ptr() as isize) as usize;
        String::from_utf16(&buffer[..n]).unwrap()
    };
    let initial = status_text();
    assert!(initial.contains(&format!("{} chars", "alpha\r\n🦀bravo\ncharlie\rdelta".chars().count())));
    assert!(initial.contains("Mixed") && initial.contains("UTF-8") && initial.contains("100%"));
    send(edit, EM_SETSEL, 7, 9);
    let deadline = Instant::now() + Duration::from_secs(10);
    while !status_text().contains("1 selected") {
        assert!(Instant::now() < deadline, "status did not count the selected Unicode character");
        thread::sleep(Duration::from_millis(25));
    }
    send(edit, EM_SETSEL, 9, 9);
    send(hwnd, WM_COMMAND, 140, 0);
    assert!(status_text().contains("110%"));
    send(hwnd, WM_COMMAND, 112, 0);
    assert!(status_text().contains("UTF-16 LE"));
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
    let wait_wrap = |editor: HWND, enabled: bool| {
        let deadline = Instant::now() + Duration::from_secs(10);
        loop {
            if send(editor, 2269, 0, 0) == isize::from(enabled)
                && (send(editor, EM_GETLINECOUNT, 0, 0) > unwrapped_lines) == enabled { return editor; }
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
            assert!(Instant::now() < deadline, "editor did not change wrapping");
            thread::sleep(Duration::from_millis(25));
        }
    };
    unsafe { assert_ne!(PostMessageW(hwnd, WM_COMMAND, 143, 0), 0); }
    edit = wait_wrap(edit, true);
    assert!(send(edit, EM_GETLINECOUNT, 0, 0) > unwrapped_lines);
    assert_eq!(text_of(edit), edited);
    let selection = send(edit, EM_GETSEL, 0, 0) as u32;
    assert_eq!((selection & 0xffff, selection >> 16), (3, 7));
    assert_eq!((send(edit, 0xd6, 10, 0) as u32) & 0xffff, position_before);
    assert_ne!(send(edit, EM_UNDO, 0, 0), 0);
    assert_eq!(text_of(edit), original);
    send(hwnd, WM_COMMAND, 148, 0);
    assert_eq!(text_of(edit), edited);
    send(edit, EM_SETSEL, 200, 200);
    let status = unsafe { GetDlgItem(hwnd, 203) };
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        let mut buffer = [0u16; 128];
        let n = send(status, WM_GETTEXT, buffer.len(), buffer.as_mut_ptr() as isize) as usize;
        if String::from_utf16(&buffer[..n]).unwrap().trim().starts_with("Ln 1, Col 201") { break; }
        assert!(Instant::now() < deadline, "status must count logical rather than wrapped lines");
        thread::sleep(Duration::from_millis(25));
    }
    send(edit, EM_SETSEL, 1, 4);
    send(edit, 0x00c2, 1, wide("🦀").as_ptr() as isize);
    let mut replaced = edited.clone();
    replaced.replace_range(1..4, "🦀");
    assert_eq!(text_of(edit), replaced);
    unsafe { assert_ne!(PostMessageW(hwnd, WM_COMMAND, 143, 0), 0); }
    edit = wait_wrap(edit, false);
    assert_eq!(send(edit, EM_GETLINECOUNT, 0, 0), unwrapped_lines);
    assert_eq!(text_of(edit), replaced);
    assert_ne!(send(edit, EM_UNDO, 0, 0), 0);
    assert_eq!(text_of(edit), edited);
    send(hwnd, WM_COMMAND, 148, 0);
    assert_eq!(text_of(edit), replaced);
    send(edit, EM_SETSEL, 1, 3);
    send(edit, 0x00c2, 1, wide("").as_ptr() as isize);
    let mut deleted = replaced.clone();
    deleted.replace_range(1..5, "");
    assert_eq!(text_of(edit), deleted);
    unsafe { assert_ne!(PostMessageW(hwnd, WM_COMMAND, 143, 0), 0); }
    edit = wait_wrap(edit, true);
    assert!(send(edit, EM_GETLINECOUNT, 0, 0) > unwrapped_lines);
    assert_eq!(text_of(edit), deleted);
    assert_ne!(send(edit, EM_UNDO, 0, 0), 0);
    assert_eq!(text_of(edit), replaced);
    send(hwnd, WM_COMMAND, 148, 0);
    assert_eq!(text_of(edit), deleted);
    send(hwnd, WM_COMMAND, 106, 0);
    assert_eq!(std::fs::read(&source).unwrap(), deleted.as_bytes());
    stop(&mut app, &windows);
    let mut app = start(&path);
    let windows = wait_for_windows(&mut app, 1);
    let edit = unsafe { GetDlgItem(windows[0], 201) };
    assert_eq!(text_of(edit), deleted);
    let deadline = Instant::now() + Duration::from_secs(10);
    while send(edit, EM_GETLINECOUNT, 0, 0) <= unwrapped_lines {
        assert!(Instant::now() < deadline, "wrapped lines were not laid out after restart");
        thread::sleep(Duration::from_millis(25));
    }
    stop(&mut app, &windows);
}

#[test]
#[ntest::timeout(180000)]
fn restored_editor_accepts_typing_while_other_windows_are_opening() {
    assert_eq!(std::env::var("NR_GUI_TEST").as_deref(), Ok("1"));
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("responsive-restore.sqlite");
    {
        let mut store = Store::open(&path).unwrap();
        store.set_resident_enabled(false).unwrap();
        for id in 0..100 {
            let tabs = (0..100).map(|n| Tab {
                id: format!("responsive-{id}-{n}"), path: None,
                text: format!("window {id} tab {n}"), encoding: Encoding::Utf8,
                dirty: true, baseline: None, label: None, selection_start: 0, selection_end: 0,
            }).collect();
            let mut window = Window { id: format!("responsive-{id}"), revision: 0,
                x: 100, y: 100, width: 800, height: 600, active_tab: 99,
                word_wrap: false, tabs };
            store.save_window(&mut window).unwrap();
        }
    }
    let mut app = start(&path);
    let deadline = Instant::now() + Duration::from_secs(60);
    let first = loop {
        if let Some(window) = visible_windows(app.0.id()).first() { break *window; }
        assert!(Instant::now() < deadline, "no restored window appeared");
        thread::sleep(Duration::from_millis(5));
    };
    let edit = unsafe { GetDlgItem(first, 201) };
    assert!(!edit.is_null());
    assert_ne!(unsafe { PostMessageW(edit, WM_CHAR, 'X' as usize, 0) }, 0);
    let mut accepted_while_restoring = false;
    while Instant::now() < deadline {
        let count = visible_windows(app.0.id()).len();
        let mut buffer = [0u16; 64];
        let mut copied = 0usize;
        let responded = unsafe { SendMessageTimeoutW(edit, WM_GETTEXT, buffer.len(),
            buffer.as_mut_ptr() as isize, SMTO_ABORTIFHUNG, 100, &mut copied) } != 0;
        if responded && buffer.first() == Some(&('X' as u16)) {
            accepted_while_restoring = visible_windows(app.0.id()).len() < 100;
            break;
        }
        if count >= 100 { break; }
        thread::sleep(Duration::from_millis(5));
    }
    assert!(accepted_while_restoring, "typing was not processed before all restored windows appeared");
    let mut process = 0;
    let thread_id = unsafe { GetWindowThreadProcessId(first, &mut process) };
    let mut info: GUITHREADINFO = unsafe { std::mem::zeroed() };
    info.cbSize = std::mem::size_of::<GUITHREADINFO>() as u32;
    assert_ne!(unsafe { GetGUIThreadInfo(thread_id, &mut info) }, 0);
    assert_eq!(info.hwndFocus, edit, "restoring another window stole the editor focus");
    // All Tabs can open a window that is still in the restore queue. That
    // window must not be created a second time when the queue reaches it.
    send(first, WM_COMMAND, 142, 0);
    let search = visible_windows(app.0.id()).into_iter().find(|hwnd| {
        let mut class = [0u16; 64];
        let n = unsafe { GetClassNameW(*hwnd, class.as_mut_ptr(), class.len() as i32) } as usize;
        String::from_utf16_lossy(&class[..n]) == "RustNotepadTabSearch"
    }).expect("All Tabs did not open during restoration");
    let search_edit = unsafe { GetDlgItem(search, 301) };
    let search_list = unsafe { GetDlgItem(search, 302) };
    for unit in "window 99 tab 99".encode_utf16() { send(search_edit, WM_CHAR, unit as usize, 0); }
    assert_eq!(send(search_list, LVM_GETITEMCOUNT, 0, 0), 1);
    assert!(visible_windows(app.0.id()).len() < 100, "restore completed before the pending-window test");
    send(search, WM_COMMAND, IDOK as usize, 0);
    let windows = wait_for_windows(&mut app, 100);
    stop(&mut app, &windows);
    let editor = Editor::open(&path).unwrap();
    assert_eq!(editor.windows().len(), 100);
    assert_eq!(editor.windows().iter().map(|window| window.tabs.len()).sum::<usize>(), 10_000);
    assert_eq!(editor.windows().iter().filter(|window| window.tabs[window.active_tab].text.starts_with('X')).count(), 1);
    for window in editor.windows() {
        let id = window.id.strip_prefix("responsive-").unwrap();
        for (index, tab) in window.tabs.iter().enumerate() {
            let expected = format!("window {id} tab {index}");
            assert!(tab.dirty);
            if index == window.active_tab && tab.text.starts_with('X') {
                assert_eq!(tab.text, format!("X{expected}"));
            } else { assert_eq!(tab.text, expected); }
        }
    }
    let saved: Vec<_> = editor.windows().iter().flat_map(|window| window.tabs.iter()
        .map(|tab| (tab.id.clone(), tab.text.clone(), tab.dirty))).collect();
    drop(editor);
    let mut interrupted = start(&path);
    let deadline = Instant::now() + Duration::from_secs(45);
    let initial = loop {
        let visible = visible_windows(interrupted.0.id());
        if !visible.is_empty() { break visible; }
        assert!(Instant::now() < deadline, "no window appeared for interrupted restore");
        thread::sleep(Duration::from_millis(2));
    };
    assert!(initial.len() < 100, "restore completed before interruption could be tested");
    for hwnd in initial { assert_ne!(unsafe { PostMessageW(hwnd, WM_CLOSE, 0, 0) }, 0); }
    loop {
        if interrupted.0.try_wait().unwrap().is_some() { break; }
        for hwnd in visible_windows(interrupted.0.id()) { unsafe { PostMessageW(hwnd, WM_CLOSE, 0, 0); } }
        assert!(Instant::now() < deadline, "closing windows during restore did not exit");
        thread::sleep(Duration::from_millis(10));
    }
    let editor = Editor::open(&path).unwrap();
    let after: Vec<_> = editor.windows().iter().flat_map(|window| window.tabs.iter()
        .map(|tab| (tab.id.clone(), tab.text.clone(), tab.dirty))).collect();
    assert_eq!(after, saved, "interrupted restoration changed the saved session");
    drop(editor);
    let mut reopened = start(&path);
    let windows = wait_for_windows(&mut reopened, 100);
    stop(&mut reopened, &windows);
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
    let host = process_resident_host(first.0.id());
    assert!(!host.is_null());
    assert_ne!(unsafe { PostMessageW(host, WM_APP + 82, 0, 0) }, 0);
    let deadline = Instant::now() + Duration::from_secs(45);
    while !visible_windows(first.0.id()).is_empty() {
        assert!(Instant::now() < deadline, "100 resident windows did not close");
        thread::sleep(Duration::from_millis(25));
    }
    assert!(first.0.try_wait().unwrap().is_none());
    assert_ne!(unsafe { PostMessageW(host, WM_APP + 81, 0, 0) }, 0);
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
    assert_eq!(send(search_list, LVM_GETITEMCOUNT, 0, 0), 10_000);
    for unit in "window 73 tab 99".encode_utf16() { send(search_edit, WM_CHAR, unit as usize, 0); }
    assert_eq!(send(search_list, LVM_GETITEMCOUNT, 0, 0), 1);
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
        let edit = GetDlgItem(windows[0], 201);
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
        for command in [130u32, 131, 132, 133, 134, 135, 136, 137, 138, 139, 146] {
            assert_ne!(GetMenuState(edit_menu, command, MF_BYCOMMAND), u32::MAX, "missing Edit command {command}");
        }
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
