#![windows_subsystem = "windows"]
mod printing;
mod print_fields_ui;
mod recent_ui;
mod markdown_ui;
mod spelling_ui;
use rust_notepad::{
    datetime, document_search, editor::Editor, font::EditorFont, history::History,
    import, legacy, session, temporary_recovery,
    startup::{self, StartupState},
    theme::Theme,
    text_file::{self, Encoding, LineEnding},
};
use std::{
    cell::{Cell, RefCell},
    collections::{HashMap, VecDeque},
    os::windows::ffi::OsStringExt,
    path::PathBuf,
    ptr,
    rc::Rc,
    sync::OnceLock,
};
use windows_sys::Win32::{
    Foundation::{CloseHandle, ERROR_ALREADY_EXISTS, GetLastError, HWND, LPARAM, LRESULT, WPARAM},
    Graphics::Dwm::{DwmSetWindowAttribute, DWMWA_CAPTION_COLOR, DWMWA_TEXT_COLOR},
    Graphics::Gdi::{
        COLOR_WINDOW, InvalidateRect, UpdateWindow, CreateFontW, CreateFontIndirectW, DeleteObject, HFONT, HBRUSH,
        ClientToScreen, ScreenToClient, GetDC, ReleaseDC, GetDeviceCaps, GetStockObject, DEFAULT_GUI_FONT, LOGPIXELSY, LOGFONTW,
        CreateSolidBrush, FillRect, FrameRect, DrawTextW, SetBkColor, SetTextColor, SetBkMode, SaveDC, RestoreDC,
        GetMonitorInfoW, MonitorFromPoint, MONITORINFO, MONITOR_DEFAULTTONEAREST,
        DT_SINGLELINE, DT_VCENTER, DT_END_ELLIPSIS, DT_NOPREFIX, TRANSPARENT,
        DEFAULT_CHARSET, CLEARTYPE_QUALITY, FIXED_PITCH, FF_MODERN, FW_NORMAL,
    },
    System::{LibraryLoader::GetModuleHandleW, SystemServices::SS_CENTERIMAGE, Threading::{CreateMutexW, GetCurrentProcessId, GetCurrentThreadId}},
    UI::{
        Controls::{Dialogs::*, *},
        Input::KeyboardAndMouse::{EnableWindow, GetCapture, SetFocus, SetCapture, ReleaseCapture, VK_ADD, VK_OEM_MINUS, VK_OEM_PLUS, VK_SUBTRACT},
        Shell::{DefSubclassProc, RemoveWindowSubclass, SetWindowSubclass},
        WindowsAndMessaging::*,
    },
};

const APP_SAVE_EDIT: u32 = WM_APP + 1;
const APP_THEME_CHANGED: u32 = WM_APP + 2;
const APP_STATUS_CHANGED: u32 = WM_APP + 3;
const APP_REFRESH_STATUS: u32 = WM_APP + 4;
const APP_FONT_CHANGED: u32 = WM_APP + 5;
const APP_HISTORY_ERROR: u32 = WM_APP + 6;
const APP_MARKDOWN_CHANGED: u32 = WM_APP + 7;
// Richedit.h / Commctrl.h edit-control zoom messages.
const EM_GETZOOM: u32 = WM_USER + 224;
const EM_SETZOOM: u32 = WM_USER + 225;
const CMD_NEW_TAB: usize = 101;
const CMD_NEW_WINDOW: usize = 102;
const CMD_IMPORT: usize = 103;
const CMD_CLOSE_TAB: usize = 104;
const CMD_OPEN_FILE: usize = 105;
const CMD_SAVE: usize = 106;
const CMD_SAVE_AS: usize = 107;
const CMD_IMPORT_LEGACY: usize = 108;
const CMD_SPLIT_TABS: usize = 109;
const CMD_ENCODING_UTF8: usize = 110;
const CMD_ENCODING_UTF8_BOM: usize = 111;
const CMD_ENCODING_UTF16_LE: usize = 112;
const CMD_ENCODING_UTF16_BE: usize = 113;
const CMD_STARTUP: usize = 120;
const CMD_UNDO: usize = 130;
const CMD_CUT: usize = 131;
const CMD_COPY: usize = 132;
const CMD_PASTE: usize = 133;
const CMD_DELETE: usize = 134;
const CMD_SELECT_ALL: usize = 135;
const CMD_FIND: usize = 136;
const CMD_REPLACE: usize = 137;
const CMD_FIND_NEXT: usize = 138;
const CMD_FIND_PREVIOUS: usize = 139;
const CMD_ZOOM_IN: usize = 140;
const CMD_ZOOM_OUT: usize = 141;
const CMD_VIEW_ALL_TABS: usize = 142;
const CMD_WORD_WRAP: usize = 143;
const CMD_STATUS_BAR: usize = 144;
const CMD_ZOOM_RESET: usize = 145;
const CMD_INSERT_DATETIME: usize = 146;
const CMD_GOTO: usize = 147;
const CMD_REDO: usize = 148;
const CMD_THEME_LIGHT: usize = 150;
const CMD_THEME_DARK: usize = 151;
const CMD_THEME_GRAY: usize = 152;
const CMD_FONT: usize = 153;
const CMD_EOL_CRLF: usize = 160;
const CMD_EOL_LF: usize = 161;
const CMD_EOL_CR: usize = 162;
const CMD_PRINT: usize = 170;
const CMD_PAGE_SETUP: usize = 171;
const CMD_SPELLING: usize = 172;
const CMD_PRINT_FIELDS: usize = 173;
const CMD_RECENT_FILES: usize = 174;
const CMD_MARKDOWN_PREVIEW: usize = 175;
const CMD_TEMP_RECOVERY: usize = 176;
const EDIT_ID: usize = 201;
const TAB_ID: usize = 202;
const STATUS_ID: usize = 203;
const SEARCH_EDIT_ID: usize = 301;
const SEARCH_LIST_ID: usize = 302;
const SEARCH_COUNT_ID: usize = 303;
const SEARCH_LABEL_ID: usize = 304;
const GOTO_EDIT_ID: usize = 401;
const TAB_DRAG_SCROLL_TIMER: usize = 0x4e52;
thread_local! {
    static WINDOWS: Cell<usize> = const { Cell::new(0) };
    static HISTORIES: RefCell<HashMap<String, History>> = RefCell::new(HashMap::new());
}

type SharedEditor = Rc<RefCell<Editor>>;
struct WindowData {
    editor: SharedEditor,
    id: String,
    edit: HWND,
    tabs: HWND,
    status: HWND,
    font: HFONT,
    status_font: HFONT,
    theme: Theme,
    brushes: [HBRUSH; 5],
    tooltip_text: Vec<u16>,
    pressed_close: RefCell<Option<String>>,
    tab_drag: RefCell<Option<TabDrag>>,
    status_pending: Cell<bool>,
    loading: Cell<bool>,
    display_safe: Cell<bool>,
    find: Option<Box<FindDialog>>,
    document_stats: Cell<DocumentStats>,
    goto: HWND,
    spelling: HWND,
    print_fields: HWND,
    recent_files: HWND,
    markdown_preview: HWND,
    history_text: RefCell<String>,
    history_replaying: Cell<bool>,
    history_selection: Cell<(u32, u32)>,
    history_error: RefCell<Option<String>>,
    history_generation: Cell<u64>,
    pending_high_surrogate: Cell<Option<u16>>,
    unicode_batch: Cell<bool>,
    edit_operation_depth: Cell<u32>,
}

struct TabDrag { tab_id: String, x: i32, y: i32, dragging: bool, scroll: i32 }

