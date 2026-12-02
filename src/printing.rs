//! Windows print and page setup. A temporary Rich Edit control lays out a copy
//! of the document for the printer; it never modifies the live editor or file.
use rust_notepad::{datetime, font::EditorFont, print_format, text_file::{convert_line_endings, LineEnding}};
use std::{cell::RefCell, collections::HashMap, ptr, sync::{Arc, Mutex, OnceLock, atomic::{AtomicBool, Ordering}, mpsc::{self, Receiver, Sender, TryRecvError}}};
use windows::Win32::{
    Foundation::RECT as WinRect,
    Graphics::Gdi::HDC as WinHdc,
    UI::Controls::RichEdit::{CHARFORMAT2W, CHARRANGE, FORMATRANGE, CFE_ITALIC, CFE_EFFECTS,
        CFM_FACE, CFM_ITALIC, CFM_MASK, CFM_SIZE, CFM_WEIGHT, EM_EXGETSEL, EM_EXLIMITTEXT,
        EM_FORMATRANGE, EM_SETCHARFORMAT, SCF_ALL},
};
use windows_sys::Win32::{
    Foundation::{FreeLibrary, GetLastError, GlobalFree, ERROR_CANCELLED, HGLOBAL, HINSTANCE, HMODULE, HWND, LPARAM, LRESULT, RECT, WPARAM},
    Graphics::Gdi::{CreateFontIndirectW, DeleteDC, DeleteObject, DrawTextW, GetDeviceCaps, GetTextMetricsW, HDC, HFONT,
        GetStockObject, HORZRES, LOGFONTW, LOGPIXELSX, LOGPIXELSY, PHYSICALHEIGHT, PHYSICALOFFSETX, PHYSICALOFFSETY, PHYSICALWIDTH,
        RestoreDC, SaveDC, SelectObject, SetBkMode, SetTextColor, TEXTMETRICW, TRANSPARENT, VERTRES,
        DEFAULT_CHARSET, DEFAULT_GUI_FONT, COLOR_WINDOW, DT_CENTER, DT_END_ELLIPSIS, DT_LEFT, DT_NOPREFIX, DT_RIGHT, DT_SINGLELINE, DT_VCENTER},
    Storage::Xps::{AbortDoc, EndDoc, EndPage, SetAbortProc, StartDocW, StartPage, DOCINFOW},
    System::LibraryLoader::{GetModuleHandleW, LoadLibraryExW, LOAD_LIBRARY_SEARCH_SYSTEM32},
    UI::{Controls::{Dialogs::*, EM_SETSEL}, Input::KeyboardAndMouse::EnableWindow, WindowsAndMessaging::*},
};

fn wide(value: &str) -> Vec<u16> { value.encode_utf16().chain(Some(0)).collect() }

struct PrinterState { mode: HGLOBAL, names: HGLOBAL, margins: RECT, header: String, footer: String }
impl Default for PrinterState {
    fn default() -> Self { Self { mode: ptr::null_mut(), names: ptr::null_mut(), margins: RECT { left: 2540, top: 2540, right: 2540, bottom: 2540 }, header: "&f".into(), footer: "Page &p".into() } }
}

pub fn header_footer() -> Result<(String, String), String> {
    with_printer(|state| Ok((state.header.clone(), state.footer.clone())))
}

