//! Icon-only formatting commands in the native menu bar.
use super::*;
use windows_sys::Win32::{
    Graphics::Gdi::{COLOR_GRAYTEXT, COLOR_HIGHLIGHT, COLOR_HIGHLIGHTTEXT, COLOR_MENU, COLOR_MENUTEXT, DT_CENTER, GetSysColor, GetSysColorBrush, SelectObject},
    UI::Input::KeyboardAndMouse::{TrackMouseEvent, TRACKMOUSEEVENT, TME_LEAVE, TME_NONCLIENT},
};

const FIRST_ITEM: usize = 5;
const TIP_TIMER: usize = 0x464d;
const MORE_ID: usize = 212;
const ITEMS: [(usize, &str, u16); 7] = [
    (FORMAT_HEADING_ID, "Heading", 0xE8D2),
    (FORMAT_LIST_ID, "List", 0xE8FD),
    (FORMAT_BOLD_ID, "Bold (Ctrl+B)", 0xE8DD),
    (FORMAT_ITALIC_ID, "Italic (Ctrl+I)", 0xE8DB),
    (FORMAT_STRIKE_ID, "Strikethrough (Ctrl+Shift+X)", 0xEDE0),
    (FORMAT_LINK_ID, "Insert link", 0xE71B),
    (FORMAT_TABLE_ID, "Insert table", 0xF0E2),
];

// Windows' menu accessibility provider expects this header at the start of
// owner-drawn item data. The boxes and UTF-16 buffers live for the UI thread.
#[repr(C)]
struct MsaaMenuInfo { signature: u32, length: u32, text: *mut u16 }
#[repr(C)]
struct AccessibleItem { info: MsaaMenuInfo, name: Vec<u16> }
thread_local! { static ACCESSIBLE_ITEMS: RefCell<HashMap<usize, Box<AccessibleItem>>> = RefCell::new(HashMap::new()); }

unsafe fn append_item(menu: HMENU, position: usize, id: usize, label: &str, submenu: HMENU) -> Result<(), &'static str> {
    unsafe {
            let mut label = wide(label);
            let mut item: MENUITEMINFOW = std::mem::zeroed();
            item.cbSize = std::mem::size_of::<MENUITEMINFOW>() as u32;
            item.fMask = MIIM_ID | MIIM_FTYPE | MIIM_STRING;
            item.fType = MFT_OWNERDRAW;
            item.wID = id as u32;
            item.dwTypeData = label.as_mut_ptr();
            item.cch = (label.len() - 1) as u32;
            let accessible = ACCESSIBLE_ITEMS.with(|items| {
                let mut items = items.borrow_mut();
                let entry = items.entry(id).or_insert_with(|| {
                    let mut name = label.clone();
                    let info = MsaaMenuInfo { signature: 0xAA0D_F00D, length: (name.len() - 1) as u32, text: name.as_mut_ptr() };
                    Box::new(AccessibleItem { info, name })
                });
                &mut **entry as *mut AccessibleItem as usize
            });
            item.fMask |= MIIM_DATA;
            item.dwItemData = accessible;
            if !submenu.is_null() { item.fMask |= MIIM_SUBMENU; item.hSubMenu = submenu; }
            if InsertMenuItemW(menu, position as u32, 1, &item) == 0 { return Err("Could not create the formatting menu."); }
        Ok(())
    }
}

pub unsafe fn append(menu: HMENU) -> Result<(), &'static str> {
    unsafe {
        for (position, (id, label, _)) in ITEMS.iter().enumerate() { append_item(menu, FIRST_ITEM + position, *id, label, ptr::null_mut())?; }
    }
    Ok(())
}

pub fn symbol(id: usize) -> Option<u16> {
    if id == MORE_ID { Some(0xE712) } else { ITEMS.iter().find(|item| item.0 == id).map(|item| item.2) }
}