#[derive(Clone, Copy)]
struct DocumentStats { characters: usize, endings: &'static str }

fn document_stats(text: &str) -> DocumentStats {
    let mut kinds = 0u8;
    let bytes = text.as_bytes();
    for position in memchr::memchr2_iter(b'\r', b'\n', bytes) {
        if bytes[position] == b'\r' {
            kinds |= if bytes.get(position + 1) == Some(&b'\n') { 1 } else { 4 };
        } else if position == 0 || bytes[position - 1] != b'\r' { kinds |= 2; }
    }
    let count = if text.is_ascii() { text.len() } else { text.chars().count() };
    DocumentStats { characters: count, endings: match kinds { 0 => "No line endings", 1 => "CRLF", 2 => "LF", 4 => "CR", _ => "Mixed" } }
}

struct FindDialog {
    params: FINDREPLACEW,
    search: [u16; 4096],
    replacement: [u16; 4096],
    hwnd: HWND,
    replacing: bool,
}

static FIND_MESSAGE: OnceLock<u32> = OnceLock::new();

struct SearchRow {
    window_id: String,
    tab_id: String,
    title: String,
    title_sort: String,
    path: String,
    path_sort: String,
    window_number: usize,
    search_text: String,
}

struct SearchData {
    editor: SharedEditor,
    search: HWND,
    label: HWND,
    list: HWND,
    count: HWND,
    open: HWND,
    close: HWND,
    font: HFONT,
    theme: Theme,
    brushes: [HBRUSH; 5],
    rows: Vec<SearchRow>,
    visible: Vec<usize>,
    sort_column: usize,
    ascending: bool,
    has_snapshot: bool,
    incomplete: bool,
    initialized: bool,
}

impl Drop for SearchData {
    fn drop(&mut self) {
        unsafe {
            for brush in self.brushes { if !brush.is_null() { DeleteObject(brush); } }
            if !self.font.is_null() { DeleteObject(self.font); }
        }
    }
}
fn wide(value: &str) -> Vec<u16> {
    value.encode_utf16().chain(Some(0)).collect()
}

struct Palette { text: u32, selected_tab_text: u32, colors: [u32; 5] }
const fn rgb(red: u32, green: u32, blue: u32) -> u32 { red | (green << 8) | (blue << 16) }
fn palette(theme: Theme) -> Palette {
    match theme {
        Theme::Light => Palette { text: rgb(24, 27, 31), selected_tab_text: rgb(0,77,170), colors: [rgb(255,255,255), rgb(227,231,236), rgb(226,231,237), rgb(255,255,255), rgb(100,111,125)] },
        Theme::Dark => Palette { text: rgb(241,243,246), selected_tab_text: rgb(165,215,255), colors: [rgb(20,22,26), rgb(28,31,37), rgb(43,48,56), rgb(65,75,89), rgb(153,166,183)] },
        Theme::Gray => Palette { text: rgb(250,250,250), selected_tab_text: rgb(190,225,255), colors: [rgb(64,68,73), rgb(78,83,89), rgb(88,95,103), rgb(31,70,101), rgb(191,201,210)] },
    }
}

unsafe fn create_theme_brushes(theme: Theme) -> Option<[HBRUSH; 5]> {
    unsafe {
        let mut brushes: [HBRUSH; 5] = [ptr::null_mut(); 5];
        for (brush, color) in brushes.iter_mut().zip(palette(theme).colors) {
            *brush = CreateSolidBrush(color);
            if brush.is_null() {
                for existing in brushes { if !existing.is_null() { DeleteObject(existing); } }
                return None;
            }
        }
        Some(brushes)
    }
}

unsafe fn set_caption_theme(hwnd: HWND, theme: Theme) {
    unsafe {
        // These optional caption attributes are supported on Windows 11; on
        // older Windows the system continues to draw the standard caption.
        let colors = palette(theme);
        let caption = if theme == Theme::Light { u32::MAX } else { colors.colors[1] };
        let caption_text = if theme == Theme::Light { u32::MAX } else { colors.text };
        DwmSetWindowAttribute(hwnd, DWMWA_CAPTION_COLOR as u32, (&caption as *const u32).cast(), 4);
        DwmSetWindowAttribute(hwnd, DWMWA_TEXT_COLOR as u32, (&caption_text as *const u32).cast(), 4);
    }
}

unsafe fn apply_theme(hwnd: HWND, state: *mut WindowData, theme: Theme) -> bool {
    unsafe {
        let Some(brushes) = create_theme_brushes(theme) else { return false; };
        for old in (*state).brushes { if !old.is_null() { DeleteObject(old); } }
        (*state).brushes = brushes;
        (*state).theme = theme;
        set_caption_theme(hwnd, theme);
        InvalidateRect(hwnd, ptr::null(), 1);
        if !(*state).edit.is_null() { InvalidateRect((*state).edit, ptr::null(), 1); }
        if !(*state).tabs.is_null() { InvalidateRect((*state).tabs, ptr::null(), 1); }
        if !(*state).status.is_null() { InvalidateRect((*state).status, ptr::null(), 1); }
        if !(*state).spelling.is_null() { PostMessageW((*state).spelling, APP_THEME_CHANGED, 0, 0); }
        if !(*state).print_fields.is_null() { PostMessageW((*state).print_fields, APP_THEME_CHANGED, 0, 0); }
        if !(*state).recent_files.is_null() { PostMessageW((*state).recent_files, APP_THEME_CHANGED, 0, 0); }
        if !(*state).markdown_preview.is_null() { PostMessageW((*state).markdown_preview, APP_THEME_CHANGED, 0, 0); }
        true
    }
}

unsafe extern "system" fn notify_theme(hwnd: HWND, _: LPARAM) -> i32 {
    unsafe {
        let mut class = [0u16; 64];
        let length = GetClassNameW(hwnd, class.as_mut_ptr(), class.len() as i32);
        if length > 0 {
            let name = String::from_utf16_lossy(&class[..length as usize]);
            if name == "RustNotepadWindow" || name == "RustNotepadTabSearch" {
                PostMessageW(hwnd, APP_THEME_CHANGED, 0, 0);
            }
        }
    }
    1
}

unsafe extern "system" fn notify_status_visibility(hwnd: HWND, _: LPARAM) -> i32 {
    unsafe {
        let mut class = [0u16; 64];
        let length = GetClassNameW(hwnd, class.as_mut_ptr(), class.len() as i32);
        if length > 0 && String::from_utf16_lossy(&class[..length as usize]) == "RustNotepadWindow" {
            PostMessageW(hwnd, APP_STATUS_CHANGED, 0, 0);
        }
    }
    1
}

unsafe extern "system" fn notify_font(hwnd: HWND, _: LPARAM) -> i32 {
    unsafe {
        let mut class = [0u16; 64];
        let length = GetClassNameW(hwnd, class.as_mut_ptr(), class.len() as i32);
        if length > 0 && String::from_utf16_lossy(&class[..length as usize]) == "RustNotepadWindow" {
            PostMessageW(hwnd, APP_FONT_CHANGED, 0, 0);
        }
    }
    1
}

unsafe fn active_tab_id(state: *mut WindowData) -> Option<String> {
    unsafe {
        let editor = (*state).editor.borrow();
        editor.windows().iter().find(|window| window.id == (*state).id)
            .map(|window| window.tabs[window.active_tab].id.clone())
    }
}

unsafe fn record_history(hwnd: HWND, state: *mut WindowData, before: &str, after: &str, before_selection: (u32, u32), after_selection: (u32, u32)) {
    unsafe {
        if before == after { return; }
        let Some(tab_id) = active_tab_id(state) else { return; };
        let result = HISTORIES.with(|histories| histories.borrow_mut().entry(tab_id.clone()).or_default()
            .record(before, after, before_selection, after_selection));
        if let Err(error) = result {
            HISTORIES.with(|histories| { histories.borrow_mut().remove(&tab_id); });
            *(*state).history_error.borrow_mut() = Some(format!("Undo history for this tab could not be preserved: {error}. The text is still in the editor."));
            PostMessageW(hwnd, APP_HISTORY_ERROR, 0, 0);
        } else {
            (*state).history_generation.set((*state).history_generation.get().wrapping_add(1));
        }
    }
}

unsafe fn capture_edit_change(hwnd: HWND, state: *mut WindowData) -> bool {
    unsafe {
        let Ok(after) = read_edit((*state).edit) else { return false; };
        let before = (*state).history_text.borrow();
        if *before == after { return false; }
        record_history(hwnd, state, &before, &after, (*state).history_selection.get(), edit_selection((*state).edit));
        drop(before);
        *(*state).history_text.borrow_mut() = after;
        true
    }
}

unsafe fn update_history_selection(state: *mut WindowData) {
    unsafe {
        let selection = edit_selection((*state).edit);
        (*state).history_selection.set(selection);
        if let Some(tab_id) = active_tab_id(state) {
            HISTORIES.with(|histories| { if let Some(history) = histories.borrow_mut().get_mut(&tab_id) { history.update_after_selection(selection); } });
        }
    }
}

unsafe fn history_action(hwnd: HWND, state: *mut WindowData, redo: bool) -> Result<bool, String> {
    unsafe {
        if !(*state).display_safe.get() { return Err("This tab cannot be edited safely.".into()); }
        let tab_id = active_tab_id(state).ok_or("The current tab is no longer available.")?;
        let current = read_edit((*state).edit).map_err(str::to_owned)?;
        if *(*state).history_text.borrow() != current { return Err("The editor text changed before undo could be applied.")?; }
        let plan = HISTORIES.with(|histories| histories.borrow().get(&tab_id)
            .map(|history| history.plan(&current, redo)).transpose()).map_err(str::to_owned)?.flatten();
        let Some(plan) = plan else { return Ok(false); };
        let original_selection = edit_selection((*state).edit);
        (*state).history_replaying.set(true);
        SendMessageW((*state).edit, EM_SETSEL, plan.start as usize, plan.end as isize);
        SendMessageW((*state).edit, EM_REPLACESEL, 0, wide(&plan.replacement).as_ptr() as isize);
        let exact = read_edit((*state).edit).ok().as_deref() == Some(plan.text.as_str());
        if !exact {
            let restored = SetWindowTextW((*state).edit, wide(&current).as_ptr()) != 0
                && read_edit((*state).edit).ok().as_deref() == Some(current.as_str());
            if restored { SendMessageW((*state).edit, EM_SETSEL, original_selection.0 as usize, original_selection.1 as isize); }
            else { (*state).display_safe.set(false); SendMessageW((*state).edit, EM_SETREADONLY, 1, 0); }
            (*state).history_replaying.set(false);
            return Err(if restored { "The undo operation could not be applied exactly; the original text was retained." } else { "The editor could not be restored. The saved session text remains available; keep this window open." }.into());
        }
        *(*state).history_text.borrow_mut() = plan.text;
        SendMessageW((*state).edit, EM_SETSEL, plan.selection.0 as usize, plan.selection.1 as isize);
        SendMessageW((*state).edit, EM_SCROLLCARET, 0, 0);
        (*state).history_selection.set(edit_selection((*state).edit));
        (*state).history_replaying.set(false);
        HISTORIES.with(|histories| histories.borrow_mut().get_mut(&tab_id).ok_or("Undo history disappeared")?.commit(redo)).map_err(str::to_owned)?;
        if !persist_edit(hwnd, state) { return Err("The edit could not be saved in the NR session.".into()); }
        let clean = (*state).editor.borrow_mut().mark_clean_if_matches_saved(&(*state).id, &tab_id).map_err(|error| error.to_string())?;
        if clean { refresh_active_title(hwnd, state); }
        Ok(true)
    }
}

unsafe fn logical_font(hwnd: HWND, font: &EditorFont) -> Result<LOGFONTW, String> {
    unsafe {
        if !font.is_valid() { return Err("The editor font setting is invalid.".into()); }
        let dc = GetDC(hwnd);
        if dc.is_null() { return Err("Could not read the screen resolution for the editor font.".into()); }
        let dpi = GetDeviceCaps(dc, LOGPIXELSY as i32);
        ReleaseDC(hwnd, dc);
        if dpi <= 0 { return Err("Could not read the screen resolution for the editor font.".into()); }
        let mut logical: LOGFONTW = std::mem::zeroed();
        let pixel_height = (i64::from(font.size_tenths) * i64::from(dpi) + 360) / 720;
        if pixel_height <= 0 || pixel_height > i64::from(i32::MAX) { return Err("The selected font size cannot be displayed.".into()); }
        logical.lfHeight = -(pixel_height as i32);
        logical.lfWeight = font.weight;
        logical.lfItalic = u8::from(font.italic);
        logical.lfCharSet = DEFAULT_CHARSET;
        logical.lfQuality = CLEARTYPE_QUALITY;
        for (slot, unit) in logical.lfFaceName.iter_mut().zip(font.family.encode_utf16()) { *slot = unit; }
        Ok(logical)
    }
}

unsafe fn apply_editor_font(hwnd: HWND, state: *mut WindowData, font: &EditorFont) -> Result<(), String> {
    unsafe {
        let logical = logical_font(hwnd, font)?;
        let new_font = CreateFontIndirectW(&logical);
        if new_font.is_null() { return Err("Could not create the editor font.".into()); }
        let old = (*state).font;
        (*state).font = new_font;
        SendMessageW((*state).edit, WM_SETFONT, new_font as usize, 1);
        if !old.is_null() { DeleteObject(old); }
        Ok(())
    }
}

unsafe fn choose_editor_font(hwnd: HWND, state: *mut WindowData) -> Result<(), String> {
    unsafe {
        let current = (*state).editor.borrow().font().clone();
        let mut logical = logical_font(hwnd, &current)?;
        let mut dialog: CHOOSEFONTW = std::mem::zeroed();
        dialog.lStructSize = std::mem::size_of::<CHOOSEFONTW>() as u32;
        dialog.hwndOwner = hwnd;
        dialog.lpLogFont = &mut logical;
        dialog.Flags = CF_SCREENFONTS | CF_INITTOLOGFONTSTRUCT | CF_NOSCRIPTSEL | CF_FORCEFONTEXIST;
        if ChooseFontW(&mut dialog) == 0 {
            let error = CommDlgExtendedError();
            return if error == 0 { Ok(()) } else { Err(format!("Could not open the font chooser (Windows error {error}).")) };
        }
        let end = logical.lfFaceName.iter().position(|&unit| unit == 0).unwrap_or(logical.lfFaceName.len());
        let font = EditorFont { family: String::from_utf16(&logical.lfFaceName[..end]).map_err(|_| "Invalid font name")?,
            size_tenths: dialog.iPointSize, weight: logical.lfWeight, italic: logical.lfItalic != 0 };
        if !font.is_valid() { return Err("The selected font could not be saved.".into()); }
        let test = CreateFontIndirectW(&logical_font(hwnd, &font)?);
        if test.is_null() { return Err("Could not create the selected font.".into()); }
        DeleteObject(test);
        (*state).editor.borrow_mut().set_font(font).map_err(|error| error.to_string())?;
        EnumThreadWindows(GetCurrentThreadId(), Some(notify_font), 0);
        Ok(())
    }
}

unsafe extern "system" fn edit_subclass(hwnd: HWND, message: u32, wparam: WPARAM, lparam: LPARAM, id: usize, reference: usize) -> LRESULT {
    unsafe {
        let state = reference as *mut WindowData;
        if message == WM_NCDESTROY {
            RemoveWindowSubclass(hwnd, Some(edit_subclass), id);
            return DefSubclassProc(hwnd, message, wparam, lparam);
        }
        if !state.is_null() && !(*state).loading.get() && !(*state).history_replaying.get() {
            if message == WM_CONTEXTMENU {
                show_editor_context_menu(hwnd, state, lparam);
                return 0;
            }
            if message == EM_CANUNDO {
                let available = active_tab_id(state).is_some_and(|id| HISTORIES.with(|histories| histories.borrow().get(&id).is_some_and(History::can_undo)));
                return isize::from(available);
            }
            let action = if message == EM_UNDO || message == WM_UNDO || (message == WM_CHAR && wparam == 26) { Some(false) }
                else if message == WM_CHAR && wparam == 25 { Some(true) } else { None };
            if let Some(redo) = action {
                let parent = GetParent(hwnd);
                return match history_action(parent, state, redo) {
                    Ok(applied) => isize::from(applied),
                    Err(error) => { alert(parent, &error); 0 }
                };
            }
            if message == WM_CHAR {
                let unit = wparam as u32;
                if (0xd800..=0xdbff).contains(&unit) {
                    if (*state).pending_high_surrogate.replace(Some(unit as u16)).is_some() {
                        alert(GetParent(hwnd), "An incomplete Unicode character could not be inserted.");
                    }
                    return 0;
                }
                if (0xdc00..=0xdfff).contains(&unit) {
                    let Some(high) = (*state).pending_high_surrogate.take() else {
                        alert(GetParent(hwnd), "An incomplete Unicode character could not be inserted.");
                        return 0;
                    };
                    let before_selection = (*state).history_selection.get();
                    (*state).unicode_batch.set(true);
                    DefSubclassProc(hwnd, WM_CHAR, high as usize, lparam);
                    let result = DefSubclassProc(hwnd, WM_CHAR, unit as usize, lparam);
                    (*state).unicode_batch.set(false);
                    match read_edit(hwnd) {
                        Ok(after) => {
                            let before = (*state).history_text.borrow();
                            let after_selection = edit_selection(hwnd);
                            record_history(GetParent(hwnd), state, &before, &after, before_selection, after_selection);
                            drop(before);
                            *(*state).history_text.borrow_mut() = after;
                            (*state).history_selection.set(after_selection);
                            PostMessageW(GetParent(hwnd), APP_SAVE_EDIT, 0, 0);
                            PostMessageW(GetParent(hwnd), APP_REFRESH_STATUS, 0, 0);
                        }
                        Err(_) => {
                            (*state).display_safe.set(false);
                            SendMessageW(hwnd, EM_SETREADONLY, 1, 0);
                            alert(GetParent(hwnd), "The editor could not complete a Unicode character. The saved session text remains available; keep this window open.");
                        }
                    }
                    return result;
                }
                if (*state).pending_high_surrogate.take().is_some() {
                    alert(GetParent(hwnd), "An incomplete Unicode character could not be inserted.");
                }
            }
        }
        let generation = if state.is_null() { 0 } else { (*state).history_generation.get() };
        let operation = !state.is_null() && !(*state).loading.get() && !(*state).history_replaying.get()
            && (matches!(message, WM_CHAR | WM_PASTE | WM_CUT | WM_CLEAR | EM_REPLACESEL | WM_IME_COMPOSITION)
                || (message == WM_KEYDOWN && matches!(wparam, 0x08 | 0x2e)));
        if operation { (*state).edit_operation_depth.set((*state).edit_operation_depth.get() + 1); }
        let result = DefSubclassProc(hwnd, message, wparam, lparam);
        if operation {
            let remaining = (*state).edit_operation_depth.get() - 1;
            (*state).edit_operation_depth.set(remaining);
            if remaining == 0 && capture_edit_change(GetParent(hwnd), state) {
                PostMessageW(GetParent(hwnd), APP_SAVE_EDIT, 0, 0);
            }
        }
        let update = matches!(message, WM_KEYDOWN | WM_KEYUP | WM_CHAR | WM_LBUTTONDOWN | WM_LBUTTONUP | WM_MOUSEWHEEL |
            WM_RBUTTONUP | WM_SETFOCUS | WM_SETTEXT | WM_PASTE | WM_CUT | WM_CLEAR | WM_UNDO | EM_UNDO | EM_SETSEL)
            || (message == WM_MOUSEMOVE && wparam & 1 != 0);
        if update && !state.is_null() && !(*state).status_pending.replace(true) {
            if PostMessageW(GetParent(hwnd), APP_REFRESH_STATUS, 0, 0) == 0 {
                (*state).status_pending.set(false);
            }
        }
        if update && !state.is_null() && !(*state).loading.get() && !(*state).history_replaying.get() {
            let selection = edit_selection(hwnd);
            (*state).history_selection.set(selection);
            if (*state).history_generation.get() != generation {
                if let Some(tab_id) = active_tab_id(state) {
                    HISTORIES.with(|histories| { if let Some(history) = histories.borrow_mut().get_mut(&tab_id) { history.update_after_selection(selection); } });
                }
            }
        }
        result
    }
}

unsafe fn show_editor_context_menu(edit: HWND, state: *mut WindowData, lparam: LPARAM) {
    unsafe {
        let parent = GetParent(edit);
        let menu = CreatePopupMenu();
        if menu.is_null() { alert(parent, "Could not open the editor menu."); return; }
        let (can_undo, can_redo) = active_tab_id(state).map(|id| HISTORIES.with(|histories| {
            histories.borrow().get(&id).map(|history| (history.can_undo(), history.can_redo())).unwrap_or((false, false))
        })).unwrap_or((false, false));
        let selection = edit_selection(edit);
        AppendMenuW(menu, MF_STRING | if can_undo { 0 } else { MF_GRAYED }, CMD_UNDO, wide("Undo\tCtrl+Z").as_ptr());
        AppendMenuW(menu, MF_STRING | if can_redo { 0 } else { MF_GRAYED }, CMD_REDO, wide("Redo\tCtrl+Y").as_ptr());
        AppendMenuW(menu, MF_SEPARATOR, 0, ptr::null());
        for (command, label, requires_selection) in [(CMD_CUT, "Cut", true), (CMD_COPY, "Copy", true),
            (CMD_PASTE, "Paste", false), (CMD_DELETE, "Delete", true), (CMD_SELECT_ALL, "Select all", false)] {
            AppendMenuW(menu, MF_STRING | if requires_selection && selection.0 == selection.1 { MF_GRAYED } else { 0 }, command, wide(label).as_ptr());
        }
        let mut point = windows_sys::Win32::Foundation::POINT { x: (lparam as u16 as i16) as i32, y: ((lparam >> 16) as u16 as i16) as i32 };
        if lparam == -1 {
            if GetCaretPos(&mut point) == 0 || ClientToScreen(edit, &mut point) == 0 { GetCursorPos(&mut point); }
        }
        let command = TrackPopupMenu(menu, TPM_RETURNCMD | TPM_RIGHTBUTTON, point.x, point.y, 0, parent, ptr::null());
        DestroyMenu(menu);
        if command != 0 { SendMessageW(parent, WM_COMMAND, command as usize, 0); }
    }
}

unsafe extern "system" fn tab_subclass(hwnd: HWND, message: u32, wparam: WPARAM, lparam: LPARAM, id: usize, reference: usize) -> LRESULT {
    unsafe {
        let state = reference as *mut WindowData;
        if !state.is_null() && message == WM_LBUTTONDOWN {
            if let Some(index) = close_hit(hwnd, lparam) {
                let tab_id = {
                    let editor = (*state).editor.borrow();
                    editor.windows().iter().find(|window| window.id == (*state).id)
                        .and_then(|window| window.tabs.get(index)).map(|tab| tab.id.clone())
                };
                if let Some(tab_id) = tab_id {
                    *(*state).pressed_close.borrow_mut() = Some(tab_id);
                    SetCapture(hwnd);
                    return 0;
                }
            }
            let tab_id = tab_hit(hwnd, lparam).and_then(|index| {
                let editor = (*state).editor.borrow();
                editor.windows().iter().find(|window| window.id == (*state).id)
                    .and_then(|window| window.tabs.get(index)).map(|tab| tab.id.clone())
            });
            if let Some(tab_id) = tab_id {
                let result = DefSubclassProc(hwnd, message, wparam, lparam);
                let x = (lparam as u16 as i16) as i32;
                let y = ((lparam >> 16) as u16 as i16) as i32;
                *(*state).tab_drag.borrow_mut() = Some(TabDrag { tab_id, x, y, dragging: false, scroll: 0 });
                SetCapture(hwnd);
                return result;
            }
        }
        if !state.is_null() && message == WM_MOUSEMOVE {
            let mut drag = (*state).tab_drag.borrow_mut();
            if let Some(drag) = drag.as_mut() {
                let x = (lparam as u16 as i16) as i32;
                let y = ((lparam >> 16) as u16 as i16) as i32;
                if (x - drag.x).abs() >= (GetSystemMetrics(SM_CXDRAG) / 2).max(1)
                    || (y - drag.y).abs() >= (GetSystemMetrics(SM_CYDRAG) / 2).max(1) {
                    drag.dragging = true;
                }
                if drag.dragging {
                    let updown = FindWindowExW(hwnd, ptr::null_mut(), wide("msctls_updown32").as_ptr(), ptr::null());
                    let mut bounds = std::mem::zeroed();
                    GetClientRect(hwnd, &mut bounds);
                    let edge = (GetSystemMetrics(SM_CXVSCROLL) * 2).max(1);
                    let scroll = if updown.is_null() || y < 0 || y >= bounds.bottom || x < 0 || x >= bounds.right { 0 }
                        else if x < edge { -1 }
                        else if x >= bounds.right - edge { 1 }
                        else { 0 };
                    if scroll != drag.scroll {
                        drag.scroll = scroll;
                        if scroll == 0 { KillTimer(hwnd, TAB_DRAG_SCROLL_TIMER); }
                        else if SetTimer(hwnd, TAB_DRAG_SCROLL_TIMER, 250, None) == 0 { drag.scroll = 0; }
                    }
                    SetCursor(LoadCursorW(ptr::null_mut(), IDC_SIZEALL));
                    return 0;
                }
            }
        }
        if !state.is_null() && message == WM_TIMER && wparam == TAB_DRAG_SCROLL_TIMER {
            let direction = (*state).tab_drag.borrow().as_ref().map(|drag| drag.scroll).unwrap_or(0);
            if direction != 0 { scroll_tabs_during_drag(hwnd, direction); }
            else { KillTimer(hwnd, TAB_DRAG_SCROLL_TIMER); }
            return 0;
        }
        if !state.is_null() && message == WM_LBUTTONUP {
            KillTimer(hwnd, TAB_DRAG_SCROLL_TIMER);
            let pressed = (*state).pressed_close.borrow_mut().take();
            if let Some(pressed) = pressed {
                let hit = close_hit(hwnd, lparam);
                ReleaseCapture();
                if let Some(index) = hit {
                    let tab_id = {
                        let editor = (*state).editor.borrow();
                        editor.windows().iter().find(|window| window.id == (*state).id)
                            .and_then(|window| window.tabs.get(index)).map(|tab| tab.id.clone())
                    };
                    let parent = GetParent(hwnd);
                    if let Some(tab_id) = tab_id {
                        if tab_id == pressed { close_tab_request(parent, state, &tab_id); }
                    }
                }
                return 0;
            }
            let drag = (*state).tab_drag.borrow_mut().take();
            if let Some(drag) = drag {
                if drag.dragging {
                    ReleaseCapture();
                    if let Some(destination) = tab_hit(hwnd, lparam) {
                        let parent = GetParent(hwnd);
                        if persist_edit(parent, state) {
                            let result = (*state).editor.borrow_mut().reorder_tab(&(*state).id, &drag.tab_id, destination);
                            match result {
                                Ok(()) => render(parent, state),
                                Err(error) => alert(parent, &format!("Could not reorder the tab: {error}")),
                            }
                        }
                    } else {
                        let parent = GetParent(hwnd);
                        let mut point = windows_sys::Win32::Foundation::POINT {
                            x: (lparam as u16 as i16) as i32, y: ((lparam >> 16) as u16 as i16) as i32,
                        };
                        let mut bounds = std::mem::zeroed();
                        if GetClientRect(hwnd, &mut bounds) == 0 {
                            alert(parent, "Could not determine where to move the tab.");
                        } else if point.x < bounds.left || point.x >= bounds.right || point.y < bounds.top || point.y >= bounds.bottom {
                            if ClientToScreen(hwnd, &mut point) == 0 {
                                alert(parent, "Could not determine where to move the tab.");
                                return 0;
                            }
                            if let Some((target, insertion)) = transfer_target(parent, state, point) {
                                let target_state = data(target);
                                if !target_state.is_null() && persist_edit(parent, state) && persist_edit(target, target_state) {
                                    let target_id = (*target_state).id.clone();
                                    let result = (*state).editor.borrow_mut().transfer_tab(&(*state).id, &drag.tab_id, &target_id, insertion);
                                    match result {
                                        Ok(source_closed) => {
                                            render(target, target_state);
                                            if source_closed { DestroyWindow(parent); }
                                            else { render(parent, state); }
                                            SetForegroundWindow(target);
                                            SetFocus((*target_state).edit);
                                        }
                                        Err(error) => alert(parent, &format!("Could not move the tab: {error}")),
                                    }
                                }
                            } else if persist_edit(parent, state) {
                                let placement = detach_position(state, point);
                                let result = placement.and_then(|(x, y)| (*state).editor.borrow_mut()
                                    .detach_tab(&(*state).id, &drag.tab_id, x, y).map_err(|error| error.to_string()));
                                match result {
                                    Ok(Some(id)) => {
                                        render(parent, state);
                                        if let Err(error) = create_window((*state).editor.clone(), id) {
                                            alert(parent, &format!("The detached tab was saved but its window could not be displayed: {error}. It will be restored on restart."));
                                        }
                                    }
                                    Ok(None) => {}
                                    Err(error) => alert(parent, &format!("Could not move the tab: {error}")),
                                }
                            }
                        }
                    }
                    return 0;
                }
                let result = DefSubclassProc(hwnd, message, wparam, lparam);
                if GetCapture() == hwnd { ReleaseCapture(); }
                return result;
            }
        }
        if !state.is_null() && message == WM_CAPTURECHANGED {
            KillTimer(hwnd, TAB_DRAG_SCROLL_TIMER);
            *(*state).pressed_close.borrow_mut() = None;
            *(*state).tab_drag.borrow_mut() = None;
        }
        if message == WM_ERASEBKGND && !state.is_null() && !(*state).brushes[1].is_null() {
            let mut rect = std::mem::zeroed();
            GetClientRect(hwnd, &mut rect);
            FillRect(wparam as _, &rect, (*state).brushes[1]);
            return 1;
        }
        if message == WM_NCDESTROY { KillTimer(hwnd, TAB_DRAG_SCROLL_TIMER); RemoveWindowSubclass(hwnd, Some(tab_subclass), id); }
        DefSubclassProc(hwnd, message, wparam, lparam)
    }
}

unsafe fn scroll_tabs_during_drag(hwnd: HWND, direction: i32) {
    unsafe {
        let updown = FindWindowExW(hwnd, ptr::null_mut(), wide("msctls_updown32").as_ptr(), ptr::null());
        if updown.is_null() { return; }
        let mut lower = 0i32;
        let mut upper = 0i32;
        SendMessageW(updown, UDM_GETRANGE32, &mut lower as *mut _ as usize, &mut upper as *mut _ as isize);
        let current = SendMessageW(updown, UDM_GETPOS32, 0, 0) as i32;
        let next = current.saturating_add(direction).clamp(lower.min(upper), lower.max(upper));
        if next == current || !(0..=u16::MAX as i32).contains(&next) { return; }
        SendMessageW(updown, UDM_SETPOS32, 0, next as isize);
        SendMessageW(hwnd, WM_HSCROLL, SB_THUMBPOSITION as usize | ((next as usize) << 16), updown as isize);
    }
}

unsafe fn transfer_target(source: HWND, state: *mut WindowData, point: windows_sys::Win32::Foundation::POINT) -> Option<(HWND, usize)> {
    unsafe {
        let target = GetAncestor(WindowFromPoint(point), GA_ROOT);
        if target.is_null() || target == source { return None; }
        let mut pid = 0;
        GetWindowThreadProcessId(target, &mut pid);
        if pid != GetCurrentProcessId() { return None; }
        let mut class = [0u16; 64];
        let length = GetClassNameW(target, class.as_mut_ptr(), class.len() as i32);
        if length <= 0 || String::from_utf16_lossy(&class[..length as usize]) != "RustNotepadWindow" { return None; }
        let target_state = data(target);
        if target_state.is_null() || !Rc::ptr_eq(&(*state).editor, &(*target_state).editor) { return None; }
        let mut bounds = std::mem::zeroed();
        if GetWindowRect((*target_state).tabs, &mut bounds) == 0 || point.x < bounds.left || point.x >= bounds.right
            || point.y < bounds.top || point.y >= bounds.bottom { return None; }
        let mut local = point;
        if ScreenToClient((*target_state).tabs, &mut local) == 0 { return None; }
        let mut hit = TCHITTESTINFO { pt: local, flags: 0 };
        let position = SendMessageW((*target_state).tabs, TCM_HITTEST, 0, &mut hit as *mut _ as isize);
        let count = SendMessageW((*target_state).tabs, TCM_GETITEMCOUNT, 0, 0);
        if count < 0 { return None; }
        Some((target, if position < 0 { count as usize } else { position as usize }))
    }
}

unsafe fn detach_position(state: *mut WindowData, point: windows_sys::Win32::Foundation::POINT) -> Result<(i32, i32), String> {
    unsafe {
        let monitor = MonitorFromPoint(point, MONITOR_DEFAULTTONEAREST);
        let mut info: MONITORINFO = std::mem::zeroed();
        info.cbSize = std::mem::size_of::<MONITORINFO>() as u32;
        if monitor.is_null() || GetMonitorInfoW(monitor, &mut info) == 0 { return Err("Could not determine the destination monitor's work area.".into()); }
        let editor = (*state).editor.borrow();
        let window = editor.windows().iter().find(|window| window.id == (*state).id).ok_or("The source window is no longer available.")?;
        let max_x = info.rcWork.right.saturating_sub(window.width).max(info.rcWork.left);
        let max_y = info.rcWork.bottom.saturating_sub(window.height).max(info.rcWork.top);
        Ok((point.x.clamp(info.rcWork.left, max_x), point.y.clamp(info.rcWork.top, max_y)))
    }
}

unsafe fn tab_hit(hwnd: HWND, lparam: LPARAM) -> Option<usize> {
    unsafe {
        let x = (lparam as u16 as i16) as i32;
        let y = ((lparam >> 16) as u16 as i16) as i32;
        let mut hit = TCHITTESTINFO { pt: windows_sys::Win32::Foundation::POINT { x, y }, flags: 0 };
        let index = SendMessageW(hwnd, TCM_HITTEST, 0, &mut hit as *mut _ as isize);
        (index >= 0).then_some(index as usize)
    }
}

unsafe fn close_hit(hwnd: HWND, lparam: LPARAM) -> Option<usize> {
    unsafe {
        let x = (lparam as u16 as i16) as i32;
        let y = ((lparam >> 16) as u16 as i16) as i32;
        let mut hit = TCHITTESTINFO { pt: windows_sys::Win32::Foundation::POINT { x, y }, flags: 0 };
        let index = SendMessageW(hwnd, TCM_HITTEST, 0, &mut hit as *mut _ as isize);
        if index < 0 { return None; }
        let mut rect: windows_sys::Win32::Foundation::RECT = std::mem::zeroed();
        if SendMessageW(hwnd, TCM_GETITEMRECT, index as usize, &mut rect as *mut _ as isize) == 0 { return None; }
        if x >= rect.right - 25 && x < rect.right && y >= rect.top && y < rect.bottom { Some(index as usize) } else { None }
    }
}

unsafe fn draw_tab(state: *mut WindowData, draw: &DRAWITEMSTRUCT) {
    unsafe {
        let saved = SaveDC(draw.hDC);
        let selected = SendMessageW((*state).tabs, TCM_GETCURSEL, 0, 0) == draw.itemID as isize;
        FillRect(draw.hDC, &draw.rcItem, (*state).brushes[if selected { 3 } else { 2 }]);
        FrameRect(draw.hDC, &draw.rcItem, (*state).brushes[4]);
        let mut label = [0u16; 512];
        let mut item: TCITEMW = std::mem::zeroed();
        item.mask = TCIF_TEXT;
        item.pszText = label.as_mut_ptr();
        item.cchTextMax = label.len() as i32;
        if SendMessageW((*state).tabs, TCM_GETITEMW, draw.itemID as usize, &mut item as *mut _ as isize) != 0 {
            SetBkMode(draw.hDC, TRANSPARENT as i32);
            let colors = palette((*state).theme);
            SetTextColor(draw.hDC, if selected { colors.selected_tab_text } else { colors.text });
            let mut rect = draw.rcItem;
            rect.left += 9;
            rect.right -= 30;
            DrawTextW(draw.hDC, label.as_ptr(), -1, &mut rect, DT_SINGLELINE | DT_VCENTER | DT_END_ELLIPSIS | DT_NOPREFIX);
        }
        let mut close_rect = draw.rcItem;
        close_rect.left = close_rect.right - 25;
        close_rect.right -= 2;
        let center_x = (close_rect.left + close_rect.right) / 2;
        let center_y = (close_rect.top + close_rect.bottom) / 2;
        for offset in -4..=4 {
            for y in [center_y + offset, center_y - offset] {
                let dot = windows_sys::Win32::Foundation::RECT {
                    left: center_x + offset, top: y, right: center_x + offset + 2, bottom: y + 2,
                };
                FillRect(draw.hDC, &dot, (*state).brushes[4]);
            }
        }
        if saved != 0 { RestoreDC(draw.hDC, saved); }
    }
}

fn tab_title(tab: &rust_notepad::workspace::Tab) -> String {
    let name = tab.label.clone().or_else(|| {
        tab.path.as_ref().and_then(|path| path.file_name())
            .map(|name| name.to_string_lossy().into_owned())
    }).unwrap_or_else(|| {
        match tab.text.split(['\r', '\n']).map(str::trim).find(|line| !line.is_empty()) {
            Some(line) => format!("Untitled / {}", line.chars().take(50).collect::<String>()),
            None => "Untitled".into(),
        }
    });
    if tab.dirty { format!("● {name}") } else { name }
}

fn tab_tooltip(tab: &rust_notepad::workspace::Tab) -> String {
    tab.path.as_ref().map(|path| path.to_string_lossy().into_owned())
        .unwrap_or_else(|| tab_title(tab))
}

#[cfg(test)]
mod title_tests {
    use super::*;
    use rust_notepad::workspace::Tab;