pub fn set_header_footer(header: String, footer: String) -> Result<(), String> {
    if header.contains('\0') || footer.contains('\0') { return Err("Headers and footers cannot contain NUL characters.".into()); }
    with_printer(|state| { state.header = header; state.footer = footer; Ok(()) })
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
// A printer DC may be used by one thread at a time. Ownership transfers to
// the print worker after the dialog returns; the UI never uses it again.
unsafe impl Send for Device {}
impl Drop for Device { fn drop(&mut self) { unsafe { if !self.0.is_null() { DeleteDC(self.0); } } } }

#[derive(Clone, Copy)]
enum Outcome { Finished, Cancelled }
type JobResult = Result<Outcome, String>;
enum JobMessage { Started, Page(usize, usize), Done(JobResult) }

struct PreparedJob {
    device: Device,
    text: String,
    title: String,
    font: EditorFont,
    margins: RECT,
    header: String,
    footer: String,
    flags: u32,
    first_page: u16,
    last_page: u16,
    copies: u16,
}

static JOB_FLAGS: OnceLock<Mutex<HashMap<usize, Arc<AtomicBool>>>> = OnceLock::new();
fn job_flags() -> &'static Mutex<HashMap<usize, Arc<AtomicBool>>> { JOB_FLAGS.get_or_init(|| Mutex::new(HashMap::new())) }

struct AbortRegistration(usize);
impl AbortRegistration {
    unsafe fn new(dc: HDC, cancel: Arc<AtomicBool>) -> Result<Self, String> {
        unsafe {
            let key = dc as usize;
            job_flags().lock().map_err(|_| "Could not register the print cancellation handler.")?.insert(key, cancel);
            if SetAbortProc(dc, Some(abort_proc)) <= 0 {
                if let Ok(mut flags) = job_flags().lock() { flags.remove(&key); }
                return Err("The printer did not accept the cancellation handler.".into());
            }
            Ok(Self(key))
        }
    }
}
impl Drop for AbortRegistration {
    fn drop(&mut self) { if let Ok(mut flags) = job_flags().lock() { flags.remove(&self.0); } }
}
unsafe extern "system" fn abort_proc(dc: HDC, _: i32) -> i32 {
    match job_flags().lock() {
        Ok(flags) => i32::from(flags.get(&(dc as usize)).is_some_and(|flag| !flag.load(Ordering::Acquire))),
        Err(_) => 0,
    }
}

const PROGRESS_TIMER: usize = 1;
const PROGRESS_CANCEL: usize = 701;
const PROGRESS_STATUS: usize = 702;
struct ProgressState { owner: HWND, cancel: Arc<AtomicBool>, messages: Receiver<JobMessage> }

pub unsafe fn register(instance: HINSTANCE) -> Result<(), String> {
    unsafe {
        let name = wide("RustNotepadPrintProgress");
        let mut class: WNDCLASSW = std::mem::zeroed();
        class.lpfnWndProc = Some(progress_proc);
        class.hInstance = instance;
        class.hCursor = LoadCursorW(ptr::null_mut(), IDC_ARROW);
        class.hbrBackground = (COLOR_WINDOW + 1) as _;
        class.lpszClassName = name.as_ptr();
        if RegisterClassW(&class) == 0 { return Err("Could not register the print progress window.".into()); }
        Ok(())
    }
}

unsafe fn progress(owner: HWND, cancel: Arc<AtomicBool>, messages: Receiver<JobMessage>) -> Result<HWND, String> {
    unsafe {
        let mut bounds = std::mem::zeroed();
        if GetWindowRect(owner, &mut bounds) == 0 { return Err("Could not locate the editor window.".into()); }
        let x = bounds.left + ((bounds.right - bounds.left - 380) / 2).max(0);
        let y = bounds.top + ((bounds.bottom - bounds.top - 150) / 2).max(0);
        // This is independent of the editor window so a running job can be
        // cancelled or finish even if its originating window is closed.
        let hwnd = CreateWindowExW(WS_EX_TOOLWINDOW | WS_EX_CONTROLPARENT, wide("RustNotepadPrintProgress").as_ptr(), wide("Printing").as_ptr(),
            WS_CAPTION | WS_SYSMENU | WS_POPUP, x, y, 380, 150, ptr::null_mut(), ptr::null_mut(), GetModuleHandleW(ptr::null()), ptr::null());
        if hwnd.is_null() { return Err("Could not open the print progress window.".into()); }
        let state = Box::new(ProgressState { owner, cancel, messages });
        SetWindowLongPtrW(hwnd, GWLP_USERDATA, Box::into_raw(state) as isize);
        super::WINDOWS.with(|count| count.set(count.get() + 1));
        let instance = GetModuleHandleW(ptr::null());
        let label = CreateWindowExW(0, wide("STATIC").as_ptr(), wide("Printing…").as_ptr(), WS_CHILD | WS_VISIBLE,
            16, 18, 330, 28, hwnd, PROGRESS_STATUS as _, instance, ptr::null());
        let button = CreateWindowExW(0, wide("BUTTON").as_ptr(), wide("Cancel").as_ptr(), WS_CHILD | WS_VISIBLE | WS_TABSTOP | BS_DEFPUSHBUTTON as u32,
            254, 64, 92, 28, hwnd, PROGRESS_CANCEL as _, instance, ptr::null());
        if label.is_null() || button.is_null() || SetTimer(hwnd, PROGRESS_TIMER, 100, None) == 0 {
            DestroyWindow(hwnd);
            return Err("Could not initialize print progress.".into());
        }
        let font = GetStockObject(DEFAULT_GUI_FONT);
        SendMessageW(label, WM_SETFONT, font as usize, 1);
        SendMessageW(button, WM_SETFONT, font as usize, 1);
        ShowWindow(hwnd, SW_SHOW);
        Ok(hwnd)
    }
}

unsafe fn request_cancel(hwnd: HWND, state: &ProgressState) {
    unsafe {
        state.cancel.store(true, Ordering::Release);
        SetWindowTextW(GetDlgItem(hwnd, PROGRESS_STATUS as i32), wide("Cancelling the print job…").as_ptr());
        EnableWindow(GetDlgItem(hwnd, PROGRESS_CANCEL as i32), 0);
    }
}

unsafe extern "system" fn progress_proc(hwnd: HWND, message: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    unsafe {
        let state = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut ProgressState;
        if state.is_null() { return DefWindowProcW(hwnd, message, wparam, lparam); }
        match message {
            WM_TIMER if wparam == PROGRESS_TIMER => {
                loop {
                    match (*state).messages.try_recv() {
                        Ok(JobMessage::Started) if !(*state).cancel.load(Ordering::Acquire) => {
                            SetWindowTextW(GetDlgItem(hwnd, PROGRESS_STATUS as i32), wide("Preparing pages…").as_ptr());
                        }
                        Ok(JobMessage::Page(page, total)) if !(*state).cancel.load(Ordering::Acquire) => {
                            SetWindowTextW(GetDlgItem(hwnd, PROGRESS_STATUS as i32), wide(&format!("Printing page {page} of {total}…")).as_ptr());
                        }
                        Ok(JobMessage::Started | JobMessage::Page(_, _)) => {}
                        Ok(JobMessage::Done(result)) => {
                            KillTimer(hwnd, PROGRESS_TIMER);
                            let owner = if IsWindow((*state).owner) != 0 { (*state).owner } else { hwnd };
                            match result {
                                Err(error) => super::alert(owner, &error),
                                Ok(Outcome::Finished) if (*state).cancel.load(Ordering::Acquire) => {
                                    super::alert(owner, "The print job was already submitted before cancellation could take effect.");
                                }
                                _ => {}
                            }
                            DestroyWindow(hwnd);
                            return 0;
                        }
                        Err(TryRecvError::Empty) => return 0,
                        Err(TryRecvError::Disconnected) => {
                            KillTimer(hwnd, PROGRESS_TIMER);
                            let owner = if IsWindow((*state).owner) != 0 { (*state).owner } else { hwnd };
                            super::alert(owner, "The print worker stopped unexpectedly.");
                            DestroyWindow(hwnd);
                            return 0;
                        }
                    }
                }
            }
            WM_COMMAND if wparam & 0xffff == PROGRESS_CANCEL || wparam & 0xffff == IDCANCEL as usize => { request_cancel(hwnd, &*state); return 0; }
            WM_CLOSE => { request_cancel(hwnd, &*state); return 0; }
            WM_NCDESTROY => {
                KillTimer(hwnd, PROGRESS_TIMER);
                (*state).cancel.store(true, Ordering::Release);
                SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0);
                drop(Box::from_raw(state));
                super::WINDOWS.with(|count| {
                    let remaining = count.get().saturating_sub(1);
                    count.set(remaining);
                    if remaining == 0 { PostQuitMessage(0); }
                });
            }
            _ => {}
        }
        DefWindowProcW(hwnd, message, wparam, lparam)
    }
}

