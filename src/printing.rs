//! Windows print and page setup. A temporary Rich Edit control lays out a copy
//! of the document for the printer; it never modifies the live editor or file.
use rust_notepad::{font::EditorFont, text_file::{convert_line_endings, LineEnding}};
use std::{cell::RefCell, ptr};
use windows::Win32::{
    Foundation::RECT as WinRect,
    Graphics::Gdi::HDC as WinHdc,
    UI::Controls::RichEdit::{CHARFORMAT2W, CHARRANGE, FORMATRANGE, CFE_ITALIC, CFE_EFFECTS,
        CFM_FACE, CFM_ITALIC, CFM_MASK, CFM_SIZE, CFM_WEIGHT, EM_EXGETSEL, EM_EXLIMITTEXT,
        EM_FORMATRANGE, EM_SETCHARFORMAT, SCF_ALL},
};
use windows_sys::Win32::{
    Foundation::{FreeLibrary, GetLastError, GlobalFree, ERROR_CANCELLED, HGLOBAL, HMODULE, HWND, RECT},
    Graphics::Gdi::{DeleteDC, GetDeviceCaps, HDC, HORZRES, LOGPIXELSX, LOGPIXELSY,
        PHYSICALHEIGHT, PHYSICALOFFSETX, PHYSICALOFFSETY, PHYSICALWIDTH, VERTRES},
    Storage::Xps::{AbortDoc, EndDoc, EndPage, StartDocW, StartPage, DOCINFOW},
    System::LibraryLoader::{GetModuleHandleW, LoadLibraryExW, LOAD_LIBRARY_SEARCH_SYSTEM32},
    UI::{Controls::{Dialogs::*, EM_SETSEL}, WindowsAndMessaging::*},
};

fn wide(value: &str) -> Vec<u16> { value.encode_utf16().chain(Some(0)).collect() }

struct PrinterState { mode: HGLOBAL, names: HGLOBAL, margins: RECT }
impl Default for PrinterState {
    fn default() -> Self { Self { mode: ptr::null_mut(), names: ptr::null_mut(), margins: RECT { left: 2540, top: 2540, right: 2540, bottom: 2540 } } }
}
impl Drop for PrinterState {
    fn drop(&mut self) { unsafe { if !self.mode.is_null() { GlobalFree(self.mode); } if !self.names.is_null() { GlobalFree(self.names); } } }
}
thread_local! { static PRINTER: RefCell<Option<PrinterState>> = RefCell::new(Some(PrinterState::default())); }

fn with_printer<T>(action: impl FnOnce(&mut PrinterState) -> Result<T, String>) -> Result<T, String> {
    let mut state = PRINTER.with(|slot| slot.borrow_mut().take()).ok_or("Another print dialog is already open.")?;
    let result = action(&mut state);
    PRINTER.with(|slot| *slot.borrow_mut() = Some(state));
    result
}

pub unsafe fn page_setup(owner: HWND) -> Result<(), String> {
    with_printer(|state| unsafe {
        let mut dialog: PAGESETUPDLGW = std::mem::zeroed();
        dialog.lStructSize = std::mem::size_of::<PAGESETUPDLGW>() as u32;
        dialog.hwndOwner = owner;
        dialog.hDevMode = state.mode;
        dialog.hDevNames = state.names;
        dialog.Flags = PSD_MARGINS | PSD_INHUNDREDTHSOFMILLIMETERS;
        dialog.rtMargin = state.margins;
        let accepted = PageSetupDlgW(&mut dialog);
        state.mode = dialog.hDevMode;
        state.names = dialog.hDevNames;
        if accepted != 0 { state.margins = dialog.rtMargin; return Ok(()); }
        let error = CommDlgExtendedError();
        if error == 0 { Ok(()) } else { Err(format!("Could not open Page Setup (Windows error {error}).")) }
    })
}

struct Device(HDC);
impl Drop for Device { fn drop(&mut self) { unsafe { if !self.0.is_null() { DeleteDC(self.0); } } } }

struct PrintEditor { window: HWND, library: HMODULE }
impl Drop for PrintEditor {
    fn drop(&mut self) { unsafe {
        if !self.window.is_null() { SendMessageW(self.window, EM_FORMATRANGE, 0, 0); DestroyWindow(self.window); }
        if !self.library.is_null() { FreeLibrary(self.library); }
    } }
}

