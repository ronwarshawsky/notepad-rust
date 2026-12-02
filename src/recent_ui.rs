//! Search and manage NR's own recent-file history.
use super::*;
use windows_sys::Win32::Foundation::HINSTANCE;

const SEARCH: usize = 801;
const LIST: usize = 802;
const COUNT: usize = 803;
const OPEN: usize = 804;
const REMOVE: usize = 805;
const CLEAR: usize = 806;

struct RecentState { owner: HWND, visible: Vec<PathBuf>, initialized: bool }

pub unsafe fn register(instance: HINSTANCE) -> Result<(), String> {
    unsafe {
        let name = wide("RustNotepadRecentFiles");
        let mut class: WNDCLASSW = std::mem::zeroed();
        class.lpfnWndProc = Some(proc);
        class.hInstance = instance;
        class.hCursor = LoadCursorW(ptr::null_mut(), IDC_ARROW);
        class.hbrBackground = (COLOR_WINDOW + 1) as _;
        class.lpszClassName = name.as_ptr();
        if RegisterClassW(&class) == 0 { return Err("Could not register the recent files window.".into()); }
        Ok(())
    }
}

pub unsafe fn open(owner: HWND, parent: *mut WindowData) -> Result<(), String> {
    unsafe {
        if !(*parent).recent_files.is_null() { SetForegroundWindow((*parent).recent_files); return Ok(()); }
        (*parent).editor.borrow().recent_files().map_err(|error| error.to_string())?;
        let hwnd = CreateWindowExW(WS_EX_CONTROLPARENT, wide("RustNotepadRecentFiles").as_ptr(), wide("Recent files").as_ptr(),
            WS_OVERLAPPEDWINDOW | WS_CLIPCHILDREN, CW_USEDEFAULT, CW_USEDEFAULT, 760, 520,
            owner, ptr::null_mut(), GetModuleHandleW(ptr::null()), ptr::null());
        if hwnd.is_null() { return Err("Could not open recent files.".into()); }
        (*parent).recent_files = hwnd;
        ShowWindow(hwnd, SW_SHOW);
        refresh(hwnd);
        SetFocus(GetDlgItem(hwnd, SEARCH as i32));
        Ok(())
    }
}

unsafe fn state(hwnd: HWND) -> *mut RecentState { unsafe { GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut RecentState } }

unsafe fn layout(hwnd: HWND) {
    unsafe {
        let mut rect = std::mem::zeroed(); GetClientRect(hwnd, &mut rect);
        let width = (rect.right - 24).max(1);
        MoveWindow(GetDlgItem(hwnd, SEARCH as i32), 12, 12, width, 28, 1);
        MoveWindow(GetDlgItem(hwnd, LIST as i32), 12, 48, width, (rect.bottom - 108).max(1), 1);
        MoveWindow(GetDlgItem(hwnd, COUNT as i32), 12, rect.bottom - 44, (width - 440).max(1), 28, 1);
        for (id, x, w) in [(OPEN, rect.right - 428, 100), (REMOVE, rect.right - 320, 100),
            (CLEAR, rect.right - 212, 118), (IDCANCEL as usize, rect.right - 86, 74)] {
            MoveWindow(GetDlgItem(hwnd, id as i32), x, rect.bottom - 44, w, 30, 1);
        }
    }
}