    fn untitled(text: &str) -> Tab {
        Tab {
            id: "title-test".into(), path: None, text: text.into(),
            encoding: Encoding::Utf8, dirty: true, baseline: None, label: None,
            selection_start: 0, selection_end: 0,
        }
    }

    #[test]
    #[ntest::timeout(5000)]
    fn untitled_uses_first_nonblank_line_with_unicode_character_limit() {
        assert_eq!(tab_title(&untitled(" \t\r\n  Привет мир  \rnext")), "● Untitled / Привет мир");
        assert_eq!(tab_title(&untitled(" \r\n\t")), "● Untitled");
        assert_eq!(tab_title(&untitled(&"😀".repeat(51))), format!("● Untitled / {}", "😀".repeat(50)));
    }

    #[test]
    #[ntest::timeout(5000)]
    fn file_names_and_explicit_backup_labels_take_precedence() {
        let mut tab = untitled("preview");
        tab.path = Some(PathBuf::from("C:\\notes\\example.txt"));
        assert_eq!(tab_title(&tab), "● example.txt");
        tab.label = Some("Historical backup".into());
        assert_eq!(tab_title(&tab), "● Historical backup");
        tab.dirty = false;
        assert_eq!(tab_title(&tab), "Historical backup");
    }

    #[test]
    #[ntest::timeout(5000)]
    fn tooltips_show_file_path_or_the_untitled_label() {
        let mut tab = untitled("preview");
        assert_eq!(tab_tooltip(&tab), "● Untitled / preview");
        tab.path = Some(PathBuf::from("C:\\notes\\example.txt"));
        assert_eq!(tab_tooltip(&tab), "C:\\notes\\example.txt");
        tab.label = Some("Historical backup".into());
        assert_eq!(tab_tooltip(&tab), "C:\\notes\\example.txt");
        tab.path = None;
        assert_eq!(tab_tooltip(&tab), "● Historical backup");
    }

    #[test]
    #[ntest::timeout(5000)]
    fn selected_tab_text_has_readable_contrast_in_each_theme() {
        fn luminance(color: u32) -> f64 {
            let channel = |shift: u32| {
                let value = ((color >> shift) & 255u32) as f64 / 255.0;
                if value <= 0.04045 { value / 12.92 } else { ((value + 0.055) / 1.055).powf(2.4) }
            };
            0.2126 * channel(0) + 0.7152 * channel(8) + 0.0722 * channel(16)
        }
        for theme in [Theme::Light, Theme::Dark, Theme::Gray] {
            let colors = palette(theme);
            let foreground = luminance(colors.selected_tab_text);
            let background = luminance(colors.colors[3]);
            let contrast = (foreground.max(background) + 0.05) / (foreground.min(background) + 0.05);
            assert!(contrast >= 4.5, "selected tab contrast must be at least 4.5:1");
            assert_ne!(colors.selected_tab_text, colors.text);
        }
    }

    #[test]
    #[ntest::timeout(5000)]
    fn column_counts_unicode_scalars_from_logical_line_start() {
        let text = "a\r\n🦀x";
        assert_eq!(unicode_column(text, 3, 3), Some(1));
        assert_eq!(unicode_column(text, 3, 5), Some(2));
        assert_eq!(unicode_column(text, 3, 6), Some(3));
        assert_eq!(unicode_column(text, 3, 4), None);
    }

