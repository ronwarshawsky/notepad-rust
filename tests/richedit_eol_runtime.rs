//! Platform probe for the editor migration constraint. Run on a Windows desktop.
use std::ptr;
use windows_sys::Win32::{
    Foundation::{FreeLibrary, HWND},
    System::LibraryLoader::LoadLibraryW,
    UI::WindowsAndMessaging::{CreateWindowExW, DestroyWindow, GetWindowTextLengthW, GetWindowTextW, SetWindowTextW, WS_CHILD, WS_OVERLAPPEDWINDOW},
};

fn wide(text: &str) -> Vec<u16> { text.encode_utf16().chain(Some(0)).collect() }

struct Window(HWND);
impl Drop for Window { fn drop(&mut self) { unsafe { DestroyWindow(self.0); } } }

unsafe fn create(class: &str, parent: HWND, style: u32) -> Window {
    let hwnd = unsafe { CreateWindowExW(0, wide(class).as_ptr(), wide("").as_ptr(), style, 0, 0, 400, 300, parent, ptr::null_mut(), ptr::null_mut(), ptr::null()) };
    assert!(!hwnd.is_null(), "could not create {class} control");
    Window(hwnd)
}

unsafe fn round_trip(hwnd: HWND, text: &str) -> String {
    assert_ne!(unsafe { SetWindowTextW(hwnd, wide(text).as_ptr()) }, 0);
    let length = unsafe { GetWindowTextLengthW(hwnd) } as usize;
    let mut result = vec![0u16; length + 1];
    let copied = unsafe { GetWindowTextW(hwnd, result.as_mut_ptr(), result.len() as i32) } as usize;
    String::from_utf16(&result[..copied]).unwrap()
}

#[test]
#[ntest::timeout(10000)]
fn native_richedit_normalizes_line_endings_that_nr_must_preserve() {
    assert_eq!(std::env::var("NR_GUI_TEST").as_deref(), Ok("1"));
    unsafe {
        let module = LoadLibraryW(wide("msftedit.dll").as_ptr());
        assert!(!module.is_null(), "Windows RichEdit is unavailable");
        {
            let parent = create("STATIC", ptr::null_mut(), WS_OVERLAPPEDWINDOW);
            let edit = create("EDIT", parent.0, WS_CHILD | 4);
            let rich = create("RICHEDIT50W", parent.0, WS_CHILD | 4);
            for (source, rich_expected) in [
                ("one\r\ntwo", "one\r\ntwo"),
                ("one\ntwo", "one\r\ntwo"),
                ("one\rtwo", "one\r\ntwo"),
                ("one\r\ntwo\nthree\rfour", "one\r\ntwo\r\nthree\r\nfour"),
            ] {
                assert_eq!(round_trip(edit.0, source), source);
                assert_eq!(round_trip(rich.0, source), rich_expected);
            }
        }
        FreeLibrary(module);
    }
}