struct PrintEditor { window: HWND, library: HMODULE }
impl Drop for PrintEditor {
    fn drop(&mut self) { unsafe {
        if !self.window.is_null() { SendMessageW(self.window, EM_FORMATRANGE, 0, 0); DestroyWindow(self.window); }
        if !self.library.is_null() { FreeLibrary(self.library); }
    } }
}

unsafe fn make_print_editor(text: &str, font: &EditorFont) -> Result<(PrintEditor, i32), String> {
    unsafe {
        let library = LoadLibraryExW(wide("Msftedit.dll").as_ptr(), ptr::null_mut(), LOAD_LIBRARY_SEARCH_SYSTEM32);
        if library.is_null() { return Err("Could not load the Windows print text formatter.".into()); }
        let mut editor = PrintEditor { window: ptr::null_mut(), library };
        editor.window = CreateWindowExW(0, wide("RICHEDIT50W").as_ptr(), ptr::null(), WS_POPUP | ES_MULTILINE as u32,
            0, 0, 100, 100, ptr::null_mut(), ptr::null_mut(), GetModuleHandleW(ptr::null()), ptr::null());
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

struct DecorationFont { font: HFONT, height_twips: i32 }
impl Drop for DecorationFont { fn drop(&mut self) { unsafe { if !self.font.is_null() { DeleteObject(self.font); } } } }

unsafe fn decoration_font(dc: HDC, font: &EditorFont) -> Result<DecorationFont, String> {
    unsafe {
        let dpi = GetDeviceCaps(dc, LOGPIXELSY as i32);
        if dpi <= 0 || !font.is_valid() { return Err("The selected print font is invalid.".into()); }
        let height = (i64::from(font.size_tenths) * i64::from(dpi) + 360) / 720;
        if height <= 0 || height > i64::from(i32::MAX) { return Err("The selected print font is too large.".into()); }
        let mut logical: LOGFONTW = std::mem::zeroed();
        logical.lfHeight = -(height as i32);
        logical.lfWeight = font.weight;
        logical.lfItalic = u8::from(font.italic);
        logical.lfCharSet = DEFAULT_CHARSET;
        for (slot, unit) in logical.lfFaceName.iter_mut().zip(font.family.encode_utf16()) { *slot = unit; }
        let created = CreateFontIndirectW(&logical);
        if created.is_null() { return Err("Could not create the header and footer font.".into()); }
        let mut result = DecorationFont { font: created, height_twips: 0 };
        let saved = SaveDC(dc);
        if saved == 0 { return Err("Could not prepare the printer for headers and footers.".into()); }
        let selected = SelectObject(dc, created as _);
        let mut metrics: TEXTMETRICW = std::mem::zeroed();
        let ok = !selected.is_null() && selected as isize != -1 && GetTextMetricsW(dc, &mut metrics) != 0;
        RestoreDC(dc, saved);
        if !ok || metrics.tmHeight <= 0 || metrics.tmExternalLeading < 0 { return Err("Could not measure the print header and footer font.".into()); }
        let height = metrics.tmHeight.checked_add(metrics.tmExternalLeading).ok_or("The print font is too large.")?;
        result.height_twips = to_twips(height, dpi)?;
        if result.height_twips <= 0 { return Err("The print header and footer font has no height.".into()); }
        Ok(result)
    }
}

fn to_pixels(twips: i32, dpi: i32) -> Result<i32, String> {
    if twips < 0 || dpi <= 0 { return Err("The printer reported invalid page dimensions.".into()); }
    i32::try_from((i64::from(twips) * i64::from(dpi) + 720) / 1440).map_err(|_| "The printer page dimensions are too large.".into())
}

unsafe fn draw_decoration(dc: HDC, font: HFONT, rect: WinRect, sections: &[String; 3]) -> Result<(), String> {
    unsafe {
        if sections.iter().all(String::is_empty) { return Ok(()); }
        let dx = GetDeviceCaps(dc, LOGPIXELSX as i32);
        let dy = GetDeviceCaps(dc, LOGPIXELSY as i32);
        let offset_x = GetDeviceCaps(dc, PHYSICALOFFSETX as i32);
        let offset_y = GetDeviceCaps(dc, PHYSICALOFFSETY as i32);
        if offset_x < 0 || offset_y < 0 { return Err("The printer reported invalid page offsets.".into()); }
        let area = RECT { left: to_pixels(rect.left, dx)? - offset_x, top: to_pixels(rect.top, dy)? - offset_y,
            right: to_pixels(rect.right, dx)? - offset_x, bottom: to_pixels(rect.bottom, dy)? - offset_y };
        let saved = SaveDC(dc);
        if saved == 0 { return Err("Could not prepare the printer for headers and footers.".into()); }
        let selected = SelectObject(dc, font as _);
        let mut result = Ok(());
        if selected.is_null() || selected as isize == -1 || SetBkMode(dc, TRANSPARENT as i32) == 0 {
            result = Err("Could not select the header and footer font.".into());
        } else {
            SetTextColor(dc, 0);
            for (text, alignment) in sections.iter().zip([DT_LEFT, DT_CENTER, DT_RIGHT]) {
                if text.is_empty() { continue; }
                let text = wide(text);
                let mut section = area;
                if DrawTextW(dc, text.as_ptr(), -1, &mut section, DT_SINGLELINE | DT_VCENTER | DT_END_ELLIPSIS | DT_NOPREFIX | alignment) == 0 {
                    result = Err("Could not print a header or footer.".into());
                    break;
                }
            }
        }
        RestoreDC(dc, saved);
        result
    }
}

unsafe fn paginate(editor: HWND, dc: HDC, margins: RECT, length: i32, header_height: i32, footer_height: i32, cancel: &AtomicBool) -> Result<(FORMATRANGE, Vec<(i32, i32)>, Option<WinRect>, Option<WinRect>), String> {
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
        let mut content = WinRect {
            left: margin_to_twips(margins.left)?.max(offset_x),
            top: margin_to_twips(margins.top)?.max(offset_y),
            right: (width - margin_to_twips(margins.right)?).min(printable_right),
            bottom: (height - margin_to_twips(margins.bottom)?).min(printable_bottom),
        };
        let header = if header_height > 0 {
            let top = (content.top - header_height).max(offset_y);
            let bottom = top.checked_add(header_height).ok_or("Invalid header dimensions")?;
            content.top = content.top.max(bottom);
            Some(WinRect { left: content.left, top, right: content.right, bottom })
        } else { None };
        let footer = if footer_height > 0 {
            let bottom = content.bottom.checked_add(footer_height).ok_or("Invalid footer dimensions")?.min(printable_bottom);
            let top = bottom - footer_height;
            content.bottom = content.bottom.min(top);
            Some(WinRect { left: content.left, top, right: content.right, bottom })
        } else { None };
        if content.right <= content.left || content.bottom <= content.top { return Err("The margins leave no printable area.")?; }
        let range = FORMATRANGE { hdc: WinHdc(dc), hdcTarget: WinHdc(dc), rc: content, rcPage: page, chrg: CHARRANGE { cpMin: 0, cpMax: length } };
        let mut pages = Vec::new();
        if length == 0 { pages.push((0, 0)); }
        let mut start = 0;
        while start < length {
            if cancel.load(Ordering::Acquire) { return Err("The print job was cancelled.".into()); }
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
        Ok((range, pages, header, footer))
    }
}

pub unsafe fn print(owner: HWND, text: &str, selection: (u32, u32), title: &str, font: &EditorFont) -> Result<(), String> {
    let prepared: Option<PreparedJob> = with_printer(|state| unsafe {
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
            return if error == 0 { Ok(None) } else { Err(format!("Could not open Print (Windows error {error}).")) };
        }
        if device.0.is_null() || dialog.nCopies == 0 { return Err("The selected printer did not provide a valid print device.".into()); }
        let to_print = if dialog.Flags & PD_SELECTION != 0 {
            let units: Vec<u16> = text.encode_utf16().collect();
            let selected = units.get(selection.0 as usize..selection.1 as usize).ok_or("The print selection is invalid.")?;
            String::from_utf16(selected).map_err(|_| "The print selection splits a Unicode character.")?
        } else { text.to_owned() };
        Ok(Some(PreparedJob { device, text: to_print, title: title.to_owned(), font: font.clone(),
            margins: state.margins, header: state.header.clone(), footer: state.footer.clone(), flags: dialog.Flags,
            first_page: dialog.nFromPage, last_page: dialog.nToPage, copies: dialog.nCopies }))
    })?;
    let Some(job) = prepared else { return Ok(()); };
    let cancel = Arc::new(AtomicBool::new(false));
    let (sender, receiver) = mpsc::channel();
    let progress = unsafe { progress(owner, cancel.clone(), receiver)? };
    let worker_cancel = cancel.clone();
    if let Err(error) = std::thread::Builder::new().name("nr-print".into()).spawn(move || {
        let result = unsafe { run_print_job(job, &worker_cancel, &sender) };
        let _ = sender.send(JobMessage::Done(result));
    }) {
        unsafe { DestroyWindow(progress); }
        return Err(format!("Could not start the print worker: {error}"));
    }
    Ok(())
}

unsafe fn run_print_job(job: PreparedJob, cancel: &Arc<AtomicBool>, progress: &Sender<JobMessage>) -> JobResult {
    unsafe {
        if cancel.load(Ordering::Acquire) { return Ok(Outcome::Cancelled); }
        let device = &job.device;
        let _abort = AbortRegistration::new(device.0, cancel.clone())?;
        let (editor, length) = make_print_editor(&job.text, &job.font)?;
        if cancel.load(Ordering::Acquire) { return Ok(Outcome::Cancelled); }
        let decorations = if job.header.is_empty() && job.footer.is_empty() { None } else { Some(decoration_font(device.0, &job.font)?) };
        let (time, date) = if decorations.is_some() { datetime::local_time_and_date().map_err(str::to_owned)? } else { (String::new(), String::new()) };
        let document_name = wide(&job.title);
        let output = wide("FILE:");
        let mut info: DOCINFOW = std::mem::zeroed();
        info.cbSize = std::mem::size_of::<DOCINFOW>() as i32;
        info.lpszDocName = document_name.as_ptr();
        if job.flags & PD_PRINTTOFILE != 0 { info.lpszOutput = output.as_ptr(); }
        let started = StartDocW(device.0, &info);
        if started <= 0 {
            let error = GetLastError();
            return if error == ERROR_CANCELLED || cancel.load(Ordering::Acquire) { Ok(Outcome::Cancelled) }
                else { Err(format!("The printer could not start the document (result {started}, Windows error {error}).")) };
        }
        let _ = progress.send(JobMessage::Started);
        if cancel.load(Ordering::Acquire) { AbortDoc(device.0); return Ok(Outcome::Cancelled); }
        if StartPage(device.0) <= 0 {
            AbortDoc(device.0);
            return if cancel.load(Ordering::Acquire) { Ok(Outcome::Cancelled) } else { Err("The printer could not start a page.".into()) };
        }
        let decoration_height = decorations.as_ref().map_or(0, |value| value.height_twips);
        let (range, pages, header_rect, footer_rect) = match paginate(editor.window, device.0, job.margins, length,
            if job.header.is_empty() { 0 } else { decoration_height }, if job.footer.is_empty() { 0 } else { decoration_height }, cancel) {
            Ok(value) => value,
            Err(error) => { AbortDoc(device.0); return if cancel.load(Ordering::Acquire) { Ok(Outcome::Cancelled) } else { Err(error) }; }
        };
        let first = if job.flags & PD_PAGENUMS != 0 { usize::from(job.first_page).saturating_sub(1) } else { 0 };
        let last = if job.flags & PD_PAGENUMS != 0 { usize::from(job.last_page).min(pages.len()) } else { pages.len() };
        if first >= last { AbortDoc(device.0); return Err("The requested page range does not contain any pages.".into()); }
        let copies = usize::from(job.copies);
        let collated = job.flags & PD_COLLATE != 0;
        let mut page_started = true;
        let mut print_page = |index: usize| -> Result<(), String> {
            if cancel.load(Ordering::Acquire) { return Err("The print job was cancelled.".into()); }
            let _ = progress.send(JobMessage::Page(index + 1, pages.len()));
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
            if let Some(decoration) = decorations.as_ref() {
                if let Some(rect) = header_rect {
                    draw_decoration(device.0, decoration.font, rect, &print_format::render(&job.header, &job.title, &date, &time, index + 1))?;
                }
                if let Some(rect) = footer_rect {
                    draw_decoration(device.0, decoration.font, rect, &print_format::render(&job.footer, &job.title, &date, &time, index + 1))?;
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
        if let Err(error) = result { AbortDoc(device.0); return if cancel.load(Ordering::Acquire) { Ok(Outcome::Cancelled) } else { Err(error) }; }
        if cancel.load(Ordering::Acquire) { AbortDoc(device.0); return Ok(Outcome::Cancelled); }
        if EndDoc(device.0) <= 0 {
            return if cancel.load(Ordering::Acquire) { Ok(Outcome::Cancelled) } else { Err("The printer could not finish the document.".into()) };
        }
        Ok(Outcome::Finished)
    }
}