    #[test]
    #[ntest::timeout(5000)]
    fn status_counts_unicode_and_distinguishes_line_endings() {
        let stats = document_stats("🦀\r\nA\nB\rC");
        assert_eq!(stats.characters, 8);
        assert_eq!(stats.endings, "Mixed");
        assert_eq!(document_stats("a\r\nb").endings, "CRLF");
        assert_eq!(document_stats("a\nb").endings, "LF");
        assert_eq!(document_stats("a\rb").endings, "CR");
        assert_eq!(document_stats("abc").endings, "No line endings");
        assert_eq!(unicode_selection_count("🦀a", 0, 2), Some(1));
        assert_eq!(unicode_selection_count("🦀a", 2, 3), Some(1));
        assert_eq!(unicode_selection_count("🦀a", 1, 2), None);
        assert_eq!(unicode_selection_count("🦀a", 0, 1), None);
        assert_eq!(unicode_selection_count("abcd", 1, 3), Some(2));
        assert_eq!(unicode_selection_count("abcd", 1, 5), None);
        assert_eq!(unicode_column("abcd", 1, 3), Some(3));
        assert_eq!(unicode_column("abcd", 1, 5), None);
    }
}

unsafe fn alert(hwnd: HWND, message: &str) {
    unsafe {
        MessageBoxW(
            hwnd,
            wide(message).as_ptr(),
            wide("NR").as_ptr(),
            MB_OK | MB_ICONERROR,
        );
    }
}

fn main() {
    if let Err(error) = run() {
        unsafe {
            alert(ptr::null_mut(), &error);
        }
    }
}
fn run() -> Result<(), String> {
    unsafe {
        let mutex_name = wide("Local\\RustNotepadSessionOwner");
        let mutex = CreateMutexW(ptr::null(), 0, mutex_name.as_ptr());
        if mutex.is_null() {
            return Err("Could not acquire the session lock.".into());
        }
        if GetLastError() == ERROR_ALREADY_EXISTS {
            CloseHandle(mutex);
            return Err(
                "NR is already running. Use its New Window command to open another window.".into(),
            );
        }
        let result = run_locked();
        CloseHandle(mutex);
        result
    }
}
unsafe fn run_locked() -> Result<(), String> {
    let database = configured_session_path()?;
    let parent = database
        .parent()
        .ok_or("Session path has no parent directory")?;
    std::fs::create_dir_all(parent).map_err(|error| error.to_string())?;
    let editor = Rc::new(RefCell::new(
        Editor::open(&database).map_err(|e| e.to_string())?,
    ));

    if editor.borrow().windows().is_empty() {
        editor
            .borrow_mut()
            .new_window()
            .map_err(|e| e.to_string())?;
    }
    unsafe {
        let mut controls: INITCOMMONCONTROLSEX = std::mem::zeroed();
        controls.dwSize = std::mem::size_of::<INITCOMMONCONTROLSEX>() as u32;
        controls.dwICC = ICC_TAB_CLASSES | ICC_LISTVIEW_CLASSES;
        if InitCommonControlsEx(&controls) == 0 {
            return Err("Could not initialize tab controls.".into());
        }
        let instance = GetModuleHandleW(ptr::null());
        let class = wide("RustNotepadWindow");
        let mut wc: WNDCLASSW = std::mem::zeroed();
        wc.lpfnWndProc = Some(window_proc);
        wc.hInstance = instance;
        wc.hCursor = LoadCursorW(ptr::null_mut(), IDC_ARROW);
        wc.hbrBackground = (COLOR_WINDOW + 1) as _;
        wc.lpszClassName = class.as_ptr();
        if RegisterClassW(&wc) == 0 {
            return Err("Could not register the NR window class.".into());
        }
        let report_class = wide("RustNotepadImportReport");
        let mut report_wc: WNDCLASSW = std::mem::zeroed();
        report_wc.lpfnWndProc = Some(report_proc);
        report_wc.hInstance = instance;
        report_wc.hCursor = LoadCursorW(ptr::null_mut(), IDC_ARROW);
        report_wc.hbrBackground = (COLOR_WINDOW + 1) as _;
        report_wc.lpszClassName = report_class.as_ptr();
        if RegisterClassW(&report_wc) == 0 {
            return Err("Could not register the import report window.".into());
        }
        let search_class = wide("RustNotepadTabSearch");
        let mut search_wc: WNDCLASSW = std::mem::zeroed();
        search_wc.lpfnWndProc = Some(search_proc);
        search_wc.hInstance = instance;
        search_wc.hCursor = LoadCursorW(ptr::null_mut(), IDC_ARROW);
        search_wc.hbrBackground = (COLOR_WINDOW + 1) as _;
        search_wc.lpszClassName = search_class.as_ptr();
        if RegisterClassW(&search_wc) == 0 {
            return Err("Could not register the tab search window.".into());
        }
        let goto_class = wide("RustNotepadGoTo");
        let mut goto_wc: WNDCLASSW = std::mem::zeroed();
        goto_wc.lpfnWndProc = Some(goto_proc);
        goto_wc.hInstance = instance;
        goto_wc.hCursor = LoadCursorW(ptr::null_mut(), IDC_ARROW);
        goto_wc.hbrBackground = (COLOR_WINDOW + 1) as _;
        goto_wc.lpszClassName = goto_class.as_ptr();
        if RegisterClassW(&goto_wc) == 0 { return Err("Could not register the Go To window.".into()); }
        spelling_ui::register(instance)?;
        print_fields_ui::register(instance)?;
        printing::register(instance)?;
        recent_ui::register(instance)?;
        markdown_ui::register(instance)?;
        let find_message = RegisterWindowMessageW(FINDMSGSTRINGW);
        if find_message == 0 { return Err("Could not register the Find dialog message.".into()); }
        let _ = FIND_MESSAGE.set(find_message);
        let mut pending: VecDeque<String> = editor
            .borrow()
            .windows()
            .iter()
            .map(|w| w.id.clone())
            .collect();
        let mut shortcuts = [
            ACCEL {
                fVirt: FVIRTKEY | FCONTROL,
                key: b'O' as u16,
                cmd: CMD_OPEN_FILE as u16,
            },
            ACCEL {
                fVirt: FVIRTKEY | FCONTROL,
                key: b'T' as u16,
                cmd: CMD_NEW_TAB as u16,
            },
            ACCEL {
                fVirt: FVIRTKEY | FCONTROL,
                key: b'N' as u16,
                cmd: CMD_NEW_WINDOW as u16,
            },
            ACCEL {
                fVirt: FVIRTKEY | FCONTROL,
                key: b'W' as u16,
                cmd: CMD_CLOSE_TAB as u16,
            },
            ACCEL {
                fVirt: FVIRTKEY | FCONTROL,
                key: b'S' as u16,
                cmd: CMD_SAVE as u16,
            },
            ACCEL {
                fVirt: FVIRTKEY | FCONTROL | FSHIFT,
                key: b'S' as u16,
                cmd: CMD_SAVE_AS as u16,
            },
            ACCEL {
                fVirt: FVIRTKEY | FCONTROL,
                key: b'A' as u16,
                cmd: CMD_SELECT_ALL as u16,
            },
            ACCEL { fVirt: FVIRTKEY | FCONTROL, key: VK_OEM_PLUS, cmd: CMD_ZOOM_IN as u16 },
            ACCEL { fVirt: FVIRTKEY | FCONTROL | FSHIFT, key: VK_OEM_PLUS, cmd: CMD_ZOOM_IN as u16 },
            ACCEL { fVirt: FVIRTKEY | FCONTROL, key: VK_ADD, cmd: CMD_ZOOM_IN as u16 },
            ACCEL { fVirt: FVIRTKEY | FCONTROL, key: VK_OEM_MINUS, cmd: CMD_ZOOM_OUT as u16 },
            ACCEL { fVirt: FVIRTKEY | FCONTROL, key: VK_SUBTRACT, cmd: CMD_ZOOM_OUT as u16 },
            ACCEL { fVirt: FVIRTKEY | FCONTROL, key: b'F' as u16, cmd: CMD_FIND as u16 },
            ACCEL { fVirt: FVIRTKEY | FCONTROL, key: b'H' as u16, cmd: CMD_REPLACE as u16 },
            ACCEL { fVirt: FVIRTKEY | FCONTROL, key: b'G' as u16, cmd: CMD_GOTO as u16 },
            ACCEL { fVirt: FVIRTKEY | FCONTROL | FSHIFT, key: b'W' as u16, cmd: CMD_WORD_WRAP as u16 },
            ACCEL { fVirt: FVIRTKEY | FCONTROL, key: b'P' as u16, cmd: CMD_PRINT as u16 },
            ACCEL { fVirt: FVIRTKEY | FCONTROL, key: b'Z' as u16, cmd: CMD_UNDO as u16 },
            ACCEL { fVirt: FVIRTKEY | FCONTROL, key: b'Y' as u16, cmd: CMD_REDO as u16 },
            ACCEL { fVirt: FVIRTKEY | FCONTROL | FSHIFT, key: b'Z' as u16, cmd: CMD_REDO as u16 },
            ACCEL { fVirt: FVIRTKEY, key: 0x72, cmd: CMD_FIND_NEXT as u16 },
            ACCEL { fVirt: FVIRTKEY | FSHIFT, key: 0x72, cmd: CMD_FIND_PREVIOUS as u16 },
            ACCEL { fVirt: FVIRTKEY, key: 0x74, cmd: CMD_INSERT_DATETIME as u16 },
            ACCEL { fVirt: FVIRTKEY | FCONTROL, key: b'0' as u16, cmd: CMD_ZOOM_RESET as u16 },
        ];
        let accelerator = CreateAcceleratorTableW(shortcuts.as_mut_ptr(), shortcuts.len() as i32);
        if accelerator.is_null() {
            return Err("Could not create keyboard shortcuts.".into());
        }
        if let Some(id) = pending.pop_front() { create_window(editor.clone(), id)?; }
        // Restore one window per idle timer tick so already-open editors can
        // process input and paint while a large session is still loading.
        let mut restore_timer = if pending.is_empty() { 0 } else { SetTimer(ptr::null_mut(), 0, 1, None) };
        if restore_timer == 0 && !pending.is_empty() {
            // If Windows cannot allocate a timer, preserve the original
            // synchronous recovery path rather than dropping saved windows.
            for id in pending.drain(..) { create_window_with_activation(editor.clone(), id, false)?; }
        }
        let mut restore_failures = Vec::new();
        let mut message: MSG = std::mem::zeroed();
        loop {
            let status = GetMessageW(&mut message, ptr::null_mut(), 0, 0);
            if status == 0 {
                break;
            }
            if status < 0 {
                return Err("Windows message loop failed.".into());
            }
            if restore_timer != 0 && message.hwnd.is_null() && message.message == WM_TIMER && message.wParam == restore_timer {
                if WINDOWS.with(|count| count.get()) == 0 {
                    KillTimer(ptr::null_mut(), restore_timer);
                    restore_timer = 0;
                    pending.clear();
                    continue;
                }
                while let Some(id) = pending.pop_front() {
                    // The user can open a not-yet-restored window via All Tabs,
                    // or alter the session, while recovery is in progress.
                    let exists = editor.borrow().windows().iter().any(|window| window.id == id);
                    if exists && editor_window(&id).is_null() {
                        if let Err(error) = create_window_with_activation(editor.clone(), id, false) {
                            restore_failures.push(error);
                        }
                        break;
                    }
                }
                if pending.is_empty() {
                    KillTimer(ptr::null_mut(), restore_timer);
                    restore_timer = 0;
                    if !restore_failures.is_empty() {
                        let owner = editor.borrow().windows().iter().map(|window| editor_window(&window.id))
                            .find(|window| !window.is_null()).unwrap_or(ptr::null_mut());
                        alert(owner, &format!("{} saved windows could not be displayed. Their session data remains available for the next start. First error: {}", restore_failures.len(), restore_failures[0]));
                    }
                }
                continue;
            }
            let root = GetAncestor(message.hwnd, GA_ROOT);
            if !root.is_null() {
                let owner = GetWindow(root, GW_OWNER);
                if !owner.is_null() {
                    let mut owner_class = [0u16; 64];
                    let owner_length = GetClassNameW(owner, owner_class.as_mut_ptr(), owner_class.len() as i32);
                    if owner_length > 0 && String::from_utf16_lossy(&owner_class[..owner_length as usize]) == "RustNotepadWindow" {
                        let owner_state = data(owner);
                        if !owner_state.is_null() && (*owner_state).find.as_ref().is_some_and(|find| find.hwnd == root) {
                            if IsDialogMessageW(root, &message) == 0 {
                                TranslateMessage(&message);
                                DispatchMessageW(&message);
                            }
                            continue;
                        }
                    }
                }
                let mut class = [0u16; 64];
                let length = GetClassNameW(root, class.as_mut_ptr(), class.len() as i32);
                if length > 0 && matches!(String::from_utf16_lossy(&class[..length as usize]).as_str(), "RustNotepadTabSearch" | "RustNotepadGoTo" | "RustNotepadSpelling" | "RustNotepadPrintFields" | "RustNotepadPrintProgress" | "RustNotepadRecentFiles") {
                    if IsDialogMessageW(root, &message) == 0 {
                        TranslateMessage(&message);
                        DispatchMessageW(&message);
                    }
                    continue;
                }
            }
            if !root.is_null() && TranslateAcceleratorW(root, accelerator, &message) != 0 {
                continue;
            }
            TranslateMessage(&message);
            DispatchMessageW(&message);
        }
        if restore_timer != 0 { KillTimer(ptr::null_mut(), restore_timer); }
        DestroyAcceleratorTable(accelerator);
        markdown_ui::uninitialize();
    }
    Ok(())
}
unsafe fn create_window(editor: SharedEditor, id: String) -> Result<(), String> {
    unsafe { create_window_with_activation(editor, id, true) }
}
unsafe fn create_window_with_activation(editor: SharedEditor, id: String, activate: bool) -> Result<(), String> {
    let (x, y, width, height) = {
        let editor = editor.borrow();
        let state = editor
            .windows()
            .iter()
            .find(|w| w.id == id)
            .ok_or("Window state is missing")?;
        if state.tabs.iter().any(|tab| tab.text.contains('\0')) {
            return Err("This session contains a tab with a NUL character that this editor cannot display safely.".into());
        }
        (state.x, state.y, state.width, state.height)
    };
    let theme = editor.borrow().theme();
    let data = Box::new(WindowData {
        editor,
        id,
        edit: ptr::null_mut(),
        tabs: ptr::null_mut(),
        status: ptr::null_mut(),
        font: ptr::null_mut(),
        status_font: ptr::null_mut(),
        theme,
        brushes: [ptr::null_mut(); 5],
        tooltip_text: Vec::new(),
        pressed_close: RefCell::new(None),
        tab_drag: RefCell::new(None),
        status_pending: Cell::new(false),
        loading: Cell::new(true),
        display_safe: Cell::new(true),
        find: None,
        document_stats: Cell::new(DocumentStats { characters: 0, endings: "No line endings" }),
        goto: ptr::null_mut(),
        spelling: ptr::null_mut(),
        print_fields: ptr::null_mut(),
        recent_files: ptr::null_mut(),
        markdown_preview: ptr::null_mut(),
        history_text: RefCell::new(String::new()),
        history_replaying: Cell::new(false),
        history_selection: Cell::new((0, 0)),
        history_error: RefCell::new(None),
        history_generation: Cell::new(0),
        pending_high_surrogate: Cell::new(None),
        unicode_batch: Cell::new(false),
        edit_operation_depth: Cell::new(0),
    });
    let raw = Box::into_raw(data);
    unsafe {
        let hwnd = CreateWindowExW(
            0,
            wide("RustNotepadWindow").as_ptr(),
            wide("NR").as_ptr(),
            WS_OVERLAPPEDWINDOW | WS_CLIPCHILDREN,
            x,
            y,
            width,
            height,
            ptr::null_mut(),
            ptr::null_mut(),
            GetModuleHandleW(ptr::null()),
            raw.cast(),
        );
        if hwnd.is_null() {
            return Err("Could not create an NR window.".into());
        }

        ShowWindow(hwnd, if activate { SW_SHOW } else { SW_SHOWNOACTIVATE });
        if activate { SetFocus((*raw).edit); }
    }
    Ok(())
}
unsafe fn data(hwnd: HWND) -> *mut WindowData {
    unsafe { GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut WindowData }
}
unsafe fn initialize(hwnd: HWND, state: *mut WindowData) -> bool {
    unsafe {
        let instance = GetModuleHandleW(ptr::null());
        let menu = CreateMenu();
        let file = CreatePopupMenu();
        AppendMenuW(
            file,
            MF_STRING,
            CMD_NEW_TAB,
            wide("New tab\tCtrl+T").as_ptr(),
        );
        AppendMenuW(
            file,
            MF_STRING,
            CMD_NEW_WINDOW,
            wide("New window\tCtrl+N").as_ptr(),
        );
        AppendMenuW(file, MF_STRING, CMD_SPLIT_TABS, wide("Split tabs into windows").as_ptr());
        AppendMenuW(
            file,
            MF_STRING,
            CMD_CLOSE_TAB,
            wide("Close tab\tCtrl+W").as_ptr(),
        );
        AppendMenuW(
            file,
            MF_STRING,
            CMD_OPEN_FILE,
            wide("Open file\tCtrl+O").as_ptr(),
        );
        AppendMenuW(file, MF_STRING, CMD_RECENT_FILES, wide("Recent files…").as_ptr());
        AppendMenuW(file, MF_STRING, CMD_SAVE, wide("Save\tCtrl+S").as_ptr());
        AppendMenuW(
            file,
            MF_STRING,
            CMD_SAVE_AS,
            wide("Save as\tCtrl+Shift+S").as_ptr(),
        );
        AppendMenuW(file, MF_STRING, CMD_PAGE_SETUP, wide("Page setup…").as_ptr());
        AppendMenuW(file, MF_STRING, CMD_PRINT_FIELDS, wide("Headers and footers…").as_ptr());
        AppendMenuW(file, MF_STRING, CMD_PRINT, wide("Print…\tCtrl+P").as_ptr());
        AppendMenuW(file, MF_SEPARATOR, 0, ptr::null());
        AppendMenuW(
            file,
            MF_STRING,
            CMD_IMPORT,
            wide("Import Microsoft Notepad session").as_ptr(),
        );
        AppendMenuW(file, MF_STRING, CMD_TEMP_RECOVERY, wide("Open Notepad recovery candidates…").as_ptr());
        AppendMenuW(menu, MF_POPUP, file as usize, wide("File").as_ptr());
        AppendMenuW(
            file,
            MF_STRING,
            CMD_IMPORT_LEGACY,
            wide("Import older Notepad Manager backups").as_ptr(),
        );
        let encoding_menu = CreatePopupMenu();
        AppendMenuW(
            encoding_menu,
            MF_STRING,
            CMD_ENCODING_UTF8,
            wide("UTF-8").as_ptr(),
        );
        AppendMenuW(
            encoding_menu,
            MF_STRING,
            CMD_ENCODING_UTF8_BOM,
            wide("UTF-8 with BOM").as_ptr(),
        );
        AppendMenuW(
            encoding_menu,
            MF_STRING,
            CMD_ENCODING_UTF16_LE,
            wide("UTF-16 LE").as_ptr(),
        );
        AppendMenuW(
            encoding_menu,
            MF_STRING,
            CMD_ENCODING_UTF16_BE,
            wide("UTF-16 BE").as_ptr(),
        );
        AppendMenuW(
            menu,
            MF_POPUP,
            encoding_menu as usize,
            wide("Encoding").as_ptr(),
        );
        let settings = CreatePopupMenu();
        AppendMenuW(
            settings,
            MF_STRING,
            CMD_STARTUP,
            wide("Start NR when I sign in").as_ptr(),
        );
        let theme_menu = CreatePopupMenu();
        AppendMenuW(theme_menu, MF_STRING, CMD_THEME_LIGHT, wide("White").as_ptr());
        AppendMenuW(theme_menu, MF_STRING, CMD_THEME_DARK, wide("Black").as_ptr());
        AppendMenuW(theme_menu, MF_STRING, CMD_THEME_GRAY, wide("Gray").as_ptr());
        AppendMenuW(settings, MF_SEPARATOR, 0, ptr::null());
        AppendMenuW(settings, MF_POPUP, theme_menu as usize, wide("Theme").as_ptr());
        AppendMenuW(settings, MF_STRING, CMD_FONT, wide("Font…").as_ptr());
        AppendMenuW(menu, MF_POPUP, settings as usize, wide("Settings").as_ptr());
        let edit_menu = CreatePopupMenu();
        AppendMenuW(edit_menu, MF_STRING, CMD_UNDO, wide("Undo\tCtrl+Z").as_ptr());
        AppendMenuW(edit_menu, MF_STRING, CMD_REDO, wide("Redo\tCtrl+Y").as_ptr());
        AppendMenuW(edit_menu, MF_SEPARATOR, 0, ptr::null());
        AppendMenuW(edit_menu, MF_STRING, CMD_CUT, wide("Cut\tCtrl+X").as_ptr());
        AppendMenuW(edit_menu, MF_STRING, CMD_COPY, wide("Copy\tCtrl+C").as_ptr());
        AppendMenuW(edit_menu, MF_STRING, CMD_PASTE, wide("Paste\tCtrl+V").as_ptr());
        AppendMenuW(edit_menu, MF_STRING, CMD_DELETE, wide("Delete\tDel").as_ptr());
        AppendMenuW(edit_menu, MF_SEPARATOR, 0, ptr::null());
        AppendMenuW(edit_menu, MF_STRING, CMD_SELECT_ALL, wide("Select all\tCtrl+A").as_ptr());
        AppendMenuW(edit_menu, MF_SEPARATOR, 0, ptr::null());
        AppendMenuW(edit_menu, MF_STRING, CMD_FIND, wide("Find…\tCtrl+F").as_ptr());
        AppendMenuW(edit_menu, MF_STRING, CMD_FIND_NEXT, wide("Find next\tF3").as_ptr());
        AppendMenuW(edit_menu, MF_STRING, CMD_FIND_PREVIOUS, wide("Find previous\tShift+F3").as_ptr());
        AppendMenuW(edit_menu, MF_STRING, CMD_REPLACE, wide("Replace…\tCtrl+H").as_ptr());
        AppendMenuW(edit_menu, MF_STRING, CMD_GOTO, wide("Go to line…\tCtrl+G").as_ptr());
        AppendMenuW(edit_menu, MF_SEPARATOR, 0, ptr::null());
        AppendMenuW(edit_menu, MF_STRING, CMD_INSERT_DATETIME, wide("Time/date\tF5").as_ptr());
        AppendMenuW(edit_menu, MF_STRING, CMD_SPELLING, wide("Check spelling…").as_ptr());
        let line_endings = CreatePopupMenu();
        AppendMenuW(line_endings, MF_STRING, CMD_EOL_CRLF, wide("Windows (CRLF)").as_ptr());
        AppendMenuW(line_endings, MF_STRING, CMD_EOL_LF, wide("Unix (LF)").as_ptr());
        AppendMenuW(line_endings, MF_STRING, CMD_EOL_CR, wide("Classic Mac (CR)").as_ptr());
        AppendMenuW(edit_menu, MF_POPUP, line_endings as usize, wide("Convert line endings").as_ptr());
        InsertMenuW(menu, 1, MF_BYPOSITION | MF_POPUP, edit_menu as usize, wide("Edit").as_ptr());
        let view_menu = CreatePopupMenu();
        AppendMenuW(view_menu, MF_STRING, CMD_VIEW_ALL_TABS, wide("View All Tabs…").as_ptr());
        AppendMenuW(view_menu, MF_SEPARATOR, 0, ptr::null());
        AppendMenuW(view_menu, MF_STRING, CMD_WORD_WRAP, wide("Word wrap\tCtrl+Shift+W").as_ptr());
        AppendMenuW(view_menu, MF_STRING, CMD_MARKDOWN_PREVIEW, wide("Markdown preview…").as_ptr());
        AppendMenuW(view_menu, MF_STRING, CMD_STATUS_BAR, wide("Status bar").as_ptr());
        AppendMenuW(view_menu, MF_SEPARATOR, 0, ptr::null());
        AppendMenuW(view_menu, MF_STRING, CMD_ZOOM_IN, wide("Zoom in\tCtrl++").as_ptr());
        AppendMenuW(view_menu, MF_STRING, CMD_ZOOM_OUT, wide("Zoom out\tCtrl+-").as_ptr());
        AppendMenuW(view_menu, MF_STRING, CMD_ZOOM_RESET, wide("Restore default zoom\tCtrl+0").as_ptr());
        AppendMenuW(menu, MF_POPUP, view_menu as usize, wide("View").as_ptr());
        SetMenu(hwnd, menu);
        (*state).tabs = CreateWindowExW(
            0,
            wide("SysTabControl32").as_ptr(),
            ptr::null(),
            WS_CHILD | WS_VISIBLE | WS_CLIPSIBLINGS | TCS_OWNERDRAWFIXED | TCS_FIXEDWIDTH | TCS_TOOLTIPS,
            0,
            0,
            100,
            28,
            hwnd,
            TAB_ID as _,
            instance,
            ptr::null(),
        );
        let word_wrap = {
            let editor = (*state).editor.borrow();
            editor.windows().iter().find(|window| window.id == (*state).id)
                .map(|window| window.word_wrap).unwrap_or(false)
        };
        (*state).edit = CreateWindowExW(
            WS_EX_CLIENTEDGE,
            wide("EDIT").as_ptr(),
            ptr::null(),
            WS_CHILD
                | WS_VISIBLE
                | WS_VSCROLL
                | (if word_wrap { 0 } else { WS_HSCROLL | ES_AUTOHSCROLL as u32 })
                | ES_MULTILINE as u32
                | ES_AUTOVSCROLL as u32
                | ES_WANTRETURN as u32,
            0,
            28,
            100,
            100,
            hwnd,
            EDIT_ID as _,
            instance,
            ptr::null(),
        );
        (*state).status = CreateWindowExW(0, wide("STATIC").as_ptr(), ptr::null(),
            WS_CHILD | WS_VISIBLE | SS_CENTERIMAGE as u32,
            0, 0, 100, 24, hwnd, STATUS_ID as _, instance, ptr::null());
        if (*state).edit.is_null() || (*state).tabs.is_null() || (*state).status.is_null() {
            return false;
        }
        if !apply_theme(hwnd, state, (*state).theme) {
            alert(hwnd, "Could not create theme colors.");
            return false;
        }
        if SetWindowSubclass((*state).tabs, Some(tab_subclass), 1, state as usize) == 0 {
            alert(hwnd, "Could not initialize the tab display.");
            return false;
        }
        if SetWindowSubclass((*state).edit, Some(edit_subclass), 1, state as usize) == 0 {
            alert(hwnd, "Could not initialize editor status tracking.");
            return false;
        }
        SendMessageW((*state).tabs, TCM_SETITEMSIZE, 0, ((27usize << 16) | 240) as isize);
        SetWindowTheme((*state).tabs, wide("").as_ptr(), wide("").as_ptr());
        (*state).status_font = CreateFontW(-16, 0, 0, 0, FW_NORMAL as i32, 0, 0, 0,
            DEFAULT_CHARSET as u32, 0, 0, CLEARTYPE_QUALITY as u32,
            (FIXED_PITCH | FF_MODERN) as u32, wide("Consolas").as_ptr());
        if (*state).status_font.is_null() {
            alert(hwnd, "Could not create the status font.");
            return false;
        }
        let font = (*state).editor.borrow().font().clone();
        if let Err(error) = apply_editor_font(hwnd, state, &font) { alert(hwnd, &error); return false; }
        SendMessageW((*state).status, WM_SETFONT, (*state).status_font as usize, 1);
        SendMessageW((*state).edit, EM_SETLIMITTEXT, 0, 0);
        let end_of_line_styles = (ES_EX_ALLOWEOL_CR | ES_EX_ALLOWEOL_LF | ES_EX_ZOOMABLE) as usize;
        SendMessageW(
            (*state).edit,
            EM_SETEXTENDEDSTYLE,
            end_of_line_styles,
            end_of_line_styles as isize,
        );
        if SendMessageW((*state).edit, EM_GETEXTENDEDSTYLE, 0, 0) as usize & end_of_line_styles
            != end_of_line_styles
        {
            alert(hwnd, "The Windows editor does not support the line endings and zoom required by NR.");
            return false;
        }

        render(hwnd, state);

        (*state).loading.set(false);
        layout(hwnd, state);
        update_status(state);
        true
    }
}
unsafe fn layout(hwnd: HWND, state: *mut WindowData) {
    unsafe {
        let mut rect = std::mem::zeroed();
        GetClientRect(hwnd, &mut rect);
        let visible = (*state).editor.borrow().status_visible();
        let status_height = if visible { 24 } else { 0 };
        MoveWindow((*state).tabs, 0, 0, rect.right, 28, 1);
        MoveWindow(
            (*state).edit,
            0,
            28,
            rect.right,
            (rect.bottom - 28 - status_height).max(0),
            1,
        );
        MoveWindow((*state).status, 0, (rect.bottom - status_height).max(0), rect.right, status_height, 1);
        ShowWindow((*state).status, if visible { SW_SHOWNA } else { SW_HIDE });
    }
}
unsafe fn render(hwnd: HWND, state: *mut WindowData) {
    unsafe {
        if (*state).pending_high_surrogate.take().is_some() {
            *(*state).history_error.borrow_mut() = Some("An incomplete Unicode character was not inserted before the tab changed.".into());
            PostMessageW(hwnd, APP_HISTORY_ERROR, 0, 0);
        }
    }
    let (titles, active, text, selection_start, selection_end) = unsafe {
        let editor = (*state).editor.borrow();
        let window = editor
            .windows()
            .iter()
            .find(|w| w.id == (*state).id)
            .expect("existing window");
        let titles = window
            .tabs
            .iter()
            .map(tab_title)
            .collect::<Vec<_>>();
        (
            titles,
            window.active_tab,
            window.tabs[window.active_tab].text.clone(),
            window.tabs[window.active_tab].selection_start,
            window.tabs[window.active_tab].selection_end,
        )
    };

    unsafe {
        (*state).document_stats.set(document_stats(&text));
        let was_loading = (*state).loading.replace(true);
        SendMessageW((*state).tabs, WM_SETREDRAW, 0, 0);
        SendMessageW((*state).tabs, TCM_DELETEALLITEMS, 0, 0);
        for (index, title) in titles.iter().enumerate() {
            let mut label = wide(title);
            let mut item: TCITEMW = std::mem::zeroed();
            item.mask = TCIF_TEXT;
            item.pszText = label.as_mut_ptr();
            SendMessageW(
                (*state).tabs,
                TCM_INSERTITEMW,
                index,
                &item as *const _ as isize,
            );
        }

        SendMessageW((*state).tabs, TCM_SETCURSEL, active, 0);
        SendMessageW((*state).tabs, WM_SETREDRAW, 1, 0);
        InvalidateRect((*state).tabs, ptr::null(), 1);
        SendMessageW(
            (*state).edit,
            EM_SETENDOFLINE,
            EC_ENDOFLINE_DETECTFROMCONTENT as usize,
            0,
        );
        let success = SetWindowTextW((*state).edit, wide(&text).as_ptr()) != 0;
        let exact = success && read_edit((*state).edit).as_deref() == Ok(text.as_str());
        if exact {
            SendMessageW(
                (*state).edit,
                EM_SETSEL,
                selection_start as usize,
                selection_end as isize,
            );
            *(*state).history_text.borrow_mut() = text.clone();
            (*state).history_selection.set(edit_selection((*state).edit));
        }
        (*state).display_safe.set(exact);
        SendMessageW((*state).edit, EM_SETREADONLY, (!exact) as usize, 0);
        SetWindowTextW(hwnd, wide(&format!("{} - NR", titles[active])).as_ptr());
        (*state).loading.set(was_loading);
        if !(*state).markdown_preview.is_null() { PostMessageW((*state).markdown_preview, APP_MARKDOWN_CHANGED, 0, 0); }
    }
}
unsafe fn read_edit(edit: HWND) -> Result<String, &'static str> {
    unsafe {
        let length = GetWindowTextLengthW(edit);
        if length < 0 {
            return Err("Could not read editor text.");
        }
        let mut units = vec![0u16; length as usize + 1];
        let read = GetWindowTextW(edit, units.as_mut_ptr(), units.len() as i32);
        if read != length {
            return Err("Could not read the complete editor text.");
        }
        String::from_utf16(&units[..read as usize])
            .map_err(|_| "The editor contains invalid UTF-16.")
    }
}

unsafe fn update_status(state: *mut WindowData) {
    unsafe {
        if (*state).edit.is_null() || (*state).status.is_null() { return; }
        let mut start = 0u32;
        let mut end = 0u32;
        SendMessageW((*state).edit, EM_GETSEL, &mut start as *mut _ as usize, &mut end as *mut _ as isize);
        let line = SendMessageW((*state).edit, EM_FILELINEFROMCHAR, start as usize, 0);
        let first = if line >= 0 { SendMessageW((*state).edit, EM_FILELINEINDEX, line as usize, 0) } else { -1 };
        let (column, selected, encoding) = {
                let editor = (*state).editor.borrow();
                editor.windows().iter().find(|window| window.id == (*state).id).map(|window| {
                    let tab = &window.tabs[window.active_tab];
                    let column = if line >= 0 && first >= 0 && first <= start as isize {
                        unicode_column(&tab.text, first as usize, start as usize)
                    } else { None };
                    (column, unicode_selection_count(&tab.text, start as usize, end as usize), match tab.encoding { Encoding::Utf8 => "UTF-8", Encoding::Utf8Bom => "UTF-8 BOM", Encoding::Utf16Le => "UTF-16 LE", Encoding::Utf16Be => "UTF-16 BE" })
                }).unwrap_or((None, None, "Unknown encoding"))
        };
        let caret = if line >= 0 && first >= 0 && first <= start as isize {
            format!("Ln {}, Col {}", line + 1, column.unwrap_or(start as usize - first as usize + 1))
        } else { "Ln —, Col —".into() };
        let mut numerator = 0u32;
        let mut denominator = 0u32;
        let zoom = if SendMessageW((*state).edit, EM_GETZOOM, &mut numerator as *mut _ as usize, &mut denominator as *mut _ as isize) != 0 && denominator != 0 {
            format!("{}%", u64::from(numerator) * 100 / u64::from(denominator))
        } else { "—%".into() };
        let stats = (*state).document_stats.get();
        let characters = match selected { Some(count) if count > 0 => format!("{} chars ({} selected)", stats.characters, count), _ => format!("{} chars", stats.characters) };
        let text = format!("{}    |    {}    |    {}    |    {}    |    {}    ", caret, characters, stats.endings, encoding, zoom);
        SetWindowTextW((*state).status, wide(&text).as_ptr());
    }
}