unsafe fn make_print_editor(owner: HWND, text: &str, font: &EditorFont) -> Result<(PrintEditor, i32), String> {
    unsafe {
        let library = LoadLibraryExW(wide("Msftedit.dll").as_ptr(), ptr::null_mut(), LOAD_LIBRARY_SEARCH_SYSTEM32);
        if library.is_null() { return Err("Could not load the Windows print text formatter.".into()); }
        let mut editor = PrintEditor { window: ptr::null_mut(), library };
        editor.window = CreateWindowExW(0, wide("RICHEDIT50W").as_ptr(), ptr::null(), WS_CHILD | ES_MULTILINE as u32,
            0, 0, 100, 100, owner, ptr::null_mut(), GetModuleHandleW(ptr::null()), ptr::null());
        if editor.window.is_null() { return Err("Could not create the print text formatter.".into()); }
        SendMessageW(editor.window, EM_EXLIMITTEXT, 0, i32::MAX as isize);
        let normalized = convert_line_endings(text, LineEnding::CrLf);
        if SetWindowTextW(editor.window, wide(&normalized).as_ptr()) == 0 { return Err("Could not load text for printing.".into()); }
        let length = GetWindowTextLengthW(editor.window);
        if length < 0 { return Err("Could not verify the text for printing.".into()); }
        let mut roundtrip = vec![0u16; length as usize + 1];
        let copied = GetWindowTextW(editor.window, roundtrip.as_mut_ptr(), roundtrip.len() as i32);
        let roundtrip = String::from_utf16(&roundtrip[..copied as usize]).map_err(|_| "The print formatter returned invalid text.")?;
        if convert_line_endings(&roundtrip, LineEnding::Lf) != convert_line_endings(text, LineEnding::Lf) {
            return Err("The print formatter could not represent the document exactly.".into());
        }
        let mut format: CHARFORMAT2W = std::mem::zeroed();
        format.Base.cbSize = std::mem::size_of::<CHARFORMAT2W>() as u32;
        format.Base.dwMask = CFM_MASK(CFM_FACE.0 | CFM_SIZE.0 | CFM_WEIGHT.0 | CFM_ITALIC.0);
        format.Base.dwEffects = CFE_EFFECTS(if font.italic { CFE_ITALIC.0 } else { 0 });
        format.Base.yHeight = font.size_tenths.checked_mul(2).ok_or("The selected font is too large to print.")?;
        format.wWeight = u16::try_from(font.weight).map_err(|_| "Invalid font weight.")?;
        for (slot, unit) in format.Base.szFaceName.iter_mut().zip(font.family.encode_utf16()) { *slot = unit; }
        if SendMessageW(editor.window, EM_SETCHARFORMAT, SCF_ALL as usize, &format as *const _ as isize) == 0 {
            return Err("Could not set the print font.".into());
        }
        SendMessageW(editor.window, EM_SETSEL, 0, -1);
        let mut selection: CHARRANGE = std::mem::zeroed();
        SendMessageW(editor.window, EM_EXGETSEL, 0, &mut selection as *mut _ as isize);
        if selection.cpMin != 0 || selection.cpMax < 0 { return Err("Could not determine the print text length.".into()); }
        Ok((editor, selection.cpMax))
    }
}

fn to_twips(value: i32, dpi: i32) -> Result<i32, String> {
    if value < 0 || dpi <= 0 { return Err("The printer reported invalid page dimensions.".into()); }
    i32::try_from((i64::from(value) * 1440 + i64::from(dpi) / 2) / i64::from(dpi))
        .map_err(|_| "The printer page dimensions are too large.".into())
}
fn margin_to_twips(value: i32) -> Result<i32, String> {
    if value < 0 { return Err("The page margins are invalid.".into()); }
    i32::try_from((i64::from(value) * 1440 + 1270) / 2540).map_err(|_| "The page margins are too large.".into())
}

unsafe fn paginate(editor: HWND, dc: HDC, margins: RECT, length: i32) -> Result<(FORMATRANGE, Vec<(i32, i32)>), String> {
    unsafe {
        let cap = |value: u32| GetDeviceCaps(dc, value as i32);
        let dx = cap(LOGPIXELSX); let dy = cap(LOGPIXELSY);
        let width = to_twips(cap(PHYSICALWIDTH), dx)?;
        let height = to_twips(cap(PHYSICALHEIGHT), dy)?;
        let offset_x = to_twips(cap(PHYSICALOFFSETX), dx)?;
        let offset_y = to_twips(cap(PHYSICALOFFSETY), dy)?;
        let printable_right = offset_x.checked_add(to_twips(cap(HORZRES), dx)?).ok_or("Invalid printer width")?;
        let printable_bottom = offset_y.checked_add(to_twips(cap(VERTRES), dy)?).ok_or("Invalid printer height")?;
        let page = WinRect { left: 0, top: 0, right: width, bottom: height };
        let content = WinRect {
            left: margin_to_twips(margins.left)?.max(offset_x),
            top: margin_to_twips(margins.top)?.max(offset_y),
            right: (width - margin_to_twips(margins.right)?).min(printable_right),
            bottom: (height - margin_to_twips(margins.bottom)?).min(printable_bottom),
        };
        if content.right <= content.left || content.bottom <= content.top { return Err("The margins leave no printable area.")?; }
        let range = FORMATRANGE { hdc: WinHdc(dc), hdcTarget: WinHdc(dc), rc: content, rcPage: page, chrg: CHARRANGE { cpMin: 0, cpMax: length } };
        let mut pages = Vec::new();
        if length == 0 { pages.push((0, 0)); }
        let mut start = 0;
        while start < length {
            // Rich Edit can adjust the supplied rectangle, so use a fresh
            // copy for every measurement and retain the original page area.
            let mut probe = range;
            probe.chrg = CHARRANGE { cpMin: start, cpMax: length };
            let next = SendMessageW(editor, EM_FORMATRANGE, 0, &mut probe as *mut _ as isize) as i32;
            if next <= start || next > length { return Err("The document could not be laid out on the selected paper.")?; }
            pages.push((start, next));
            start = next;
        }
        SendMessageW(editor, EM_FORMATRANGE, 0, 0);
        Ok((range, pages))
    }
}

