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
        Controls::{EM_CANUNDO, EM_UNDO, EM_GETLINECOUNT, EM_GETSEL, EM_SETSEL, EM_REPLACESEL, TCM_GETCURSEL, TCM_GETITEMCOUNT,
            LVITEMW, LVIF_TEXT, LVM_GETITEMW, LVM_GETHEADER, LVM_GETITEMCOUNT, LVM_GETITEMTEXTW, LVM_GETNEXTITEM, LVM_SETITEMSTATE, LVIS_FOCUSED, LVIS_SELECTED, LVNI_SELECTED},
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
    let edit = unsafe { GetDlgItem(windows[0], 201) };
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
        assert!(width(unsafe { GetDlgItem(*window, 201) }) > *old, "font size should survive restart");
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
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::{keybd_event, KEYEVENTF_KEYUP, VK_CONTROL, VK_SHIFT};
    assert_eq!(std::env::var("NR_GUI_TEST").as_deref(), Ok("1"));
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("wrap-shortcut.sqlite");
    let mut app = start(&path);
    let windows = wait_for_windows(&mut app, 1);
    let hwnd = windows[0];
    let tabs = unsafe { GetDlgItem(hwnd, 202) };
    let mut edit = unsafe { GetDlgItem(hwnd, 201) };
    send(edit, WM_SETTEXT, 0, wide(&"long line ".repeat(200)).as_ptr() as isize);
    let unwrapped = send(edit, EM_GETLINECOUNT, 0, 0);
    assert_ne!(unsafe { SetForegroundWindow(hwnd) }, 0);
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
            let current = unsafe { GetDlgItem(hwnd, 201) };
            if !current.is_null() && current != edit { edit = current; break; }
            assert!(Instant::now() < deadline, "wrap shortcut did not replace the editor");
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
        unsafe { assert_ne!(PostMessageW(header, WM_LBUTTONDOWN, 1, point), 0); assert_ne!(PostMessageW(header, WM_LBUTTONUP, 0, point), 0); }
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
    click_header(620, 0, 2, "1");
    assert_eq!(cell(1, 2), "2");
    assert_eq!(cell(10, 2), "10");
    click_header(620, 0, 2, "12");
    assert_eq!(cell(0, 2), "12");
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
    let previous = edit;
    unsafe { assert_ne!(PostMessageW(hwnd, WM_COMMAND, 143, 0), 0); }
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        edit = unsafe { GetDlgItem(hwnd, 201) };
        if !edit.is_null() && edit != previous { break; }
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
    edit = wait_replacement(edit);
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
    edit = wait_replacement(edit);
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
    assert!(send(edit, EM_GETLINECOUNT, 0, 0) > unwrapped_lines);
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