fn unicode_selection_count(text: &str, start: usize, end: usize) -> Option<usize> {
    if start > end { return None; }
    if text.is_ascii() { return (end <= text.len()).then_some(end - start); }
    let mut offset = 0usize;
    let mut count = 0usize;
    let mut in_selection = start == 0;
    for ch in text.chars() {
        if offset == start { in_selection = true; }
        if offset == end { return in_selection.then_some(count); }
        if offset > start && !in_selection || offset > end { return None; }
        if in_selection { count += 1; }
        offset += ch.len_utf16();
    }
    if offset == start { in_selection = true; }
    (offset == end && in_selection).then_some(count)
}

fn unicode_column(text: &str, line_start: usize, caret: usize) -> Option<usize> {
    if line_start > caret { return None; }
    if text.is_ascii() { return (caret <= text.len()).then_some(caret - line_start + 1); }
    let mut offset = 0usize;
    let mut count = 0usize;
    let mut on_line = line_start == 0;
    for ch in text.chars() {
        if offset == line_start { on_line = true; }
        if offset == caret { return on_line.then_some(count + 1); }
        if offset > caret || (offset < line_start && offset + ch.len_utf16() > line_start) { return None; }
        if on_line { count += 1; }
        offset += ch.len_utf16();
    }
    if offset == line_start { on_line = true; }
    (offset == caret && on_line).then_some(count + 1)
}

unsafe fn persist_edit(hwnd: HWND, state: *mut WindowData) -> bool {
    unsafe {
        if !(*state).display_safe.get() {
            return true;
        }
        let text = match read_edit((*state).edit) {
            Ok(text) => text,
            Err(error) => {
                alert(hwnd, &format!("{error} Keep this window open."));
                return false;
            }
        };
        let (tab_id, unchanged) = {
            let editor = (*state).editor.borrow();
            let window = editor
                .windows()
                .iter()
                .find(|w| w.id == (*state).id)
                .expect("existing window");
            let tab = &window.tabs[window.active_tab];
            (tab.id.clone(), tab.text == text)
        };
        let mut start = 0u32;
        let mut end = 0u32;
        SendMessageW(
            (*state).edit,
            EM_GETSEL,
            &mut start as *mut _ as usize,
            &mut end as *mut _ as isize,
        );
        let updated_stats = (!unchanged).then(|| document_stats(&text));
        let result = if unchanged {
            (*state)
                .editor
                .borrow_mut()
                .set_selection(&(*state).id, &tab_id, start, end)
        } else {
            (*state)
                .editor
                .borrow_mut()
                .edit(&(*state).id, &tab_id, text, start, end)
        };
        if let Err(error) = result {
            alert(
                hwnd,
                &format!("Could not preserve this edit: {error}. Keep this window open."),
            );
            return false;
        }
        if !unchanged {
            if let Some(stats) = updated_stats { (*state).document_stats.set(stats); }
            refresh_active_title(hwnd, state);
            update_status(state);
        }
        true
    }
}

unsafe fn activate_tab(hwnd: HWND, state: *mut WindowData, tab_id: &str) -> bool {
    unsafe {
        if !persist_edit(hwnd, state) { return false; }
        let already_active = {
            let editor = (*state).editor.borrow();
            editor.windows().iter().find(|window| window.id == (*state).id)
                .map(|window| window.tabs[window.active_tab].id == tab_id).unwrap_or(false)
        };
        let result = (*state).editor.borrow_mut().select_tab(&(*state).id, tab_id);
        if let Err(error) = result {
            alert(hwnd, &error.to_string());
            return false;
        }
        if !already_active { render(hwnd, state); }
        SetFocus((*state).edit);
        true
    }
}

struct PendingEdit(HWND);
impl Drop for PendingEdit {
    fn drop(&mut self) { unsafe { if !self.0.is_null() { DestroyWindow(self.0); } } }
}

unsafe fn edit_selection(edit: HWND) -> (u32, u32) {
    unsafe {
        let mut start = 0u32;
        let mut end = 0u32;
        SendMessageW(edit, EM_GETSEL, &mut start as *mut _ as usize, &mut end as *mut _ as isize);
        (start, end)
    }
}

unsafe fn restore_view(edit: HWND, selection: (u32, u32), first_character: isize) {
    unsafe {
        SendMessageW(edit, EM_SETSEL, selection.0 as usize, selection.1 as isize);
        if first_character >= 0 {
            let target = SendMessageW(edit, EM_LINEFROMCHAR, first_character as usize, 0);
            let current = SendMessageW(edit, EM_GETFIRSTVISIBLELINE, 0, 0);
            if target >= 0 && current >= 0 { SendMessageW(edit, EM_LINESCROLL, 0, target - current); }
        }
    }
}

unsafe fn set_word_wrap(hwnd: HWND, state: *mut WindowData, enabled: bool) -> Result<(), String> {
    unsafe {
        if !(*state).display_safe.get() { return Err("This tab cannot be displayed safely enough to change wrapping.".into()); }
        let old = (*state).edit;
        let current = read_edit(old).map_err(str::to_owned)?;
        let selection = edit_selection(old);
        let first_line = SendMessageW(old, EM_GETFIRSTVISIBLELINE, 0, 0);
        let first_character = if first_line >= 0 { SendMessageW(old, EM_LINEINDEX, first_line as usize, 0) } else { -1 };
        let mut zoom_numerator = 0u32;
        let mut zoom_denominator = 0u32;
        if SendMessageW(old, EM_GETZOOM, &mut zoom_numerator as *mut _ as usize, &mut zoom_denominator as *mut _ as isize) == 0 || zoom_denominator == 0 {
            return Err("Could not preserve the current zoom level.".into());
        }
        let style = WS_CHILD | WS_VSCROLL | ES_MULTILINE as u32 | ES_AUTOVSCROLL as u32 | ES_WANTRETURN as u32
            | (if enabled { 0 } else { WS_HSCROLL | ES_AUTOHSCROLL as u32 });
        let mut candidate = PendingEdit(CreateWindowExW(WS_EX_CLIENTEDGE, wide("EDIT").as_ptr(), ptr::null(),
            style, 0, 28, 100, 100, hwnd, EDIT_ID as _, GetModuleHandleW(ptr::null()), ptr::null()));
        if candidate.0.is_null() { return Err("Could not create the wrapped editor.".into()); }
        if SetWindowSubclass(candidate.0, Some(edit_subclass), 1, state as usize) == 0 {
            return Err("Could not initialize the wrapped editor.".into());
        }
        SendMessageW(candidate.0, WM_SETFONT, (*state).font as usize, 0);
        SendMessageW(candidate.0, EM_SETLIMITTEXT, 0, 0);
        let styles = (ES_EX_ALLOWEOL_CR | ES_EX_ALLOWEOL_LF | ES_EX_ZOOMABLE) as usize;
        SendMessageW(candidate.0, EM_SETEXTENDEDSTYLE, styles, styles as isize);
        if SendMessageW(candidate.0, EM_GETEXTENDEDSTYLE, 0, 0) as usize & styles != styles {
            return Err("The new editor cannot preserve line endings and zoom.".into());
        }
        SendMessageW(candidate.0, EM_SETENDOFLINE, EC_ENDOFLINE_DETECTFROMCONTENT as usize, 0);
        if SendMessageW(candidate.0, EM_SETZOOM, zoom_numerator as usize, zoom_denominator as isize) == 0 {
            return Err("Could not preserve the current zoom level.".into());
        }
        let was_loading = (*state).loading.replace(true);
        let result = (|| -> Result<(), String> {
            if SetWindowTextW(candidate.0, wide(&current).as_ptr()) == 0 || read_edit(candidate.0).ok().as_deref() != Some(current.as_str()) {
                return Err("The new editor could not display the original text exactly.".into());
            }
            SendMessageW(candidate.0, EM_SETSEL, selection.0 as usize, selection.1 as isize);
            if edit_selection(candidate.0) != selection { return Err("Could not preserve the selection.".into()); }
            (*state).editor.borrow_mut().set_word_wrap(&(*state).id, enabled).map_err(|error| error.to_string())?;
            let new_edit = candidate.0;
            candidate.0 = ptr::null_mut();
            (*state).edit = new_edit;
            DestroyWindow(old);
            layout(hwnd, state);
            ShowWindow(new_edit, SW_SHOWNA);
            restore_view(new_edit, selection, first_character);
            (*state).history_selection.set(edit_selection(new_edit));
            SetFocus(new_edit);
            Ok(())
        })();
        (*state).loading.set(was_loading);
        update_status(state);
        result
    }
}

unsafe fn open_find_dialog(hwnd: HWND, state: *mut WindowData, replacing: bool) -> Result<(), String> {
    unsafe {
        if !(*state).display_safe.get() { return Err("This tab cannot be searched safely.".into()); }
        if (*state).find.is_none() {
            (*state).find = Some(Box::new(FindDialog {
                params: std::mem::zeroed(), search: [0; 4096], replacement: [0; 4096],
                hwnd: ptr::null_mut(), replacing,
            }));
        }
        let find = (*state).find.as_mut().unwrap().as_mut() as *mut FindDialog;
        if !(*find).hwnd.is_null() {
            if (*find).replacing == replacing {
                SetForegroundWindow((*find).hwnd);
                return Ok(());
            }
            if DestroyWindow((*find).hwnd) == 0 { return Err("Could not close the existing search dialog.".into()); }
        }
        let previous_flags = (*find).params.Flags;
        (*find).params = std::mem::zeroed();
        (*find).params.lStructSize = std::mem::size_of::<FINDREPLACEW>() as u32;
        (*find).params.hwndOwner = hwnd;
        (*find).params.lpstrFindWhat = (*find).search.as_mut_ptr();
        (*find).params.lpstrReplaceWith = (*find).replacement.as_mut_ptr();
        (*find).params.wFindWhatLen = (*find).search.len() as u16;
        (*find).params.wReplaceWithLen = (*find).replacement.len() as u16;
        (*find).params.Flags = FR_HIDEWHOLEWORD | FR_SHOWWRAPAROUND
            | if previous_flags == 0 { FR_DOWN | FR_WRAPAROUND } else { previous_flags & (FR_DOWN | FR_MATCHCASE | FR_WRAPAROUND) };
        (*find).replacing = replacing;
        let dialog = if replacing { ReplaceTextW(&mut (*find).params) } else { FindTextW(&mut (*find).params) };
        if dialog.is_null() { return Err(format!("Could not open the search dialog (Windows error {}).", CommDlgExtendedError())); }
        (*find).hwnd = dialog;
        Ok(())
    }
}

unsafe fn handle_find_dialog(hwnd: HWND, state: *mut WindowData, params: *const FINDREPLACEW) {
    unsafe {
        let flags = (*params).Flags;
        if flags & FR_DIALOGTERM != 0 {
            if let Some(find) = (*state).find.as_mut() { find.hwnd = ptr::null_mut(); }
            return;
        }
        let action = flags & (FR_FINDNEXT | FR_REPLACE | FR_REPLACEALL);
        if action != 0 {
            if let Err(error) = find_action(hwnd, state, action, flags & FR_DOWN != 0) {
                alert(hwnd, &error);
            }
        }
    }
}

unsafe fn replace_verified(hwnd: HWND, state: *mut WindowData, selection: (usize, usize), replacement: &str, expected: &str, original: &str) -> Result<(), String> {
    unsafe {
        let edit = (*state).edit;
        let before_selection = edit_selection(edit);
        (*state).history_replaying.set(true);
        SendMessageW(edit, EM_SETSEL, selection.0, selection.1 as isize);
        SendMessageW(edit, EM_REPLACESEL, 1, wide(replacement).as_ptr() as isize);
        if read_edit(edit).ok().as_deref() != Some(expected) {
            if read_edit(edit).ok().as_deref() != Some(original) { SendMessageW(edit, EM_UNDO, 0, 0); }
            if read_edit(edit).ok().as_deref() != Some(original) {
                (*state).display_safe.set(false);
                SendMessageW(edit, EM_SETREADONLY, 1, 0);
                (*state).history_replaying.set(false);
                return Err("The editor could not be restored after replacement. The prior session text remains available; keep this window open.".into());
            }
            SendMessageW(edit, EM_SETSEL, before_selection.0 as usize, before_selection.1 as isize);
            (*state).history_selection.set(before_selection);
            (*state).history_replaying.set(false);
            return Err("The replacement could not be applied exactly; the original text was retained.".into());
        }
        let after_selection = edit_selection(edit);
        record_history(hwnd, state, original, expected, before_selection, after_selection);
        *(*state).history_text.borrow_mut() = expected.to_owned();
        (*state).history_selection.set(after_selection);
        (*state).history_replaying.set(false);
        if !persist_edit(hwnd, state) { return Err("The replacement could not be saved in the NR session.".into()); }
        Ok(())
    }
}

unsafe fn insert_datetime(hwnd: HWND, state: *mut WindowData) -> Result<(), String> {
    unsafe {
        if !(*state).display_safe.get() || !persist_edit(hwnd, state) { return Err("The current tab cannot be edited safely.".into()); }
        let timestamp = datetime::local_datetime().map_err(str::to_owned)?;
        let original = read_edit((*state).edit).map_err(str::to_owned)?;
        let source: Vec<u16> = original.encode_utf16().collect();
        let selected = edit_selection((*state).edit);
        let selected = (selected.0 as usize, selected.1 as usize);
        if selected.0 > selected.1 || selected.1 > source.len() { return Err("The editor selection is invalid.".into()); }
        let mut expected = Vec::new();
        expected.extend_from_slice(&source[..selected.0]);
        expected.extend(timestamp.encode_utf16());
        expected.extend_from_slice(&source[selected.1..]);
        let expected = String::from_utf16(&expected).map_err(|_| "The selection splits a Unicode character.")?;
        replace_verified(hwnd, state, selected, &timestamp, &expected, &original)
    }
}

unsafe fn change_line_endings(hwnd: HWND, state: *mut WindowData, ending: LineEnding) -> Result<(), String> {
    unsafe {
        if !(*state).display_safe.get() || !persist_edit(hwnd, state) { return Err("The current tab cannot be edited safely.".into()); }
        let original = read_edit((*state).edit).map_err(str::to_owned)?;
        let converted = text_file::convert_line_endings(&original, ending);
        if converted == original { return Ok(()); }
        let source: Vec<u16> = original.encode_utf16().collect();
        let selection = edit_selection((*state).edit);
        let map_offset = |offset: u32| -> Result<usize, String> {
            let prefix = source.get(..offset as usize).ok_or("The editor selection is invalid.")?;
            let prefix = String::from_utf16(prefix).map_err(|_| "The selection splits a Unicode character.")?;
            Ok(text_file::convert_line_endings(&prefix, ending).encode_utf16().count())
        };
        let mapped = (map_offset(selection.0)?, map_offset(selection.1)?);
        replace_verified(hwnd, state, (0, source.len()), &converted, &converted, &original)?;
        SendMessageW((*state).edit, EM_SETSEL, mapped.0, mapped.1 as isize);
        SendMessageW((*state).edit, EM_SCROLLCARET, 0, 0);
        update_history_selection(state);
        if !persist_edit(hwnd, state) { return Err("The converted selection could not be saved in the NR session.".into()); }
        Ok(())
    }
}

unsafe fn find_action(hwnd: HWND, state: *mut WindowData, action: u32, down: bool) -> Result<(), String> {
    unsafe {
        if !(*state).display_safe.get() || !persist_edit(hwnd, state) { return Err("The current tab could not be searched safely.".into()); }
        let find = (*state).find.as_ref().ok_or("Enter text to search for first.")?;
        let read_buffer = |buffer: &[u16]| -> Result<String, String> {
            let end = buffer.iter().position(|&unit| unit == 0).unwrap_or(buffer.len());
            String::from_utf16(&buffer[..end]).map_err(|_| "The search text is not valid UTF-16.".into())
        };
        let needle = read_buffer(&find.search)?;
        let replacement = read_buffer(&find.replacement)?;
        if needle.is_empty() { return Err("Enter text to search for first.".into()); }
        let match_case = find.params.Flags & FR_MATCHCASE != 0;
        let wrap = find.params.Flags & FR_WRAPAROUND != 0;
        let edit = (*state).edit;
        let text = read_edit(edit).map_err(str::to_owned)?;
        let found = document_search::matches(&text, &needle, match_case).map_err(str::to_owned)?;
        let (start, end) = edit_selection(edit);
        let selected = (start as usize, end as usize);
        if action & FR_REPLACEALL != 0 {
            let source: Vec<u16> = text.encode_utf16().collect();
            let replacement_units: Vec<u16> = replacement.encode_utf16().collect();
            let mut result = Vec::new();
            let mut cursor = 0;
            let mut count = 0;
            for item in found.iter().copied() {
                if item.start < cursor { continue; }
                result.extend_from_slice(&source[cursor..item.start]);
                result.extend_from_slice(&replacement_units);
                cursor = item.end;
                count += 1;
            }
            if count == 0 { return Err("No matches were found.".into()); }
            result.extend_from_slice(&source[cursor..]);
            let result = String::from_utf16(&result).map_err(|_| "Replacement would create invalid text.")?;
            return replace_verified(hwnd, state, (0, source.len()), &result, &result, &text);
        }
        if action & FR_REPLACE != 0 && found.iter().any(|item| (item.start, item.end) == selected) {
            let source: Vec<u16> = text.encode_utf16().collect();
            let mut expected = Vec::new();
            expected.extend_from_slice(&source[..selected.0]);
            expected.extend(replacement.encode_utf16());
            expected.extend_from_slice(&source[selected.1..]);
            let expected = String::from_utf16(&expected).map_err(|_| "Replacement would create invalid text.")?;
            replace_verified(hwnd, state, selected, &replacement, &expected, &text)?;
            let refreshed = document_search::matches(&expected, &needle, match_case).map_err(str::to_owned)?;
            let current = edit_selection(edit);
            if let Some(item) = document_search::next(&refreshed, (current.0 as usize, current.1 as usize), down, wrap) {
                SendMessageW(edit, EM_SETSEL, item.start, item.end as isize);
                SendMessageW(edit, EM_SCROLLCARET, 0, 0);
                if expected != text { update_history_selection(state); }
            }
            return Ok(());
        }
        let item = document_search::next(&found, selected, down, wrap).ok_or("No further matches were found.")?;
        SendMessageW(edit, EM_SETSEL, item.start, item.end as isize);
        SendMessageW(edit, EM_SCROLLCARET, 0, 0);
        Ok(())
    }
}

unsafe fn open_goto(owner: HWND, state: *mut WindowData) -> Result<(), String> {
    unsafe {
        if !(*state).display_safe.get() { return Err("This tab cannot be navigated safely.".into()); }
        if !(*state).goto.is_null() {
            SetForegroundWindow((*state).goto);
            return Ok(());
        }
        let mut bounds = std::mem::zeroed();
        if GetWindowRect(owner, &mut bounds) == 0 { return Err("Could not locate the editor window.".into()); }
        let x = bounds.left + ((bounds.right - bounds.left - 340) / 2).max(0);
        let y = bounds.top + ((bounds.bottom - bounds.top - 150) / 2).max(0);
        let dialog = CreateWindowExW(WS_EX_DLGMODALFRAME | WS_EX_CONTROLPARENT,
            wide("RustNotepadGoTo").as_ptr(), wide("Go to line").as_ptr(),
            WS_CAPTION | WS_SYSMENU | WS_POPUP, x, y, 340, 150,
            owner, ptr::null_mut(), GetModuleHandleW(ptr::null()), ptr::null());
        if dialog.is_null() { return Err("Could not open Go to line.".into()); }
        (*state).goto = dialog;
        ShowWindow(dialog, SW_SHOW);
        let input = GetDlgItem(dialog, GOTO_EDIT_ID as i32);
        SetFocus(input);
        SendMessageW(input, EM_SETSEL, 0, -1);
        Ok(())
    }
}

