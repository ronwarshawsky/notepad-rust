#![windows_subsystem = "windows"]
mod printing;
mod print_fields_ui;
mod recent_ui;
mod markdown_ui;
mod menu_icons;
mod format_menu;
mod spelling_ui;
mod auto_spelling;
mod spell_tip;
mod visible_spelling;
mod taskbar;
use rust_notepad::{
    datetime, document_search, editor::Editor, font::EditorFont, history::History,
    scintilla_compat,
    import, legacy, session, session_backup, session_lock, session_recovery, temporary_recovery,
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
        Input::KeyboardAndMouse::{EnableWindow, IsWindowEnabled, GetCapture, GetFocus, GetKeyState, SetFocus, SetCapture, ReleaseCapture, VK_ADD, VK_CONTROL, VK_SHIFT, VK_OEM_MINUS, VK_OEM_PLUS, VK_SUBTRACT, VK_UP, VK_DOWN, VK_HOME, VK_END, VK_PRIOR, VK_NEXT},
        Shell::{DefSubclassProc, RemoveWindowSubclass, SetWindowSubclass, Shell_NotifyIconW, Shell_NotifyIconGetRect, NOTIFYICONDATAW, NOTIFYICONIDENTIFIER, NIF_ICON, NIF_MESSAGE, NIF_TIP, NIM_ADD, NIM_DELETE},
        WindowsAndMessaging::*,
    },
};

const APP_SAVE_EDIT: u32 = WM_APP + 1;
const APP_THEME_CHANGED: u32 = WM_APP + 2;
const APP_STATUS_CHANGED: u32 = WM_APP + 3;
const APP_REFRESH_STATUS: u32 = WM_APP + 4;
const APP_SEARCH_REFRESH: u32 = WM_APP + 30;
const APP_TASKBAR_SYNC: u32 = WM_APP + 31;
const APP_FONT_CHANGED: u32 = WM_APP + 5;
const APP_HISTORY_ERROR: u32 = WM_APP + 6;
const APP_MARKDOWN_CHANGED: u32 = WM_APP + 7;
const APP_TRAY: u32 = WM_APP + 80;
const APP_RESIDENT_OPEN: u32 = WM_APP + 81;
const APP_RESIDENT_CLOSE: u32 = WM_APP + 82;
const APP_RESIDENT_EXIT: u32 = WM_APP + 83;
const APP_RESIDENT_EXECUTE: u32 = WM_APP + 84;
const APP_RESIDENT_ICON_LOST: u32 = WM_APP + 85;
const APP_RESIDENT_NEW_WINDOW: u32 = WM_APP + 86;
const RESIDENT_DEFER_TIMER: usize = 0x4e53;
const RESIDENT_RESTORE_TIMER: usize = 0x4e54;
// Richedit.h / Commctrl.h edit-control zoom messages.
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
const CMD_RESIDENT: usize = 121;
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
const TAB_LIST_ID: usize = 204;
const FORMAT_BOLD_ID: usize = 205;
const FORMAT_ITALIC_ID: usize = 206;
const FORMAT_STRIKE_ID: usize = 207;
const FORMAT_HEADING_ID: usize = 208;
const FORMAT_LIST_ID: usize = 209;
const FORMAT_LINK_ID: usize = 210;
const FORMAT_TABLE_ID: usize = 211;
const SEARCH_EDIT_ID: usize = 301;
const SEARCH_LIST_ID: usize = 302;
const SEARCH_COUNT_ID: usize = 303;
const SEARCH_LABEL_ID: usize = 304;
const SEARCH_PIN_ID: usize = 305;
const SEARCH_CLOSE_TAB_ID: usize = 306;
const SEARCH_CONTENT_ID: usize = 307;
const SEARCH_CONTENT_TIMER: usize = 0x4e55;
const SEARCH_PREVIEW_TIMER: usize = 0x4e56;
const GOTO_EDIT_ID: usize = 401;
const TAB_DRAG_SCROLL_TIMER: usize = 0x4e52;
thread_local! {
    static WINDOWS: Cell<usize> = const { Cell::new(0) };
    static HISTORIES: RefCell<HashMap<String, History>> = RefCell::new(HashMap::new());
    static RESIDENT_HOST: Cell<HWND> = const { Cell::new(ptr::null_mut()) };
    static TRAY_ACTIVE: Cell<bool> = const { Cell::new(false) };
    static RESIDENT_PREFERENCE: Cell<bool> = const { Cell::new(false) };
    static DEFERRED_RESIDENT_ACTIONS: RefCell<VecDeque<u32>> = const { RefCell::new(VecDeque::new()) };
    static RESIDENT_EDITOR: RefCell<Option<SharedEditor>> = const { RefCell::new(None) };
    static RESIDENT_RESTORE: RefCell<VecDeque<String>> = const { RefCell::new(VecDeque::new()) };
    static MENU_COLOR_WARNING: Cell<bool> = const { Cell::new(false) };
    static TASKBAR_SYNC_PENDING: Cell<bool> = const { Cell::new(false) };
    static TASKBAR_WARNING_SHOWN: Cell<bool> = const { Cell::new(false) };
    static SEARCH_SIZE_WINDOWS: RefCell<Vec<HWND>> = const { RefCell::new(Vec::new()) };
}
static TASKBAR_CREATED: OnceLock<u32> = OnceLock::new();
static TASKBAR_BUTTON_CREATED: OnceLock<u32> = OnceLock::new();

