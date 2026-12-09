//! Shared native menu bitmaps. Windows still owns layout, text, checks and input.
use super::*;
use std::collections::HashMap;
use windows_sys::Win32::Graphics::Gdi::{
    BITMAPINFO, BI_RGB, COLOR_MENUTEXT, CreateCompatibleDC, CreateDIBSection,
    DIBSECTION, DIB_RGB_COLORS, DT_CENTER, DeleteDC, GdiFlush, GetObjectW, GetSysColor, HBITMAP, SelectObject,
};

struct Icons(HashMap<u16, HBITMAP>);
impl Drop for Icons {
    fn drop(&mut self) { for bitmap in self.0.values() { unsafe { DeleteObject(*bitmap as _); } } }
}
thread_local! { static ICONS: RefCell<Icons> = RefCell::new(Icons(HashMap::new())); }

fn tinted_pixel(alpha: u8, color: u32) -> u32 {
    let alpha = u32::from(alpha);
    let blue = ((color >> 16) & 255) * alpha / 255;
    let green = ((color >> 8) & 255) * alpha / 255;
    let red = (color & 255) * alpha / 255;
    (alpha << 24) | (red << 16) | (green << 8) | blue
}

/// Recolor the existing DIBs in place; menus still hold their bitmap handles.
pub unsafe fn refresh_colors() -> bool {
    unsafe {
        GdiFlush();
        let color = GetSysColor(COLOR_MENUTEXT);
        ICONS.with(|icons| {
            for bitmap in icons.borrow().0.values() {
                let mut section: DIBSECTION = std::mem::zeroed();
                if GetObjectW(*bitmap as _, std::mem::size_of::<DIBSECTION>() as i32, (&mut section as *mut DIBSECTION).cast())
                    != std::mem::size_of::<DIBSECTION>() as i32
                    || section.dsBm.bmWidth != 16 || !matches!(section.dsBm.bmHeight, 16 | -16)
                    || section.dsBm.bmWidthBytes != 64
                    || section.dsBm.bmBitsPixel != 32 || section.dsBm.bmBits.is_null() { return false; }
                for pixel in std::slice::from_raw_parts_mut(section.dsBm.bmBits.cast::<u32>(), 16 * 16) {
                    *pixel = tinted_pixel((*pixel >> 24) as u8, color);
                }
            }
            true
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    #[ntest::timeout(5000)]
    fn icon_tint_preserves_alpha_and_uses_windows_color_channels() {
        assert_eq!(tinted_pixel(255, 0), 0xff00_0000);
        assert_eq!(tinted_pixel(255, 0x00ff_ffff), 0xffff_ffff);
        assert_eq!(tinted_pixel(128, 0x0000_00ff), 0x8080_0000);
        assert_eq!(tinted_pixel(0, 0x00ff_ffff), 0);
    }

    #[test]
    #[ntest::timeout(5000)]
    fn existing_native_bitmap_is_recolored_without_replacing_its_handle() {
        unsafe {
            let bitmap = create_bitmap(0xE8DD).expect("could not create the Windows test bitmap");
            ICONS.with(|icons| { icons.borrow_mut().0.insert(0xE8DD, bitmap); });
            let mut section: DIBSECTION = std::mem::zeroed();
            assert_eq!(GetObjectW(bitmap as _, std::mem::size_of::<DIBSECTION>() as i32, (&mut section as *mut DIBSECTION).cast()), std::mem::size_of::<DIBSECTION>() as i32);
            assert!(!section.dsBm.bmBits.is_null());
            let current = GetSysColor(COLOR_MENUTEXT);
            {
                let pixels = std::slice::from_raw_parts_mut(section.dsBm.bmBits.cast::<u32>(), 16 * 16);
                assert!(pixels.iter().any(|pixel| *pixel >> 24 != 0));
                for pixel in pixels { *pixel = tinted_pixel((*pixel >> 24) as u8, current ^ 0x00ff_ffff); }
            }
            assert!(refresh_colors());
            let pixels = std::slice::from_raw_parts(section.dsBm.bmBits.cast::<u32>(), 16 * 16);
            for pixel in pixels { assert_eq!(*pixel, tinted_pixel((*pixel >> 24) as u8, current)); }
            assert_eq!(ICONS.with(|icons| *icons.borrow().0.get(&0xE8DD).unwrap()), bitmap);
        }
    }
}

// Segoe MDL2 Assets ships with Windows and provides the same symbols at each DPI.
fn glyph(id: usize) -> Option<u16> {
    Some(match id {
        CMD_NEW_TAB => 0xE710, CMD_NEW_WINDOW => 0xE8A7, CMD_SPLIT_TABS => 0xE89A,
        CMD_CLOSE_TAB => 0xE711, CMD_OPEN_FILE => 0xE8E5, CMD_RECENT_FILES => 0xE81C,
        CMD_SAVE => 0xE74E, CMD_SAVE_AS => 0xE792, CMD_PAGE_SETUP => 0xE713,
        CMD_PRINT_FIELDS => 0xE8A5, CMD_PRINT => 0xE749, CMD_IMPORT => 0xE8B5,
        CMD_TEMP_RECOVERY => 0xE81C, CMD_IMPORT_LEGACY => 0xE8B6,
        CMD_UNDO => 0xE7A7, CMD_REDO => 0xE7A6, CMD_CUT => 0xE8C6,
        CMD_COPY => 0xE8C8, CMD_PASTE => 0xE77F, CMD_DELETE => 0xE74D,
        CMD_SELECT_ALL => 0xE8B3, CMD_FIND => 0xE721, CMD_FIND_NEXT => 0xE72A,
        CMD_FIND_PREVIOUS => 0xE72B, CMD_REPLACE => 0xE8AB, CMD_GOTO => 0xE8AD,
        CMD_INSERT_DATETIME => 0xE787, CMD_SPELLING => 0xF87B,
        CMD_ENCODING_UTF8 | CMD_ENCODING_UTF8_BOM | CMD_ENCODING_UTF16_LE | CMD_ENCODING_UTF16_BE => 0xE8C1,
        CMD_STARTUP => 0xE768, CMD_RESIDENT => 0xE7F4,
        CMD_THEME_LIGHT => 0xE706, CMD_THEME_DARK => 0xE708, CMD_THEME_GRAY => 0xE790,
        CMD_FONT => 0xE8D2, CMD_EOL_CRLF | CMD_EOL_LF | CMD_EOL_CR => 0xE8A5,
        CMD_VIEW_ALL_TABS => 0xE8A9, CMD_WORD_WRAP => 0xE8E4, CMD_STATUS_BAR => 0xE8A5,
        CMD_MARKDOWN_PREVIEW => 0xE8FF, CMD_ZOOM_IN => 0xE8A3, CMD_ZOOM_OUT => 0xE71F,
        CMD_ZOOM_RESET => 0xE72C,
        FORMAT_HEADING_ID | FORMAT_LIST_ID | FORMAT_BOLD_ID | FORMAT_ITALIC_ID | FORMAT_STRIKE_ID | FORMAT_LINK_ID | FORMAT_TABLE_ID => return format_menu::symbol(id),
        _ => return None,
    })
}

unsafe fn create_bitmap(symbol: u16) -> Option<HBITMAP> {
    unsafe {
        const SIDE: i32 = 16;
        let dc = CreateCompatibleDC(ptr::null_mut());
        if dc.is_null() { return None; }
        let mut info: BITMAPINFO = std::mem::zeroed();
        info.bmiHeader.biSize = std::mem::size_of_val(&info.bmiHeader) as u32;
        info.bmiHeader.biWidth = SIDE;
        info.bmiHeader.biHeight = -SIDE;
        info.bmiHeader.biPlanes = 1;
        info.bmiHeader.biBitCount = 32;
        info.bmiHeader.biCompression = BI_RGB;
        let mut pixels = ptr::null_mut();
        let bitmap = CreateDIBSection(dc, &info, DIB_RGB_COLORS, &mut pixels, ptr::null_mut(), 0);
        let font = CreateFontW(-16, 0, 0, 0, FW_NORMAL as i32, 0, 0, 0,
            DEFAULT_CHARSET as u32, 0, 0, 4, 0, wide("Segoe MDL2 Assets").as_ptr());
        if bitmap.is_null() || font.is_null() || pixels.is_null() {
            if !bitmap.is_null() { DeleteObject(bitmap as _); }
            if !font.is_null() { DeleteObject(font as _); }
            DeleteDC(dc);
            return None;
        }
        let old_bitmap = SelectObject(dc, bitmap as _);
        let old_font = SelectObject(dc, font as _);
        std::ptr::write_bytes(pixels.cast::<u8>(), 0, (SIDE * SIDE * 4) as usize);
        SetBkMode(dc, TRANSPARENT as i32);
        SetTextColor(dc, 0x00ff_ffff);
        let mut rect = windows_sys::Win32::Foundation::RECT { left: 0, top: 0, right: SIDE, bottom: SIDE };
        let mut text = [symbol, 0];
        DrawTextW(dc, text.as_mut_ptr(), 1, &mut rect, DT_SINGLELINE | DT_CENTER | DT_VCENTER | DT_NOPREFIX);
        GdiFlush();
        let color = GetSysColor(COLOR_MENUTEXT);
        for pixel in std::slice::from_raw_parts_mut(pixels.cast::<u32>(), (SIDE * SIDE) as usize) {
            let alpha = (*pixel & 0xff) as u8;
            *pixel = tinted_pixel(alpha, color);
        }
        SelectObject(dc, old_font);
        SelectObject(dc, old_bitmap);
        DeleteObject(font as _);
        DeleteDC(dc);
        Some(bitmap)
    }
}

/// Install icons on every non-separator item in the application's menus.
pub unsafe fn apply(menu: HMENU) -> Result<(), &'static str> { unsafe { apply_level(menu, true) } }
pub unsafe fn apply_popup(menu: HMENU) -> Result<(), &'static str> { unsafe { apply_level(menu, false) } }

unsafe fn assign(menu: HMENU, index: u32, symbol: u16) -> Result<(), &'static str> {
    unsafe {
        let bitmap = ICONS.with(|icons| {
            let mut icons = icons.borrow_mut();
            if let Some(bitmap) = icons.0.get(&symbol) { return Some(*bitmap); }
            let bitmap = create_bitmap(symbol)?;
            icons.0.insert(symbol, bitmap);
            Some(bitmap)
        }).ok_or("Could not create a menu icon.")?;
        let mut update: MENUITEMINFOW = std::mem::zeroed();
        update.cbSize = std::mem::size_of::<MENUITEMINFOW>() as u32;
        update.fMask = MIIM_BITMAP;
        update.hbmpItem = bitmap;
        if SetMenuItemInfoW(menu, index, 1, &update) == 0 { return Err("Could not assign a menu icon."); }
        Ok(())
    }
}

pub unsafe fn apply_tray(menu: HMENU) -> Result<(), &'static str> {
    unsafe {
        for (index, symbol) in [(0, 0xE8A9), (1, 0xE711), (2, 0xE8A7), (4, 0xE8BB)] { assign(menu, index, symbol)?; }
        Ok(())
    }
}

pub unsafe fn apply_symbols(menu: HMENU, symbols: &[u16]) -> Result<(), &'static str> {
    unsafe {
        for (index, symbol) in symbols.iter().enumerate() { assign(menu, index as u32, *symbol)?; }
        Ok(())
    }
}