unsafe extern "system" fn goto_proc(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    unsafe {
        match msg {
            WM_CREATE => {
                let owner = GetWindow(hwnd, GW_OWNER);
                let state = data(owner);
                if state.is_null() { return -1; }
                let instance = GetModuleHandleW(ptr::null());
                let label = CreateWindowExW(0, wide("STATIC").as_ptr(), wide("Line number:").as_ptr(),
                    WS_CHILD | WS_VISIBLE, 16, 14, 280, 20, hwnd, ptr::null_mut(), instance, ptr::null());
                let input = CreateWindowExW(WS_EX_CLIENTEDGE, wide("EDIT").as_ptr(), ptr::null(),
                    WS_CHILD | WS_VISIBLE | WS_TABSTOP | ES_AUTOHSCROLL as u32 | ES_NUMBER as u32,
                    16, 37, 290, 25, hwnd, GOTO_EDIT_ID as _, instance, ptr::null());
                let go = CreateWindowExW(0, wide("BUTTON").as_ptr(), wide("Go to").as_ptr(),
                    WS_CHILD | WS_VISIBLE | WS_TABSTOP | BS_DEFPUSHBUTTON as u32,
                    130, 75, 84, 27, hwnd, IDOK as _, instance, ptr::null());
                let cancel = CreateWindowExW(0, wide("BUTTON").as_ptr(), wide("Cancel").as_ptr(),
                    WS_CHILD | WS_VISIBLE | WS_TABSTOP, 222, 75, 84, 27, hwnd, IDCANCEL as _, instance, ptr::null());
                if [label, input, go, cancel].iter().any(|item| item.is_null()) { return -1; }
                let font = GetStockObject(DEFAULT_GUI_FONT);
                for control in [label, input, go, cancel] { SendMessageW(control, WM_SETFONT, font as usize, 1); }
                let selection = edit_selection((*state).edit);
                let line = SendMessageW((*state).edit, EM_FILELINEFROMCHAR, selection.0 as usize, 0);
                if line >= 0 { SetWindowTextW(input, wide(&(line + 1).to_string()).as_ptr()); }
                return 0;
            }
            WM_COMMAND => match wparam & 0xffff {
                value if value == IDOK as usize => {
                    let owner = GetWindow(hwnd, GW_OWNER);
                    let state = data(owner);
                    if state.is_null() || !(*state).display_safe.get() { return 0; }
                    let input = GetDlgItem(hwnd, GOTO_EDIT_ID as i32);
                    let length = GetWindowTextLengthW(input);
                    if !(1..=10).contains(&length) { alert(hwnd, "Enter a valid line number."); return 0; }
                    let mut buffer = vec![0u16; length as usize + 1];
                    if GetWindowTextW(input, buffer.as_mut_ptr(), buffer.len() as i32) != length { alert(hwnd, "Could not read the line number."); return 0; }
                    let number = String::from_utf16(&buffer[..length as usize]).ok().and_then(|value| value.parse::<u32>().ok());
                    let Some(number) = number.filter(|value| *value > 0 && *value <= i32::MAX as u32) else { alert(hwnd, "Enter a valid line number."); return 0; };
                    let target = SendMessageW((*state).edit, EM_FILELINEINDEX, (number - 1) as usize, 0) as i32;
                    if target < 0 { alert(hwnd, "The document does not contain that line."); return 0; }
                    SendMessageW((*state).edit, EM_SETSEL, target as usize, target as isize);
                    SendMessageW((*state).edit, EM_SCROLLCARET, 0, 0);
                    let edit = (*state).edit;
                    DestroyWindow(hwnd);
                    SetForegroundWindow(owner);
                    SetFocus(edit);
                    return 0;
                }
                value if value == IDCANCEL as usize => { DestroyWindow(hwnd); return 0; }
                _ => {}
            },
            WM_CLOSE => { DestroyWindow(hwnd); return 0; }
            WM_NCDESTROY => {
                let owner = GetWindow(hwnd, GW_OWNER);
                if !owner.is_null() {
                    let state = data(owner);
                    if !state.is_null() && (*state).goto == hwnd { (*state).goto = ptr::null_mut(); }
                }
            }
            _ => {}
        }
        DefWindowProcW(hwnd, msg, wparam, lparam)
    }
}

unsafe fn close_tab_request(hwnd: HWND, state: *mut WindowData, tab_id: &str) {
    unsafe {
        if !persist_edit(hwnd, state) { return; }
        let details = {
            let editor = (*state).editor.borrow();
            editor.windows().iter().find(|window| window.id == (*state).id)
                .and_then(|window| window.tabs.iter().find(|tab| tab.id == tab_id))
                .map(|tab| (tab.dirty, tab_title(tab)))
        };
        let Some((dirty, label)) = details else { return; };
        let discard = if dirty {
            let label = label.strip_prefix("● ").unwrap_or(&label);
            let prompt = format!("Save changes to \"{label}\" before closing?");
            match MessageBoxW(hwnd, wide(&prompt).as_ptr(),
                wide("Close tab").as_ptr(), MB_YESNOCANCEL | MB_ICONWARNING) {
                IDYES => {
                    if !activate_tab(hwnd, state, tab_id) || !save_current(hwnd, state, false) { return; }
                    false
                }
                IDNO => true,
                _ => return,
            }
        } else { false };
        let details = {
            let editor = (*state).editor.borrow();
            editor.windows().iter().find(|window| window.id == (*state).id).and_then(|window| {
                window.tabs.iter().position(|tab| tab.id == tab_id)
                    .map(|index| (index, index == window.active_tab, window.tabs.len() == 1))
            })
        };
        let Some((index, was_active, last)) = details else { return; };
        let result = (*state).editor.borrow_mut().close_tab(&(*state).id, tab_id, discard);
        if result.is_ok() {
            HISTORIES.with(|histories| { histories.borrow_mut().remove(tab_id); });
            spelling_ui::forget_tab(tab_id);
        }
        match result {
            Ok(()) if last => { DestroyWindow(hwnd); }
            Ok(()) if !was_active => {
                let active = {
                    let editor = (*state).editor.borrow();
                    editor.windows().iter().find(|window| window.id == (*state).id)
                        .map(|window| window.active_tab).unwrap_or(0)
                };
                if SendMessageW((*state).tabs, TCM_DELETEITEM, index, 0) == 0 {
                    render(hwnd, state);
                } else {
                    SendMessageW((*state).tabs, TCM_SETCURSEL, active, 0);
                    refresh_active_title(hwnd, state);
                }
                SetFocus((*state).edit);
            }
            Ok(()) => { render(hwnd, state); SetFocus((*state).edit); }
            Err(error) => alert(hwnd, &error.to_string()),
        }
    }
}
unsafe extern "system" fn window_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    unsafe {
        if msg == WM_NCCREATE {
            let create = &*(lparam as *const CREATESTRUCTW);
            SetWindowLongPtrW(hwnd, GWLP_USERDATA, create.lpCreateParams as isize);
            WINDOWS.with(|count| count.set(count.get() + 1));
        }
        let state = data(hwnd);
        if state.is_null() {
            return DefWindowProcW(hwnd, msg, wparam, lparam);
        }
        if FIND_MESSAGE.get().copied() == Some(msg) && lparam != 0 {
            handle_find_dialog(hwnd, state, lparam as *const FINDREPLACEW);
            return 0;
        }
        match msg {
            WM_CREATE => {
                if !initialize(hwnd, state) {
                    return -1;
                }
                return 0;
            }
            WM_SIZE => {
                if !(*state).edit.is_null() {
                    layout(hwnd, state);
                }
                return 0;
            }
            WM_ERASEBKGND => {
                if !(*state).brushes[1].is_null() {
                    let mut rect = std::mem::zeroed();
                    GetClientRect(hwnd, &mut rect);
                    FillRect(wparam as _, &rect, (*state).brushes[1]);
                    return 1;
                }
            }
            WM_CTLCOLOREDIT | WM_CTLCOLORSTATIC => {
                if lparam as HWND == (*state).edit && !(*state).brushes[0].is_null() {
                    let colors = palette((*state).theme);
                    SetTextColor(wparam as _, colors.text);
                    SetBkColor(wparam as _, colors.colors[0]);
                    return (*state).brushes[0] as isize;
                }
                if lparam as HWND == (*state).status && !(*state).brushes[1].is_null() {
                    let colors = palette((*state).theme);
                    SetTextColor(wparam as _, colors.text);
                    SetBkColor(wparam as _, colors.colors[1]);
                    return (*state).brushes[1] as isize;
                }
            }
            WM_DRAWITEM => {
                if lparam != 0 {
                    let draw = &*(lparam as *const DRAWITEMSTRUCT);
                    if draw.CtlType == ODT_TAB && draw.CtlID == TAB_ID as u32
                        && !(*state).brushes[0].is_null() {
                        draw_tab(state, draw);
                        return 1;
                    }
                }
            }
            APP_THEME_CHANGED => {
                let theme = (*state).editor.borrow().theme();
                if !apply_theme(hwnd, state, theme) {
                    alert(hwnd, "Could not apply the selected theme to this window.");
                }
                return 0;
            }
            APP_STATUS_CHANGED => { layout(hwnd, state); update_status(state); return 0; }
            APP_FONT_CHANGED => {
                let font = (*state).editor.borrow().font().clone();
                if let Err(error) = apply_editor_font(hwnd, state, &font) { alert(hwnd, &error); }
                return 0;
            }
            APP_REFRESH_STATUS => {
                (*state).status_pending.set(false);
                update_status(state);
                return 0;
            }
            APP_HISTORY_ERROR => {
                let error = (*state).history_error.borrow_mut().take();
                if let Some(error) = error { alert(hwnd, &error); }
                return 0;
            }
            WM_INITMENUPOPUP => {
                let view_menu = GetSubMenu(GetMenu(hwnd), 4);
                if wparam == view_menu as usize {
                    let editor = (*state).editor.borrow();
                    let wrap = editor.windows().iter().find(|window| window.id == (*state).id)
                        .map(|window| window.word_wrap).unwrap_or(false);
                    CheckMenuItem(view_menu, CMD_WORD_WRAP as u32, MF_BYCOMMAND | if wrap { MF_CHECKED } else { MF_UNCHECKED });
                    CheckMenuItem(view_menu, CMD_STATUS_BAR as u32, MF_BYCOMMAND | if editor.status_visible() { MF_CHECKED } else { MF_UNCHECKED });
                }
                let encoding_menu = GetSubMenu(GetMenu(hwnd), 2);
                if wparam == encoding_menu as usize {
                    let encoding = {
                        let editor = (*state).editor.borrow();
                        let window = editor
                            .windows()
                            .iter()
                            .find(|window| window.id == (*state).id)
                            .expect("existing window");
                        window.tabs[window.active_tab].encoding
                    };
                    let selected = match encoding {
                        Encoding::Utf8 => CMD_ENCODING_UTF8,
                        Encoding::Utf8Bom => CMD_ENCODING_UTF8_BOM,
                        Encoding::Utf16Le => CMD_ENCODING_UTF16_LE,
                        Encoding::Utf16Be => CMD_ENCODING_UTF16_BE,
                    };
                    CheckMenuRadioItem(
                        encoding_menu,
                        CMD_ENCODING_UTF8 as u32,
                        CMD_ENCODING_UTF16_BE as u32,
                        selected as u32,
                        MF_BYCOMMAND,
                    );
                }
                let settings_menu = GetSubMenu(GetMenu(hwnd), 3);
                let theme_menu = GetSubMenu(settings_menu, 2);
                if wparam == theme_menu as usize {
                    let selected = match (*state).editor.borrow().theme() {
                        Theme::Light => CMD_THEME_LIGHT,
                        Theme::Dark => CMD_THEME_DARK,
                        Theme::Gray => CMD_THEME_GRAY,
                    };
                    CheckMenuRadioItem(theme_menu, CMD_THEME_LIGHT as u32, CMD_THEME_GRAY as u32, selected as u32, MF_BYCOMMAND);
                }
                if wparam == settings_menu as usize {
                    if let Ok((name, executable, database)) = startup_context() {
                        if let Ok(status) = startup::status(&name, &executable, &database) {
                            CheckMenuItem(
                                settings_menu,
                                CMD_STARTUP as u32,
                                MF_BYCOMMAND
                                    | if status == StartupState::Enabled {
                                        MF_CHECKED
                                    } else {
                                        MF_UNCHECKED
                                    },
                            );
                        }
                    }
                }
                return 0;
            }
            WM_COMMAND => {
                let id = wparam & 0xffff;
                let code = (wparam >> 16) & 0xffff;
                if id == EDIT_ID && code == EN_CHANGE as usize {
                    if !(*state).loading.get() && !(*state).unicode_batch.get() && (*state).edit_operation_depth.get() == 0 {
                        if !(*state).history_replaying.get() {
                            capture_edit_change(hwnd, state);
                        }
                        PostMessageW(hwnd, APP_SAVE_EDIT, 0, 0);
                    }
                } else if (CMD_UNDO..=CMD_SELECT_ALL).contains(&id) {
                    let edit = (*state).edit;
                    match id {
                        CMD_UNDO => { SendMessageW(edit, EM_UNDO, 0, 0); }
                        CMD_CUT => { SendMessageW(edit, WM_CUT, 0, 0); }
                        CMD_COPY => { SendMessageW(edit, WM_COPY, 0, 0); }
                        CMD_PASTE => { SendMessageW(edit, WM_PASTE, 0, 0); }
                        CMD_DELETE => { SendMessageW(edit, WM_CLEAR, 0, 0); }
                        CMD_SELECT_ALL => { SendMessageW(edit, EM_SETSEL, 0, -1); }
                        _ => unreachable!(),
                    }
                    SetFocus(edit);
                } else if id == CMD_FIND || id == CMD_REPLACE {
                    if let Err(error) = open_find_dialog(hwnd, state, id == CMD_REPLACE) {
                        alert(hwnd, &error);
                    }
                } else if id == CMD_REDO {
                    if let Err(error) = history_action(hwnd, state, true) { alert(hwnd, &error); }
                    SetFocus((*state).edit);
                } else if id == CMD_FIND_NEXT || id == CMD_FIND_PREVIOUS {
                    if (*state).find.is_some() {
                        if let Err(error) = find_action(hwnd, state, FR_FINDNEXT, id == CMD_FIND_NEXT) {
                            alert(hwnd, &error);
                        }
                    } else if let Err(error) = open_find_dialog(hwnd, state, false) {
                        alert(hwnd, &error);
                    }
                } else if id == CMD_INSERT_DATETIME {
                    if let Err(error) = insert_datetime(hwnd, state) { alert(hwnd, &error); }
                    SetFocus((*state).edit);
                } else if id == CMD_GOTO {
                    if let Err(error) = open_goto(hwnd, state) { alert(hwnd, &error); }
                } else if id == CMD_SPELLING {
                    if let Err(error) = spelling_ui::open(hwnd, state) { alert(hwnd, &error); }
                } else if (CMD_EOL_CRLF..=CMD_EOL_CR).contains(&id) {
                    let ending = match id { CMD_EOL_CRLF => LineEnding::CrLf, CMD_EOL_LF => LineEnding::Lf, _ => LineEnding::Cr };
                    if let Err(error) = change_line_endings(hwnd, state, ending) { alert(hwnd, &error); }
                    SetFocus((*state).edit);
                } else if id == CMD_PAGE_SETUP {
                    if let Err(error) = printing::page_setup(hwnd) { alert(hwnd, &error); }
                } else if id == CMD_PRINT_FIELDS {
                    if let Err(error) = print_fields_ui::open(hwnd, state) { alert(hwnd, &error); }
                } else if id == CMD_RECENT_FILES {
                    if let Err(error) = recent_ui::open(hwnd, state) { alert(hwnd, &error); }
                } else if id == CMD_PRINT {
                    if (*state).display_safe.get() && persist_edit(hwnd, state) {
                        let (title, text, font) = {
                            let editor = (*state).editor.borrow();
                            let window = editor.windows().iter().find(|window| window.id == (*state).id).expect("existing window");
                            let tab = &window.tabs[window.active_tab];
                            let title = tab.path.as_ref().and_then(|path| path.file_name()).map(|name| name.to_string_lossy().into_owned())
                                .or_else(|| tab.label.clone()).unwrap_or_else(|| "Untitled".into());
                            (title, tab.text.clone(), editor.font().clone())
                        };
                        let selection = edit_selection((*state).edit);
                        if let Err(error) = printing::print(hwnd, &text, selection, &title, &font) { alert(hwnd, &error); }
                    }
                } else if id == CMD_VIEW_ALL_TABS {
                    if persist_edit(hwnd, state) {
                        if let Err(error) = open_tab_search(hwnd, (*state).editor.clone()) {
                            alert(hwnd, &error);
                        }
                    }
                } else if id == CMD_MARKDOWN_PREVIEW {
                    if let Err(error) = markdown_ui::open(hwnd, state) { alert(hwnd, &error); }
                } else if id == CMD_WORD_WRAP {
                    if persist_edit(hwnd, state) {
                        let current = {
                            let editor = (*state).editor.borrow();
                            editor.windows().iter().find(|window| window.id == (*state).id)
                                .map(|window| window.word_wrap).unwrap_or(false)
                        };
                        if let Err(error) = set_word_wrap(hwnd, state, !current) {
                            alert(hwnd, &format!("Could not change word wrap: {error}"));
                        }
                    }
                } else if id == CMD_STATUS_BAR {
                    let visible = (*state).editor.borrow().status_visible();
                    let result = (*state).editor.borrow_mut().set_status_visible(!visible);
                    match result {
                        Ok(()) => { EnumThreadWindows(GetCurrentThreadId(), Some(notify_status_visibility), 0); }
                        Err(error) => alert(hwnd, &format!("Could not save the status bar setting: {error}")),
                    }
                } else if id == CMD_FONT {
                    if let Err(error) = choose_editor_font(hwnd, state) { alert(hwnd, &error); }
                } else if (CMD_THEME_LIGHT..=CMD_THEME_GRAY).contains(&id) {
                    let theme = match id { CMD_THEME_LIGHT => Theme::Light, CMD_THEME_DARK => Theme::Dark, _ => Theme::Gray };
                    let result = (*state).editor.borrow_mut().set_theme(theme);
                    match result {
                        Ok(()) => { EnumThreadWindows(GetCurrentThreadId(), Some(notify_theme), 0); }
                        Err(error) => alert(hwnd, &format!("Could not save the theme: {error}")),
                    }
                } else if id == CMD_ZOOM_IN || id == CMD_ZOOM_OUT || id == CMD_ZOOM_RESET {
                    let mut numerator = 0u32;
                    let mut denominator = 0u32;
                    if SendMessageW((*state).edit, EM_GETZOOM, &mut numerator as *mut _ as usize, &mut denominator as *mut _ as isize) == 0 || denominator == 0 {
                        alert(hwnd, "Could not read the editor zoom level.");
                    } else {
                        let current = (u64::from(numerator) * 100 / u64::from(denominator)) as i32;
                        let target = if id == CMD_ZOOM_RESET { 100 } else { (current + if id == CMD_ZOOM_IN { 10 } else { -10 }).clamp(10, 500) };
                        if SendMessageW((*state).edit, EM_SETZOOM, target as usize, 100) == 0 {
                            alert(hwnd, "Could not change the editor zoom level.");
                        }
                        update_status(state);
                    }
                    SetFocus((*state).edit);
                } else if id == CMD_SPLIT_TABS {
                    if persist_edit(hwnd, state) {
                        let result = (*state).editor.borrow_mut().split_tabs(&(*state).id);
                        match result {
                            Ok(ids) => {
                                if !ids.is_empty() {
                                    render(hwnd, state);
                                    let mut failures = 0;
                                    for id in ids {
                                        if create_window((*state).editor.clone(), id).is_err() {
                                            failures += 1;
                                        }
                                    }
                                    if failures != 0 {
                                        alert(hwnd, &format!("{failures} split windows could not be displayed. Their tabs remain in the saved session and will be retried on restart."));
                                    }
                                }
                            }
                            Err(error) => alert(hwnd, &error.to_string()),
                        }
                    }
                } else if id == CMD_NEW_TAB {
                    if persist_edit(hwnd, state) {
                        let result = (*state)
                            .editor
                            .borrow_mut()
                            .add_tab(&(*state).id)
                            .map(|_| ());
                        match result {
                            Ok(()) => {
                                render(hwnd, state);
                                SetFocus((*state).edit);
                            }
                            Err(e) => alert(hwnd, &e.to_string()),
                        }
                    }
                } else if id == CMD_OPEN_FILE {
                    if persist_edit(hwnd, state) {
                        match choose_file(hwnd) {
                            Ok(Some(path)) => {
                                let result = (*state)
                                    .editor
                                    .borrow_mut()
                                    .open_file(&(*state).id, &path)
                                    .map(|_| ());
                                match result {
                                    Ok(()) => {
                                        render(hwnd, state);
                                        SetFocus((*state).edit);
                                    }
                                    Err(error) => alert(hwnd, &error.to_string()),
                                }
                            }
                            Ok(None) => {}
                            Err(error) => alert(hwnd, &error),
                        }
                    }
                } else if id == CMD_STARTUP {
                    match startup_context().and_then(|(name, executable, database)| {
                        let status = startup::status(&name, &executable, &database).map_err(|error| error.to_string())?;
                        if status == StartupState::Foreign { return Err("The startup entry belongs to a different command or session and was not changed.".into()); }
                        startup::set_enabled(&name, &executable, &database, status == StartupState::Disabled).map_err(|error| error.to_string())
                    }) {
                        Ok(()) => {},
                        Err(error) => alert(hwnd, &format!("Could not change sign-in startup: {error}")),
                    }
                } else if (CMD_ENCODING_UTF8..=CMD_ENCODING_UTF16_BE).contains(&id) {
                    if persist_edit(hwnd, state) {
                        let tab_id = {
                            let editor = (*state).editor.borrow();
                            let window = editor
                                .windows()
                                .iter()
                                .find(|window| window.id == (*state).id)
                                .expect("existing window");
                            window.tabs[window.active_tab].id.clone()
                        };
                        let encoding = match id {
                            CMD_ENCODING_UTF8 => Encoding::Utf8,
                            CMD_ENCODING_UTF8_BOM => Encoding::Utf8Bom,
                            CMD_ENCODING_UTF16_LE => Encoding::Utf16Le,
                            CMD_ENCODING_UTF16_BE => Encoding::Utf16Be,
                            _ => unreachable!(),
                        };
                        let result = (*state).editor.borrow_mut().set_encoding(
                            &(*state).id,
                            &tab_id,
                            encoding,
                        );
                        match result {
                            Ok(()) => { refresh_active_title(hwnd, state); update_status(state); },
                            Err(error) => alert(hwnd, &error.to_string()),
                        }
                    }
                } else if id == CMD_SAVE || id == CMD_SAVE_AS {
                    if persist_edit(hwnd, state) {
                        save_current(hwnd, state, id == CMD_SAVE_AS);
                    }
                } else if id == CMD_CLOSE_TAB {
                    let tab_id = {
                        let editor = (*state).editor.borrow();
                        editor.windows().iter().find(|window| window.id == (*state).id)
                            .map(|window| window.tabs[window.active_tab].id.clone())
                    };
                    if let Some(tab_id) = tab_id { close_tab_request(hwnd, state, &tab_id); }
                } else if id == CMD_IMPORT_LEGACY {
                    if persist_edit(hwnd, state) {
                        if let Err(error) = import_legacy(hwnd, (*state).editor.clone()) {
                            alert(hwnd, &error);
                        }
                    }
                } else if id == CMD_IMPORT {
                    if persist_edit(hwnd, state) {
                        if let Err(error) = import_session(hwnd, (*state).editor.clone()) {
                            alert(hwnd, &error);
                        }
                    }
                } else if id == CMD_TEMP_RECOVERY {
                    if persist_edit(hwnd, state) {
                        if let Err(error) = import_temporary_recovery(hwnd, (*state).editor.clone()) { alert(hwnd, &error); }
                    }
                } else if id == CMD_NEW_WINDOW {
                    let result = (*state)
                        .editor
                        .borrow_mut()
                        .new_window()
                        .map(|w| w.id.clone());
                    match result {
                        Ok(id) => {
                            if let Err(e) = create_window((*state).editor.clone(), id) {
                                alert(hwnd, &e);
                            }
                        }
                        Err(e) => alert(hwnd, &e.to_string()),
                    }
                }
                return 0;
            }
            WM_NOTIFY => {
                let header = &*(lparam as *const NMHDR);
                if header.code == TTN_GETDISPINFOW && header.hwndFrom == SendMessageW((*state).tabs, TCM_GETTOOLTIPS, 0, 0) as HWND {
                    let title = {
                        let editor = (*state).editor.borrow();
                        editor.windows().iter().find(|window| window.id == (*state).id)
                            .and_then(|window| window.tabs.get(header.idFrom))
                            .map(tab_tooltip)
                    };
                    if let Some(title) = title {
                        (*state).tooltip_text = wide(&title);
                        let info = &mut *(lparam as *mut NMTTDISPINFOW);
                        info.lpszText = (*state).tooltip_text.as_mut_ptr();
                    }
                    return 0;
                }
                if header.idFrom == TAB_ID && header.code == TCN_SELCHANGE {
                    let selected = SendMessageW((*state).tabs, TCM_GETCURSEL, 0, 0);
                    let old_active = {
                        let editor = (*state).editor.borrow();
                        editor
                            .windows()
                            .iter()
                            .find(|w| w.id == (*state).id)
                            .expect("existing window")
                            .active_tab
                    };
                    if selected < 0 || !persist_edit(hwnd, state) {
                        SendMessageW((*state).tabs, TCM_SETCURSEL, old_active, 0);
                        return 0;
                    }
                    let id = {
                        let editor = (*state).editor.borrow();
                        let window = editor
                            .windows()
                            .iter()
                            .find(|w| w.id == (*state).id)
                            .expect("existing window");
                        window.tabs.get(selected as usize).map(|t| t.id.clone())
                    };
                    if let Some(id) = id {
                        let result = (*state).editor.borrow_mut().select_tab(&(*state).id, &id);
                        if let Err(e) = result {
                            alert(hwnd, &e.to_string());
                            SendMessageW((*state).tabs, TCM_SETCURSEL, old_active, 0);
                            return 0;
                        }
                        render(hwnd, state);
                        SetFocus((*state).edit);
                    }
                    return 0;
                }
            }
            APP_SAVE_EDIT => {
                if !(*state).loading.get() {
                    persist_edit(hwnd, state);
                    if !(*state).markdown_preview.is_null() { PostMessageW((*state).markdown_preview, APP_MARKDOWN_CHANGED, 0, 0); }
                }
                return 0;
            }
            WM_EXITSIZEMOVE => {
                let mut rect = std::mem::zeroed();
                if GetWindowRect(hwnd, &mut rect) == 0 {
                    alert(hwnd, "Could not read the window position.");
                } else {
                    let width = rect.right - rect.left;
                    let height = rect.bottom - rect.top;
                    let result = (*state).editor.borrow_mut().set_bounds(
                        &(*state).id,
                        rect.left,
                        rect.top,
                        width,
                        height,
                    );
                    if let Err(error) = result {
                        alert(
                            hwnd,
                            &format!("Could not preserve the window position: {error}"),
                        );
                    }
                }
                return 0;
            }
            WM_QUERYENDSESSION => {
                // Windows is preparing to end this user session. Each open
                // window commits its current edit before allowing shutdown.
                return if persist_edit(hwnd, state) { 1 } else { 0 };
            }
            WM_CLOSE => {
                if persist_edit(hwnd, state) {
                    DestroyWindow(hwnd);
                }
                return 0;
            }
            WM_NCDESTROY => {
                SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0);
                if !(*state).font.is_null() {
                    DeleteObject((*state).font);
                }
                if !(*state).status_font.is_null() { DeleteObject((*state).status_font); }
                for brush in (*state).brushes { if !brush.is_null() { DeleteObject(brush); } }
                drop(Box::from_raw(state));
                WINDOWS.with(|count| {
                    let remaining = count.get().saturating_sub(1);
                    count.set(remaining);
                    if remaining == 0 {
                        PostQuitMessage(0);
                    }
                });
            }
            _ => {}
        }
        DefWindowProcW(hwnd, msg, wparam, lparam)
    }
}

