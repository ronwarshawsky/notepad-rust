//! Real Windows Scintilla position mapping. Run in a background desktop session.
#![cfg(windows)]

use rust_notepad::{scintilla_compat::{handle_message, initialize, apply_style}, scintilla_offsets::{byte_from_utf16, utf16_from_byte}};
use std::{ffi::{CString, c_void}, ptr};
use windows_sys::Win32::{
    System::LibraryLoader::GetModuleHandleW,
    UI::{Controls::{EM_GETSEL, EM_REPLACESEL, EM_SETSEL, EM_SETREADONLY, EM_FILELINEFROMCHAR, EM_FILELINEINDEX}, Shell::{DefSubclassProc, SetWindowSubclass}, WindowsAndMessaging::{CreateWindowExW, DestroyWindow, SendMessageW, WM_SETTEXT, WS_POPUP}},
};

unsafe extern "C" {
    fn Scintilla_RegisterClasses(instance: *mut c_void) -> i32;
    fn Scintilla_ReleaseResources() -> i32;
}

unsafe extern "system" fn compatibility_subclass(hwnd: windows_sys::Win32::Foundation::HWND, message: u32, wparam: usize, lparam: isize, _: usize, _: usize) -> isize {
    unsafe { handle_message(hwnd, message, wparam, lparam).unwrap_or_else(|| DefSubclassProc(hwnd, message, wparam, lparam)) }
}