unsafe fn refresh(hwnd: HWND) {
    unsafe {
        let state = state(hwnd);
        if state.is_null() || !(*state).initialized { return; }
        let parent = data((*state).owner);
        if parent.is_null() { return; }
        let query = read_edit(GetDlgItem(hwnd, SEARCH as i32)).unwrap_or_default().trim().to_lowercase();
        let list = GetDlgItem(hwnd, LIST as i32);
        let paths = match (*parent).editor.borrow().recent_files() {
            Ok(paths) => paths,
            Err(error) => {
                SendMessageW(list, LB_RESETCONTENT, 0, 0);
                (*state).visible.clear();
                SetWindowTextW(GetDlgItem(hwnd, COUNT as i32), wide(&format!("Could not read history: {error}")).as_ptr());
                EnableWindow(GetDlgItem(hwnd, OPEN as i32), 0);
                EnableWindow(GetDlgItem(hwnd, REMOVE as i32), 0);
                EnableWindow(GetDlgItem(hwnd, CLEAR as i32), 0);
                return;
            }
        };
        let any = !paths.is_empty();
        SendMessageW(list, WM_SETREDRAW, 0, 0);
        SendMessageW(list, LB_RESETCONTENT, 0, 0);
        (*state).visible.clear();
        let mut incomplete = false;
        for path in paths {
            let text = path.to_string_lossy();
            if !query.is_empty() && !text.to_lowercase().contains(&query) { continue; }
            if SendMessageW(list, LB_ADDSTRING, 0, wide(&text).as_ptr() as isize) < 0 { incomplete = true; break; }
            (*state).visible.push(path);
        }
        SendMessageW(list, WM_SETREDRAW, 1, 0);
        InvalidateRect(list, ptr::null(), 1);
        let count = (*state).visible.len();
        if count > 0 { SendMessageW(list, LB_SETCURSEL, 0, 0); }
        EnableWindow(GetDlgItem(hwnd, OPEN as i32), i32::from(count > 0));
        EnableWindow(GetDlgItem(hwnd, REMOVE as i32), i32::from(count > 0));
        EnableWindow(GetDlgItem(hwnd, CLEAR as i32), i32::from(any));
        let label = if incomplete { format!("{count} shown; list incomplete") } else { format!("{count} files") };
        SetWindowTextW(GetDlgItem(hwnd, COUNT as i32), wide(&label).as_ptr());
    }
}

unsafe fn selected(hwnd: HWND) -> Option<PathBuf> {
    unsafe {
        let state = state(hwnd);
        if state.is_null() { return None; }
        let index = SendMessageW(GetDlgItem(hwnd, LIST as i32), LB_GETCURSEL, 0, 0);
        if index < 0 { return None; }
        (&(*state).visible).get(index as usize).cloned()
    }
}

unsafe fn open_selected(hwnd: HWND) {
    unsafe {
        let Some(path) = selected(hwnd) else { return; };
        let state = state(hwnd);
        let owner = (*state).owner;
        let parent = data(owner);
        if parent.is_null() || !persist_edit(owner, parent) { return; }
        let result = (*parent).editor.borrow_mut().open_file(&(*parent).id, &path).map(|_| ());
        match result {
            Ok(()) => {
                render(owner, parent);
                let edit = (*parent).edit;
                DestroyWindow(hwnd);
                SetForegroundWindow(owner);
                SetFocus(edit);
            }
            Err(error) => alert(hwnd, &format!("Could not open the selected file: {error}")),
        }
    }
}

