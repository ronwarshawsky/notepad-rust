//! Modeless header and footer settings for the current NR run.
use super::*;
use windows_sys::Win32::Foundation::HINSTANCE;
use windows_sys::Win32::Graphics::Gdi::{RedrawWindow, RDW_ALLCHILDREN, RDW_ERASE, RDW_INVALIDATE};
use windows_sys::Win32::System::SystemServices::SS_NOPREFIX;

const HEADER: usize = 601;
const FOOTER: usize = 602;

pub unsafe fn register(instance: HINSTANCE) -> Result<(), String> {
    unsafe {
        let name = wide("RustNotepadPrintFields");
        let mut class: WNDCLASSW = std::mem::zeroed();
        class.lpfnWndProc = Some(proc);
        class.hInstance = instance;
        class.hCursor = LoadCursorW(ptr::null_mut(), IDC_ARROW);
        class.hbrBackground = (COLOR_WINDOW + 1) as _;
        class.lpszClassName = name.as_ptr();
        if RegisterClassW(&class) == 0 { return Err("Could not register the headers and footers window.".into()); }
        Ok(())
    }
}

pub unsafe fn open(owner: HWND, parent: *mut WindowData) -> Result<(), String> {
    unsafe {
        if !(*parent).print_fields.is_null() { SetForegroundWindow((*parent).print_fields); return Ok(()); }
        // Check availability before creating the window, so a concurrent print
        // dialog cannot accidentally replace the stored values.
        printing::header_footer()?;
        let mut bounds = std::mem::zeroed();
        if GetWindowRect(owner, &mut bounds) == 0 { return Err("Could not locate the editor window.".into()); }
        let x = bounds.left + ((bounds.right - bounds.left - 530) / 2).max(0);
        let y = bounds.top + ((bounds.bottom - bounds.top - 260) / 2).max(0);
        let dialog = CreateWindowExW(WS_EX_DLGMODALFRAME | WS_EX_CONTROLPARENT,
            wide("RustNotepadPrintFields").as_ptr(), wide("Headers and footers").as_ptr(),
            WS_CAPTION | WS_SYSMENU | WS_POPUP, x, y, 530, 260, owner, ptr::null_mut(), GetModuleHandleW(ptr::null()), ptr::null());
        if dialog.is_null() { return Err("Could not open headers and footers.".into()); }
        (*parent).print_fields = dialog;
        ShowWindow(dialog, SW_SHOW);
        SetFocus(GetDlgItem(dialog, HEADER as i32));
        Ok(())
    }
}

unsafe fn field(hwnd: HWND, id: usize) -> Result<String, String> {
    unsafe {
        let control = GetDlgItem(hwnd, id as i32);
        let length = GetWindowTextLengthW(control);
        if length < 0 { return Err("Could not read the print field.".into()); }
        let mut buffer = vec![0u16; length as usize + 1];
        if GetWindowTextW(control, buffer.as_mut_ptr(), buffer.len() as i32) != length { return Err("Could not read the print field.".into()); }
        String::from_utf16(&buffer[..length as usize]).map_err(|_| "The print field contains invalid Unicode.".into())
    }
}

unsafe extern "system" fn proc(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    unsafe {
        if msg == WM_CREATE {
            let instance = GetModuleHandleW(ptr::null());
            let controls = [
                ("STATIC", "Header:", WS_CHILD | WS_VISIBLE, 16, 18, 90, 20, 0),
                ("EDIT", "", WS_CHILD | WS_VISIBLE | WS_TABSTOP | ES_AUTOHSCROLL as u32, 110, 15, 380, 25, HEADER),
                ("STATIC", "Footer:", WS_CHILD | WS_VISIBLE, 16, 55, 90, 20, 0),
                ("EDIT", "", WS_CHILD | WS_VISIBLE | WS_TABSTOP | ES_AUTOHSCROLL as u32, 110, 52, 380, 25, FOOTER),
                ("STATIC", "&f file    &d date    &t time    &p page\r\n&l left    &c center    &r right    && ampersand",
                    WS_CHILD | WS_VISIBLE | SS_NOPREFIX as u32, 16, 92, 474, 47, 0),
                ("BUTTON", "OK", WS_CHILD | WS_VISIBLE | WS_TABSTOP | BS_DEFPUSHBUTTON as u32, 302, 166, 90, 28, IDOK as usize),
                ("BUTTON", "Cancel", WS_CHILD | WS_VISIBLE | WS_TABSTOP, 400, 166, 90, 28, IDCANCEL as usize),
            ];
            for (class, text, style, x, y, width, height, id) in controls {
                let control = CreateWindowExW(if class == "EDIT" { WS_EX_CLIENTEDGE } else { 0 }, wide(class).as_ptr(), wide(text).as_ptr(),
                    style, x, y, width, height, hwnd, id as _, instance, ptr::null());
                if control.is_null() { return -1; }
                SendMessageW(control, WM_SETFONT, GetStockObject(DEFAULT_GUI_FONT) as usize, 1);
            }
            let Ok((header, footer)) = printing::header_footer() else { return -1; };
            SetWindowTextW(GetDlgItem(hwnd, HEADER as i32), wide(&header).as_ptr());
            SetWindowTextW(GetDlgItem(hwnd, FOOTER as i32), wide(&footer).as_ptr());
            let parent = data(GetWindow(hwnd, GW_OWNER));
            if !parent.is_null() { set_caption_theme(hwnd, (*parent).theme); }
            return 0;
        }
        match msg {
            WM_ERASEBKGND => {
                let parent = data(GetWindow(hwnd, GW_OWNER));
                if !parent.is_null() && !(*parent).brushes[1].is_null() {
                    let mut rect = std::mem::zeroed(); GetClientRect(hwnd, &mut rect);
                    FillRect(wparam as _, &rect, (*parent).brushes[1]); return 1;
                }
            }
            WM_CTLCOLOREDIT | WM_CTLCOLORSTATIC => {
                let parent = data(GetWindow(hwnd, GW_OWNER));
                if !parent.is_null() {
                    let colors = palette((*parent).theme);
                    let index = if msg == WM_CTLCOLORSTATIC { 1 } else { 0 };
                    SetTextColor(wparam as _, colors.text);
                    SetBkColor(wparam as _, colors.colors[index]);
                    return (*parent).brushes[index] as isize;
                }
            }
            APP_THEME_CHANGED => {
                let parent = data(GetWindow(hwnd, GW_OWNER));
                if !parent.is_null() {
                    set_caption_theme(hwnd, (*parent).theme);
                    RedrawWindow(hwnd, ptr::null(), ptr::null_mut(), RDW_INVALIDATE | RDW_ERASE | RDW_ALLCHILDREN);
                }
                return 0;
            }
            WM_COMMAND => {
                match wparam & 0xffff {
                    value if value == IDOK as usize => {
                        let result = field(hwnd, HEADER).and_then(|header| field(hwnd, FOOTER).and_then(|footer| printing::set_header_footer(header, footer)));
                        match result { Ok(()) => { DestroyWindow(hwnd); }, Err(error) => alert(hwnd, &error) }
                    }
                    value if value == IDCANCEL as usize => { DestroyWindow(hwnd); }
                    _ => {}
                }
                return 0;
            }
            WM_CLOSE => { DestroyWindow(hwnd); return 0; }
            WM_NCDESTROY => {
                let owner = GetWindow(hwnd, GW_OWNER);
                let parent = data(owner);
                if !parent.is_null() && (*parent).print_fields == hwnd { (*parent).print_fields = ptr::null_mut(); }
            }
            _ => {}
        }
        DefWindowProcW(hwnd, msg, wparam, lparam)
    }
}
