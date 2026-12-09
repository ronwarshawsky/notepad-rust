//! UTF-16 Win32 edit-message compatibility for the Scintilla editor.
#![cfg(windows)]

use crate::scintilla_offsets::{byte_from_utf16, utf16_from_byte};
use windows::core::{GUID, IUnknown, Interface};
use windows_sys::Win32::{Foundation::HWND, UI::{Controls::{EM_GETSEL, EM_REPLACESEL, EM_SETSEL, EM_SETREADONLY, EM_LINEFROMCHAR, EM_LINEINDEX, EM_GETLINECOUNT, EM_POSFROMCHAR, EM_FILELINEFROMCHAR, EM_FILELINEINDEX}, WindowsAndMessaging::{GetWindowLongPtrW, SetWindowLongPtrW, GWL_STYLE, ES_READONLY, SendMessageW, WM_SETTEXT, WM_GETTEXTLENGTH, WM_CLEAR}}};

#[link(name = "oleacc")]
unsafe extern "system" {
    fn CreateStdAccessibleProxyW(hwnd: HWND, class: *const u16, object: i32, iid: *const GUID, out: *mut *mut std::ffi::c_void) -> i32;
    fn LresultFromObject(iid: *const GUID, wparam: usize, object: *mut std::ffi::c_void) -> isize;
}
const IID_IACCESSIBLE: GUID = GUID::from_u128(0x618736e0_3c3d_11cf_810c_00aa00389b71);

const SCI_GETCURRENTPOS: u32 = 2008;
const SCI_GETSELECTIONSTART: u32 = 2143;
const SCI_GETSELECTIONEND: u32 = 2145;
const SCI_SETSEL: u32 = 2160;
const SCI_POINTXFROMPOSITION: u32 = 2164;
const SCI_POINTYFROMPOSITION: u32 = 2165;
const SCI_LINEFROMPOSITION: u32 = 2166;
const SCI_POSITIONFROMLINE: u32 = 2167;
const SCI_REPLACESEL: u32 = 2170;
const SCI_SETTEXT: u32 = 2181;

/// Configure a newly created control before loading document text.
pub unsafe fn initialize(hwnd: HWND) -> Result<(), &'static str> {
    unsafe {
        if hwnd.is_null() { return Err("The editor control was not created."); }
        SendMessageW(hwnd, 2037, 65001, 0); // SCI_SETCODEPAGE, SC_CP_UTF8
        SendMessageW(hwnd, 2711, 2, 0); // SCI_ALLOCATELINECHARACTERINDEX, UTF-16
        if SendMessageW(hwnd, 2710, 0, 0) & 2 == 0 { return Err("Could not create the editor's UTF-16 index."); }
        SendMessageW(hwnd, 2467, 0, 0); // SCI_SETPASTECONVERTENDINGS
        // Scintilla needs its own undo collection for tentative IME composition.
        // User-visible undo is still handled by NR's per-tab history.
        SendMessageW(hwnd, 2012, 1, 0); // SCI_SETUNDOCOLLECTION
        for (key, modifiers) in [(b'L', 2), (b'L', 3), (b'T', 3), (b'D', 2), (b'U', 2), (b'U', 3)] {
            SendMessageW(hwnd, 2071, key as usize | (modifiers << 16), 0); // SCI_CLEARCMDKEY
        }
        for margin in 0..5 { SendMessageW(hwnd, 2242, margin, 0); } // SCI_SETMARGINWIDTHN
        // The DC-backed DirectWrite renderer avoids retaining a full-window
        // render target for every editor while preserving DirectWrite shaping.
        SendMessageW(hwnd, 2630, 3, 0); // SCI_SETTECHNOLOGY, SC_TECHNOLOGY_DIRECTWRITEDC
        if SendMessageW(hwnd, 2631, 0, 0) != 3 { return Err("DirectWrite is unavailable for the editor."); }
        SendMessageW(hwnd, 2709, 1, 0); // SCI_SETBIDIRECTIONAL, LTR base with RTL runs.
        if SendMessageW(hwnd, 2708, 0, 0) != 1 { return Err("Bidirectional text is unavailable for the editor."); }
        SendMessageW(hwnd, 2763, 1, 0); // SCI_SETSELECTIONLAYER, under text for bidirectional rendering.
        Ok(())
    }
}