struct FindWindowRequest<'a> { id: &'a str, hwnd: HWND }

unsafe extern "system" fn find_editor_window(hwnd: HWND, param: LPARAM) -> i32 {
    unsafe {
        let mut class = [0u16; 64];
        let length = GetClassNameW(hwnd, class.as_mut_ptr(), class.len() as i32);
        if length > 0 && String::from_utf16_lossy(&class[..length as usize]) == "RustNotepadWindow" {
            let state = data(hwnd);
            let request = &mut *(param as *mut FindWindowRequest<'_>);
            if !state.is_null() && (*state).id == request.id {
                request.hwnd = hwnd;
                return 0;
            }
        }
        1
    }
}

unsafe fn editor_window(id: &str) -> HWND {
    unsafe {
        let mut request = FindWindowRequest { id, hwnd: ptr::null_mut() };
        EnumThreadWindows(GetCurrentThreadId(), Some(find_editor_window), &mut request as *mut _ as isize);
        request.hwnd
    }
}

unsafe fn open_tab_search(owner: HWND, editor: SharedEditor) -> Result<(), String> {
    unsafe {
        let theme = editor.borrow().theme();
        let brushes = create_theme_brushes(theme).ok_or("Could not create search window colors")?;
        let state = Box::new(SearchData {
            editor, search: ptr::null_mut(), label: ptr::null_mut(), list: ptr::null_mut(), count: ptr::null_mut(),
            open: ptr::null_mut(), close: ptr::null_mut(), font: ptr::null_mut(), theme, brushes,
            rows: Vec::new(), visible: Vec::new(), sort_column: 2, ascending: true,
            has_snapshot: false, incomplete: false, initialized: false,
        });
        let raw = Box::into_raw(state);
        let hwnd = CreateWindowExW(0, wide("RustNotepadTabSearch").as_ptr(), wide("All Tabs").as_ptr(),
            WS_OVERLAPPEDWINDOW | WS_CLIPCHILDREN, CW_USEDEFAULT, CW_USEDEFAULT, 760, 600,
            owner, ptr::null_mut(), GetModuleHandleW(ptr::null()), raw.cast());
        if hwnd.is_null() {
            drop(Box::from_raw(raw));
            return Err("Could not open the tab search window".into());
        }
        ShowWindow(hwnd, SW_SHOW);
        if !(*raw).has_snapshot { refresh_search(raw, true); }
        SetFocus((*raw).search);
        Ok(())
    }
}

unsafe fn search_layout(hwnd: HWND, state: *mut SearchData) {
    unsafe {
        let mut rect = std::mem::zeroed();
        GetClientRect(hwnd, &mut rect);
        let width = (rect.right - 24).max(1);
        let bottom = rect.bottom;
        MoveWindow((*state).label, 12, 10, width, 20, 1);
        MoveWindow((*state).search, 12, 31, width, 28, 1);
        MoveWindow((*state).list, 12, 67, width, (bottom - 119).max(1), 1);
        MoveWindow((*state).count, 12, bottom - 40, (width - 230).max(1), 28, 1);
        MoveWindow((*state).open, rect.right - 220, bottom - 42, 126, 30, 1);
        MoveWindow((*state).close, rect.right - 86, bottom - 42, 74, 30, 1);
    }
}

unsafe fn search_table_theme(state: *mut SearchData) {
    unsafe {
        let colors = palette((*state).theme);
        SendMessageW((*state).list, LVM_SETBKCOLOR, 0, colors.colors[0] as isize);
        SendMessageW((*state).list, LVM_SETTEXTBKCOLOR, 0, colors.colors[0] as isize);
        SendMessageW((*state).list, LVM_SETTEXTCOLOR, 0, colors.text as isize);
        InvalidateRect((*state).list, ptr::null(), 1);
    }
}

unsafe fn search_sort_indicator(state: *mut SearchData) {
    unsafe {
        let header = SendMessageW((*state).list, LVM_GETHEADER, 0, 0) as HWND;
        if header.is_null() { return; }
        for column in 0..3 {
            let mut item: HDITEMW = std::mem::zeroed();
            item.mask = HDI_FORMAT;
            if SendMessageW(header, HDM_GETITEMW, column, &mut item as *mut _ as isize) == 0 { continue; }
            item.fmt &= !((HDF_SORTUP | HDF_SORTDOWN) as i32);
            if column == (*state).sort_column {
                item.fmt |= (if (*state).ascending { HDF_SORTUP } else { HDF_SORTDOWN }) as i32;
            }
            SendMessageW(header, HDM_SETITEMW, column, &item as *const _ as isize);
        }
    }
}

unsafe fn refresh_search(state: *mut SearchData, rebuild: bool) {
    unsafe {
        if (*state).search.is_null() || (*state).list.is_null() { return; }
        let rebuild = rebuild || !(*state).has_snapshot;
        let selected = SendMessageW((*state).list, LVM_GETNEXTITEM, usize::MAX, LVNI_SELECTED as isize);
        let selected_id = if selected >= 0 {
            (&(*state).visible).get(selected as usize).and_then(|index| (&(*state).rows).get(*index))
                .map(|row| (row.window_id.clone(), row.tab_id.clone()))
        } else { None };
        let query = match read_edit((*state).search) {
            Ok(value) => value.trim().to_lowercase(),
            Err(_) => return,
        };
        if rebuild {
            let editor = (*state).editor.borrow();
            let mut rows = Vec::new();
            for (number, window) in editor.windows().iter().enumerate() {
                for tab in &window.tabs {
                    let title = tab_title(tab);
                    let path = tab.path.as_ref().map(|path| path.to_string_lossy().into_owned()).unwrap_or_default();
                    let title_sort = if tab.dirty { title.strip_prefix("● ").unwrap_or(&title) } else { &title }.to_lowercase();
                    rows.push(SearchRow { window_id: window.id.clone(), tab_id: tab.id.clone(),
                        search_text: format!("{title}\n{path}\n{}", number + 1).to_lowercase(),
                        title, title_sort, path_sort: path.to_lowercase(), path, window_number: number + 1 });
                }
            }
            (*state).rows = rows;
            (*state).has_snapshot = true;
        }
        let mut matches: Vec<usize> = (&(*state).rows).iter().enumerate()
            .filter(|(_, row)| query.is_empty() || row.search_text.contains(&query))
            .map(|(index, _)| index).collect();
        let rows = &(*state).rows;
        let column = (*state).sort_column;
        let ascending = (*state).ascending;
        matches.sort_by(|left, right| {
            let a = &rows[*left]; let b = &rows[*right];
            let order = match column { 0 => a.title_sort.cmp(&b.title_sort),
                1 => a.path_sort.cmp(&b.path_sort), _ => a.window_number.cmp(&b.window_number) };
            (if ascending { order } else { order.reverse() }).then_with(|| left.cmp(right))
        });
        if !rebuild && !(*state).incomplete && matches.as_slice() == (&(*state).visible).as_slice() { return; }
        SendMessageW((*state).list, WM_SETREDRAW, 0, 0);
        let mut item: LVITEMW = std::mem::zeroed();
        item.stateMask = LVIS_SELECTED | LVIS_FOCUSED;
        SendMessageW((*state).list, LVM_SETITEMSTATE, usize::MAX, &item as *const _ as isize);
        (*state).visible = matches;
        let incomplete = SendMessageW((*state).list, LVM_SETITEMCOUNT, (*state).visible.len(), 0) == 0;
        if incomplete { (*state).visible.clear(); SendMessageW((*state).list, LVM_SETITEMCOUNT, 0, 0); }
        (*state).incomplete = incomplete;
        let selection = selected_id.and_then(|(window, tab)| (&(*state).visible).iter().position(|index| {
            let row = &(&(*state).rows)[*index]; row.window_id == window && row.tab_id == tab
        })).or_else(|| if (*state).visible.is_empty() { None } else { Some(0) });
        if let Some(index) = selection {
            item.state = LVIS_SELECTED | LVIS_FOCUSED;
            SendMessageW((*state).list, LVM_SETITEMSTATE, index, &item as *const _ as isize);
            SendMessageW((*state).list, LVM_ENSUREVISIBLE, index, 0);
        }
        SendMessageW((*state).list, WM_SETREDRAW, 1, 0);
        InvalidateRect((*state).list, ptr::null(), 1);
        EnableWindow((*state).open, selection.is_some() as i32);
        let count = if incomplete { format!("{} tabs shown; list incomplete", (*state).visible.len()) }
                    else { format!("{} tabs", (*state).visible.len()) };
        SetWindowTextW((*state).count, wide(&count).as_ptr());
    }
}

unsafe fn open_search_result(hwnd: HWND, state: *mut SearchData) {
    unsafe {
        let selected = SendMessageW((*state).list, LVM_GETNEXTITEM, usize::MAX, LVNI_SELECTED as isize);
        if selected < 0 { return; }
        open_search_row(hwnd, state, selected as usize);
    }
}

unsafe fn open_search_row(hwnd: HWND, state: *mut SearchData, selected: usize) {
    unsafe {
        let Some(index) = (&(*state).visible).get(selected).copied() else { return; };
        let Some(row) = (&(*state).rows).get(index) else { return; };
        let window_id = row.window_id.clone();
        let tab_id = row.tab_id.clone();
        let editor = (*state).editor.clone();
        let mut target = editor_window(&window_id);
        if target.is_null() {
            let result = editor.borrow_mut().select_tab(&window_id, &tab_id);
            if let Err(error) = result { alert(hwnd, &error.to_string()); refresh_search(state, true); return; }
            if let Err(error) = create_window(editor, window_id.clone()) { alert(hwnd, &error); return; }
            target = editor_window(&window_id);
            if target.is_null() { alert(hwnd, "The selected window could not be opened."); return; }
        } else {
            let target_state = data(target);
            if target_state.is_null() || !activate_tab(target, target_state, &tab_id) { return; }
        }
        DestroyWindow(hwnd);
        if IsIconic(target) != 0 { ShowWindow(target, SW_RESTORE); }
        else { ShowWindow(target, SW_SHOW); }
        SetForegroundWindow(target);
        let target_state = data(target);
        if !target_state.is_null() { SetFocus((*target_state).edit); }
    }
}

unsafe extern "system" fn search_proc(hwnd: HWND, message: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    unsafe {
        if message == WM_NCCREATE {
            let create = &*(lparam as *const CREATESTRUCTW);
            SetWindowLongPtrW(hwnd, GWLP_USERDATA, create.lpCreateParams as isize);
        }
        let state = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut SearchData;
        if state.is_null() { return DefWindowProcW(hwnd, message, wparam, lparam); }
        match message {
            WM_CREATE => {
                let instance = GetModuleHandleW(ptr::null());
                (*state).label = CreateWindowExW(0, wide("STATIC").as_ptr(), wide("Search tabs and file paths").as_ptr(), WS_CHILD | WS_VISIBLE,
                    0, 0, 100, 20, hwnd, SEARCH_LABEL_ID as _, instance, ptr::null());
                (*state).search = CreateWindowExW(WS_EX_CLIENTEDGE, wide("EDIT").as_ptr(), ptr::null(),
                    WS_CHILD | WS_VISIBLE | WS_TABSTOP | ES_AUTOHSCROLL as u32, 0, 0, 100, 28,
                    hwnd, SEARCH_EDIT_ID as _, instance, ptr::null());
                (*state).list = CreateWindowExW(WS_EX_CLIENTEDGE, wide("SysListView32").as_ptr(), ptr::null(),
                    WS_CHILD | WS_VISIBLE | WS_TABSTOP | WS_VSCROLL | LVS_REPORT | LVS_OWNERDATA | LVS_SINGLESEL | LVS_SHOWSELALWAYS,
                    0, 0, 100, 100, hwnd, SEARCH_LIST_ID as _, instance, ptr::null());
                (*state).count = CreateWindowExW(0, wide("STATIC").as_ptr(), ptr::null(), WS_CHILD | WS_VISIBLE,
                    0, 0, 100, 28, hwnd, SEARCH_COUNT_ID as _, instance, ptr::null());
                (*state).open = CreateWindowExW(0, wide("BUTTON").as_ptr(), wide("Open selected").as_ptr(),
                    WS_CHILD | WS_VISIBLE | WS_TABSTOP | BS_DEFPUSHBUTTON as u32, 0, 0, 120, 30,
                    hwnd, IDOK as _, instance, ptr::null());
                (*state).close = CreateWindowExW(0, wide("BUTTON").as_ptr(), wide("Close").as_ptr(),
                    WS_CHILD | WS_VISIBLE | WS_TABSTOP, 0, 0, 74, 30, hwnd, IDCANCEL as _, instance, ptr::null());
                if [(*state).label, (*state).search, (*state).list, (*state).count, (*state).open, (*state).close].iter().any(|handle| handle.is_null()) {
                    return -1;
                }
                (*state).font = CreateFontW(-16, 0, 0, 0, FW_NORMAL as i32, 0, 0, 0,
                    DEFAULT_CHARSET as u32, 0, 0, CLEARTYPE_QUALITY as u32, 0, wide("Segoe UI").as_ptr());
                if (*state).font.is_null() { return -1; }
                for control in [(*state).label, (*state).search, (*state).list, (*state).count, (*state).open, (*state).close] {
                    SendMessageW(control, WM_SETFONT, (*state).font as usize, 1);
                }
                SendMessageW((*state).list, LVM_SETEXTENDEDLISTVIEWSTYLE, 0, (LVS_EX_FULLROWSELECT | LVS_EX_DOUBLEBUFFER) as isize);
                for (index, (label, width)) in [("Tab", 275), ("File path", 290), ("Window", 95)].iter().enumerate() {
                    let mut text = wide(label);
                    let mut column: LVCOLUMNW = std::mem::zeroed();
                    column.mask = LVCF_TEXT | LVCF_WIDTH;
                    column.pszText = text.as_mut_ptr();
                    column.cx = *width;
                    if SendMessageW((*state).list, LVM_INSERTCOLUMNW, index, &column as *const _ as isize) < 0 { return -1; }
                }
                search_table_theme(state);
                search_sort_indicator(state);
                SendMessageW((*state).search, EM_SETCUEBANNER, 0, wide("Search tabs and file paths").as_ptr() as isize);
                set_caption_theme(hwnd, (*state).theme);
                (*state).initialized = true;
                search_layout(hwnd, state);
                return 0;
            }
            WM_GETMINMAXINFO => {
                let info = &mut *(lparam as *mut MINMAXINFO);
                info.ptMinTrackSize.x = 420;
                info.ptMinTrackSize.y = 300;
                return 0;
            }
            WM_SIZE => { if (*state).initialized { search_layout(hwnd, state); } return 0; }
            WM_ACTIVATE => { if (*state).initialized && (wparam & 0xffff) != WA_INACTIVE as usize { refresh_search(state, true); } }
            WM_ERASEBKGND => {
                let mut rect = std::mem::zeroed();
                GetClientRect(hwnd, &mut rect);
                FillRect(wparam as _, &rect, (*state).brushes[1]);
                return 1;
            }
            WM_CTLCOLOREDIT | WM_CTLCOLORLISTBOX | WM_CTLCOLORSTATIC => {
                let colors = palette((*state).theme);
                let is_label = lparam as HWND == (*state).count || lparam as HWND == (*state).label;
                let index = if is_label { 1 } else { 0 };
                SetTextColor(wparam as _, colors.text);
                SetBkColor(wparam as _, colors.colors[index]);
                return (*state).brushes[index] as isize;
            }
            APP_THEME_CHANGED => {
                let theme = (*state).editor.borrow().theme();
                if let Some(brushes) = create_theme_brushes(theme) {
                    for old in (*state).brushes { if !old.is_null() { DeleteObject(old); } }
                    (*state).brushes = brushes;
                    (*state).theme = theme;
                    set_caption_theme(hwnd, theme);
                    search_table_theme(state);
                    InvalidateRect(hwnd, ptr::null(), 1);
                    for control in [(*state).label, (*state).search, (*state).list, (*state).count] { InvalidateRect(control, ptr::null(), 1); }
                } else { alert(hwnd, "Could not apply the selected theme to tab search."); }
                return 0;
            }
            WM_COMMAND => {
                let id = wparam & 0xffff;
                let code = (wparam >> 16) & 0xffff;
                if id == SEARCH_EDIT_ID && code == EN_CHANGE as usize { refresh_search(state, false); }
                else if id == IDOK as usize { open_search_result(hwnd, state); }
                else if id == IDCANCEL as usize { DestroyWindow(hwnd); }
                return 0;
            }
            WM_NOTIFY if lparam != 0 => {
                let header = &*(lparam as *const NMHDR);
                if header.hwndFrom != (*state).list { return DefWindowProcW(hwnd, message, wparam, lparam); }
                if header.code == LVN_GETDISPINFOW {
                    let item = &mut (*(lparam as *mut NMLVDISPINFOW)).item;
                    if item.mask & LVIF_TEXT != 0 && !item.pszText.is_null() && item.cchTextMax > 0 {
                        let text = usize::try_from(item.iItem).ok().and_then(|index| (&(*state).visible).get(index))
                            .and_then(|index| (&(*state).rows).get(*index))
                            .map(|row| match item.iSubItem { 0 => row.title.clone(), 1 => row.path.clone(),
                                2 => row.window_number.to_string(), _ => String::new() }).unwrap_or_default();
                        let mut units: Vec<u16> = text.encode_utf16().take(item.cchTextMax.saturating_sub(1) as usize).collect();
                        if units.last().is_some_and(|unit| (0xd800..=0xdbff).contains(unit)) { units.pop(); }
                        ptr::copy_nonoverlapping(units.as_ptr(), item.pszText, units.len());
                        *item.pszText.add(units.len()) = 0;
                    }
                    return 0;
                }
                if header.code == LVN_COLUMNCLICK {
                    let column = (*(lparam as *const NMLISTVIEW)).iSubItem;
                    if (0..3).contains(&column) {
                        let column = column as usize;
                        if (*state).sort_column == column { (*state).ascending = !(*state).ascending; }
                        else { (*state).sort_column = column; (*state).ascending = true; }
                        search_sort_indicator(state);
                        refresh_search(state, false);
                    }
                    return 0;
                }
                if header.code == NM_DBLCLK {
                    let action = &*(lparam as *const NMITEMACTIVATE);
                    let mut hit: LVHITTESTINFO = std::mem::zeroed();
                    hit.pt = action.ptAction;
                    let index = SendMessageW((*state).list, LVM_SUBITEMHITTEST, 0, &mut hit as *mut _ as isize);
                    if index >= 0 && (hit.flags & (LVHT_ONITEMICON | LVHT_ONITEMLABEL | LVHT_ONITEMSTATEICON)) != 0 {
                        open_search_row(hwnd, state, index as usize);
                    }
                    return 0;
                }
                if header.code == LVN_ITEMCHANGED {
                    let selected = SendMessageW((*state).list, LVM_GETNEXTITEM, usize::MAX, LVNI_SELECTED as isize);
                    EnableWindow((*state).open, i32::from(selected >= 0));
                    return 0;
                }
                return 0;
            }
            WM_CLOSE => { DestroyWindow(hwnd); return 0; }
            WM_NCDESTROY => {
                SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0);
                if (*state).initialized { drop(Box::from_raw(state)); }
            }
            _ => {}
        }
        DefWindowProcW(hwnd, message, wparam, lparam)
    }
}