unsafe fn apply_level(menu: HMENU, top_level: bool) -> Result<(), &'static str> {
    unsafe {
        let count = GetMenuItemCount(menu);
        if count < 0 { return Err("Could not inspect the menu."); }
        for index in 0..count as u32 {
            let mut item: MENUITEMINFOW = std::mem::zeroed();
            item.cbSize = std::mem::size_of::<MENUITEMINFOW>() as u32;
            item.fMask = MIIM_FTYPE | MIIM_ID | MIIM_SUBMENU;
            if GetMenuItemInfoW(menu, index, 1, &mut item) == 0 { return Err("Could not inspect a menu item."); }
            if item.fType & MFT_SEPARATOR != 0 { continue; }
            let id = if item.hSubMenu.is_null() { item.wID as usize } else {
                let first = GetMenuItemID(item.hSubMenu, 0);
                if first == u32::MAX { 0 } else { first as usize }
            };
            if !item.hSubMenu.is_null() { apply_level(item.hSubMenu, false)?; }
            if top_level && item.fType & MFT_OWNERDRAW != 0 { continue; }
            let symbol = if top_level {
                [0xE8B7, 0xE70F, 0xE8C1, 0xE713, 0xE890].get(index as usize).copied().or_else(|| glyph(id)).unwrap_or(0xE713)
            } else { glyph(id).unwrap_or(0xE713) };
            assign(menu, index, symbol)?;
        }
        Ok(())
    }
}