/// Apply the user's font and theme to the plain-text editor.
pub unsafe fn apply_style(hwnd: HWND, font: &crate::font::EditorFont, foreground: u32, background: u32, zoom: u32) -> Result<(), &'static str> {
    unsafe {
        if hwnd.is_null() || !font.is_valid() || !(10..=500).contains(&zoom) { return Err("Invalid editor appearance."); }
        let family = std::ffi::CString::new(font.family.as_str()).map_err(|_| "Invalid editor font name.")?;
        let hundredths = i64::from(font.size_tenths).checked_mul(i64::from(zoom)).ok_or("Font size overflow.")? / 10;
        if hundredths <= 0 || hundredths > i64::from(i32::MAX) { return Err("Invalid editor font size."); }
        const STYLE_DEFAULT: usize = 32;
        SendMessageW(hwnd, 2056, STYLE_DEFAULT, family.as_ptr() as isize); // SCI_STYLESETFONT
        SendMessageW(hwnd, 2061, STYLE_DEFAULT, hundredths as isize); // SCI_STYLESETSIZEFRACTIONAL
        SendMessageW(hwnd, 2063, STYLE_DEFAULT, font.weight as isize); // SCI_STYLESETWEIGHT
        SendMessageW(hwnd, 2054, STYLE_DEFAULT, isize::from(font.italic)); // SCI_STYLESETITALIC
        SendMessageW(hwnd, 2051, STYLE_DEFAULT, foreground as isize); // SCI_STYLESETFORE
        SendMessageW(hwnd, 2052, STYLE_DEFAULT, background as isize); // SCI_STYLESETBACK
        SendMessageW(hwnd, 2050, 0, 0); // SCI_STYLECLEARALL
        SendMessageW(hwnd, 2069, foreground as usize, 0); // SCI_SETCARETFORE
        Ok(())
    }
}