/// Keep the main menu to one row where the five existing menus fit. At small
/// widths, remaining formatting commands move to a native More menu.
pub unsafe fn adjust(hwnd: HWND, state: *mut WindowData, width: i32) {
    unsafe {
        if (*state).format_menu_active.get() || (*state).format_layout_busy.get() { return; }
        let menu = GetMenu(hwnd);
        if menu.is_null() { return; }
        let (mut first, mut view) = (std::mem::zeroed(), std::mem::zeroed());
        if GetMenuItemRect(hwnd, menu, 0, &mut first) == 0 || GetMenuItemRect(hwnd, menu, 4, &mut view) == 0 { return; }
        let base = view.right - first.left;
        let item_width = ITEMS.iter().find_map(|item| item_rect(hwnd, item.0))
            .or_else(|| item_rect(hwnd, MORE_ID)).map(|rect| rect.right - rect.left).filter(|width| *width >= 30).unwrap_or(44);
        let padding = item_width - 30;
        // When even the More icon cannot fit, put the commands in View so
        // the native menu bar does not acquire a second row.
        let visible = if width < base + item_width + 16 { 8 }
            else if width >= base + 7 * item_width + 12 { 7 }
            else { ((width - base - item_width - 16) / item_width).clamp(0, 6) as usize };
        let group_width = if visible == 8 { 0 } else if visible == 7 { 7 * item_width } else { (visible as i32 + 1) * item_width };
        let desired_gap = if visible == 8 { 0 } else { ((width - group_width) / 2 - base).max(0).min((width - base - group_width - 12).max(0)) };
        let gap = desired_gap;
        if visible == (*state).format_visible.get() && gap == (*state).format_gap.get() { return; }
        (*state).format_layout_busy.set(true);
        (*state).format_gap.set(gap);
        (*state).format_padding.set(padding);
        (*state).format_lead.set(if visible == 8 { 0 } else if visible == 0 { MORE_ID } else { FORMAT_HEADING_ID });
        hide_tip(hwnd, state);
        let view_menu = GetSubMenu(menu, 4);
        if !(*state).format_view_menu.is_null() && !view_menu.is_null() {
            let count = GetMenuItemCount(view_menu);
            for position in 0..count {
                if GetSubMenu(view_menu, position) == (*state).format_view_menu {
                    if RemoveMenu(view_menu, position as u32, MF_BYPOSITION) != 0 { DestroyMenu((*state).format_view_menu); }
                    break;
                }
            }
            (*state).format_view_menu = ptr::null_mut();
        }
        while GetMenuItemCount(menu) > FIRST_ITEM as i32 {
            let submenu = GetSubMenu(menu, FIRST_ITEM as i32);
            if RemoveMenu(menu, FIRST_ITEM as u32, MF_BYPOSITION) == 0 { break; }
            if !submenu.is_null() { DestroyMenu(submenu); }
        }
        let mut success = true;
        let direct = if visible == 8 { 0 } else { visible };
        let start = FIRST_ITEM;
        for (position, (id, label, _)) in ITEMS.iter().take(direct).enumerate() {
            if append_item(menu, start + position, *id, label, ptr::null_mut()).is_err() { success = false; break; }
        }
        if success && direct < ITEMS.len() {
            let popup = CreatePopupMenu();
            if popup.is_null() { success = false; }
            else {
                for (id, label, _) in &ITEMS[direct..] {
                    if AppendMenuW(popup, MF_STRING, *id, wide(label).as_ptr()) == 0 { success = false; break; }
                }
                if success && visible == 8 {
                    if view_menu.is_null() || AppendMenuW(view_menu, MF_POPUP, popup as usize, wide("Formatting").as_ptr()) == 0 { success = false; }
                    else { (*state).format_view_menu = popup; }
                } else if success && append_item(menu, start + direct, MORE_ID, "More formatting options", popup).is_err() { success = false; }
                if !success { DestroyMenu(popup); }
            }
        }
        if success {
            (*state).format_visible.set(visible);
            let _ = menu_icons::apply(menu);
            DrawMenuBar(hwnd);
        } else { alert(hwnd, "Could not update the formatting menu."); }
        (*state).format_layout_busy.set(false);
    }
}

pub unsafe fn measure(item: &mut MEASUREITEMSTRUCT, state: *mut WindowData) -> bool {
    if item.CtlType != ODT_MENU || symbol(item.itemID as usize).is_none() { return false; }
    item.itemWidth = 30 + if item.itemID as usize == unsafe { (*state).format_lead.get() } { unsafe { (*state).format_gap.get().max(0) as u32 } } else { 0 };
    item.itemHeight = 32;
    true
}

