//! Checked conversion between Scintilla UTF-8 positions and NR UTF-16 positions.
#![cfg(windows)]

use windows_sys::Win32::{Foundation::HWND, UI::WindowsAndMessaging::SendMessageW};

const SCI_GETLENGTH: u32 = 2006;
const SCI_GETCHARAT: u32 = 2007;
const SCI_GETLINECOUNT: u32 = 2154;
const SCI_LINEFROMPOSITION: u32 = 2166;
const SCI_POSITIONFROMLINE: u32 = 2167;
const SCI_GETLINECHARACTERINDEX: u32 = 2710;
const SCI_LINEFROMINDEXPOSITION: u32 = 2713;
const SCI_INDEXPOSITIONFROMLINE: u32 = 2714;
const SCI_COUNTCODEUNITS: u32 = 2715;
const SCI_GETRANGEPOINTER: u32 = 2643;
const UTF16_INDEX: isize = 2;

/// Translate a UTF-16 boundary into the control's UTF-8 byte position.
/// An offset in the middle of a surrogate pair is not a valid position. The
/// caller must allocate Scintilla's UTF-16 line index for the control lifetime.
pub unsafe fn byte_from_utf16(control: HWND, offset: u32) -> Option<usize> {
    unsafe {
        if control.is_null() { return None; }
        if SendMessageW(control, SCI_GETLINECHARACTERINDEX, 0, 0) & UTF16_INDEX == 0 { return None; }
        let lines = SendMessageW(control, SCI_GETLINECOUNT, 0, 0);
        if lines <= 0 { return None; }
        let total = SendMessageW(control, SCI_INDEXPOSITIONFROMLINE, lines as usize, UTF16_INDEX);
        if total < 0 || i64::from(offset) > total as i64 { return None; }
        let line = SendMessageW(control, SCI_LINEFROMINDEXPOSITION, offset as usize, UTF16_INDEX);
        if line < 0 || line >= lines { return None; }
        let line_utf16 = SendMessageW(control, SCI_INDEXPOSITIONFROMLINE, line as usize, UTF16_INDEX);
        let line_byte = SendMessageW(control, SCI_POSITIONFROMLINE, line as usize, 0);
        if line_utf16 < 0 || line_byte < 0 { return None; }
        let relative = u32::try_from((offset as isize).checked_sub(line_utf16)?).ok()?;
        if relative == 0 { return Some(line_byte as usize); }
        let end = if line + 1 < lines { SendMessageW(control, SCI_POSITIONFROMLINE, (line + 1) as usize, 0) }
            else { SendMessageW(control, SCI_GETLENGTH, 0, 0) };
        let byte_len = usize::try_from(end.checked_sub(line_byte)?).ok()?;
        if byte_len == 0 { return None; }
        let ptr = SendMessageW(control, SCI_GETRANGEPOINTER, line_byte as usize, byte_len as isize) as *const u8;
        if ptr.is_null() { return None; }
        // The pointer is valid until the next Scintilla call. Scan only this line,
        // and reject a split surrogate without Scintilla's unbounded reverse walk.
        let text = std::str::from_utf8(std::slice::from_raw_parts(ptr, byte_len)).ok()?;
        let mut units = 0u32;
        for (byte, ch) in text.char_indices() {
            if units == relative { return Some(line_byte as usize + byte); }
            units = units.checked_add(ch.len_utf16() as u32)?;
            if units > relative { return None; }
        }
        (units == relative).then_some(line_byte as usize + byte_len)
    }
}

/// Translate a UTF-8 character boundary into an NR UTF-16 offset.
pub unsafe fn utf16_from_byte(control: HWND, byte: usize) -> Option<u32> {
    unsafe { byte_from_utf16_roundtrip(control, byte) }
}

unsafe fn byte_from_utf16_roundtrip(control: HWND, byte: usize) -> Option<u32> {
    unsafe {
        if control.is_null() { return None; }
        if SendMessageW(control, SCI_GETLINECHARACTERINDEX, 0, 0) & UTF16_INDEX == 0 { return None; }
        let length = SendMessageW(control, SCI_GETLENGTH, 0, 0);
        if length < 0 || byte > length as usize { return None; }
        if byte < length as usize {
            let next = SendMessageW(control, SCI_GETCHARAT, byte, 0) as u8;
            if next & 0xc0 == 0x80 { return None; }
        }
        let line = SendMessageW(control, SCI_LINEFROMPOSITION, byte, 0);
        if line < 0 { return None; }
        let line_byte = SendMessageW(control, SCI_POSITIONFROMLINE, line as usize, 0);
        let prefix = SendMessageW(control, SCI_INDEXPOSITIONFROMLINE, line as usize, UTF16_INDEX);
        if line_byte < 0 || prefix < 0 { return None; }
        let units = SendMessageW(control, SCI_COUNTCODEUNITS, line_byte as usize, byte as isize);
        u32::try_from(prefix.checked_add(units)?).ok()
    }
}