type SharedEditor = Rc<RefCell<Editor>>;
unsafe extern "C" { fn Scintilla_RegisterClasses(instance: *mut std::ffi::c_void) -> i32; }
struct WindowData {
    editor: SharedEditor,
    id: String,
    edit: HWND,
    tabs: HWND,
    tab_list: HWND,
    format_tip: HWND,
    format_tip_text: Vec<u16>,
    format_hover: Cell<Option<usize>>,
    format_visible: Cell<usize>,
    format_gap: Cell<i32>,
    format_padding: Cell<i32>,
    format_lead: Cell<usize>,
    format_view_menu: HMENU,
    format_menu_active: Cell<bool>,
    format_layout_busy: Cell<bool>,
    format_ignore_release: Cell<bool>,
    status: HWND,
    font: HFONT,
    zoom_percent: Cell<u32>,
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
    link_dialog: HWND,
    table_dialog: HWND,
    spelling: HWND,
    auto_spelling: RefCell<auto_spelling::AutoSpelling>,
    spell_tip: RefCell<spell_tip::SpellTip>,
    visible_spelling: RefCell<visible_spelling::VisibleSpelling>,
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
    ime_composing: Cell<bool>,
    return_key_down: Cell<bool>,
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
    tab_index: usize,
    size_bytes: usize,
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
    pin: HWND,
    content: HWND,
    close_tab: HWND,
    settings: rust_notepad::workspace::AllTabsSettings,
    list_width: i32,
    saved_on_close: bool,
    font: HFONT,
    theme: Theme,
    brushes: [HBRUSH; 5],
    rows: Vec<SearchRow>,
    visible: Vec<usize>,
    sort_column: usize,
    ascending: bool,
    has_snapshot: bool,
    search_pending: bool,
    pending_preview: Option<(String, String, std::time::Instant)>,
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

unsafe extern "system" fn collect_search_windows(hwnd: HWND, param: LPARAM) -> i32 {
    unsafe {
        let mut class = [0u16; 64];
        let len = GetClassNameW(hwnd, class.as_mut_ptr(), class.len() as i32) as usize;
        if String::from_utf16_lossy(&class[..len]) == "RustNotepadTabSearch" {
            (&mut *(param as *mut Vec<HWND>)).push(hwnd);
        }
        1
    }
}

unsafe fn search_windows() -> Vec<HWND> {
    let mut windows = Vec::new();
    unsafe { EnumThreadWindows(GetCurrentThreadId(), Some(collect_search_windows), &mut windows as *mut _ as LPARAM); }
    windows
}

struct SuspendedSearchPins(Vec<HWND>);
impl SuspendedSearchPins {
    unsafe fn new() -> Self {
        let mut windows = Vec::new();
        for hwnd in unsafe { search_windows() } {
            let pin = unsafe { GetDlgItem(hwnd, SEARCH_PIN_ID as i32) };
            if !pin.is_null() && unsafe { SendMessageW(pin, BM_GETCHECK, 0, 0) } == BST_CHECKED as isize {
                unsafe { SetWindowPos(hwnd, HWND_NOTOPMOST, 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE); }
                windows.push(hwnd);
            }
        }
        Self(windows)
    }
}
impl Drop for SuspendedSearchPins {
    fn drop(&mut self) {
        unsafe {
            for &hwnd in &self.0 {
                if IsWindow(hwnd) == 0 { continue; }
                let pin = GetDlgItem(hwnd, SEARCH_PIN_ID as i32);
                if !pin.is_null() && SendMessageW(pin, BM_GETCHECK, 0, 0) == BST_CHECKED as isize {
                    SetWindowPos(hwnd, HWND_TOPMOST, 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE);
                }
            }
        }
    }
}

unsafe fn refresh_all_tab_searches() {
    for hwnd in unsafe { search_windows() } { unsafe { PostMessageW(hwnd, APP_SEARCH_REFRESH, 0, 0); } }
}

fn format_tab_size(bytes: usize) -> String {
    if bytes < 1_000 { format!("{bytes} B") }
    else if bytes < 1_000_000 { format!("{:.1} KB", bytes as f64 / 1_000.0) }
    else if bytes < 1_000_000_000 { format!("{:.1} MB", bytes as f64 / 1_000_000.0) }
    else { format!("{:.1} GB", bytes as f64 / 1_000_000_000.0) }
}

unsafe fn update_search_tab_size(window_id: &str, tab_id: &str, size_bytes: usize) {
    for hwnd in SEARCH_SIZE_WINDOWS.with(|windows| windows.borrow().clone()) {
        unsafe {
            let state = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut SearchData;
            if state.is_null() || !(*state).has_snapshot { continue; }
            let row = (&mut (*state).rows).iter_mut().find(|row| row.window_id == window_id && row.tab_id == tab_id);
            if let Some(row) = row {
                if row.size_bytes == size_bytes { continue; }
                row.size_bytes = size_bytes;
                if (*state).sort_column == 3 { refresh_search(state, false); }
                InvalidateRect((*state).list, ptr::null(), 0);
            }
        }
    }
}

unsafe fn preserve_pinned_searches(owner: HWND) {
    unsafe extern "system" fn find_other(hwnd: HWND, param: LPARAM) -> i32 {
        unsafe {
            let request = &mut *(param as *mut (HWND, HWND));
            let mut class = [0u16; 64];
            let len = GetClassNameW(hwnd, class.as_mut_ptr(), class.len() as i32) as usize;
            if hwnd != request.0 && String::from_utf16_lossy(&class[..len]) == "RustNotepadWindow" {
                request.1 = hwnd;
                return 0;
            }
            1
        }
    }
    unsafe {
        let mut request: (HWND, HWND) = (owner, ptr::null_mut());
        EnumThreadWindows(GetCurrentThreadId(), Some(find_other), &mut request as *mut _ as LPARAM);
        if request.1.is_null() { return; }
        for hwnd in search_windows() {
            let pin = GetDlgItem(hwnd, SEARCH_PIN_ID as i32);
            if GetWindow(hwnd, GW_OWNER) == owner && !pin.is_null()
                && SendMessageW(pin, BM_GETCHECK, 0, 0) == BST_CHECKED as isize {
                SetWindowLongPtrW(hwnd, GWLP_HWNDPARENT, request.1 as isize);
            }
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
        if !(*state).edit.is_null() {
            let font = (*state).editor.borrow().font().clone();
            let colors = palette(theme);
            if scintilla_compat::apply_style((*state).edit, &font, colors.text, colors.colors[0], (*state).zoom_percent.get()).is_err() { return false; }
        }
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
        windows_sys::Win32::UI::Accessibility::NotifyWinEvent(0x800e, (*state).edit, -4, 0); // EVENT_OBJECT_VALUECHANGE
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
        let applied_selection = edit_selection((*state).edit);
        (*state).history_selection.set(applied_selection);
        (*state).history_replaying.set(false);
        windows_sys::Win32::UI::Accessibility::NotifyWinEvent(0x800e, (*state).edit, -4, 0);
        if applied_selection != original_selection { windows_sys::Win32::UI::Accessibility::NotifyWinEvent(0x8014, (*state).edit, -4, 0); }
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
        let colors = palette((*state).theme);
        if let Err(error) = scintilla_compat::apply_style((*state).edit, font, colors.text, colors.colors[0], (*state).zoom_percent.get()) {
            DeleteObject(new_font);
            return Err(error.into());
        }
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
        let mut direct_return = false;
        if !state.is_null() {
            if matches!(message, WM_LBUTTONDOWN | WM_RBUTTONDOWN | WM_MBUTTONDOWN | WM_KEYDOWN | WM_MOUSEWHEEL) {
                spell_tip::cancel(GetParent(hwnd), state);
            }
            if message == WM_IME_STARTCOMPOSITION { (*state).ime_composing.set(true); }
            if message == WM_KEYDOWN && wparam == 0x0d { (*state).return_key_down.set(true); }
            if message == WM_CHAR {
                let from_keydown = (*state).return_key_down.replace(false);
                direct_return = wparam == 0x0d && !from_keydown;
            }
        }
        if message == WM_NCDESTROY {
            if !state.is_null() { (*state).ime_composing.set(false); }
            RemoveWindowSubclass(hwnd, Some(edit_subclass), id);
            return DefSubclassProc(hwnd, message, wparam, lparam);
        }
        if !state.is_null() && message == EM_SETZOOM {
            let percent = if wparam == 0 && lparam == 0 { 100 } else {
                if lparam <= 0 { return 0; }
                let Some(value) = (wparam as u64).checked_mul(100).map(|value| value / lparam as u64) else { return 0; };
                if !(10..=500).contains(&value) { return 0; }
                value as u32
            };
            let font = (*state).editor.borrow().font().clone();
            let colors = palette((*state).theme);
            if scintilla_compat::apply_style(hwnd, &font, colors.text, colors.colors[0], percent).is_err() { return 0; }
            (*state).zoom_percent.set(percent);
            return 1;
        }
        if !state.is_null() && message == WM_MOUSEWHEEL && wparam & 8 != 0 {
            let delta = ((wparam >> 16) as u16) as i16;
            if delta != 0 { SendMessageW(GetParent(hwnd), WM_COMMAND, if delta > 0 { CMD_ZOOM_IN } else { CMD_ZOOM_OUT }, 0); }
            return 0;
        }
        if !state.is_null() && !(*state).loading.get() && !(*state).history_replaying.get() {
            if message == WM_CONTEXTMENU {
                if !spell_tip::request_context(hwnd, state, lparam) { show_editor_context_menu(hwnd, state, lparam, None); }
                return 0;
            }
            if message == EM_CANUNDO {
                let available = active_tab_id(state).is_some_and(|id| HISTORIES.with(|histories| histories.borrow().get(&id).is_some_and(History::can_undo)));
                return isize::from(available);
            }
            let action = if message == EM_UNDO || message == WM_UNDO || (message == WM_CHAR && wparam == 26)
                || (message == WM_SYSKEYDOWN && wparam == 0x08 && (lparam & (1 << 29)) != 0) { Some(false) }
                else if message == WM_CHAR && wparam == 25 { Some(true) } else { None };
            if let Some(redo) = action {
                let parent = GetParent(hwnd);
                return match history_action(parent, state, redo) {
                    Ok(applied) => { if applied { spell_tip::after_history(state); } isize::from(applied) },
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
                            let changed = *before != after;
                            let after_selection = edit_selection(hwnd);
                            record_history(GetParent(hwnd), state, &before, &after, before_selection, after_selection);
                            drop(before);
                            *(*state).history_text.borrow_mut() = after;
                            (*state).history_selection.set(after_selection);
                            if changed { windows_sys::Win32::UI::Accessibility::NotifyWinEvent(0x800e, hwnd, -4, 0); }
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
            && (matches!(message, WM_CHAR | WM_SETTEXT | WM_PASTE | WM_CUT | WM_CLEAR | EM_REPLACESEL | WM_IME_COMPOSITION)
                || (message == WM_KEYDOWN && (matches!(wparam, 0x08 | 0x0d | 0x2e)
                    || (matches!(wparam, 0x56 | 0x58) && GetKeyState(VK_CONTROL as i32) < 0)
                    || (wparam == 0x2d && GetKeyState(VK_SHIFT as i32) < 0))));
        let paste = operation && (*state).edit_operation_depth.get() == 0 && (message == WM_PASTE
            || (message == WM_KEYDOWN && ((wparam == 0x56 && GetKeyState(VK_CONTROL as i32) < 0)
                || (wparam == 0x2d && GetKeyState(VK_SHIFT as i32) < 0))));
        let paste_before = if paste { Some((SendMessageW(hwnd, 2143, 0, 0), SendMessageW(hwnd, 2145, 0, 0), SendMessageW(hwnd, 2006, 0, 0))) } else { None };
        if operation { (*state).edit_operation_depth.set((*state).edit_operation_depth.get() + 1); }
        if operation { spell_tip::cancel(GetParent(hwnd), state); auto_spelling::before_edit(hwnd); }
        let result = if direct_return {
            SendMessageW(hwnd, 2329, 0, 0); // SCI_NEWLINE uses the document's EOL mode.
            0
        } else {
            scintilla_compat::handle_message(hwnd, message, wparam, lparam)
                .unwrap_or_else(|| DefSubclassProc(hwnd, message, wparam, lparam))
        };
        if message == WM_KILLFOCUS && !state.is_null() && !(*state).loading.get() {
            PostMessageW(GetParent(hwnd), APP_SAVE_EDIT, 0, 0);
        }
        if operation {
            let remaining = (*state).edit_operation_depth.get() - 1;
            (*state).edit_operation_depth.set(remaining);
            if remaining == 0 && !(*state).ime_composing.get() && capture_edit_change(GetParent(hwnd), state) {
                PostMessageW(GetParent(hwnd), APP_SAVE_EDIT, 0, 0);
            }
            if remaining == 0 && !(*state).ime_composing.get() { SendMessageW(hwnd, 2175, 0, 0); } // SCI_EMPTYUNDOBUFFER
            if remaining == 0 {
                if let Some((start, end, length)) = paste_before {
                    let after = SendMessageW(hwnd, 2006, 0, 0);
                    if start >= 0 && end >= start && length >= end && after >= length - (end - start) {
                        let inserted = after - (length - (end - start));
                        if inserted > 0 {
                            let mut begin = start as usize;
                            let mut finish = (start + inserted) as usize;
                            let word_start = SendMessageW(hwnd, 2266, begin, 1).max(0) as usize;
                            let word_end = SendMessageW(hwnd, 2267, finish, 1).max(0) as usize;
                            if begin.saturating_sub(word_start) <= 256 { begin = word_start; }
                            if word_end.saturating_sub(finish) <= 256 { finish = word_end; }
                            visible_spelling::pasted(GetParent(hwnd), state, begin, finish);
                        }
                    }
                }
            }
        }
        if operation && message == WM_CHAR && !(*state).ime_composing.get() {
            auto_spelling::completed(GetParent(hwnd), state, wparam as u32);
        }
        if !state.is_null() && message == WM_IME_ENDCOMPOSITION {
            (*state).ime_composing.set(false);
            if !(*state).loading.get() && capture_edit_change(GetParent(hwnd), state) {
                PostMessageW(GetParent(hwnd), APP_SAVE_EDIT, 0, 0);
            }
            SendMessageW(hwnd, 2175, 0, 0);
        }
        if !state.is_null() && !(*state).loading.get() && (matches!(message, WM_SETFOCUS | WM_LBUTTONUP | WM_MOUSEWHEEL | WM_VSCROLL | WM_HSCROLL | WM_SIZE)
            || (message == WM_KEYUP && (0x21..=0x28).contains(&wparam))) {
            visible_spelling::schedule(GetParent(hwnd), state);
        }
        let update = matches!(message, WM_KEYDOWN | WM_KEYUP | WM_CHAR | WM_LBUTTONDOWN | WM_LBUTTONUP | WM_MOUSEWHEEL |
            WM_RBUTTONUP | WM_SETFOCUS | WM_SETTEXT | WM_PASTE | WM_CUT | WM_CLEAR | WM_UNDO | EM_UNDO | EM_SETSEL)
            || (message == WM_MOUSEMOVE && wparam & 1 != 0);
        if update && !state.is_null() && !(*state).status_pending.replace(true) {
            if PostMessageW(GetParent(hwnd), APP_REFRESH_STATUS, 0, 0) == 0 {
                (*state).status_pending.set(false);
            }
        }
        if update && !state.is_null() && !(*state).loading.get() && !(*state).history_replaying.get() && !(*state).ime_composing.get() {
            let selection = edit_selection(hwnd);
            if !operation && selection != (*state).history_selection.get() {
                windows_sys::Win32::UI::Accessibility::NotifyWinEvent(0x8014, hwnd, -4, 0); // EVENT_OBJECT_TEXTSELECTIONCHANGED
            }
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

enum EditorMenuChoice { Suggestion(usize), AddToDictionary }

unsafe fn show_editor_context_menu(edit: HWND, state: *mut WindowData, lparam: LPARAM, suggestions: Option<&[String]>) -> Option<EditorMenuChoice> {
    unsafe {
        let parent = GetParent(edit);
        let menu = CreatePopupMenu();
        if menu.is_null() { alert(parent, "Could not open the editor menu."); return None; }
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
        if let Err(error) = menu_icons::apply_popup(menu) { alert(parent, error); }
        const SUGGESTION_BASE: usize = 60000;
        const ADD_DICTIONARY: usize = 59999;
        if let Some(suggestions) = suggestions {
            InsertMenuW(menu, 0, MF_BYPOSITION | MF_SEPARATOR, 0, ptr::null());
            InsertMenuW(menu, 0, MF_BYPOSITION | MF_STRING, ADD_DICTIONARY, wide("Add to Windows dictionary").as_ptr());
            if suggestions.is_empty() {
                InsertMenuW(menu, 0, MF_BYPOSITION | MF_STRING | MF_GRAYED, 0, wide("No spelling suggestions").as_ptr());
            } else {
                for (index, suggestion) in suggestions.iter().enumerate().rev() {
                    InsertMenuW(menu, 0, MF_BYPOSITION | MF_STRING, SUGGESTION_BASE + index, wide(&suggestion.replace('&', "&&")).as_ptr());
                }
            }
        }
        let mut point = windows_sys::Win32::Foundation::POINT { x: (lparam as u16 as i16) as i32, y: ((lparam >> 16) as u16 as i16) as i32 };
        if lparam == -1 {
            if GetCaretPos(&mut point) == 0 || ClientToScreen(edit, &mut point) == 0 { GetCursorPos(&mut point); }
        }
        let command = TrackPopupMenu(menu, TPM_RETURNCMD | TPM_RIGHTBUTTON, point.x, point.y, 0, parent, ptr::null());
        DestroyMenu(menu);
        if command as usize == ADD_DICTIONARY { return Some(EditorMenuChoice::AddToDictionary); }
        if command as usize >= SUGGESTION_BASE { return Some(EditorMenuChoice::Suggestion(command as usize - SUGGESTION_BASE)); }
        if command != 0 && IsWindow(parent) != 0 { SendMessageW(parent, WM_COMMAND, command as usize, 0); }
        None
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

    #[test]
    #[ntest::timeout(10000)]
    fn recovery_timestamps_are_readable_utc() {
        assert_eq!(recovery_timestamp(0), "1970-01-01 00:00:00 UTC");
        assert_eq!(recovery_timestamp(1_700_000_000), "2023-11-14 22:13:20 UTC");
        assert!(recovery_timestamp(u64::MAX).contains("seconds since 1970 UTC"));
    }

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

unsafe fn tray_icon(host: HWND, add: bool) -> bool {
    unsafe {
        let mut data: NOTIFYICONDATAW = std::mem::zeroed();
        data.cbSize = std::mem::size_of::<NOTIFYICONDATAW>() as u32;
        data.hWnd = host;
        data.uID = 1;
        if add {
            data.uFlags = NIF_ICON | NIF_MESSAGE | NIF_TIP;
            data.uCallbackMessage = APP_TRAY;
            data.hIcon = LoadIconW(GetModuleHandleW(ptr::null()), 1usize as _);
            let tip = wide("NR");
            data.szTip[..tip.len()].copy_from_slice(&tip);
            if data.hIcon.is_null() { return false; }
        }
        Shell_NotifyIconW(if add { NIM_ADD } else { NIM_DELETE }, &data) != 0
    }
}

unsafe fn tray_available(host: HWND) -> bool {
    unsafe {
        if host.is_null() { return false; }
        let mut identifier: NOTIFYICONIDENTIFIER = std::mem::zeroed();
        identifier.cbSize = std::mem::size_of::<NOTIFYICONIDENTIFIER>() as u32;
        identifier.hWnd = host;
        identifier.uID = 1;
        let mut rectangle = std::mem::zeroed();
        Shell_NotifyIconGetRect(&identifier, &mut rectangle) == 0
    }
}

unsafe fn queue_taskbar_sync() {
    let host = RESIDENT_HOST.with(Cell::get);
    if host.is_null() || TASKBAR_SYNC_PENDING.with(|pending| pending.replace(true)) { return; }
    if unsafe { PostMessageW(host, APP_TASKBAR_SYNC, 0, 0) } == 0 {
        TASKBAR_SYNC_PENDING.with(|pending| pending.set(false));
    }
}

unsafe extern "system" fn resident_proc(hwnd: HWND, message: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    unsafe {
        if TASKBAR_CREATED.get().copied() == Some(message) {
            taskbar::shell_restarted();
            TASKBAR_WARNING_SHOWN.with(|shown| shown.set(false));
            if RESIDENT_PREFERENCE.with(Cell::get) {
                let added = tray_icon(hwnd, true);
                TRAY_ACTIVE.with(|active| active.set(added));
                if !added {
                    PostMessageW(hwnd, APP_RESIDENT_EXECUTE, APP_RESIDENT_ICON_LOST as usize, 0);
                }
            }
            return 0;
        }
        match message {
            APP_TASKBAR_SYNC => {
                TASKBAR_SYNC_PENDING.with(|pending| pending.set(false));
                if let Err(error) = taskbar::reconcile() {
                    if !TASKBAR_WARNING_SHOWN.with(|shown| shown.replace(true)) { alert(hwnd, &error); }
                }
                return 0;
            }
            APP_RESIDENT_OPEN | APP_RESIDENT_CLOSE | APP_RESIDENT_EXIT | APP_RESIDENT_NEW_WINDOW => {
                let mut windows = ThreadWindowList::default();
                EnumThreadWindows(GetCurrentThreadId(), Some(collect_thread_windows), &mut windows as *mut _ as LPARAM);
                if !windows.modal.is_null() && matches!(message, APP_RESIDENT_CLOSE | APP_RESIDENT_EXIT) {
                    SetForegroundWindow(windows.modal);
                    return 2;
                }
                return if PostMessageW(hwnd, APP_RESIDENT_EXECUTE, message as usize, 0) != 0 { 1 } else { 0 };
            }
            // Modal Windows message loops dispatch window messages themselves.
            // Keep the action until the outer NR loop can process it.
            APP_RESIDENT_EXECUTE => {
                if matches!(wparam as u32, APP_RESIDENT_OPEN | APP_RESIDENT_NEW_WINDOW) {
                    let editor = RESIDENT_EDITOR.with(|slot| slot.borrow().clone());
                    if let Some(editor) = editor {
                        let available = editor.try_borrow_mut().is_ok();
                        if available {
                            if wparam as u32 == APP_RESIDENT_NEW_WINDOW {
                                let result = editor.borrow_mut().new_window().map(|window| window.id.clone());
                                match result {
                                    Ok(id) => if let Err(error) = create_window(editor, id) { alert(hwnd, &error); },
                                    Err(error) => alert(hwnd, &error.to_string()),
                                }
                            } else {
                                let empty = editor.borrow().windows().is_empty();
                                if empty {
                                    let result = editor.borrow_mut().new_window().map(|_| ());
                                    if let Err(error) = result { alert(hwnd, &error.to_string()); return 0; }
                                }
                                let ids: Vec<_> = editor.borrow().windows().iter().map(|window| window.id.clone()).collect();
                                let mut pending = VecDeque::new();
                                for id in ids {
                                    let window = editor_window(&id);
                                    if window.is_null() { pending.push_back(id); }
                                    else if IsIconic(window) != 0 || IsWindowVisible(window) == 0 { ShowWindow(window, SW_SHOWNOACTIVATE); }
                                }
                                RESIDENT_RESTORE.with(|queue| *queue.borrow_mut() = pending);
                                if !RESIDENT_RESTORE.with(|queue| queue.borrow().is_empty()) && SetTimer(hwnd, RESIDENT_RESTORE_TIMER, 1, None) == 0 {
                                    alert(hwnd, "NR could not schedule restoration of its remaining windows. Try opening all windows again.");
                                }
                            }
                            return 0;
                        }
                    }
                }
                DEFERRED_RESIDENT_ACTIONS.with(|actions| actions.borrow_mut().push_back(wparam as u32));
                SetTimer(hwnd, RESIDENT_DEFER_TIMER, 100, None);
                return 0;
            }
            WM_TIMER if wparam == RESIDENT_DEFER_TIMER => {
                let next = DEFERRED_RESIDENT_ACTIONS.with(|actions| actions.borrow_mut().pop_front());
                if let Some(action) = next {
                    if PostMessageW(hwnd, APP_RESIDENT_EXECUTE, action as usize, 0) == 0 {
                        DEFERRED_RESIDENT_ACTIONS.with(|actions| actions.borrow_mut().push_front(action));
                    }
                }
                if DEFERRED_RESIDENT_ACTIONS.with(|actions| actions.borrow().is_empty()) { KillTimer(hwnd, RESIDENT_DEFER_TIMER); }
                return 0;
            }
            WM_TIMER if wparam == RESIDENT_RESTORE_TIMER => {
                let editor = RESIDENT_EDITOR.with(|slot| slot.borrow().clone());
                if let Some(editor) = editor {
                    if editor.try_borrow_mut().is_ok() {
                        let next = RESIDENT_RESTORE.with(|queue| queue.borrow_mut().pop_front());
                        if let Some(id) = next {
                            let exists = editor.borrow().windows().iter().any(|window| window.id == id);
                            if exists && editor_window(&id).is_null() {
                                if let Err(error) = create_window_with_activation(editor, id, false) { alert(hwnd, &error); }
                            }
                        }
                    }
                }
                if RESIDENT_RESTORE.with(|queue| queue.borrow().is_empty()) { KillTimer(hwnd, RESIDENT_RESTORE_TIMER); }
                return 0;
            }
            APP_TRAY => {
                match lparam as u32 {
                    WM_LBUTTONUP | WM_LBUTTONDBLCLK => { SendMessageW(hwnd, APP_RESIDENT_OPEN, 0, 0); }
                    WM_RBUTTONUP | WM_CONTEXTMENU => {
                        let menu = CreatePopupMenu();
                        if !menu.is_null() {
                            AppendMenuW(menu, MF_STRING, 1, wide("Open all windows").as_ptr());
                            AppendMenuW(menu, MF_STRING, 2, wide("Close all windows").as_ptr());
                            AppendMenuW(menu, MF_STRING, 4, wide("Open new window").as_ptr());
                            AppendMenuW(menu, MF_SEPARATOR, 0, ptr::null());
                            AppendMenuW(menu, MF_STRING, 3, wide("Exit NR").as_ptr());
                            if let Err(error) = menu_icons::apply_tray(menu) { alert(hwnd, error); }
                            let mut point = std::mem::zeroed();
                            if GetCursorPos(&mut point) != 0 {
                                SetForegroundWindow(hwnd);
                                let command = TrackPopupMenu(menu, TPM_RETURNCMD | TPM_RIGHTBUTTON, point.x, point.y, 0, hwnd, ptr::null());
                                let request = match command { 1 => APP_RESIDENT_OPEN, 2 => APP_RESIDENT_CLOSE, 3 => APP_RESIDENT_EXIT, 4 => APP_RESIDENT_NEW_WINDOW, _ => 0 };
                                if request != 0 { SendMessageW(hwnd, request, 0, 0); }
                                PostMessageW(hwnd, WM_NULL, 0, 0);
                            }
                            DestroyMenu(menu);
                        }
                    }
                    _ => {}
                }
                return 0;
            }
            WM_QUERYENDSESSION => {
                let mut windows = ThreadWindowList::default();
                EnumThreadWindows(GetCurrentThreadId(), Some(collect_thread_windows), &mut windows as *mut _ as LPARAM);
                for editor in windows.editors {
                    let state = data(editor);
                    if !state.is_null() && !persist_edit(editor, state) { return 0; }
                }
                return 1;
            }
            WM_DESTROY => {
                KillTimer(hwnd, RESIDENT_RESTORE_TIMER);
                RESIDENT_RESTORE.with(|queue| queue.borrow_mut().clear());
                RESIDENT_EDITOR.with(|editor| *editor.borrow_mut() = None);
                if TRAY_ACTIVE.with(Cell::get) { tray_icon(hwnd, false); TRAY_ACTIVE.with(|active| active.set(false)); }
                RESIDENT_HOST.with(|host| host.set(ptr::null_mut()));
                return 0;
            }
            _ => {}
        }
        DefWindowProcW(hwnd, message, wparam, lparam)
    }
}

#[derive(Default)]
struct ThreadWindowList { editors: Vec<HWND>, other_visible: bool, modal: HWND }

unsafe extern "system" fn collect_thread_windows(hwnd: HWND, parameter: LPARAM) -> i32 {
    unsafe {
        let mut class = [0u16; 64];
        let length = GetClassNameW(hwnd, class.as_mut_ptr(), class.len() as i32).max(0) as usize;
        let list = &mut *(parameter as *mut ThreadWindowList);
        let class = String::from_utf16_lossy(&class[..length]);
        if class == "RustNotepadWindow" { list.editors.push(hwnd); }
        else if IsWindowVisible(hwnd) != 0 && class != "RustNotepadMarkdownPreview" && !class.eq_ignore_ascii_case("tooltips_class32") {
            list.other_visible = true;
            if class == "#32770" { list.modal = hwnd; }
        }
        1
    }
}

fn session_identity(database: &std::path::Path) -> Result<String, String> {
    let parent = database.parent().ok_or("Session path has no parent directory")?;
    std::fs::create_dir_all(parent).map_err(|error| error.to_string())?;
    let absolute = if database.exists() { std::fs::canonicalize(database) } else {
        std::fs::canonicalize(parent).map(|parent| parent.join(database.file_name().unwrap_or_default()))
    }.map_err(|error| format!("Could not resolve the session path: {error}"))?;
    let identity = absolute.to_str().ok_or("The session path cannot be represented as Unicode for resident-session identification.")?;
    Ok(format!("NR session: {identity}"))
}

unsafe fn forward_to_resident(identity: &str) -> Result<(), String> {
    unsafe {
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
        loop {
            let host = FindWindowW(wide("RustNotepadResident").as_ptr(), wide(identity).as_ptr());
            if !host.is_null() {
                let mut result = 0usize;
                if SendMessageTimeoutW(host, APP_RESIDENT_OPEN, 0, 0, SMTO_ABORTIFHUNG, 5000, &mut result) != 0 {
                    if result == 1 { return Ok(()); }
                    if result == 2 { return Err("Finish or close the open NR dialog before reopening its windows.".into()); }
                }
                return Err("Could not confirm that the running NR session accepted the request to open its windows.".into());
            }
            if std::time::Instant::now() >= deadline {
                return Err("NR is already running with a different session path, or its resident host did not start.".into());
            }
            std::thread::sleep(std::time::Duration::from_millis(100));
        }
    }
}

fn main() {
    if let Err(error) = run() {
        unsafe {
            alert(ptr::null_mut(), &error);
        }
        std::process::exit(1);
    }
}
fn run() -> Result<(), String> {
    let database = configured_session_path()?;
    let identity = session_identity(&database)?;
    unsafe {
        let mutex_name = wide("Local\\RustNotepadSessionOwner");
        let mutex = CreateMutexW(ptr::null(), 0, mutex_name.as_ptr());
        if mutex.is_null() {
            return Err("Could not acquire the session lock.".into());
        }
        if GetLastError() == ERROR_ALREADY_EXISTS {
            CloseHandle(mutex);
            return forward_to_resident(&identity);
        }
        let lock = match session_lock::acquire(&database) {
            Ok(lock) => lock,
            Err(error) => { CloseHandle(mutex); return Err(format!("Could not exclusively open the NR session. Another Windows session may already be using it: {error}")); }
        };
        let result = run_locked(&database, &identity);
        drop(lock);
        CloseHandle(mutex);
        result
    }
}

unsafe fn recovery_question(message: &str) -> i32 {
    unsafe { MessageBoxW(ptr::null_mut(), wide(message).as_ptr(), wide("NR session recovery").as_ptr(), MB_YESNOCANCEL | MB_ICONWARNING) }
}

fn recovery_timestamp(seconds: u64) -> String {
    let Some(ticks) = seconds.checked_mul(10_000_000).and_then(|value| value.checked_add(116_444_736_000_000_000)) else {
        return format!("{seconds} seconds since 1970 UTC");
    };
    let filetime = windows_sys::Win32::Foundation::FILETIME { dwLowDateTime: ticks as u32, dwHighDateTime: (ticks >> 32) as u32 };
    let mut time: windows_sys::Win32::Foundation::SYSTEMTIME = unsafe { std::mem::zeroed() };
    if unsafe { windows_sys::Win32::System::Time::FileTimeToSystemTime(&filetime, &mut time) } == 0 {
        return format!("{seconds} seconds since 1970 UTC");
    }
    format!("{:04}-{:02}-{:02} {:02}:{:02}:{:02} UTC", time.wYear, time.wMonth, time.wDay, time.wHour, time.wMinute, time.wSecond)
}

unsafe fn recover_session(database: &std::path::Path, reason: &str, evidence: &session_recovery::PreflightEvidence) -> Result<(), String> {
    unsafe {
        let scan = match session_backup::scan(database) {
            Ok(scan) => scan,
            Err(error) => {
                alert(ptr::null_mut(), &format!("Could not inspect NR recovery points: {error}. You can still review the Microsoft Notepad recovery option."));
                session_backup::SnapshotScan::default()
            }
        };
        let invalid_count = scan.failures.len();
        let usable = scan.snapshots;
        for (index, snapshot) in usable.iter().enumerate() {
            let name = snapshot.path.file_name().unwrap_or_default().to_string_lossy();
            let message = format!("{reason}\n\nNR recovery point {} of {}:\n{}\n{}\n{} windows, {} tabs, {} unsaved tabs.\n\nYes: restore this point. No: review the next option. Cancel: leave all files unchanged.\n\nOlder recovery points may contain tabs you later closed. {} invalid or unreadable recovery points were skipped.",
                index + 1, usable.len(), recovery_timestamp(snapshot.timestamp), name, snapshot.windows, snapshot.tabs, snapshot.dirty_tabs, invalid_count);
            match recovery_question(&message) {
                IDYES => {
                    let evidence = session_recovery::recover_with_evidence(database, Some(snapshot), Some(evidence), |_| Ok(())).map_err(|error| format!("Could not restore the NR recovery point: {error}"))?;
                    MessageBoxW(ptr::null_mut(), wide(&format!("NR restored the selected recovery point. Original session files, if present, are preserved at:\n{}", evidence.display())).as_ptr(), wide("NR session recovery").as_ptr(), MB_OK | MB_ICONINFORMATION);
                    return Ok(());
                }
                IDNO => {}
                _ => return Err("Session recovery was cancelled; no session was replaced.".into()),
            }
        }
        let message = format!("{reason}\n\nNo NR recovery point was selected. Would you like to recover candidates from the Microsoft Notepad cache?\n\nThese are read-only, best-effort copies. They may be old, incomplete or duplicated, and cannot recover NR-only or newer edits.\n\nYes: import available candidates. No: review the empty-session option. Cancel: leave files unchanged.");
        match recovery_question(&message) {
            IDYES => {
                let local = notepad_local_state()?;
                let backups = match std::env::var_os("NR_NOTEPAD_BACKUPS") {
                    Some(path) => PathBuf::from(path),
                    None => PathBuf::from(std::env::var_os("APPDATA").ok_or("APPDATA is unavailable")?).join("NotepadManager/Backups"),
                };
                let source = session::scan_with_backups(&local, &backups);
                let mut result = String::new();
                let evidence = session_recovery::recover_with_evidence(database, None, Some(evidence), |editor| {
                    let mut count = 0usize;
                    let mut issues = Vec::new();
                    match source {
                        Ok(ref snapshot) => {
                            let report = import::import(editor, snapshot);
                            count += report.tabs_imported;
                            issues.extend(report.issues.into_iter().map(|issue| issue.message));
                        }
                        Err(ref error) => issues.push(format!("Could not scan the Notepad session: {error}")),
                    }
                    match temporary_recovery::import(editor, &local) {
                        Ok(report) => { count += report.tabs_imported; issues.extend(report.issues.into_iter().map(|issue| issue.message)); }
                        Err(error) => issues.push(format!("Could not scan temporary Notepad candidates: {error}")),
                    }
                    if count == 0 { return Err(std::io::Error::other(format!("No Notepad candidates could be imported. {}", issues.first().cloned().unwrap_or_default()))); }
                    result = format!("Imported {count} candidate tabs. {} issues were reported. {}", issues.len(), issues.first().cloned().unwrap_or_default());
                    Ok(())
                }).map_err(|error| format!("Could not recover Notepad candidates: {error}"))?;
                MessageBoxW(ptr::null_mut(), wide(&format!("{result}\n\nOriginal session files, if present, are preserved at:\n{}", evidence.display())).as_ptr(), wide("NR session recovery").as_ptr(), MB_OK | MB_ICONINFORMATION);
                Ok(())
            }
            IDNO => {
                match recovery_question("Start a new empty NR session? Original session files, if present, will be preserved separately.\n\nYes: start an empty session. No or Cancel: leave the session unchanged.") {
                    IDYES => { session_recovery::recover_with_evidence(database, None, Some(evidence), |_| Ok(())).map_err(|error| format!("Could not create an empty recovery session: {error}"))?; Ok(()) }
                    _ => Err("Session recovery was cancelled; no session was replaced.".into()),
                }
            }
            _ => Err("Session recovery was cancelled; no session was replaced.".into()),
        }
    }
}

unsafe fn open_session(database: &std::path::Path) -> Result<Editor, String> {
    use session_recovery::Health;
    if session_recovery::pending_directory(database).exists() {
        session_recovery::resume(database).map_err(|error| format!("Could not finish an interrupted session recovery: {error}"))?;
    }
    let evidence = session_recovery::capture_preflight(database).map_err(|error| format!("Could not preserve session recovery evidence: {error}"))?;
    let health = session_recovery::diagnose_preflight(&evidence).map_err(|error| format!("Could not inspect the session database: {error}"))?;
    let reason = match health {
        Health::Missing if session_recovery::initialized_marker(database).exists() || session_backup::directory(database).exists() || ["-wal", "-shm", "-journal"].iter().any(|suffix| {
            let mut path = database.as_os_str().to_os_string(); path.push(suffix); std::path::Path::new(&path).exists()
        }) => Some("The NR session database is missing.".to_owned()),
        Health::Missing => None,
        Health::Damaged(reason) => Some(format!("The NR session database is damaged: {reason}")),
        Health::NewerVersion(_) => return Err("This session was created by a newer version of NR. Update NR before opening it.".into()),
        Health::Healthy => None,
    };
    if let Some(reason) = reason { unsafe { recover_session(database, &reason, &evidence)?; } }
    let editor = match Editor::open(database) {
        Ok(editor) => Ok(editor),
        Err(rust_notepad::editor::EditorError::Store(rust_notepad::workspace::StoreError::Invalid(reason))) if reason != "session database was created by a newer version" => {
            unsafe { recover_session(database, &format!("The NR session cannot be loaded: {reason}"), &evidence)?; }
            Editor::open(database).map_err(|error| error.to_string())
        }
        Err(error) => Err(error.to_string()),
    }?;
    session_recovery::mark_initialized(database).map_err(|error| format!("Could not mark the initialized NR session: {error}"))?;
    Ok(editor)
}

unsafe fn run_locked(database: &std::path::Path, identity: &str) -> Result<(), String> {
    struct ComApartment;
    impl Drop for ComApartment {
        fn drop(&mut self) { unsafe { windows::Win32::System::Com::CoUninitialize(); } }
    }
    unsafe { windows::Win32::System::Com::CoInitializeEx(None, windows::Win32::System::Com::COINIT_APARTMENTTHREADED) }
        .ok().map_err(|error| format!("Could not initialize Windows accessibility: {error}"))?;
    let _apartment = ComApartment;
    let parent = database
        .parent()
        .ok_or("Session path has no parent directory")?;
    std::fs::create_dir_all(parent).map_err(|error| error.to_string())?;
    let editor = Rc::new(RefCell::new(unsafe { open_session(database)? }));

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
        if Scintilla_RegisterClasses(instance) == 0 { return Err("Could not initialize the text editor.".into()); }
        let app_icon = LoadIconW(instance, 1usize as _);
        if app_icon.is_null() { return Err("Could not load the NR application icon.".into()); }
        let class = wide("RustNotepadWindow");
        let mut wc: WNDCLASSW = std::mem::zeroed();
        wc.lpfnWndProc = Some(window_proc);
        wc.hInstance = instance;
        wc.hIcon = app_icon;
        wc.hCursor = LoadCursorW(ptr::null_mut(), IDC_ARROW);
        wc.hbrBackground = (COLOR_WINDOW + 1) as _;
        wc.lpszClassName = class.as_ptr();
        if RegisterClassW(&wc) == 0 {
            return Err("Could not register the NR window class.".into());
        }
        let resident_class = wide("RustNotepadResident");
        let mut resident_wc: WNDCLASSW = std::mem::zeroed();
        resident_wc.lpfnWndProc = Some(resident_proc);
        resident_wc.hInstance = instance;
        resident_wc.hIcon = app_icon;
        resident_wc.lpszClassName = resident_class.as_ptr();
        if RegisterClassW(&resident_wc) == 0 { return Err("Could not register the NR resident host.".into()); }
        let taskbar_message = RegisterWindowMessageW(wide("TaskbarCreated").as_ptr());
        if taskbar_message == 0 { return Err("Could not register the Windows taskbar notification.".into()); }
        let _ = TASKBAR_CREATED.set(taskbar_message);
        let taskbar_button_message = RegisterWindowMessageW(wide("TaskbarButtonCreated").as_ptr());
        if taskbar_button_message == 0 { return Err("Could not register the taskbar button notification.".into()); }
        let _ = TASKBAR_BUTTON_CREATED.set(taskbar_button_message);
        let host = CreateWindowExW(0, resident_class.as_ptr(), wide(identity).as_ptr(), WS_OVERLAPPED, 0, 0, 0, 0,
            ptr::null_mut(), ptr::null_mut(), instance, ptr::null());
        if host.is_null() { return Err("Could not create the NR resident host.".into()); }
        RESIDENT_HOST.with(|value| value.set(host));
        RESIDENT_EDITOR.with(|value| *value.borrow_mut() = Some(editor.clone()));
        let report_class = wide("RustNotepadImportReport");
        let mut report_wc: WNDCLASSW = std::mem::zeroed();
        report_wc.lpfnWndProc = Some(report_proc);
        report_wc.hInstance = instance;
        report_wc.hIcon = app_icon;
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
        search_wc.hIcon = app_icon;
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
        goto_wc.hIcon = app_icon;
        goto_wc.hCursor = LoadCursorW(ptr::null_mut(), IDC_ARROW);
        goto_wc.hbrBackground = (COLOR_WINDOW + 1) as _;
        goto_wc.lpszClassName = goto_class.as_ptr();
        if RegisterClassW(&goto_wc) == 0 { return Err("Could not register the Go To window.".into()); }
        let link_class = wide("RustNotepadLink");
        let mut link_wc: WNDCLASSW = std::mem::zeroed();
        link_wc.lpfnWndProc = Some(link_proc);
        link_wc.hInstance = instance;
        link_wc.hIcon = app_icon;
        link_wc.hCursor = LoadCursorW(ptr::null_mut(), IDC_ARROW);
        link_wc.hbrBackground = (COLOR_WINDOW + 1) as _;
        link_wc.lpszClassName = link_class.as_ptr();
        if RegisterClassW(&link_wc) == 0 { return Err("Could not register the Link window.".into()); }
        let table_class = wide("RustNotepadTable");
        let mut table_wc: WNDCLASSW = std::mem::zeroed();
        table_wc.lpfnWndProc = Some(table_proc);
        table_wc.hInstance = instance;
        table_wc.hIcon = app_icon;
        table_wc.hCursor = LoadCursorW(ptr::null_mut(), IDC_ARROW);
        table_wc.hbrBackground = (COLOR_WINDOW + 1) as _;
        table_wc.lpszClassName = table_class.as_ptr();
        if RegisterClassW(&table_wc) == 0 { return Err("Could not register the Table window.".into()); }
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
            ACCEL { fVirt: FVIRTKEY | FCONTROL, key: b'B' as u16, cmd: FORMAT_BOLD_ID as u16 },
            ACCEL { fVirt: FVIRTKEY | FCONTROL, key: b'I' as u16, cmd: FORMAT_ITALIC_ID as u16 },
            ACCEL { fVirt: FVIRTKEY | FCONTROL | FSHIFT, key: b'X' as u16, cmd: FORMAT_STRIKE_ID as u16 },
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
        let resident = editor.borrow().resident_enabled().map_err(|error| error.to_string())?;
        RESIDENT_PREFERENCE.with(|value| value.set(resident));
        if resident {
            let added = tray_icon(host, true);
            TRAY_ACTIVE.with(|value| value.set(added));
            if !added { alert(ptr::null_mut(), "NR could not create its notification icon. Closing the last editor will exit NR until the icon is available."); }
        }
        let backup_worker = session_backup::BackupWorker::start(database.to_path_buf())
            .map_err(|error| format!("Could not start session backups: {error}"))?;
        let backup_timer = SetTimer(ptr::null_mut(), 0, 1000, None);
        if backup_timer == 0 {
            for report in backup_worker.shutdown() {
                if let Err(error) = report { alert(ptr::null_mut(), &error); }
            }
            return Err("Could not monitor session backups.".into());
        }
        let mut last_backup_error: Option<String> = None;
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
            if message.hwnd == host && message.message == APP_RESIDENT_EXECUTE && message.wParam as u32 == APP_RESIDENT_NEW_WINDOW {
                let result = editor.borrow_mut().new_window().map(|window| window.id.clone());
                match result {
                    Ok(id) => if let Err(error) = create_window(editor.clone(), id) { alert(ptr::null_mut(), &error); },
                    Err(error) => alert(ptr::null_mut(), &error.to_string()),
                }
                continue;
            }
            if message.hwnd == host && message.message == APP_RESIDENT_EXECUTE && matches!(message.wParam as u32, APP_RESIDENT_OPEN | APP_RESIDENT_ICON_LOST) {
                let icon_lost = message.wParam as u32 == APP_RESIDENT_ICON_LOST;
                if icon_lost && TRAY_ACTIVE.with(Cell::get) && tray_available(host) { continue; }
                if editor.borrow().windows().is_empty() {
                    if let Err(error) = editor.borrow_mut().new_window() { alert(ptr::null_mut(), &error.to_string()); continue; }
                }
                let ids: Vec<_> = editor.borrow().windows().iter().map(|window| window.id.clone()).collect();
                pending = ids.into_iter().filter(|id| editor_window(id).is_null()).collect();
                if WINDOWS.with(Cell::get) == 0 {
                    if let Some(id) = pending.pop_front() {
                        if let Err(error) = create_window(editor.clone(), id) { alert(ptr::null_mut(), &error); }
                    }
                } else {
                    let existing: Vec<_> = editor.borrow().windows().iter().map(|window| editor_window(&window.id)).filter(|window| !window.is_null()).collect();
                    for hwnd in &existing {
                        if IsIconic(*hwnd) != 0 || IsWindowVisible(*hwnd) == 0 { ShowWindow(*hwnd, SW_SHOWNOACTIVATE); }
                    }
                    if let Some(hwnd) = existing.first() { SetForegroundWindow(*hwnd); }
                }
                if restore_timer == 0 && !pending.is_empty() {
                    restore_timer = SetTimer(ptr::null_mut(), 0, 1, None);
                    if restore_timer == 0 {
                        for id in pending.drain(..) {
                            if let Err(error) = create_window_with_activation(editor.clone(), id, false) { alert(ptr::null_mut(), &error); }
                        }
                    }
                }
                if icon_lost { alert(ptr::null_mut(), "NR lost its notification icon. Its editor windows are available; closing the last window will exit NR until the icon is restored."); }
                continue;
            }
            if message.hwnd == host && message.message == APP_RESIDENT_EXECUTE && matches!(message.wParam as u32, APP_RESIDENT_CLOSE | APP_RESIDENT_EXIT) {
                let action = message.wParam as u32;
                if action == APP_RESIDENT_CLOSE && (!TRAY_ACTIVE.with(Cell::get) || !tray_available(host)) {
                    TRAY_ACTIVE.with(|active| active.set(false));
                    alert(ptr::null_mut(), "The NR notification icon is unavailable, so windows cannot be closed together while NR remains resident.");
                    continue;
                }
                let mut windows = ThreadWindowList::default();
                EnumThreadWindows(GetCurrentThreadId(), Some(collect_thread_windows), &mut windows as *mut _ as LPARAM);
                if windows.other_visible {
                    alert(ptr::null_mut(), "Finish or close the open NR dialog before closing all windows or exiting.");
                    continue;
                }
                KillTimer(host, RESIDENT_RESTORE_TIMER);
                RESIDENT_RESTORE.with(|queue| queue.borrow_mut().clear());
                if restore_timer != 0 { KillTimer(ptr::null_mut(), restore_timer); restore_timer = 0; }
                pending.clear();
                for hwnd in windows.editors {
                    SendMessageW(hwnd, WM_CLOSE, 0, 0);
                    if IsWindow(hwnd) != 0 { break; }
                }
                if action == APP_RESIDENT_EXIT && WINDOWS.with(Cell::get) == 0 {
                    DestroyWindow(host);
                    PostQuitMessage(0);
                }
                continue;
            }
            if message.hwnd.is_null() && message.message == WM_TIMER && message.wParam == backup_timer {
                while let Some(report) = backup_worker.try_report() {
                    match report {
                        Ok(_) => last_backup_error = None,
                        Err(error) if last_backup_error.as_ref() != Some(&error) => {
                            alert(ptr::null_mut(), &error);
                            last_backup_error = Some(error);
                        }
                        Err(_) => {}
                    }
                }
                if TRAY_ACTIVE.with(Cell::get) && !tray_available(host) {
                    TRAY_ACTIVE.with(|active| active.set(false));
                    PostMessageW(host, APP_RESIDENT_EXECUTE, APP_RESIDENT_ICON_LOST as usize, 0);
                }
                continue;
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
                if length > 0 && matches!(String::from_utf16_lossy(&class[..length as usize]).as_str(), "RustNotepadTabSearch" | "RustNotepadGoTo" | "RustNotepadLink" | "RustNotepadTable" | "RustNotepadSpelling" | "RustNotepadPrintFields" | "RustNotepadPrintProgress" | "RustNotepadRecentFiles") {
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
        KillTimer(ptr::null_mut(), backup_timer);
        for report in backup_worker.shutdown() {
            if let Err(error) = report {
                if last_backup_error.as_ref() != Some(&error) { alert(ptr::null_mut(), &error); }
            }
        }
        DestroyAcceleratorTable(accelerator);
        if !RESIDENT_HOST.with(Cell::get).is_null() { DestroyWindow(host); }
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
        tab_list: ptr::null_mut(),
        format_tip: ptr::null_mut(),
        format_tip_text: Vec::new(),
        format_hover: Cell::new(None),
        format_visible: Cell::new(7),
        format_gap: Cell::new(-1),
        format_padding: Cell::new(14),
        format_lead: Cell::new(0),
        format_view_menu: ptr::null_mut(),
        format_menu_active: Cell::new(false),
        format_layout_busy: Cell::new(false),
        format_ignore_release: Cell::new(false),
        status: ptr::null_mut(),
        font: ptr::null_mut(),
        zoom_percent: Cell::new(100),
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
        link_dialog: ptr::null_mut(),
        table_dialog: ptr::null_mut(),
        spelling: ptr::null_mut(),
        auto_spelling: RefCell::new(auto_spelling::AutoSpelling::new()),
        spell_tip: RefCell::new(spell_tip::SpellTip::new()),
        visible_spelling: RefCell::new(visible_spelling::VisibleSpelling::new()),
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
        ime_composing: Cell::new(false),
        return_key_down: Cell::new(false),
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

        taskbar::register(hwnd, activate);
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
        AppendMenuW(settings, MF_SEPARATOR, 0, ptr::null());
        AppendMenuW(settings, MF_STRING, CMD_RESIDENT, wide("Keep NR in the notification area").as_ptr());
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
        if let Err(error) = format_menu::append(menu) { alert(hwnd, error); return false; }
        if let Err(error) = menu_icons::apply(menu) { alert(hwnd, error); }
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
        (*state).tab_list = CreateWindowExW(0, wide("BUTTON").as_ptr(), wide("Tabs ▾").as_ptr(),
            WS_CHILD | WS_VISIBLE | WS_TABSTOP | BS_PUSHBUTTON as u32,
            0, 0, 72, 28, hwnd, TAB_LIST_ID as _, instance, ptr::null());
        let word_wrap = {
            let editor = (*state).editor.borrow();
            editor.windows().iter().find(|window| window.id == (*state).id)
                .map(|window| window.word_wrap).unwrap_or(false)
        };
        (*state).edit = CreateWindowExW(
            WS_EX_CLIENTEDGE,
            wide("Scintilla").as_ptr(),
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
        if (*state).edit.is_null() || (*state).tabs.is_null() || (*state).tab_list.is_null() || (*state).status.is_null()
        {
            return false;
        }
        if let Err(error) = scintilla_compat::initialize((*state).edit) { alert(hwnd, error); return false; }
        SendMessageW((*state).edit, 2264, 500, 0); // SCI_SETMOUSEDWELLTIME
        SendMessageW((*state).edit, 2268, usize::from(word_wrap), 0); // SCI_SETWRAPMODE
        SendMessageW((*state).tab_list, WM_SETFONT, GetStockObject(DEFAULT_GUI_FONT) as usize, 1);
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
        layout(hwnd, state);
        render(hwnd, state);

        (*state).loading.set(false);
        update_status(state);
        true
    }
}
unsafe fn layout(hwnd: HWND, state: *mut WindowData) {
    unsafe {
        let mut rect = std::mem::zeroed();
        GetClientRect(hwnd, &mut rect);
        format_menu::adjust(hwnd, state, rect.right);
        GetClientRect(hwnd, &mut rect);
        let visible = (*state).editor.borrow().status_visible();
        let status_height = if visible { 24 } else { 0 };
        let button_width = rect.right.clamp(0, 72);
        MoveWindow((*state).tabs, 0, 0, (rect.right - button_width).max(0), 28, 1);
        MoveWindow((*state).tab_list, (rect.right - button_width).max(0), 0, button_width, 28, 1);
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
        spell_tip::cancel(hwnd, state);
        auto_spelling::before_render(state);
        let previous_text = read_edit((*state).edit).ok();
        let previous_selection = edit_selection((*state).edit);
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
        let line_mode = match text.bytes().position(|byte| byte == b'\r' || byte == b'\n') {
            Some(pos) if text.as_bytes()[pos] == b'\r' && text.as_bytes().get(pos + 1) == Some(&b'\n') => 0,
            Some(pos) if text.as_bytes()[pos] == b'\r' => 1,
            Some(_) => 2,
            None => 0,
        };
        SendMessageW((*state).edit, 2031, line_mode, 0); // SCI_SETEOLMODE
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
        auto_spelling::after_render(state, exact);
        SendMessageW((*state).edit, EM_SETREADONLY, (!exact) as usize, 0);
        SetWindowTextW(hwnd, wide(&format!("{} - NR", titles[active])).as_ptr());
        (*state).loading.set(was_loading);
        if exact && !was_loading { visible_spelling::schedule(hwnd, state); }
        if exact && previous_text.as_deref() != Some(text.as_str()) {
            windows_sys::Win32::UI::Accessibility::NotifyWinEvent(0x800e, (*state).edit, -4, 0);
        }
        if exact && previous_selection != edit_selection((*state).edit) {
            windows_sys::Win32::UI::Accessibility::NotifyWinEvent(0x8014, (*state).edit, -4, 0);
        }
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
        let zoom = format!("{}%", (*state).zoom_percent.get());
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
        if (*state).ime_composing.get() { return false; }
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
        let size_bytes = text.len();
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
            update_search_tab_size(&(*state).id, &tab_id, size_bytes);
        }
        true
    }
}

unsafe fn select_window_tab(hwnd: HWND, state: *mut WindowData, tab_id: &str) -> bool {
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
        true
    }
}

unsafe fn activate_tab(hwnd: HWND, state: *mut WindowData, tab_id: &str) -> bool {
    unsafe {
        if !select_window_tab(hwnd, state, tab_id) { return false; }
        SetFocus((*state).edit);
        true
    }
}

unsafe fn show_window_tabs(hwnd: HWND, state: *mut WindowData) {
    unsafe {
        let (tabs, active) = {
            let editor = (*state).editor.borrow();
            let Some(window) = editor.windows().iter().find(|window| window.id == (*state).id) else { return; };
            (window.tabs.iter().map(|tab| (tab.id.clone(), tab_title(tab))).collect::<Vec<_>>(), window.active_tab)
        };
        if tabs.is_empty() { return; }
        let menu = CreatePopupMenu();
        if menu.is_null() { alert(hwnd, "Could not open the tab list."); return; }
        let mut populated = true;
        for (index, (_, title)) in tabs.iter().enumerate() {
            let text = title.replace('&', "&&");
            if AppendMenuW(menu, MF_STRING | if index == active { MF_CHECKED } else { MF_UNCHECKED }, index + 1, wide(&text).as_ptr()) == 0 {
                populated = false;
                break;
            }
        }
        if !populated {
            DestroyMenu(menu);
            alert(hwnd, "Could not build the tab list.");
            return;
        }
        let mut bounds = std::mem::zeroed();
        if GetWindowRect((*state).tab_list, &mut bounds) == 0 {
            DestroyMenu(menu);
            alert(hwnd, "Could not position the tab list.");
            return;
        }
        let selected = TrackPopupMenu(menu, TPM_RETURNCMD | TPM_RIGHTALIGN | TPM_LEFTBUTTON,
            bounds.right, bounds.bottom, 0, hwnd, ptr::null());
        DestroyMenu(menu);
        if selected > 0 && IsWindow(hwnd) != 0 && data(hwnd) == state {
            if let Some((tab_id, _)) = tabs.get(selected as usize - 1) { activate_tab(hwnd, state, tab_id); }
        }
    }
}

unsafe fn edit_selection(edit: HWND) -> (u32, u32) {
    unsafe {
        let mut start = 0u32;
        let mut end = 0u32;
        SendMessageW(edit, EM_GETSEL, &mut start as *mut _ as usize, &mut end as *mut _ as isize);
        (start, end)
    }
}

unsafe fn set_word_wrap(hwnd: HWND, state: *mut WindowData, enabled: bool) -> Result<(), String> {
    unsafe {
        if !(*state).display_safe.get() { return Err("This tab cannot be displayed safely enough to change wrapping.".into()); }
        let edit = (*state).edit;
        let selection = edit_selection(edit);
        let anchor = SendMessageW(edit, 2023, 4, 2); // SCI_POSITIONFROMPOINTCLOSE
        let previous = SendMessageW(edit, 2269, 0, 0); // SCI_GETWRAPMODE
        SendMessageW(edit, 2268, usize::from(enabled), 0); // SCI_SETWRAPMODE
        if SendMessageW(edit, 2269, 0, 0) != isize::from(enabled) {
            return Err("Could not change text wrapping.".into());
        }
        if let Err(error) = (*state).editor.borrow_mut().set_word_wrap(&(*state).id, enabled) {
            SendMessageW(edit, 2268, previous as usize, 0);
            return Err(error.to_string());
        }
        if anchor >= 0 {
            let y = SendMessageW(edit, 2165, 0, anchor); // SCI_POINTYFROMPOSITION
            let height = SendMessageW(edit, 2279, 0, 0); // SCI_TEXTHEIGHT
            if height > 0 { SendMessageW(edit, 2168, 0, y.div_euclid(height)); } // SCI_LINESCROLL
        }
        (*state).history_selection.set(selection);
        SetFocus(edit);
        update_status(state);
        let _ = hwnd;
        Ok(())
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

unsafe fn format_inline(hwnd: HWND, state: *mut WindowData, style: rust_notepad::markdown_edit::InlineStyle) -> Result<(), String> {
    unsafe {
        if (*state).ime_composing.get() { return Err("Finish composing text before applying formatting.".into()); }
        if !(*state).display_safe.get() || !persist_edit(hwnd, state) { return Err("The current tab cannot be edited safely.".into()); }
        let edit = (*state).edit;
        let original = read_edit(edit).map_err(str::to_owned)?;
        let plan = rust_notepad::markdown_edit::inline(&original, edit_selection(edit), style).map_err(str::to_owned)?;
        apply_markdown_source_edit(hwnd, state, &original, plan)
    }
}

unsafe fn apply_markdown_source_edit(hwnd: HWND, state: *mut WindowData, original: &str, plan: rust_notepad::markdown_edit::SourceEdit) -> Result<(), String> {
    unsafe {
        let edit = (*state).edit;
        let mut units: Vec<u16> = original.encode_utf16().collect();
        let (start, end) = (plan.range.0 as usize, plan.range.1 as usize);
        if start > end || end > units.len() { return Err("The formatting range is invalid.".into()); }
        units.splice(start..end, plan.replacement.encode_utf16());
        let expected = String::from_utf16(&units).map_err(|_| "The selection splits a Unicode character.")?;
        replace_verified(hwnd, state, (start, end), &plan.replacement, &expected, original)?;
        SendMessageW(edit, EM_SETSEL, plan.selection.0 as usize, plan.selection.1 as isize);
        SendMessageW(edit, EM_SCROLLCARET, 0, 0);
        update_history_selection(state);
        if !persist_edit(hwnd, state) { return Err("The formatted selection could not be saved in the NR session.".into()); }
        SetFocus(edit);
        Ok(())
    }
}

unsafe fn format_heading_menu(hwnd: HWND, state: *mut WindowData) {
    unsafe {
        let menu = CreatePopupMenu();
        if menu.is_null() { alert(hwnd, "Could not open heading options."); return; }
        for (index, label) in ["Normal text", "Heading 1", "Heading 2", "Heading 3", "Heading 4", "Heading 5", "Heading 6"].into_iter().enumerate() {
            if AppendMenuW(menu, MF_STRING, index + 1, wide(label).as_ptr()) == 0 {
                DestroyMenu(menu); alert(hwnd, "Could not create heading options."); return;
            }
        }
        if let Err(error) = menu_icons::apply_symbols(menu, &[0xE8A5, 0xE8D2, 0xE8D2, 0xE8D2, 0xE8D2, 0xE8D2, 0xE8D2]) { DestroyMenu(menu); alert(hwnd, error); return; }
        let Some(rect) = format_menu::anchor_rect(hwnd, FORMAT_HEADING_ID) else { DestroyMenu(menu); alert(hwnd, "Could not position heading options."); return; };
        let choice = TrackPopupMenu(menu, TPM_RETURNCMD | TPM_LEFTBUTTON, rect.left, rect.bottom, 0, hwnd, ptr::null());
        DestroyMenu(menu);
        if choice == 0 || IsWindow(hwnd) == 0 || data(hwnd) != state { return; }
        let result = (|| -> Result<(), String> {
            if (*state).ime_composing.get() { return Err("Finish composing text before applying formatting.".into()); }
            if !(*state).display_safe.get() || !persist_edit(hwnd, state) { return Err("The current tab cannot be edited safely.".into()); }
            let original = read_edit((*state).edit).map_err(str::to_owned)?;
            let plan = rust_notepad::markdown_edit::heading(&original, edit_selection((*state).edit), (choice - 1) as u8).map_err(str::to_owned)?;
            apply_markdown_source_edit(hwnd, state, &original, plan)
        })();
        if let Err(error) = result { alert(hwnd, &error); SetFocus((*state).edit); }
    }
}

unsafe fn format_list_menu(hwnd: HWND, state: *mut WindowData) {
    unsafe {
        let menu = CreatePopupMenu();
        if menu.is_null() { alert(hwnd, "Could not open list options."); return; }
        for (index, label) in ["Bulleted list", "Numbered list", "Task list"].into_iter().enumerate() {
            if AppendMenuW(menu, MF_STRING, index + 1, wide(label).as_ptr()) == 0 {
                DestroyMenu(menu); alert(hwnd, "Could not create list options."); return;
            }
        }
        if let Err(error) = menu_icons::apply_symbols(menu, &[0xE8FD, 0xE8FD, 0xE73E]) { DestroyMenu(menu); alert(hwnd, error); return; }
        let Some(rect) = format_menu::anchor_rect(hwnd, FORMAT_LIST_ID) else { DestroyMenu(menu); alert(hwnd, "Could not position list options."); return; };
        let choice = TrackPopupMenu(menu, TPM_RETURNCMD | TPM_LEFTBUTTON, rect.left, rect.bottom, 0, hwnd, ptr::null());
        DestroyMenu(menu);
        if choice == 0 || IsWindow(hwnd) == 0 || data(hwnd) != state { return; }
        let style = match choice { 1 => rust_notepad::markdown_edit::ListStyle::Bulleted,
            2 => rust_notepad::markdown_edit::ListStyle::Numbered, 3 => rust_notepad::markdown_edit::ListStyle::Task, _ => return };
        let result = (|| -> Result<(), String> {
            if (*state).ime_composing.get() { return Err("Finish composing text before applying formatting.".into()); }
            if !(*state).display_safe.get() || !persist_edit(hwnd, state) { return Err("The current tab cannot be edited safely.".into()); }
            let original = read_edit((*state).edit).map_err(str::to_owned)?;
            let plan = rust_notepad::markdown_edit::list(&original, edit_selection((*state).edit), style).map_err(str::to_owned)?;
            apply_markdown_source_edit(hwnd, state, &original, plan)
        })();
        if let Err(error) = result { alert(hwnd, &error); SetFocus((*state).edit); }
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

struct LinkSnapshot { tab_id: String, source: String, selection: (u32, u32) }
const LINK_DESTINATION_ID: usize = 701;

unsafe fn open_link_dialog(owner: HWND, state: *mut WindowData) -> Result<(), String> {
    unsafe {
        if !(*state).link_dialog.is_null() { SetForegroundWindow((*state).link_dialog); return Ok(()); }
        if (*state).ime_composing.get() { return Err("Finish composing text before inserting a link.".into()); }
        if !(*state).display_safe.get() || !persist_edit(owner, state) { return Err("The current tab cannot be edited safely.".into()); }
        let selection = edit_selection((*state).edit);
        if selection.0 == selection.1 { return Err("Select the text to turn into a link.".into()); }
        let snapshot = Box::new(LinkSnapshot {
            tab_id: active_tab_id(state).ok_or("The current tab is no longer available.")?,
            source: read_edit((*state).edit).map_err(str::to_owned)?,
            selection,
        });
        let mut bounds = std::mem::zeroed();
        if GetWindowRect(owner, &mut bounds) == 0 { return Err("Could not locate the editor window.".into()); }
        let dialog = CreateWindowExW(WS_EX_DLGMODALFRAME | WS_EX_CONTROLPARENT,
            wide("RustNotepadLink").as_ptr(), wide("Insert link").as_ptr(),
            WS_CAPTION | WS_SYSMENU | WS_POPUP,
            bounds.left + ((bounds.right - bounds.left - 480) / 2).max(0),
            bounds.top + ((bounds.bottom - bounds.top - 150) / 2).max(0), 480, 150,
            owner, ptr::null_mut(), GetModuleHandleW(ptr::null()), ptr::null());
        if dialog.is_null() { return Err("Could not open the link dialog.".into()); }
        SetWindowLongPtrW(dialog, GWLP_USERDATA, Box::into_raw(snapshot) as isize);
        (*state).link_dialog = dialog;
        ShowWindow(dialog, SW_SHOW);
        SetFocus(GetDlgItem(dialog, LINK_DESTINATION_ID as i32));
        Ok(())
    }
}

unsafe extern "system" fn link_proc(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    unsafe {
        match msg {
            WM_CREATE => {
                let instance = GetModuleHandleW(ptr::null());
                let label = CreateWindowExW(0, wide("STATIC").as_ptr(), wide("Link destination:").as_ptr(), WS_CHILD | WS_VISIBLE,
                    16, 14, 430, 20, hwnd, ptr::null_mut(), instance, ptr::null());
                let input = CreateWindowExW(WS_EX_CLIENTEDGE, wide("EDIT").as_ptr(), ptr::null(),
                    WS_CHILD | WS_VISIBLE | WS_TABSTOP | ES_AUTOHSCROLL as u32, 16, 37, 432, 25,
                    hwnd, LINK_DESTINATION_ID as _, instance, ptr::null());
                let insert = CreateWindowExW(0, wide("BUTTON").as_ptr(), wide("Insert").as_ptr(),
                    WS_CHILD | WS_VISIBLE | WS_TABSTOP | BS_DEFPUSHBUTTON as u32, 272, 75, 84, 27,
                    hwnd, IDOK as _, instance, ptr::null());
                let cancel = CreateWindowExW(0, wide("BUTTON").as_ptr(), wide("Cancel").as_ptr(),
                    WS_CHILD | WS_VISIBLE | WS_TABSTOP, 364, 75, 84, 27, hwnd, IDCANCEL as _, instance, ptr::null());
                if [label, input, insert, cancel].iter().any(|item| item.is_null()) { return -1; }
                for item in [label, input, insert, cancel] { SendMessageW(item, WM_SETFONT, GetStockObject(DEFAULT_GUI_FONT) as usize, 1); }
                return 0;
            }
            WM_COMMAND if wparam & 0xffff == IDOK as usize => {
                let snapshot = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut LinkSnapshot;
                let owner = GetWindow(hwnd, GW_OWNER);
                let state = if owner.is_null() { ptr::null_mut() } else { data(owner) };
                if snapshot.is_null() || state.is_null() { return 0; }
                let input = GetDlgItem(hwnd, LINK_DESTINATION_ID as i32);
                let length = GetWindowTextLengthW(input);
                if !(1..=8192).contains(&length) { alert(hwnd, "Enter a link destination of up to 8192 characters."); return 0; }
                let mut buffer = vec![0u16; length as usize + 1];
                if GetWindowTextW(input, buffer.as_mut_ptr(), buffer.len() as i32) != length { alert(hwnd, "Could not read the link destination."); return 0; }
                let destination = match String::from_utf16(&buffer[..length as usize]) { Ok(value) => value, Err(_) => { alert(hwnd, "The link destination is not valid Unicode."); return 0; } };
                let unchanged = active_tab_id(state).as_deref() == Some((*snapshot).tab_id.as_str())
                    && read_edit((*state).edit).is_ok_and(|source| source == (*snapshot).source)
                    && edit_selection((*state).edit) == (*snapshot).selection && !(*state).ime_composing.get();
                if !unchanged { alert(hwnd, "The tab or selection changed. Close this dialog and select the text again."); return 0; }
                let result = rust_notepad::markdown_edit::link(&(*snapshot).source, (*snapshot).selection, &destination)
                    .map_err(str::to_owned).and_then(|plan| apply_markdown_source_edit(owner, state, &(*snapshot).source, plan));
                if let Err(error) = result { alert(hwnd, &error); return 0; }
                let edit = (*state).edit;
                DestroyWindow(hwnd);
                SetForegroundWindow(owner);
                SetFocus(edit);
                return 0;
            }
            WM_COMMAND if wparam & 0xffff == IDCANCEL as usize => { DestroyWindow(hwnd); return 0; }
            WM_CLOSE => { DestroyWindow(hwnd); return 0; }
            WM_NCDESTROY => {
                let owner = GetWindow(hwnd, GW_OWNER);
                if !owner.is_null() {
                    let state = data(owner);
                    if !state.is_null() && (*state).link_dialog == hwnd { (*state).link_dialog = ptr::null_mut(); }
                }
                let snapshot = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut LinkSnapshot;
                if !snapshot.is_null() { SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0); drop(Box::from_raw(snapshot)); }
            }
            _ => {}
        }
        DefWindowProcW(hwnd, msg, wparam, lparam)
    }
}

const TABLE_COLUMNS_ID: usize = 702;
const TABLE_ROWS_ID: usize = 703;

unsafe fn open_table_dialog(owner: HWND, state: *mut WindowData) -> Result<(), String> {
    unsafe {
        if !(*state).table_dialog.is_null() { SetForegroundWindow((*state).table_dialog); return Ok(()); }
        if (*state).ime_composing.get() { return Err("Finish composing text before inserting a table.".into()); }
        if !(*state).display_safe.get() || !persist_edit(owner, state) { return Err("The current tab cannot be edited safely.".into()); }
        let snapshot = Box::new(LinkSnapshot {
            tab_id: active_tab_id(state).ok_or("The current tab is no longer available.")?,
            source: read_edit((*state).edit).map_err(str::to_owned)?,
            selection: edit_selection((*state).edit),
        });
        rust_notepad::markdown_edit::table(&snapshot.source, snapshot.selection, 2, 2).map_err(str::to_owned)?;
        let mut bounds = std::mem::zeroed();
        if GetWindowRect(owner, &mut bounds) == 0 { return Err("Could not locate the editor window.".into()); }
        let dialog = CreateWindowExW(WS_EX_DLGMODALFRAME | WS_EX_CONTROLPARENT,
            wide("RustNotepadTable").as_ptr(), wide("Insert table").as_ptr(), WS_CAPTION | WS_SYSMENU | WS_POPUP,
            bounds.left + ((bounds.right - bounds.left - 340) / 2).max(0),
            bounds.top + ((bounds.bottom - bounds.top - 180) / 2).max(0), 340, 180,
            owner, ptr::null_mut(), GetModuleHandleW(ptr::null()), ptr::null());
        if dialog.is_null() { return Err("Could not open the table dialog.".into()); }
        SetWindowLongPtrW(dialog, GWLP_USERDATA, Box::into_raw(snapshot) as isize);
        (*state).table_dialog = dialog;
        ShowWindow(dialog, SW_SHOW);
        let input = GetDlgItem(dialog, TABLE_COLUMNS_ID as i32);
        SetFocus(input);
        SendMessageW(input, EM_SETSEL, 0, -1);
        Ok(())
    }
}

unsafe extern "system" fn table_proc(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    unsafe {
        match msg {
            WM_CREATE => {
                let instance = GetModuleHandleW(ptr::null());
                let columns_label = CreateWindowExW(0, wide("STATIC").as_ptr(), wide("Columns (1–12):").as_ptr(), WS_CHILD | WS_VISIBLE,
                    16, 15, 150, 20, hwnd, ptr::null_mut(), instance, ptr::null());
                let rows_label = CreateWindowExW(0, wide("STATIC").as_ptr(), wide("Body rows (1–20):").as_ptr(), WS_CHILD | WS_VISIBLE,
                    170, 15, 150, 20, hwnd, ptr::null_mut(), instance, ptr::null());
                let columns = CreateWindowExW(WS_EX_CLIENTEDGE, wide("EDIT").as_ptr(), wide("2").as_ptr(),
                    WS_CHILD | WS_VISIBLE | WS_TABSTOP | ES_AUTOHSCROLL as u32 | ES_NUMBER as u32,
                    16, 38, 135, 25, hwnd, TABLE_COLUMNS_ID as _, instance, ptr::null());
                let rows = CreateWindowExW(WS_EX_CLIENTEDGE, wide("EDIT").as_ptr(), wide("2").as_ptr(),
                    WS_CHILD | WS_VISIBLE | WS_TABSTOP | ES_AUTOHSCROLL as u32 | ES_NUMBER as u32,
                    170, 38, 135, 25, hwnd, TABLE_ROWS_ID as _, instance, ptr::null());
                let insert = CreateWindowExW(0, wide("BUTTON").as_ptr(), wide("Insert").as_ptr(),
                    WS_CHILD | WS_VISIBLE | WS_TABSTOP | BS_DEFPUSHBUTTON as u32, 129, 92, 84, 27,
                    hwnd, IDOK as _, instance, ptr::null());
                let cancel = CreateWindowExW(0, wide("BUTTON").as_ptr(), wide("Cancel").as_ptr(),
                    WS_CHILD | WS_VISIBLE | WS_TABSTOP, 221, 92, 84, 27, hwnd, IDCANCEL as _, instance, ptr::null());
                if [columns_label, rows_label, columns, rows, insert, cancel].iter().any(|item| item.is_null()) { return -1; }
                for item in [columns_label, rows_label, columns, rows, insert, cancel] { SendMessageW(item, WM_SETFONT, GetStockObject(DEFAULT_GUI_FONT) as usize, 1); }
                return 0;
            }
            WM_COMMAND if wparam & 0xffff == IDOK as usize => {
                let snapshot = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut LinkSnapshot;
                let owner = GetWindow(hwnd, GW_OWNER);
                let state = if owner.is_null() { ptr::null_mut() } else { data(owner) };
                if snapshot.is_null() || state.is_null() { return 0; }
                let number = |id| -> Option<usize> {
                    let input = GetDlgItem(hwnd, id as i32);
                    let length = GetWindowTextLengthW(input);
                    if !(1..=2).contains(&length) { return None; }
                    let mut buffer = [0u16; 3];
                    if GetWindowTextW(input, buffer.as_mut_ptr(), buffer.len() as i32) != length { return None; }
                    String::from_utf16(&buffer[..length as usize]).ok()?.parse().ok()
                };
                let (Some(columns), Some(rows)) = (number(TABLE_COLUMNS_ID), number(TABLE_ROWS_ID)) else {
                    alert(hwnd, "Enter a valid number of columns and rows."); return 0;
                };
                let unchanged = active_tab_id(state).as_deref() == Some((*snapshot).tab_id.as_str())
                    && read_edit((*state).edit).is_ok_and(|source| source == (*snapshot).source)
                    && edit_selection((*state).edit) == (*snapshot).selection && !(*state).ime_composing.get();
                if !unchanged { alert(hwnd, "The tab or selection changed. Close this dialog and select the insertion point again."); return 0; }
                let result = rust_notepad::markdown_edit::table(&(*snapshot).source, (*snapshot).selection, columns, rows)
                    .map_err(str::to_owned).and_then(|plan| apply_markdown_source_edit(owner, state, &(*snapshot).source, plan));
                if let Err(error) = result { alert(hwnd, &error); return 0; }
                let edit = (*state).edit;
                DestroyWindow(hwnd);
                SetForegroundWindow(owner);
                SetFocus(edit);
                return 0;
            }
            WM_COMMAND if wparam & 0xffff == IDCANCEL as usize => { DestroyWindow(hwnd); return 0; }
            WM_CLOSE => { DestroyWindow(hwnd); return 0; }
            WM_NCDESTROY => {
                let owner = GetWindow(hwnd, GW_OWNER);
                if !owner.is_null() {
                    let state = data(owner);
                    if !state.is_null() && (*state).table_dialog == hwnd { (*state).table_dialog = ptr::null_mut(); }
                }
                let snapshot = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut LinkSnapshot;
                if !snapshot.is_null() { SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0); drop(Box::from_raw(snapshot)); }
            }
            _ => {}
        }
        DefWindowProcW(hwnd, msg, wparam, lparam)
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
        let _suspended_pins = if dirty { Some(SuspendedSearchPins::new()) } else { None };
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
            auto_spelling::forget_displayed(state, tab_id);
            if last { preserve_pinned_searches(hwnd); }
            refresh_all_tab_searches();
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
        if TASKBAR_BUTTON_CREATED.get().copied() == Some(msg) {
            taskbar::button_created(hwnd);
            queue_taskbar_sync();
            return 0;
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
            WM_SETFOCUS => {
                if !(*state).edit.is_null() && IsWindowEnabled((*state).edit) != 0 {
                    SetFocus((*state).edit);
                    return 0;
                }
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
            WM_MEASUREITEM => {
                if lparam != 0 && format_menu::measure(&mut *(lparam as *mut MEASUREITEMSTRUCT), state) { return 1; }
            }
            WM_DRAWITEM => {
                if lparam != 0 {
                    let draw = &*(lparam as *const DRAWITEMSTRUCT);
                    if format_menu::draw(draw, state) { return 1; }
                    if draw.CtlType == ODT_TAB && draw.CtlID == TAB_ID as u32
                        && !(*state).brushes[0].is_null() {
                        draw_tab(state, draw);
                        return 1;
                    }
                }
            }
            WM_NCMOUSEMOVE => { format_menu::mouse_move(hwnd, state); }
            WM_NCMOUSELEAVE => { format_menu::hide_tip(hwnd, state); }
            WM_NCLBUTTONDOWN => { format_menu::hide_tip(hwnd, state); let blank = format_menu::blank_hit(hwnd, state); (*state).format_ignore_release.set(blank); if blank { return 0; } }
            WM_NCLBUTTONUP => { if (*state).format_ignore_release.replace(false) { return 0; } }
            WM_ACTIVATE if wparam & 0xffff == WA_INACTIVE as usize => { format_menu::hide_tip(hwnd, state); }
            WM_ACTIVATE => { if taskbar::activate(hwnd) { queue_taskbar_sync(); } visible_spelling::schedule(hwnd, state); }
            WM_ACTIVATEAPP if wparam == 0 => { format_menu::hide_tip(hwnd, state); }
            WM_SYSCOLORCHANGE | WM_THEMECHANGED => {
                if menu_icons::refresh_colors() {
                    MENU_COLOR_WARNING.with(|warning| warning.set(false));
                    DrawMenuBar(hwnd);
                } else if MENU_COLOR_WARNING.with(|warning| !warning.replace(true)) {
                    alert(hwnd, "Could not update menu icons for the Windows color change.");
                }
            }
            WM_ENTERMENULOOP => { (*state).format_menu_active.set(true); format_menu::hide_tip(hwnd, state); }
            WM_EXITMENULOOP => { (*state).format_menu_active.set(false); layout(hwnd, state); }
            WM_TIMER => { if visible_spelling::timer(hwnd, state, wparam) || spell_tip::timer(hwnd, state, wparam) || auto_spelling::timer(hwnd, state, wparam) || format_menu::timer(hwnd, state, wparam) { return 0; } }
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
                    if let Ok(enabled) = (*state).editor.borrow().resident_enabled() {
                        CheckMenuItem(settings_menu, CMD_RESIDENT as u32, MF_BYCOMMAND | if enabled { MF_CHECKED } else { MF_UNCHECKED });
                    }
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
                    if !(*state).loading.get() && !(*state).ime_composing.get() && !(*state).unicode_batch.get() && (*state).edit_operation_depth.get() == 0 {
                        if !(*state).history_replaying.get() {
                            capture_edit_change(hwnd, state);
                        }
                        PostMessageW(hwnd, APP_SAVE_EDIT, 0, 0);
                    }
                } else if id == FORMAT_HEADING_ID && code == BN_CLICKED as usize {
                    format_heading_menu(hwnd, state);
                } else if id == FORMAT_LIST_ID && code == BN_CLICKED as usize {
                    format_list_menu(hwnd, state);
                } else if id == FORMAT_LINK_ID && code == BN_CLICKED as usize {
                    if let Err(error) = open_link_dialog(hwnd, state) { alert(hwnd, &error); }
                } else if id == FORMAT_TABLE_ID && code == BN_CLICKED as usize {
                    if let Err(error) = open_table_dialog(hwnd, state) { alert(hwnd, &error); }
                } else if (FORMAT_BOLD_ID..=FORMAT_STRIKE_ID).contains(&id) && (code == BN_CLICKED as usize || code == 1) {
                    let style = match id {
                        FORMAT_BOLD_ID => rust_notepad::markdown_edit::InlineStyle::Bold,
                        FORMAT_ITALIC_ID => rust_notepad::markdown_edit::InlineStyle::Italic,
                        _ => rust_notepad::markdown_edit::InlineStyle::Strikethrough,
                    };
                    if let Err(error) = format_inline(hwnd, state, style) { alert(hwnd, &error); SetFocus((*state).edit); }
                } else if id == TAB_LIST_ID && code == BN_CLICKED as usize {
                    show_window_tabs(hwnd, state);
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
                    {
                        let current = (*state).zoom_percent.get() as i32;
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
                } else if id == CMD_RESIDENT {
                    let current = (*state).editor.borrow().resident_enabled();
                    match current.and_then(|enabled| (*state).editor.borrow_mut().set_resident_enabled(!enabled).map(|()| !enabled)) {
                        Ok(enabled) => {
                            RESIDENT_PREFERENCE.with(|value| value.set(enabled));
                            let host = RESIDENT_HOST.with(Cell::get);
                            if enabled {
                                let added = !host.is_null() && tray_icon(host, true);
                                TRAY_ACTIVE.with(|value| value.set(added));
                                if !added { alert(hwnd, "NR could not create its notification icon. Closing the last editor will exit NR until the icon is available."); }
                            } else {
                                if TRAY_ACTIVE.with(Cell::get) && !host.is_null() { tray_icon(host, false); }
                                TRAY_ACTIVE.with(|value| value.set(false));
                            }
                        }
                        Err(error) => alert(hwnd, &format!("Could not change the resident setting: {error}")),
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
                if header.hwndFrom == (*state).edit && header.code == 2016 { // SCN_DWELLSTART
                    #[repr(C)]
                    struct ScintillaNotification { header: NMHDR, position: isize }
                    let notice = &*(lparam as *const ScintillaNotification);
                    spell_tip::dwell(hwnd, state, notice.position);
                    return 0;
                }
                if header.hwndFrom == (*state).edit && header.code == 2021 { // SCN_CALLTIPCLICK
                    spell_tip::click(hwnd, state);
                    return 0;
                }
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
                taskbar::forget(hwnd);
                queue_taskbar_sync();
                format_menu::hide_tip(hwnd, state);
                if !(*state).format_tip.is_null() && IsWindow((*state).format_tip) != 0 { DestroyWindow((*state).format_tip); }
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
                    if remaining == 0 && TRAY_ACTIVE.with(Cell::get) && !tray_available(RESIDENT_HOST.with(Cell::get)) {
                        TRAY_ACTIVE.with(|active| active.set(false));
                        alert(ptr::null_mut(), "NR's notification icon is unavailable. NR will exit after preserving the session.");
                    }
                    if remaining == 0 && !TRAY_ACTIVE.with(Cell::get) {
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
        let owner_state = data(owner);
        if !owner_state.is_null() && !persist_edit(owner, owner_state) {
            return Err("The current tab could not be preserved for search.".into());
        }
        let theme = editor.borrow().theme();
        let settings = editor.borrow().all_tabs_settings().map_err(|error| error.to_string())?;
        let brushes = create_theme_brushes(theme).ok_or("Could not create search window colors")?;
        let state = Box::new(SearchData {
            editor, search: ptr::null_mut(), label: ptr::null_mut(), list: ptr::null_mut(), count: ptr::null_mut(),
            open: ptr::null_mut(), close: ptr::null_mut(), pin: ptr::null_mut(), content: ptr::null_mut(), close_tab: ptr::null_mut(), settings, list_width: 0, saved_on_close: false,
            font: ptr::null_mut(), theme, brushes,
            rows: Vec::new(), visible: Vec::new(), sort_column: 2, ascending: true,
            has_snapshot: false, search_pending: false, pending_preview: None, incomplete: false, initialized: false,
        });
        let raw = Box::into_raw(state);
        let hwnd = CreateWindowExW(0, wide("RustNotepadTabSearch").as_ptr(), wide("All Tabs").as_ptr(),
            WS_OVERLAPPEDWINDOW | WS_CLIPCHILDREN, CW_USEDEFAULT, CW_USEDEFAULT, settings.width, settings.height,
            owner, ptr::null_mut(), GetModuleHandleW(ptr::null()), raw.cast());
        if hwnd.is_null() {
            drop(Box::from_raw(raw));
            return Err("Could not open the tab search window".into());
        }
        ShowWindow(hwnd, SW_SHOW);
        if settings.keep_open { SetWindowPos(hwnd, HWND_TOPMOST, 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE); }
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
        MoveWindow((*state).label, 12, 10, (width - 180).max(1), 20, 1);
        MoveWindow((*state).content, rect.right - 180, 7, 168, 24, 1);
        MoveWindow((*state).search, 12, 31, width, 28, 1);
        MoveWindow((*state).list, 12, 67, width, (bottom - 152).max(1), 1);
        MoveWindow((*state).count, 12, bottom - 76, (rect.right - 170).max(1), 28, 1);
        MoveWindow((*state).pin, rect.right - 152, bottom - 76, 140, 28, 1);
        MoveWindow((*state).close_tab, rect.right - 390, bottom - 42, 160, 30, 1);
        MoveWindow((*state).open, rect.right - 220, bottom - 42, 126, 30, 1);
        MoveWindow((*state).close, rect.right - 86, bottom - 42, 74, 30, 1);
        let mut list_rect = std::mem::zeroed();
        GetClientRect((*state).list, &mut list_rect);
        let available = (list_rect.right - GetSystemMetrics(SM_CXVSCROLL)).max(3);
        if (*state).list_width == 0 {
            // Recover old layouts where every saved column became unusably
            // narrow; retain deliberate widths, including individual hidden columns.
            if (*state).settings.columns.iter().all(|width| *width <= 24) {
                let defaults = rust_notepad::workspace::AllTabsSettings::default().columns;
                let total: i32 = defaults.iter().sum();
                let remaining = (available - 96).max(3);
                let first = remaining * defaults[0] / total;
                let second = remaining * defaults[1] / total;
                for (index, value) in [first, second, remaining - first - second].into_iter().enumerate() {
                    SendMessageW((*state).list, LVM_SETCOLUMNWIDTH, index, value as isize);
                }
            } else {
                // Leave existing layouts intact when possible while making the new column visible.
                let widths = [0, 1, 2].map(|column| SendMessageW((*state).list, LVM_GETCOLUMNWIDTH, column, 0) as i32);
                let excess = (widths.iter().sum::<i32>() + 96 - available).max(0);
                if excess > 0 && widths[1] > 60 {
                    SendMessageW((*state).list, LVM_SETCOLUMNWIDTH, 1, (widths[1] - excess).max(60) as isize);
                }
            }
            (*state).list_width = available;
        } else if available != (*state).list_width {
            let widths = [0, 1, 2].map(|column| SendMessageW((*state).list, LVM_GETCOLUMNWIDTH, column, 0).max(1) as i64);
            let sum: i64 = widths.iter().sum();
            let target = (sum + i64::from(available - (*state).list_width)).clamp(3, 32767);
            let first = ((target * widths[0]) / sum).clamp(1, target - 2) as i32;
            let second = ((target * widths[1]) / sum).clamp(1, target - i64::from(first) - 1) as i32;
            for (index, value) in [first, second, target as i32 - first - second].into_iter().enumerate() {
                SendMessageW((*state).list, LVM_SETCOLUMNWIDTH, index, value as isize);
            }
            (*state).list_width = available;
        }
    }
}

unsafe fn save_search_settings(hwnd: HWND, state: *mut SearchData) -> Result<(), String> {
    unsafe {
        let mut placement: WINDOWPLACEMENT = std::mem::zeroed();
        placement.length = std::mem::size_of::<WINDOWPLACEMENT>() as u32;
        if GetWindowPlacement(hwnd, &mut placement) == 0 { return Err("Could not read All Tabs window size.".into()); }
        let rect = placement.rcNormalPosition;
        let columns = [0, 1, 2].map(|column| SendMessageW((*state).list, LVM_GETCOLUMNWIDTH, column, 0) as i32);
        let settings = rust_notepad::workspace::AllTabsSettings {
            width: (rect.right - rect.left).max(420), height: (rect.bottom - rect.top).max(300), columns,
            keep_open: SendMessageW((*state).pin, BM_GETCHECK, 0, 0) == BST_CHECKED as isize,
        };
        (*state).editor.borrow_mut().set_all_tabs_settings(settings).map_err(|error| error.to_string())?;
        (*state).settings = settings;
        Ok(())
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
        for column in 0..4 {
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
        (*state).search_pending = false;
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
                for (tab_index, tab) in window.tabs.iter().enumerate() {
                    let title = tab_title(tab);
                    let path = tab.path.as_ref().map(|path| path.to_string_lossy().into_owned()).unwrap_or_default();
                    let title_sort = if tab.dirty { title.strip_prefix("● ").unwrap_or(&title) } else { &title }.to_lowercase();
                    rows.push(SearchRow { window_id: window.id.clone(), tab_id: tab.id.clone(),
                        search_text: format!("{title}\n{path}\n{}", number + 1).to_lowercase(),
                        title, title_sort, path_sort: path.to_lowercase(), path, window_number: number + 1, tab_index, size_bytes: tab.text.len() });
                }
            }
            (*state).rows = rows;
            (*state).has_snapshot = true;
        }
        let include_content = SendMessageW((*state).content, BM_GETCHECK, 0, 0) == BST_CHECKED as isize;
        let editor = (*state).editor.borrow();
        let mut matches: Vec<usize> = (&(*state).rows).iter().enumerate()
            .filter(|(_, row)| {
                query.is_empty() || row.search_text.contains(&query) || (include_content && editor.windows()
                    .get(row.window_number - 1).filter(|window| window.id == row.window_id)
                    .and_then(|window| window.tabs.get(row.tab_index))
                    .filter(|tab| tab.id == row.tab_id)
                    .is_some_and(|tab| tab.text.to_lowercase().contains(&query)))
            })
            .map(|(index, _)| index).collect();
        drop(editor);
        let rows = &(*state).rows;
        let column = (*state).sort_column;
        let ascending = (*state).ascending;
        matches.sort_by(|left, right| {
            let a = &rows[*left]; let b = &rows[*right];
            let order = match column { 0 => a.title_sort.cmp(&b.title_sort),
                1 => a.path_sort.cmp(&b.path_sort), 3 => a.size_bytes.cmp(&b.size_bytes), _ => a.window_number.cmp(&b.window_number) };
            (if ascending { order } else { order.reverse() }).then_with(|| left.cmp(right))
        });
        if !rebuild && !(*state).incomplete && matches.as_slice() == (&(*state).visible).as_slice() {
            let selected = SendMessageW((*state).list, LVM_GETNEXTITEM, usize::MAX, LVNI_SELECTED as isize) >= 0;
            EnableWindow((*state).open, selected as i32);
            EnableWindow((*state).close_tab, selected as i32);
            SetWindowTextW((*state).count, wide(&format!("{} tabs", matches.len())).as_ptr());
            return;
        }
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
        })).or_else(|| {
            if (*state).visible.is_empty() { None }
            else if rebuild && selected >= 0 { Some((selected as usize).min((*state).visible.len() - 1)) }
            else { Some(0) }
        });
        if let Some(index) = selection {
            item.state = LVIS_SELECTED | LVIS_FOCUSED;
            SendMessageW((*state).list, LVM_SETITEMSTATE, index, &item as *const _ as isize);
            SendMessageW((*state).list, LVM_ENSUREVISIBLE, index, 0);
        }
        SendMessageW((*state).list, WM_SETREDRAW, 1, 0);
        InvalidateRect((*state).list, ptr::null(), 1);
        EnableWindow((*state).open, selection.is_some() as i32);
        EnableWindow((*state).close_tab, selection.is_some() as i32);
        let count = if incomplete { format!("{} tabs shown; list incomplete", (*state).visible.len()) }
                    else { format!("{} tabs", (*state).visible.len()) };
        SetWindowTextW((*state).count, wide(&count).as_ptr());
    }
}

unsafe fn schedule_content_search(hwnd: HWND, state: *mut SearchData) {
    unsafe {
        KillTimer(hwnd, SEARCH_CONTENT_TIMER);
        if SetTimer(hwnd, SEARCH_CONTENT_TIMER, 250, None) == 0 {
            refresh_search(state, false);
        } else {
            (*state).search_pending = true;
            EnableWindow((*state).open, 0);
            EnableWindow((*state).close_tab, 0);
            SetWindowTextW((*state).count, wide("Searching…").as_ptr());
        }
    }
}

unsafe fn open_search_result(hwnd: HWND, state: *mut SearchData) {
    unsafe {
        let selected = SendMessageW((*state).list, LVM_GETNEXTITEM, usize::MAX, LVNI_SELECTED as isize);
        if selected < 0 { return; }
        open_search_row(hwnd, state, selected as usize);
    }
}

unsafe fn cancel_search_preview(hwnd: HWND, state: *mut SearchData) {
    unsafe {
        KillTimer(hwnd, SEARCH_PREVIEW_TIMER);
        (*state).pending_preview = None;
    }
}

unsafe fn schedule_search_preview(hwnd: HWND, state: *mut SearchData) {
    unsafe {
        cancel_search_preview(hwnd, state);
        if (*state).search_pending { return; }
        let selected = SendMessageW((*state).list, LVM_GETNEXTITEM, usize::MAX, LVNI_SELECTED as isize);
        let Some(index) = usize::try_from(selected).ok().and_then(|selected| (&(*state).visible).get(selected)).copied() else { return; };
        let Some(row) = (&(*state).rows).get(index) else { return; };
        (*state).pending_preview = Some((row.window_id.clone(), row.tab_id.clone(), std::time::Instant::now() + std::time::Duration::from_millis(180)));
        if SetTimer(hwnd, SEARCH_PREVIEW_TIMER, 180, None) == 0 {
            if let Some((_, _, deadline)) = &mut (*state).pending_preview { *deadline = std::time::Instant::now(); }
            preview_search_result(hwnd, state);
        }
    }
}

unsafe extern "system" fn search_list_subclass(hwnd: HWND, message: u32, wparam: WPARAM, lparam: LPARAM, id: usize, _data: usize) -> LRESULT {
    unsafe {
        if message == WM_NCDESTROY { RemoveWindowSubclass(hwnd, Some(search_list_subclass), id); }
        let result = DefSubclassProc(hwnd, message, wparam, lparam);
        if message == WM_KEYDOWN && [VK_UP, VK_DOWN, VK_HOME, VK_END, VK_PRIOR, VK_NEXT].contains(&(wparam as u16)) && IsWindow(hwnd) != 0 && GetFocus() == hwnd {
            let parent = GetParent(hwnd);
            let state = GetWindowLongPtrW(parent, GWLP_USERDATA) as *mut SearchData;
            if !state.is_null() { schedule_search_preview(parent, state); }
        }
        result
    }
}

unsafe fn preview_search_result(hwnd: HWND, state: *mut SearchData) {
    unsafe {
        let Some((pending_window, pending_tab, deadline)) = (*state).pending_preview.take() else { return; };
        let remaining = deadline.saturating_duration_since(std::time::Instant::now());
        if !remaining.is_zero() {
            (*state).pending_preview = Some((pending_window, pending_tab, deadline));
            let delay = remaining.as_millis().saturating_add(1).min(u128::from(u32::MAX)) as u32;
            if SetTimer(hwnd, SEARCH_PREVIEW_TIMER, delay, None) == 0 { (*state).pending_preview = None; }
            return;
        }
        if (*state).search_pending || GetFocus() != (*state).list { return; }
        let selected = SendMessageW((*state).list, LVM_GETNEXTITEM, usize::MAX, LVNI_SELECTED as isize);
        let Some(index) = usize::try_from(selected).ok().and_then(|selected| (&(*state).visible).get(selected)).copied() else { return; };
        let Some(row) = (&(*state).rows).get(index) else { return; };
        let window_id = row.window_id.clone();
        let tab_id = row.tab_id.clone();
        if window_id != pending_window || tab_id != pending_tab { return; }
        let editor = (*state).editor.clone();
        let mut target = editor_window(&window_id);
        if target.is_null() {
            if let Err(error) = editor.borrow_mut().select_tab(&window_id, &tab_id) {
                alert(hwnd, &error.to_string()); refresh_search(state, true); return;
            }
            if let Err(error) = create_window_with_activation(editor, window_id.clone(), false) { alert(hwnd, &error); return; }
            target = editor_window(&window_id);
            if target.is_null() { alert(hwnd, "The selected window could not be opened."); return; }
        } else {
            let target_state = data(target);
            if target_state.is_null() || !select_window_tab(target, target_state, &tab_id) { return; }
        }
        if IsIconic(target) != 0 || IsWindowVisible(target) == 0 { ShowWindow(target, SW_SHOWNOACTIVATE); }
        let insert_after = if GetWindowLongPtrW(hwnd, GWL_EXSTYLE) & WS_EX_TOPMOST as isize != 0 { HWND_TOP } else { hwnd };
        SetWindowPos(target, insert_after, 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE);
    }
}

unsafe fn open_search_row(hwnd: HWND, state: *mut SearchData, selected: usize) {
    unsafe {
        cancel_search_preview(hwnd, state);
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
        let keep_open = SendMessageW((*state).pin, BM_GETCHECK, 0, 0) == BST_CHECKED as isize;
        if !keep_open {
            if let Err(error) = save_search_settings(hwnd, state) { alert(hwnd, &error); return; }
            (*state).saved_on_close = true;
            DestroyWindow(hwnd);
        }
        if IsIconic(target) != 0 { ShowWindow(target, SW_RESTORE); }
        else { ShowWindow(target, SW_SHOW); }
        SetForegroundWindow(target);
        let target_state = data(target);
        if !target_state.is_null() { SetFocus((*target_state).edit); }
    }
}

unsafe fn close_search_result(hwnd: HWND, state: *mut SearchData) {
    unsafe {
        let selected = SendMessageW((*state).list, LVM_GETNEXTITEM, usize::MAX, LVNI_SELECTED as isize);
        if selected < 0 { return; }
        let Some(index) = (&(*state).visible).get(selected as usize).copied() else { return; };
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
        }
        let target_state = data(target);
        if target_state.is_null() { return; }
        close_tab_request(target, target_state, &tab_id);
        // Closing the last tab may also destroy the owner and this dialog.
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
                (*state).content = CreateWindowExW(0, wide("BUTTON").as_ptr(), wide("Search content").as_ptr(),
                    WS_CHILD | WS_VISIBLE | WS_TABSTOP | BS_AUTOCHECKBOX as u32, 0, 0, 168, 24,
                    hwnd, SEARCH_CONTENT_ID as _, instance, ptr::null());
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
                (*state).pin = CreateWindowExW(0, wide("BUTTON").as_ptr(), wide("Keep on top").as_ptr(),
                    WS_CHILD | WS_VISIBLE | WS_TABSTOP | BS_AUTOCHECKBOX as u32, 0, 0, 140, 28,
                    hwnd, SEARCH_PIN_ID as _, instance, ptr::null());
                (*state).close_tab = CreateWindowExW(0, wide("BUTTON").as_ptr(), wide("Close selected tab").as_ptr(),
                    WS_CHILD | WS_VISIBLE | WS_TABSTOP, 0, 0, 160, 30,
                    hwnd, SEARCH_CLOSE_TAB_ID as _, instance, ptr::null());
                if [(*state).label, (*state).search, (*state).content, (*state).list, (*state).count, (*state).open, (*state).close, (*state).pin, (*state).close_tab].iter().any(|handle| handle.is_null()) {
                    return -1;
                }
                if SetWindowSubclass((*state).list, Some(search_list_subclass), SEARCH_LIST_ID, 0) == 0 { return -1; }
                (*state).font = CreateFontW(-16, 0, 0, 0, FW_NORMAL as i32, 0, 0, 0,
                    DEFAULT_CHARSET as u32, 0, 0, CLEARTYPE_QUALITY as u32, 0, wide("Segoe UI").as_ptr());
                if (*state).font.is_null() { return -1; }
                for control in [(*state).label, (*state).search, (*state).content, (*state).list, (*state).count, (*state).open, (*state).close, (*state).pin, (*state).close_tab] {
                    SendMessageW(control, WM_SETFONT, (*state).font as usize, 1);
                }
                SendMessageW((*state).list, LVM_SETEXTENDEDLISTVIEWSTYLE, 0, (LVS_EX_FULLROWSELECT | LVS_EX_DOUBLEBUFFER) as isize);
                for (index, (label, width)) in [("Tab", (*state).settings.columns[0]), ("File path", (*state).settings.columns[1]), ("Window", (*state).settings.columns[2]), ("Size", 96)].iter().enumerate() {
                    let mut text = wide(label);
                    let mut column: LVCOLUMNW = std::mem::zeroed();
                    column.mask = LVCF_TEXT | LVCF_WIDTH;
                    column.pszText = text.as_mut_ptr();
                    column.cx = *width;
                    if SendMessageW((*state).list, LVM_INSERTCOLUMNW, index, &column as *const _ as isize) < 0 { return -1; }
                }
                SendMessageW((*state).pin, BM_SETCHECK, if (*state).settings.keep_open { BST_CHECKED as usize } else { BST_UNCHECKED as usize }, 0);
                SetWindowTheme((*state).pin, wide("").as_ptr(), wide("").as_ptr());
                SetWindowTheme((*state).content, wide("").as_ptr(), wide("").as_ptr());
                search_table_theme(state);
                search_sort_indicator(state);
                SendMessageW((*state).search, EM_SETCUEBANNER, 0, wide("Search tabs and file paths").as_ptr() as isize);
                set_caption_theme(hwnd, (*state).theme);
                (*state).initialized = true;
                SEARCH_SIZE_WINDOWS.with(|windows| windows.borrow_mut().push(hwnd));
                search_layout(hwnd, state);
                return 0;
            }
            WM_GETMINMAXINFO => {
                let info = &mut *(lparam as *mut MINMAXINFO);
                info.ptMinTrackSize.x = 420;
                info.ptMinTrackSize.y = 300;
                return 0;
            }
            WM_SIZE => { if (*state).initialized && wparam != SIZE_MINIMIZED as usize { search_layout(hwnd, state); } return 0; }
            WM_EXITSIZEMOVE => { if let Err(error) = save_search_settings(hwnd, state) { alert(hwnd, &error); } return 0; }
            WM_ACTIVATE => {
                if (wparam & 0xffff) == WA_INACTIVE as usize { cancel_search_preview(hwnd, state); }
                else if (*state).initialized { KillTimer(hwnd, SEARCH_CONTENT_TIMER); refresh_search(state, true); }
            }
            APP_SEARCH_REFRESH => { KillTimer(hwnd, SEARCH_CONTENT_TIMER); refresh_search(state, true); return 0; }
            WM_TIMER if wparam == SEARCH_CONTENT_TIMER => { KillTimer(hwnd, SEARCH_CONTENT_TIMER); refresh_search(state, false); return 0; }
            WM_TIMER if wparam == SEARCH_PREVIEW_TIMER => { KillTimer(hwnd, SEARCH_PREVIEW_TIMER); preview_search_result(hwnd, state); return 0; }
            WM_ERASEBKGND => {
                let mut rect = std::mem::zeroed();
                GetClientRect(hwnd, &mut rect);
                FillRect(wparam as _, &rect, (*state).brushes[1]);
                return 1;
            }
            WM_CTLCOLOREDIT | WM_CTLCOLORLISTBOX | WM_CTLCOLORSTATIC => {
                let colors = palette((*state).theme);
                let is_label = lparam as HWND == (*state).count || lparam as HWND == (*state).label || lparam as HWND == (*state).pin || lparam as HWND == (*state).content;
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
                    for control in [(*state).label, (*state).search, (*state).content, (*state).list, (*state).count] { InvalidateRect(control, ptr::null(), 1); }
                } else { alert(hwnd, "Could not apply the selected theme to tab search."); }
                return 0;
            }
            WM_COMMAND => {
                let id = wparam & 0xffff;
                let code = (wparam >> 16) & 0xffff;
                if (id == SEARCH_EDIT_ID && code == EN_CHANGE as usize) || (id == SEARCH_CONTENT_ID && code == BN_CLICKED as usize) {
                    cancel_search_preview(hwnd, state);
                    if SendMessageW((*state).content, BM_GETCHECK, 0, 0) == BST_CHECKED as isize {
                        schedule_content_search(hwnd, state);
                    } else {
                        KillTimer(hwnd, SEARCH_CONTENT_TIMER);
                        refresh_search(state, false);
                    }
                }
                else if id == SEARCH_PIN_ID && code == BN_CLICKED as usize {
                    let topmost = if SendMessageW((*state).pin, BM_GETCHECK, 0, 0) == BST_CHECKED as isize { HWND_TOPMOST } else { HWND_NOTOPMOST };
                    SetWindowPos(hwnd, topmost, 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE);
                    if let Err(error) = save_search_settings(hwnd, state) { alert(hwnd, &error); }
                }
                else if id == SEARCH_CLOSE_TAB_ID && code == BN_CLICKED as usize && !(*state).search_pending { close_search_result(hwnd, state); }
                else if id == IDOK as usize { KillTimer(hwnd, SEARCH_CONTENT_TIMER); refresh_search(state, false); open_search_result(hwnd, state); }
                else if id == IDCANCEL as usize { SendMessageW(hwnd, WM_CLOSE, 0, 0); }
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
                                2 => row.window_number.to_string(), 3 => format_tab_size(row.size_bytes), _ => String::new() }).unwrap_or_default();
                        let mut units: Vec<u16> = text.encode_utf16().take(item.cchTextMax.saturating_sub(1) as usize).collect();
                        if units.last().is_some_and(|unit| (0xd800..=0xdbff).contains(unit)) { units.pop(); }
                        ptr::copy_nonoverlapping(units.as_ptr(), item.pszText, units.len());
                        *item.pszText.add(units.len()) = 0;
                    }
                    return 0;
                }
                if header.code == LVN_COLUMNCLICK {
                    let column = (*(lparam as *const NMLISTVIEW)).iSubItem;
                    if (0..4).contains(&column) {
                        let column = column as usize;
                        if (*state).sort_column == column { (*state).ascending = !(*state).ascending; }
                        else { (*state).sort_column = column; (*state).ascending = true; }
                        search_sort_indicator(state);
                        refresh_search(state, false);
                    }
                    return 0;
                }
                if header.code == NM_DBLCLK {
                    if (*state).search_pending { return 0; }
                    let action = &*(lparam as *const NMITEMACTIVATE);
                    let mut hit: LVHITTESTINFO = std::mem::zeroed();
                    hit.pt = action.ptAction;
                    let index = SendMessageW((*state).list, LVM_SUBITEMHITTEST, 0, &mut hit as *mut _ as isize);
                    if index >= 0 && (hit.flags & (LVHT_ONITEMICON | LVHT_ONITEMLABEL | LVHT_ONITEMSTATEICON)) != 0 {
                        open_search_row(hwnd, state, index as usize);
                    }
                    return 0;
                }
                if header.code == NM_CLICK {
                    let action = &*(lparam as *const NMITEMACTIVATE);
                    let mut hit: LVHITTESTINFO = std::mem::zeroed();
                    hit.pt = action.ptAction;
                    let index = SendMessageW((*state).list, LVM_SUBITEMHITTEST, 0, &mut hit as *mut _ as isize);
                    if index >= 0 && (hit.flags & (LVHT_ONITEMICON | LVHT_ONITEMLABEL | LVHT_ONITEMSTATEICON)) != 0 {
                        schedule_search_preview(hwnd, state);
                    }
                    return 0;
                }
                if header.code == LVN_ITEMCHANGED {
                    let selected = SendMessageW((*state).list, LVM_GETNEXTITEM, usize::MAX, LVNI_SELECTED as isize);
                    EnableWindow((*state).open, i32::from(selected >= 0 && !(*state).search_pending));
                    EnableWindow((*state).close_tab, i32::from(selected >= 0 && !(*state).search_pending));
                    return 0;
                }
                return 0;
            }
            WM_CLOSE => { if let Err(error) = save_search_settings(hwnd, state) { alert(hwnd, &error); } else { (*state).saved_on_close = true; DestroyWindow(hwnd); } return 0; }
            WM_DESTROY => { if (*state).initialized && !(*state).saved_on_close { if let Err(error) = save_search_settings(hwnd, state) { alert(ptr::null_mut(), &format!("Could not remember All Tabs layout: {error}")); } } return 0; }
            WM_NCDESTROY => {
                SEARCH_SIZE_WINDOWS.with(|windows| windows.borrow_mut().retain(|window| *window != hwnd));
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
        let (tab_id, existing_path) = {
            let editor = (*state).editor.borrow();
            let window = editor
                .windows()
                .iter()
                .find(|window| window.id == (*state).id)
                .expect("existing window");
            let tab = &window.tabs[window.active_tab];
            (tab.id.clone(), tab.path.clone())
        };
        let choose_target = || -> Option<(PathBuf, bool)> {
            let path = match choose_save_file(hwnd) {
                Ok(Some(path)) => path,
                Ok(None) => return None,
                Err(error) => {
                    alert(hwnd, &error);
                    return None;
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
                return None;
            }
            Some((path, exists))
        };
        let save_as = |path: &std::path::Path, overwrite| {
            (*state)
                .editor
                .borrow_mut()
                .save_as(&(*state).id, &tab_id, path, overwrite)
        };
        let result = if force_save_as || existing_path.is_none() {
            let Some((path, exists)) = choose_target() else { return false; };
            save_as(&path, exists)
        } else {
            let result = (*state).editor.borrow_mut().save(&(*state).id, &tab_id);
            if matches!(result, Err(rust_notepad::editor::EditorError::NoBaseline)) {
                let path = existing_path.as_ref().expect("existing path was checked");
                let message = format!("NR cannot verify which version of this file the tab was based on. The file on disk may contain different changes.\r\n\r\n{}\r\n\r\nYes: Replace the file with this tab.\r\nNo: Choose a different file with Save As.\r\nCancel: Keep editing without saving.", path.display());
                match MessageBoxW(hwnd, wide(&message).as_ptr(), wide("Confirm file replacement").as_ptr(),
                    MB_YESNOCANCEL | MB_ICONWARNING | MB_DEFBUTTON3) {
                    IDYES => save_as(path, true),
                    IDNO => {
                        let Some((path, exists)) = choose_target() else { return false; };
                        save_as(&path, exists)
                    }
                    _ => return false,
                }
            } else { result }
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