pub unsafe fn draw(item: &DRAWITEMSTRUCT, state: *mut WindowData) -> bool {
    unsafe {
        if item.CtlType != ODT_MENU { return false; }
        let Some(symbol) = symbol(item.itemID as usize) else { return false; };
        let selected = item.itemState & (ODS_SELECTED | ODS_HOTLIGHT) != 0;
        let background = if selected { COLOR_HIGHLIGHT } else { COLOR_MENU };
        let foreground = if item.itemState & (ODS_DISABLED | ODS_GRAYED) != 0 { COLOR_GRAYTEXT }
            else if selected { COLOR_HIGHLIGHTTEXT } else { COLOR_MENUTEXT };
        let mut icon_rect = item.rcItem;
        if item.itemID as usize == (*state).format_lead.get() && (*state).format_gap.get() > 0 {
            FillRect(item.hDC, &item.rcItem, GetSysColorBrush(COLOR_MENU));
            icon_rect.left = (icon_rect.right - 30 - (*state).format_padding.get()).max(icon_rect.left);
        }
        FillRect(item.hDC, &icon_rect, GetSysColorBrush(background));
        let height = (item.rcItem.bottom - item.rcItem.top - 5).clamp(12, 24);
        let font = CreateFontW(-height, 0, 0, 0, FW_NORMAL as i32, 0, 0, 0,
            DEFAULT_CHARSET as u32, 0, 0, 4, 0, wide("Segoe MDL2 Assets").as_ptr());
        if font.is_null() { return true; }
        let saved = SaveDC(item.hDC);
        let old = SelectObject(item.hDC, font as _);
        SetBkMode(item.hDC, TRANSPARENT as i32);
        SetTextColor(item.hDC, GetSysColor(foreground));
        let mut rect = icon_rect;
        let glyph = [symbol, 0];
        DrawTextW(item.hDC, glyph.as_ptr(), 1, &mut rect, DT_SINGLELINE | DT_VCENTER | DT_CENTER | DT_NOPREFIX);
        SelectObject(item.hDC, old);
        if saved != 0 { RestoreDC(item.hDC, saved); }
        DeleteObject(font as _);
        true
    }
}

unsafe fn raw_item_rect(hwnd: HWND, id: usize) -> Option<windows_sys::Win32::Foundation::RECT> {
    unsafe {
        let menu = GetMenu(hwnd);
        if menu.is_null() { return None; }
        let position = (FIRST_ITEM..GetMenuItemCount(menu).max(0) as usize).find(|position| {
            let mut item: MENUITEMINFOW = std::mem::zeroed();
            item.cbSize = std::mem::size_of::<MENUITEMINFOW>() as u32;
            item.fMask = MIIM_ID;
            GetMenuItemInfoW(menu, *position as u32, 1, &mut item) != 0 && item.wID as usize == id
        })?;
        let mut rect = std::mem::zeroed();
        (GetMenuItemRect(hwnd, menu, position as u32, &mut rect) != 0).then_some(rect)
    }
}

pub unsafe fn item_rect(hwnd: HWND, id: usize) -> Option<windows_sys::Win32::Foundation::RECT> {
    unsafe {
        let mut rect = raw_item_rect(hwnd, id)?;
        let state = data(hwnd);
        if !state.is_null() && (*state).format_lead.get() == id && (*state).format_gap.get() > 0 {
            rect.left = (rect.right - 30 - (*state).format_padding.get()).max(rect.left);
        }
        Some(rect)
    }
}

pub unsafe fn blank_hit(hwnd: HWND, state: *mut WindowData) -> bool {
    unsafe {
        let id = (*state).format_lead.get();
        if id == 0 || (*state).format_gap.get() <= 0 { return false; }
        let (Some(raw), Some(icon)) = (raw_item_rect(hwnd, id), item_rect(hwnd, id)) else { return false; };
        let mut point = std::mem::zeroed();
        GetCursorPos(&mut point) != 0 && point.x >= raw.left && point.x < icon.left && point.y >= raw.top && point.y < raw.bottom
    }
}

pub unsafe fn anchor_rect(hwnd: HWND, id: usize) -> Option<windows_sys::Win32::Foundation::RECT> {
    unsafe { item_rect(hwnd, id).or_else(|| item_rect(hwnd, MORE_ID)).or_else(|| {
        let mut rect = std::mem::zeroed();
        (GetMenuItemRect(hwnd, GetMenu(hwnd), 4, &mut rect) != 0).then_some(rect)
    }) }
}