pub unsafe fn print(owner: HWND, text: &str, selection: (u32, u32), title: &str, font: &EditorFont) -> Result<(), String> {
    with_printer(|state| unsafe {
        let mut dialog: PRINTDLGW = std::mem::zeroed();
        dialog.lStructSize = std::mem::size_of::<PRINTDLGW>() as u32;
        dialog.hwndOwner = owner;
        dialog.hDevMode = state.mode;
        dialog.hDevNames = state.names;
        dialog.Flags = PD_RETURNDC | PD_USEDEVMODECOPIESANDCOLLATE | if selection.0 == selection.1 { PD_NOSELECTION } else { 0 };
        dialog.nMinPage = 1; dialog.nMaxPage = u16::MAX; dialog.nFromPage = 1; dialog.nToPage = u16::MAX; dialog.nCopies = 1;
        let accepted = PrintDlgW(&mut dialog);
        state.mode = dialog.hDevMode;
        state.names = dialog.hDevNames;
        let device = Device(dialog.hDC);
        if accepted == 0 {
            let error = CommDlgExtendedError();
            return if error == 0 { Ok(()) } else { Err(format!("Could not open Print (Windows error {error}).")) };
        }
        if device.0.is_null() || dialog.nCopies == 0 { return Err("The selected printer did not provide a valid print device.".into()); }
        let selected_text;
        let to_print = if dialog.Flags & PD_SELECTION != 0 {
            let units: Vec<u16> = text.encode_utf16().collect();
            let selected = units.get(selection.0 as usize..selection.1 as usize).ok_or("The print selection is invalid.")?;
            selected_text = String::from_utf16(selected).map_err(|_| "The print selection splits a Unicode character.")?;
            selected_text.as_str()
        } else { text };
        let (editor, length) = make_print_editor(owner, to_print, font)?;
        let title = wide(title);
        let output = wide("FILE:");
        let mut info: DOCINFOW = std::mem::zeroed();
        info.cbSize = std::mem::size_of::<DOCINFOW>() as i32;
        info.lpszDocName = title.as_ptr();
        if dialog.Flags & PD_PRINTTOFILE != 0 { info.lpszOutput = output.as_ptr(); }
        let started = StartDocW(device.0, &info);
        if started <= 0 {
            let error = GetLastError();
            return if error == ERROR_CANCELLED { Ok(()) } else { Err(format!("The printer could not start the document (result {started}, Windows error {error}).")) };
        }
        if StartPage(device.0) <= 0 { AbortDoc(device.0); return Err("The printer could not start a page.".into()); }
        let (range, pages) = match paginate(editor.window, device.0, state.margins, length) {
            Ok(value) => value,
            Err(error) => { AbortDoc(device.0); return Err(error); }
        };
        let first = if dialog.Flags & PD_PAGENUMS != 0 { usize::from(dialog.nFromPage).saturating_sub(1) } else { 0 };
        let last = if dialog.Flags & PD_PAGENUMS != 0 { usize::from(dialog.nToPage).min(pages.len()) } else { pages.len() };
        if first >= last { AbortDoc(device.0); return Err("The requested page range does not contain any pages.".into()); }
        let copies = usize::from(dialog.nCopies);
        let collated = dialog.Flags & PD_COLLATE != 0;
        let mut page_started = true;
        let mut print_page = |index: usize| -> Result<(), String> {
            if !page_started && StartPage(device.0) <= 0 { return Err("The printer could not start a page.".into()); }
            page_started = true;
            let mut page_range = range;
            page_range.chrg = CHARRANGE { cpMin: pages[index].0, cpMax: pages[index].1 };
            if pages[index].1 > pages[index].0 {
                let done = SendMessageW(editor.window, EM_FORMATRANGE, 1, &mut page_range as *mut _ as isize) as i32;
                if done != pages[index].1 {
                    let rect = page_range.rc;
                    return Err(format!("The printer could not render page {} completely (start {}, expected end {}, actual end {}, area {},{},{},{}).", index + 1, pages[index].0, pages[index].1, done, rect.left, rect.top, rect.right, rect.bottom));
                }
            }
            if EndPage(device.0) <= 0 { return Err("The printer could not finish a page.".into()); }
            page_started = false;
            Ok(())
        };
        let mut result = Ok(());
        if collated {
            'copies: for _ in 0..copies { for page in first..last {
                if let Err(error) = print_page(page) { result = Err(error); break 'copies; }
            } }
        } else {
            'pages: for page in first..last { for _ in 0..copies {
                if let Err(error) = print_page(page) { result = Err(error); break 'pages; }
            } }
        }
        if let Err(error) = result { AbortDoc(device.0); return Err(error); }
        if EndDoc(device.0) <= 0 { return Err("The printer could not finish the document.".into()); }
        Ok(())
    })
}