/// Handles messages whose Win32 edit-control contract differs from Scintilla's.
/// Returns `None` for messages which must continue to the native control.
/// The caller must bracket replacements with its normal history/change guards.
pub unsafe fn handle_message(hwnd: HWND, message: u32, wparam: usize, lparam: isize) -> Option<isize> {
    unsafe {
        match message {
            WM_CLEAR if SendMessageW(hwnd, SCI_GETSELECTIONSTART, 0, 0) == SendMessageW(hwnd, SCI_GETSELECTIONEND, 0, 0) => Some(0),
            0x003d if lparam as i32 == -4 => { // WM_GETOBJECT / OBJID_CLIENT
                let class: Vec<u16> = "Edit\0".encode_utf16().collect();
                let mut raw = std::ptr::null_mut();
                if CreateStdAccessibleProxyW(hwnd, class.as_ptr(), -4, &IID_IACCESSIBLE, &mut raw) < 0 || raw.is_null() { return None; }
                let object = IUnknown::from_raw(raw);
                let result = LresultFromObject(&IID_IACCESSIBLE, wparam, object.as_raw());
                Some(result)
            }
            WM_SETTEXT | EM_REPLACESEL => {
                let text = if lparam == 0 { String::new() } else {
                    let input = lparam as *const u16;
                    let mut length = 0usize;
                    while *input.add(length) != 0 { length = length.checked_add(1)?; }
                    match String::from_utf16(std::slice::from_raw_parts(input, length)) {
                        Ok(text) => text,
                        Err(_) => return Some(0),
                    }
                };
                let mut utf8 = text.into_bytes();
                utf8.push(0);
                let command = if message == WM_SETTEXT { SCI_SETTEXT } else { SCI_REPLACESEL };
                let was_readonly = message == WM_SETTEXT && SendMessageW(hwnd, 2140, 0, 0) != 0; // SCI_GETREADONLY
                if was_readonly { SendMessageW(hwnd, 2171, 0, 0); } // SCI_SETREADONLY
                SendMessageW(hwnd, command, 0, utf8.as_ptr() as isize);
                if was_readonly { SendMessageW(hwnd, 2171, 1, 0); }
                Some(if message == WM_SETTEXT { 1 } else { 0 })
            }
            EM_SETREADONLY => {
                let old = SendMessageW(hwnd, 2140, 0, 0); // SCI_GETREADONLY
                let style = GetWindowLongPtrW(hwnd, GWL_STYLE);
                let requested = wparam != 0;
                let next = if requested { style | ES_READONLY as isize } else { style & !(ES_READONLY as isize) };
                SetWindowLongPtrW(hwnd, GWL_STYLE, next);
                if (GetWindowLongPtrW(hwnd, GWL_STYLE) & ES_READONLY as isize != 0) != requested { return Some(0); }
                SendMessageW(hwnd, 2171, usize::from(requested), 0); // SCI_SETREADONLY
                if (SendMessageW(hwnd, 2140, 0, 0) != 0) != requested {
                    SetWindowLongPtrW(hwnd, GWL_STYLE, style);
                    SendMessageW(hwnd, 2171, usize::from(old != 0), 0);
                    return Some(0);
                }
                Some(1)
            }
            EM_GETSEL => {
                let start = SendMessageW(hwnd, SCI_GETSELECTIONSTART, 0, 0);
                let end = SendMessageW(hwnd, SCI_GETSELECTIONEND, 0, 0);
                if start < 0 || end < 0 { return Some(-1); }
                let Some(start) = utf16_from_byte(hwnd, start as usize) else { return Some(-1); };
                let Some(end) = utf16_from_byte(hwnd, end as usize) else { return Some(-1); };
                if wparam != 0 { *(wparam as *mut u32) = start; }
                if lparam != 0 { *(lparam as *mut u32) = end; }
                Some(if start > u16::MAX as u32 || end > u16::MAX as u32 { -1 }
                     else { ((end << 16) | start) as isize })
            }
            EM_SETSEL => {
                let start = wparam as isize;
                if start == -1 {
                    let caret = SendMessageW(hwnd, SCI_GETCURRENTPOS, 0, 0);
                    if caret < 0 { return Some(0); }
                    SendMessageW(hwnd, SCI_SETSEL, caret as usize, caret);
                    return Some(0);
                }
                let length = SendMessageW(hwnd, WM_GETTEXTLENGTH, 0, 0);
                if length < 0 { return Some(0); }
                let Ok(start_units) = u32::try_from(start.min(length)) else { return Some(0); };
                let end_units = if lparam == -1 { length as u32 } else {
                    let Ok(end) = u32::try_from(lparam.min(length)) else { return Some(0); }; end
                };
                let boundary = |offset: u32, round_up: bool| byte_from_utf16(hwnd, offset).or_else(|| {
                    if round_up { offset.checked_add(1).and_then(|value| byte_from_utf16(hwnd, value)) }
                    else { offset.checked_sub(1).and_then(|value| byte_from_utf16(hwnd, value)) }
                });
                let Some(start) = boundary(start_units, start_units > end_units) else { return Some(0); };
                let Some(end) = boundary(end_units, end_units > start_units) else { return Some(0); };
                let end = end as isize;
                if end >= 0 { SendMessageW(hwnd, SCI_SETSEL, start, end); }
                Some(0)
            }
            EM_LINEFROMCHAR | EM_FILELINEFROMCHAR => {
                let byte = if wparam as isize == -1 {
                    SendMessageW(hwnd, SCI_GETCURRENTPOS, 0, 0)
                } else {
                    let Ok(offset) = u32::try_from(wparam) else { return Some(-1); };
                    let Some(byte) = byte_from_utf16(hwnd, offset) else { return Some(-1); };
                    byte as isize
                };
                if byte < 0 { return Some(-1); }
                Some(SendMessageW(hwnd, SCI_LINEFROMPOSITION, byte as usize, 0))
            }
            EM_GETLINECOUNT => {
                let count = SendMessageW(hwnd, 2154, 0, 0); // SCI_GETLINECOUNT
                if count <= 0 { return Some(0); }
                let last = (count - 1) as usize;
                let first_display = SendMessageW(hwnd, 2220, last, 0); // SCI_VISIBLEFROMDOCLINE
                let wraps = SendMessageW(hwnd, 2235, last, 0); // SCI_WRAPCOUNT
                Some(first_display.saturating_add(wraps))
            }
            EM_LINEINDEX | EM_FILELINEINDEX => {
                let line = if wparam as isize == -1 {
                    let caret = SendMessageW(hwnd, SCI_GETCURRENTPOS, 0, 0);
                    SendMessageW(hwnd, SCI_LINEFROMPOSITION, caret as usize, 0)
                } else { wparam as isize };
                if line < 0 { return Some(-1); }
                let byte = SendMessageW(hwnd, SCI_POSITIONFROMLINE, line as usize, 0);
                if byte < 0 { return Some(-1); }
                Some(utf16_from_byte(hwnd, byte as usize).map_or(-1, |offset| offset as isize))
            }
            EM_POSFROMCHAR => {
                let Ok(offset) = u32::try_from(wparam) else { return Some(-1); };
                let Some(byte) = byte_from_utf16(hwnd, offset) else { return Some(-1); };
                let x = SendMessageW(hwnd, SCI_POINTXFROMPOSITION, 0, byte as isize);
                let y = SendMessageW(hwnd, SCI_POINTYFROMPOSITION, 0, byte as isize);
                Some(((x as u16 as u32) | ((y as u16 as u32) << 16)) as isize)
            }
            _ => None,
        }
    }
}