pub unsafe fn hide_tip(hwnd: HWND, state: *mut WindowData) {
    unsafe {
        KillTimer(hwnd, TIP_TIMER);
        (*state).format_hover.set(None);
        if !(*state).format_tip.is_null() {
            let mut tool: TTTOOLINFOW = std::mem::zeroed();
            tool.cbSize = std::mem::size_of::<TTTOOLINFOW>() as u32;
            tool.hwnd = hwnd;
            tool.uId = 1;
            SendMessageW((*state).format_tip, TTM_TRACKACTIVATE, 0, &tool as *const _ as isize);
        }
    }
}

pub unsafe fn mouse_move(hwnd: HWND, state: *mut WindowData) {
    unsafe {
        let mut point = std::mem::zeroed();
        if GetCursorPos(&mut point) == 0 { hide_tip(hwnd, state); return; }
        let hit = |id| item_rect(hwnd, id).is_some_and(|rect|
            point.x >= rect.left && point.x < rect.right && point.y >= rect.top && point.y < rect.bottom);
        let hovered = ITEMS.iter().position(|item| hit(item.0)).or_else(|| hit(MORE_ID).then_some(ITEMS.len()));
        if hovered != (*state).format_hover.get() {
            hide_tip(hwnd, state);
            (*state).format_hover.set(hovered);
            if hovered.is_some() { SetTimer(hwnd, TIP_TIMER, 600, None); }
        }
        let mut tracking: TRACKMOUSEEVENT = std::mem::zeroed();
        tracking.cbSize = std::mem::size_of::<TRACKMOUSEEVENT>() as u32;
        tracking.dwFlags = TME_LEAVE | TME_NONCLIENT;
        tracking.hwndTrack = hwnd;
        TrackMouseEvent(&mut tracking);
    }
}

pub unsafe fn timer(hwnd: HWND, state: *mut WindowData, id: usize) -> bool {
    unsafe {
        if id != TIP_TIMER { return false; }
        KillTimer(hwnd, TIP_TIMER);
        let Some(index) = (*state).format_hover.get() else { return true; };
        let (id, label) = if index < ITEMS.len() { (ITEMS[index].0, ITEMS[index].1) } else { (MORE_ID, "More formatting options") };
        let Some(rect) = item_rect(hwnd, id) else { return true; };
        if (*state).format_tip.is_null() {
            let tip = CreateWindowExW(WS_EX_TOPMOST, TOOLTIPS_CLASSW, ptr::null(), WS_POPUP | TTS_NOPREFIX | TTS_ALWAYSTIP,
                0, 0, 0, 0, hwnd, ptr::null_mut(), GetModuleHandleW(ptr::null()), ptr::null());
            if tip.is_null() { return true; }
            (*state).format_tip = tip;
            let mut tool: TTTOOLINFOW = std::mem::zeroed();
            tool.cbSize = std::mem::size_of::<TTTOOLINFOW>() as u32;
            tool.uFlags = TTF_TRACK | TTF_ABSOLUTE;
            tool.hwnd = hwnd;
            tool.uId = 1;
            (*state).format_tip_text = wide(label);
            tool.lpszText = (*state).format_tip_text.as_mut_ptr();
            if SendMessageW(tip, TTM_ADDTOOLW, 0, &tool as *const _ as isize) == 0 { DestroyWindow(tip); (*state).format_tip = ptr::null_mut(); return true; }
        }
        (*state).format_tip_text = wide(label);
        let mut tool: TTTOOLINFOW = std::mem::zeroed();
        tool.cbSize = std::mem::size_of::<TTTOOLINFOW>() as u32;
        tool.hwnd = hwnd;
        tool.uId = 1;
        tool.lpszText = (*state).format_tip_text.as_mut_ptr();
        SendMessageW((*state).format_tip, TTM_UPDATETIPTEXTW, 0, &tool as *const _ as isize);
        let position = ((rect.left as u16 as u32) | ((rect.bottom as u16 as u32) << 16)) as isize;
        SendMessageW((*state).format_tip, TTM_TRACKPOSITION, 0, position);
        SendMessageW((*state).format_tip, TTM_TRACKACTIVATE, 1, &tool as *const _ as isize);
        true
    }
}