unsafe extern "system" fn proc(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    unsafe {
        if msg == WM_CREATE {
            let owner = GetWindow(hwnd, GW_OWNER);
            let initial = Box::new(RecentState { owner, visible: Vec::new(), initialized: false });
            SetWindowLongPtrW(hwnd, GWLP_USERDATA, Box::into_raw(initial) as isize);
            let instance = GetModuleHandleW(ptr::null());
            let controls = [
                ("EDIT", "", WS_CHILD | WS_VISIBLE | WS_TABSTOP | ES_AUTOHSCROLL as u32, SEARCH),
                ("LISTBOX", "", WS_CHILD | WS_VISIBLE | WS_TABSTOP | WS_VSCROLL | LBS_NOTIFY as u32 | LBS_NOINTEGRALHEIGHT as u32, LIST),
                ("STATIC", "", WS_CHILD | WS_VISIBLE, COUNT),
                ("BUTTON", "Open", WS_CHILD | WS_VISIBLE | WS_TABSTOP | BS_DEFPUSHBUTTON as u32, OPEN),
                ("BUTTON", "Remove", WS_CHILD | WS_VISIBLE | WS_TABSTOP, REMOVE),
                ("BUTTON", "Clear history", WS_CHILD | WS_VISIBLE | WS_TABSTOP, CLEAR),
                ("BUTTON", "Close", WS_CHILD | WS_VISIBLE | WS_TABSTOP, IDCANCEL as usize),
            ];
            for (class, text, style, id) in controls {
                let control = CreateWindowExW(if class == "EDIT" || class == "LISTBOX" { WS_EX_CLIENTEDGE } else { 0 },
                    wide(class).as_ptr(), wide(text).as_ptr(), style, 0, 0, 100, 28, hwnd, id as _, instance, ptr::null());
                if control.is_null() { return -1; }
                SendMessageW(control, WM_SETFONT, GetStockObject(DEFAULT_GUI_FONT) as usize, 1);
            }
            let current = state(hwnd);
            (*current).initialized = true;
            let parent = data(owner);
            if !parent.is_null() { set_caption_theme(hwnd, (*parent).theme); }
            layout(hwnd);
            return 0;
        }
        let current = state(hwnd);
        if current.is_null() { return DefWindowProcW(hwnd, msg, wparam, lparam); }
        match msg {
            WM_GETMINMAXINFO => { let info = &mut *(lparam as *mut MINMAXINFO); info.ptMinTrackSize.x = 600; info.ptMinTrackSize.y = 300; return 0; }
            WM_SIZE => { if (*current).initialized { layout(hwnd); } return 0; }
            WM_ACTIVATE => { if (*current).initialized && (wparam & 0xffff) != WA_INACTIVE as usize { refresh(hwnd); } }
            WM_ERASEBKGND => {
                let parent = data((*current).owner);
                if !parent.is_null() && !(*parent).brushes[1].is_null() {
                    let mut rect = std::mem::zeroed(); GetClientRect(hwnd, &mut rect);
                    FillRect(wparam as _, &rect, (*parent).brushes[1]); return 1;
                }
            }
            WM_CTLCOLOREDIT | WM_CTLCOLORLISTBOX | WM_CTLCOLORSTATIC => {
                let parent = data((*current).owner);
                if !parent.is_null() {
                    let colors = palette((*parent).theme);
                    let index = if msg == WM_CTLCOLORSTATIC { 1 } else { 0 };
                    SetTextColor(wparam as _, colors.text); SetBkColor(wparam as _, colors.colors[index]);
                    return (*parent).brushes[index] as isize;
                }
            }
            APP_THEME_CHANGED => {
                let parent = data((*current).owner);
                if !parent.is_null() {
                    set_caption_theme(hwnd, (*parent).theme);
                    InvalidateRect(hwnd, ptr::null(), 1);
                    for id in [SEARCH, LIST, COUNT] { InvalidateRect(GetDlgItem(hwnd, id as i32), ptr::null(), 1); }
                }
                return 0;
            }
            WM_COMMAND => {
                let id = wparam & 0xffff; let code = (wparam >> 16) & 0xffff;
                if id == SEARCH && code == EN_CHANGE as usize { refresh(hwnd); }
                else if id == OPEN || id == IDOK as usize || (id == LIST && code == LBN_DBLCLK as usize) { open_selected(hwnd); }
                else if id == REMOVE {
                    if let Some(path) = selected(hwnd) {
                        let parent = data((*current).owner);
                        if !parent.is_null() {
                            let result = (*parent).editor.borrow_mut().remove_recent_file(&path);
                            match result { Ok(_) => refresh(hwnd), Err(error) => alert(hwnd, &format!("Could not remove the history entry: {error}")) }
                        }
                    }
                } else if id == CLEAR {
                    let answer = MessageBoxW(hwnd, wide("Clear NR's recent-file history? Your files will not be deleted.").as_ptr(),
                        wide("Clear recent files").as_ptr(), MB_YESNO | MB_ICONQUESTION);
                    if answer == IDYES && IsWindow(hwnd) != 0 {
                        let current = state(hwnd);
                        if !current.is_null() {
                            let parent = data((*current).owner);
                            if !parent.is_null() {
                                let result = (*parent).editor.borrow_mut().clear_recent_files();
                                match result { Ok(()) => refresh(hwnd), Err(error) => alert(hwnd, &format!("Could not clear history: {error}")) }
                            }
                        }
                    }
                } else if id == IDCANCEL as usize { DestroyWindow(hwnd); }
                return 0;
            }
            WM_CLOSE => { DestroyWindow(hwnd); return 0; }
            WM_NCDESTROY => {
                let owner = (*current).owner;
                let parent = data(owner);
                if !parent.is_null() && (*parent).recent_files == hwnd { (*parent).recent_files = ptr::null_mut(); }
                SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0);
                drop(Box::from_raw(current));
            }
            _ => {}
        }
        DefWindowProcW(hwnd, msg, wparam, lparam)
    }
}