fn notepad_local_state() -> Result<PathBuf, String> {
    Ok(match std::env::var_os("NR_NOTEPAD_LOCALSTATE") {
        Some(path) => PathBuf::from(path),
        None => {
            PathBuf::from(std::env::var_os("LOCALAPPDATA").ok_or("LOCALAPPDATA is unavailable")?)
                .join("Packages/Microsoft.WindowsNotepad_8wekyb3d8bbwe/LocalState")
        }
    })
}

unsafe fn import_temporary_recovery(hwnd: HWND, editor: SharedEditor) -> Result<(), String> {
    let local = notepad_local_state()?;
    let before = editor.borrow().windows().len();
    let report = temporary_recovery::import(&mut editor.borrow_mut(), &local)
        .map_err(|error| format!("Could not read Notepad recovery candidates: {error}"))?;
    unsafe { present_import_report(hwnd, editor, before, report, "Notepad recovery candidates",
        "Temporary and backup files are read only and opened as unsaved copies. They may be stale, incomplete, or duplicates; review them before keeping or discarding them.") }
}

unsafe fn import_session(hwnd: HWND, editor: SharedEditor) -> Result<(), String> {
    let local = notepad_local_state()?;
    let backups = match std::env::var_os("NR_NOTEPAD_BACKUPS") {
        Some(path) => PathBuf::from(path),
        None => PathBuf::from(std::env::var_os("APPDATA").ok_or("APPDATA is unavailable")?)
            .join("NotepadManager/Backups"),
    };
    let snapshot = session::scan_with_backups(&local, &backups)
        .map_err(|error| format!("Could not read the Notepad session: {error}"))?;
    let before = editor.borrow().windows().len();
    let report = import::import(&mut editor.borrow_mut(), &snapshot);
    unsafe {
        present_import_report(
            hwnd,
            editor,
            before,
            report,
            "Microsoft Notepad session import",
            "The source cache was read only. The scan can change while Notepad is running.",
        )
    }
}

unsafe fn import_legacy(hwnd: HWND, editor: SharedEditor) -> Result<(), String> {
    let root = match std::env::var_os("NR_LEGACY_BACKUPS") {
        Some(path) => PathBuf::from(path),
        None => PathBuf::from(std::env::var_os("APPDATA").ok_or("APPDATA is unavailable")?)
            .join("NotepadBackups"),
    };
    let scan =
        legacy::scan(&root).map_err(|error| format!("Could not read older backups: {error}"))?;
    let before = editor.borrow().windows().len();
    let report = legacy::import(&mut editor.borrow_mut(), &root, &scan);
    unsafe {
        present_import_report(
            hwnd,
            editor,
            before,
            report,
            "Older Notepad Manager backups",
            "The source backups were read only. These historical files cannot be matched to specific missing tabs automatically.",
        )
    }
}

unsafe fn present_import_report(
    hwnd: HWND,
    editor: SharedEditor,
    before: usize,
    report: import::ImportReport,
    heading: &str,
    description: &str,
) -> Result<(), String> {
    let ids: Vec<_> = editor.borrow().windows()[before..]
        .iter()
        .map(|window| window.id.clone())
        .collect();
    let mut result = format!(
        "{}\r\n\r\nImported {} window{} and {} tab{}. {}\r\n\r\n",
        heading, report.windows_imported, if report.windows_imported == 1 { "" } else { "s" },
        report.tabs_imported, if report.tabs_imported == 1 { "" } else { "s" }, description
    );
    for id in ids {
        if let Err(error) = unsafe { create_window(editor.clone(), id.clone()) } {
            result.push_str(&format!(
                "Window {id} was stored but could not be opened: {error}\r\n"
            ));
        }
    }
    if report.issues.is_empty() {
        result.push_str("No additional issues were reported.\r\n");
    } else {
        result.push_str(&format!(
            "{} observations requiring attention:\r\n",
            report.issues.len()
        ));
        for issue in report.issues {
            if issue.window_id.is_empty() {
                result.push_str("Unattached record");
            } else {
                result.push_str(&format!("Window {}", issue.window_id));
            }
            if let Some(tab) = issue.tab_id {
                result.push_str(&format!(", tab {tab}"));
            }
            result.push_str(&format!(": {}\r\n", issue.message));
        }
    }
    let text = wide(&result);
    let report = unsafe {
        CreateWindowExW(
            0,
            wide("RustNotepadImportReport").as_ptr(),
            wide(heading).as_ptr(),
            WS_OVERLAPPEDWINDOW | WS_CLIPCHILDREN,
            150,
            150,
            900,
            600,
            hwnd,
            ptr::null_mut(),
            GetModuleHandleW(ptr::null()),
            text.as_ptr().cast(),
        )
    };
    if report.is_null() {
        return Err(format!(
            "The import completed, but its report window could not be opened.\r\n{result}"
        ));
    }
    unsafe {
        ShowWindow(report, SW_SHOW);
        UpdateWindow(report);
    }
    Ok(())
}

unsafe extern "system" fn report_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    unsafe {
        match msg {
            WM_CREATE => {
                let create = &*(lparam as *const CREATESTRUCTW);
                let child = CreateWindowExW(
                    WS_EX_CLIENTEDGE,
                    wide("EDIT").as_ptr(),
                    ptr::null(),
                    WS_CHILD
                        | WS_VISIBLE
                        | WS_VSCROLL
                        | ES_MULTILINE as u32
                        | ES_READONLY as u32
                        | ES_AUTOVSCROLL as u32,
                    0,
                    0,
                    100,
                    100,
                    hwnd,
                    1usize as _,
                    GetModuleHandleW(ptr::null()),
                    ptr::null(),
                );
                if child.is_null() {
                    return -1;
                }
                SendMessageW(child, EM_SETLIMITTEXT, 0, 0);
                if SetWindowTextW(child, create.lpCreateParams.cast()) == 0 {
                    return -1;
                }
                return 0;
            }
            WM_SIZE => {
                let mut rect = std::mem::zeroed();
                GetClientRect(hwnd, &mut rect);
                let child = GetDlgItem(hwnd, 1);
                if !child.is_null() {
                    MoveWindow(child, 0, 0, rect.right, rect.bottom, 1);
                }
                return 0;
            }
            _ => {}
        }
        DefWindowProcW(hwnd, msg, wparam, lparam)
    }
}

unsafe fn choose_file(hwnd: HWND) -> Result<Option<PathBuf>, String> {
    unsafe {
        let mut buffer = vec![0u16; 32768];
        let filter = wide("Text and Markdown files (*.txt;*.md;*.markdown)\0*.txt;*.md;*.markdown\0Text files (*.txt)\0*.txt\0Markdown files (*.md;*.markdown)\0*.md;*.markdown\0All files (*.*)\0*.*\0");
        let mut dialog: OPENFILENAMEW = std::mem::zeroed();
        dialog.lStructSize = std::mem::size_of::<OPENFILENAMEW>() as u32;
        dialog.hwndOwner = hwnd;
        dialog.lpstrFilter = filter.as_ptr();
        dialog.lpstrFile = buffer.as_mut_ptr();
        dialog.nMaxFile = buffer.len() as u32;
        dialog.Flags = OFN_EXPLORER
            | OFN_FILEMUSTEXIST
            | OFN_PATHMUSTEXIST
            | OFN_NOCHANGEDIR
            | OFN_HIDEREADONLY;
        if GetOpenFileNameW(&mut dialog) == 0 {
            let error = CommDlgExtendedError();
            if error == 0 {
                return Ok(None);
            }
            return Err(format!("The Open dialog failed (Windows error {error})."));
        }
        let length = buffer
            .iter()
            .position(|unit| *unit == 0)
            .ok_or("The selected path was too long")?;
        Ok(Some(PathBuf::from(std::ffi::OsString::from_wide(
            &buffer[..length],
        ))))
    }
}

unsafe fn save_current(hwnd: HWND, state: *mut WindowData, force_save_as: bool) -> bool {
    unsafe {
        let (tab_id, has_path) = {
            let editor = (*state).editor.borrow();
            let window = editor
                .windows()
                .iter()
                .find(|window| window.id == (*state).id)
                .expect("existing window");
            let tab = &window.tabs[window.active_tab];
            (tab.id.clone(), tab.path.is_some())
        };
        let result = if force_save_as || !has_path {
            let path = match choose_save_file(hwnd) {
                Ok(Some(path)) => path,
                Ok(None) => return false,
                Err(error) => {
                    alert(hwnd, &error);
                    return false;
                }
            };
            let exists = path.exists();
            if exists
                && MessageBoxW(
                    hwnd,
                    wide(&format!("Replace the existing file?\r\n{}", path.display())).as_ptr(),
                    wide("Confirm replacement").as_ptr(),
                    MB_YESNO | MB_ICONWARNING | MB_DEFBUTTON2,
                ) != IDYES
            {
                return false;
            }
            (*state)
                .editor
                .borrow_mut()
                .save_as(&(*state).id, &tab_id, &path, exists)
        } else {
            (*state).editor.borrow_mut().save(&(*state).id, &tab_id)
        };
        match result {
            Ok(warning) => {
                refresh_titles(hwnd, state);
                if !(*state).markdown_preview.is_null() { PostMessageW((*state).markdown_preview, APP_MARKDOWN_CHANGED, 0, 0); }
                if let Some(warning) = warning {
                    MessageBoxW(
                        hwnd,
                        wide(&warning).as_ptr(),
                        wide("File saved with a warning").as_ptr(),
                        MB_OK | MB_ICONWARNING,
                    );
                }
            }
            Err(error) => {
                alert(hwnd, &error.to_string());
                return false;
            }
        }
        true
    }
}

unsafe fn refresh_titles(hwnd: HWND, state: *mut WindowData) {
    let (titles, active) = unsafe {
        let editor = (*state).editor.borrow();
        let window = editor
            .windows()
            .iter()
            .find(|w| w.id == (*state).id)
            .expect("existing window");
        let titles = window
            .tabs
            .iter()
            .map(tab_title)
            .collect::<Vec<_>>();
        (titles, window.active_tab)
    };
    unsafe {
        for (index, title) in titles.iter().enumerate() {
            let mut label = wide(title);
            let mut item: TCITEMW = std::mem::zeroed();
            item.mask = TCIF_TEXT;
            item.pszText = label.as_mut_ptr();
            SendMessageW(
                (*state).tabs,
                TCM_SETITEMW,
                index,
                &item as *const _ as isize,
            );
        }
        SetWindowTextW(hwnd, wide(&format!("{} - NR", titles[active])).as_ptr());
    }
}

unsafe extern "system" fn save_file_hook(hwnd: HWND, msg: u32, _: WPARAM, lparam: LPARAM) -> usize {
    unsafe {
        if msg == WM_NOTIFY && lparam != 0 {
            let notification = &*(lparam as *const OFNOTIFYW);
            if notification.hdr.code == CDN_TYPECHANGE && !notification.lpOFN.is_null() {
                let extension = if (*notification.lpOFN).nFilterIndex == 2 { "md" } else { "txt" };
                SendMessageW(GetParent(hwnd), CDM_SETDEFEXT, 0, wide(extension).as_ptr() as isize);
            }
        }
        0
    }
}

unsafe fn choose_save_file(hwnd: HWND) -> Result<Option<PathBuf>, String> {
    unsafe {
        let mut buffer = vec![0u16; 32768];
        let filter = wide("Text files (*.txt)\0*.txt\0Markdown files (*.md;*.markdown)\0*.md;*.markdown\0All files (*.*)\0*.*\0");
        let state = data(hwnd);
        let markdown = if state.is_null() { false } else {
            let editor = (*state).editor.borrow();
            editor.windows().iter().find(|window| window.id == (*state).id)
                .and_then(|window| window.tabs.get(window.active_tab))
                .and_then(|tab| tab.path.as_ref())
                .and_then(|path| path.extension())
                .and_then(|extension| extension.to_str())
                .is_some_and(|extension| extension.eq_ignore_ascii_case("md") || extension.eq_ignore_ascii_case("markdown"))
        };
        let default_extension = wide(if markdown { "md" } else { "txt" });
        let mut dialog: OPENFILENAMEW = std::mem::zeroed();
        dialog.lStructSize = std::mem::size_of::<OPENFILENAMEW>() as u32;
        dialog.hwndOwner = hwnd;
        dialog.lpstrFilter = filter.as_ptr();
        dialog.lpstrFile = buffer.as_mut_ptr();
        dialog.nMaxFile = buffer.len() as u32;
        dialog.lpstrDefExt = default_extension.as_ptr();
        dialog.nFilterIndex = if markdown { 2 } else { 1 };
        dialog.lpfnHook = Some(save_file_hook);
        dialog.Flags = OFN_EXPLORER | OFN_PATHMUSTEXIST | OFN_NOCHANGEDIR | OFN_HIDEREADONLY | OFN_ENABLEHOOK;
        if GetSaveFileNameW(&mut dialog) == 0 {
            let error = CommDlgExtendedError();
            if error == 0 {
                return Ok(None);
            }
            return Err(format!(
                "The Save As dialog failed (Windows error {error})."
            ));
        }
        let length = buffer
            .iter()
            .position(|unit| *unit == 0)
            .ok_or("The selected path was too long")?;
        Ok(Some(PathBuf::from(std::ffi::OsString::from_wide(
            &buffer[..length],
        ))))
    }
}

unsafe fn refresh_active_title(hwnd: HWND, state: *mut WindowData) {
    let (active, title) = unsafe {
        let editor = (*state).editor.borrow();
        let window = editor
            .windows()
            .iter()
            .find(|window| window.id == (*state).id)
            .expect("existing window");
        let tab = &window.tabs[window.active_tab];
        (window.active_tab, tab_title(tab))
    };
    unsafe {
        let mut label = wide(&title);
        let mut item: TCITEMW = std::mem::zeroed();
        item.mask = TCIF_TEXT;
        item.pszText = label.as_mut_ptr();
        SendMessageW(
            (*state).tabs,
            TCM_SETITEMW,
            active,
            &item as *const _ as isize,
        );
        SetWindowTextW(hwnd, wide(&format!("{title} - NR")).as_ptr());
    }
}

fn configured_session_path() -> Result<PathBuf, String> {
    let mut arguments = std::env::args_os().skip(1);
    let configured = match arguments.next() {
        Some(flag) if flag == "--session-path" => {
            let path = arguments
                .next()
                .ok_or("--session-path requires a file path")?;
            if arguments.next().is_some() {
                return Err("Unexpected command-line arguments".into());
            }
            PathBuf::from(path)
        }
        Some(_) => return Err("Unrecognized command-line argument".into()),
        None => match std::env::var_os("NR_SESSION_PATH") {
            Some(path) => PathBuf::from(path),
            None => PathBuf::from(
                std::env::var_os("LOCALAPPDATA").ok_or("LOCALAPPDATA is unavailable")?,
            )
            .join("RustNotepad/session.sqlite"),
        },
    };
    if configured.is_absolute() {
        Ok(configured)
    } else {
        Ok(std::env::current_dir()
            .map_err(|error| error.to_string())?
            .join(configured))
    }
}
fn startup_context() -> Result<(String, PathBuf, PathBuf), String> {
    let name = std::env::var("NR_STARTUP_VALUE_NAME").unwrap_or_else(|_| "RustNotepad".into());
    let executable = std::env::current_exe().map_err(|error| error.to_string())?;
    Ok((name, executable, configured_session_path()?))
}