#[test]
#[ntest::timeout(20000)]
fn real_scintilla_maps_unicode_boundaries_and_rejects_partial_characters() {
    unsafe {
        let instance = GetModuleHandleW(ptr::null());
        assert_ne!(Scintilla_RegisterClasses(instance), 0, "could not register Scintilla");
        let class: Vec<u16> = "Scintilla\0".encode_utf16().collect();
        let hwnd = CreateWindowExW(0, class.as_ptr(), ptr::null(), WS_POPUP, 0, 0, 320, 200,
            ptr::null_mut(), ptr::null_mut(), instance, ptr::null());
        assert!(!hwnd.is_null(), "could not create Scintilla");
        initialize(hwnd).unwrap();
        assert_eq!(SendMessageW(hwnd, 2631, 0, 0), 3); // DirectWrite DC avoids a full-window render target.
        assert_eq!(SendMessageW(hwnd, 2468, 0, 0), 0); // Preserve pasted line endings.
        assert_eq!(SendMessageW(hwnd, 2019, 0, 0), 1); // IME composition requires tentative undo.
        let font = rust_notepad::font::EditorFont { family: "Consolas".into(), size_tenths: 120, weight: 700, italic: true };
        apply_style(hwnd, &font, 0x00abcdef, 0x00123456, 150).unwrap();
        assert_eq!(SendMessageW(hwnd, 2062, 32, 0), 1800);
        assert_eq!(SendMessageW(hwnd, 2064, 32, 0), 700);
        assert_eq!(SendMessageW(hwnd, 2484, 32, 0), 1);
        assert_eq!(SendMessageW(hwnd, 2481, 32, 0), 0x00abcdef);
        assert_eq!(SendMessageW(hwnd, 2482, 32, 0), 0x00123456);
        let text = "A😀🇺🇳\r\nx\ny\rz✅";
        let c_text = CString::new(text).unwrap();
        SendMessageW(hwnd, 2181, 0, c_text.as_ptr() as isize); // SCI_SETTEXT
        let mut utf16 = 0u32;
        for (byte, ch) in text.char_indices() {
            assert_eq!(byte_from_utf16(hwnd, utf16), Some(byte));
            assert_eq!(utf16_from_byte(hwnd, byte), Some(utf16));
            for interior in 1..ch.len_utf8() {
                assert_eq!(utf16_from_byte(hwnd, byte + interior), None);
            }
            if ch.len_utf16() == 2 {
                assert_eq!(byte_from_utf16(hwnd, utf16 + 1), None);
            }
            utf16 += ch.len_utf16() as u32;
        }
        assert_eq!(byte_from_utf16(hwnd, utf16), Some(text.len()));
        assert_eq!(utf16_from_byte(hwnd, text.len()), Some(utf16));
        assert_eq!(byte_from_utf16(hwnd, utf16 + 1), None);
        assert_eq!(utf16_from_byte(hwnd, text.len() + 1), None);
        assert_ne!(SetWindowSubclass(hwnd, Some(compatibility_subclass), 1, 0), 0);
        let wide_text: Vec<u16> = "A😀B\r\nC\nD\rE\0".encode_utf16().collect();
        assert_eq!(SendMessageW(hwnd, WM_SETTEXT, 0, wide_text.as_ptr() as isize), 1);
        assert_eq!(SendMessageW(hwnd, EM_SETSEL, 1, 3), 0);
        let mut start = 0u32;
        let mut end = 0u32;
        assert_eq!(SendMessageW(hwnd, EM_GETSEL, &mut start as *mut _ as usize, &mut end as *mut _ as isize), (3 << 16) | 1);
        assert_eq!((start, end), (1, 3));
        let replacement: Vec<u16> = "🧩\0".encode_utf16().collect();
        assert_eq!(SendMessageW(hwnd, EM_REPLACESEL, 1, replacement.as_ptr() as isize), 0);
        let length = SendMessageW(hwnd, 2006, 0, 0) as usize; // SCI_GETLENGTH
        let mut bytes = vec![0u8; length + 1];
        SendMessageW(hwnd, 2182, bytes.len(), bytes.as_mut_ptr() as isize); // SCI_GETTEXT
        assert_eq!(std::str::from_utf8(&bytes[..length]).unwrap(), "A🧩B\r\nC\nD\rE");
        assert_eq!(SendMessageW(hwnd, EM_SETSEL, 0, -1), 0);
        assert_eq!(SendMessageW(hwnd, EM_GETSEL, &mut start as *mut _ as usize, &mut end as *mut _ as isize), 11 << 16);
        assert_eq!(SendMessageW(hwnd, EM_FILELINEFROMCHAR, 7, 0), 1);
        assert_eq!(SendMessageW(hwnd, EM_FILELINEINDEX, 1, 0), 6);
        assert_eq!(SendMessageW(hwnd, EM_SETSEL, 2, 2), 0); // Split surrogate: move to its beginning.
        assert_eq!(SendMessageW(hwnd, EM_GETSEL, &mut start as *mut _ as usize, &mut end as *mut _ as isize), (1 << 16) | 1);
        assert_eq!(SendMessageW(hwnd, EM_SETSEL, 0, 2), 0); // A range includes the entire character.
        assert_eq!(SendMessageW(hwnd, EM_GETSEL, &mut start as *mut _ as usize, &mut end as *mut _ as isize), 3 << 16);
        assert_eq!(SendMessageW(hwnd, EM_SETSEL, 100, 100), 0); // Win32 clamps to the end.
        assert_eq!(SendMessageW(hwnd, EM_GETSEL, &mut start as *mut _ as usize, &mut end as *mut _ as isize), (11 << 16) | 11);
        assert_eq!(SendMessageW(hwnd, EM_SETREADONLY, 1, 0), 1);
        let new_text: Vec<u16> = "readonly ✅\0".encode_utf16().collect();
        assert_eq!(SendMessageW(hwnd, WM_SETTEXT, 0, new_text.as_ptr() as isize), 1);
        assert_eq!(SendMessageW(hwnd, 2140, 0, 0), 1); // SCI_GETREADONLY
        let mut new_bytes = [0u8; 64];
        let len = SendMessageW(hwnd, 2182, new_bytes.len(), new_bytes.as_mut_ptr() as isize) as usize;
        assert_eq!(std::str::from_utf8(&new_bytes[..len]).unwrap(), "readonly ✅");
        DestroyWindow(hwnd);
        assert_ne!(Scintilla_ReleaseResources(), 0, "could not release Scintilla");
    }
}
