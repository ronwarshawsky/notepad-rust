//! A clickable suggestion for an underlined word, using Scintilla's call tip.
use super::*;
use rust_notepad::{scintilla_offsets, spellcheck};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, TryRecvError};
use std::time::{Duration, Instant};
use windows_sys::Win32::Globalization::GetUserDefaultLocaleName;

const TIMER: usize = 0x4e58;
const INDICATOR: usize = 8;
static WORKER_BUSY: AtomicBool = AtomicBool::new(false);

struct Word { tab: String, start: usize, marked: usize, text: String, language: String }
struct Suggestion { word: Word, replacement: String, outside_since: Option<Instant> }
pub(super) struct SpellTip {
    queued: Option<Word>,
    pending: Option<(Word, Receiver<Result<Vec<String>, String>>)>,
    shown: Option<Suggestion>,
    last_correction: Option<Word>,
}
impl SpellTip {
    pub(super) fn new() -> Self { Self { queued: None, pending: None, shown: None, last_correction: None } }
}

unsafe fn word_at(state: *mut WindowData, position: isize) -> Option<Word> {
    unsafe {
        if position < 0 || !(*state).display_safe.get() { return None; }
        let edit = (*state).edit;
        let mut position = position as usize;
        if SendMessageW(edit, 2507, INDICATOR, position as isize) == 0 {
            if position == 0 || SendMessageW(edit, 2507, INDICATOR, (position - 1) as isize) == 0 { return None; }
            position -= 1;
        }
        let start = SendMessageW(edit, 2266, position, 1).max(0) as usize;
        let end = SendMessageW(edit, 2267, position, 1).max(0) as usize;
        let text = auto_spelling::text_at(edit, start, end)?;
        let tab = active_tab_id(state)?;
        let mut locale = [0u16; 85];
        let count = GetUserDefaultLocaleName(locale.as_mut_ptr(), locale.len() as i32);
        if count <= 1 { return None; }
        let language = String::from_utf16_lossy(&locale[..count as usize - 1]);
        Some(Word { tab, start, marked: position, text, language })
    }
}

unsafe fn current(state: *mut WindowData, word: &Word) -> bool {
    unsafe {
        if !(*state).display_safe.get() || active_tab_id(state).as_deref() != Some(&word.tab) { return false; }
        let edit = (*state).edit;
        let end = word.start + word.text.len();
        auto_spelling::text_at(edit, word.start, end).as_deref() == Some(word.text.as_str())
            && SendMessageW(edit, 2266, word.start, 1) == word.start as isize
            && SendMessageW(edit, 2267, word.start, 1) == end as isize
            && SendMessageW(edit, 2507, INDICATOR, word.marked as isize) != 0
    }
}

unsafe fn pointer_over_word(edit: HWND, word: &Word) -> bool {
    unsafe {
        let mut point = windows_sys::Win32::Foundation::POINT { x: 0, y: 0 };
        if GetCursorPos(&mut point) == 0 || WindowFromPoint(point) != edit || ScreenToClient(edit, &mut point) == 0 { return false; }
        let position = SendMessageW(edit, 2023, point.x as usize, point.y as isize); // SCI_POSITIONFROMPOINTCLOSE
        position >= word.start as isize && position <= (word.start + word.text.len()) as isize
    }
}

unsafe fn pointer_over_tip(edit: HWND) -> bool {
    unsafe {
        let mut point = windows_sys::Win32::Foundation::POINT { x: 0, y: 0 };
        if GetCursorPos(&mut point) == 0 { return false; }
        let window = WindowFromPoint(point);
        if window.is_null() || GetWindow(window, GW_OWNER) != edit { return false; }
        let mut class = [0u16; 32];
        let length = GetClassNameW(window, class.as_mut_ptr(), class.len() as i32).max(0) as usize;
        String::from_utf16_lossy(&class[..length]) == "CallTip"
    }
}

pub(super) unsafe fn cancel(owner: HWND, state: *mut WindowData) {
    unsafe {
        let mut tip = (*state).spell_tip.borrow_mut();
        tip.queued = None;
        tip.pending = None;
        tip.shown = None;
        KillTimer(owner, TIMER);
        SendMessageW((*state).edit, 2201, 0, 0); // SCI_CALLTIPCANCEL
    }
}

pub(super) unsafe fn dwell(owner: HWND, state: *mut WindowData, position: isize) {
    unsafe {
        let Some(word) = word_at(state, position) else { return; };
        let mut tip = (*state).spell_tip.borrow_mut();
        tip.pending = None;
        tip.shown = None;
        tip.queued = Some(word);
        SendMessageW((*state).edit, 2201, 0, 0);
        if SetTimer(owner, TIMER, 100, None) == 0 { tip.queued = None; }
    }
}

pub(super) unsafe fn timer(owner: HWND, state: *mut WindowData, id: usize) -> bool {
    if id != TIMER { return false; }
    unsafe {
        let mut tip = (*state).spell_tip.borrow_mut();
        let edit = (*state).edit;
        if let Some((word, receiver)) = tip.pending.take() {
            match receiver.try_recv() {
                Err(TryRecvError::Empty) => tip.pending = Some((word, receiver)),
                Ok(Ok(suggestions)) if current(state, &word) && pointer_over_word(edit, &word) => {
                    if let Some(replacement) = suggestions.into_iter().find(|s| !s.is_empty() && s.chars().count() <= 128 && !s.chars().any(char::is_control)) {
                        if let Ok(label) = std::ffi::CString::new(format!("Click to replace with: {replacement}")) {
                            SendMessageW(edit, 2200, word.start, label.as_ptr() as isize); // SCI_CALLTIPSHOW
                            tip.shown = Some(Suggestion { word, replacement, outside_since: None });
                        }
                    }
                }
                _ => {}
            }
        }
        if let Some(shown) = tip.shown.as_mut() {
            if SendMessageW(edit, 2202, 0, 0) == 0 || !current(state, &shown.word) {
                tip.shown = None;
            } else if pointer_over_word(edit, &shown.word) || pointer_over_tip(edit) {
                shown.outside_since = None;
            } else if shown.outside_since.get_or_insert_with(Instant::now).elapsed() >= Duration::from_millis(800) {
                SendMessageW(edit, 2201, 0, 0);
                tip.shown = None;
            }
        }
        if tip.pending.is_none() && tip.queued.is_some()
            && WORKER_BUSY.compare_exchange(false, true, Ordering::AcqRel, Ordering::Relaxed).is_ok() {
            let word = tip.queued.take().unwrap();
            if current(state, &word) && pointer_over_word(edit, &word) {
                let text = word.text.clone();
                let language = word.language.clone();
                let (sender, receiver) = mpsc::channel();
                if std::thread::Builder::new().name("nr-spelling-tip".into()).spawn(move || {
                    struct BusyGuard;
                    impl Drop for BusyGuard { fn drop(&mut self) { WORKER_BUSY.store(false, Ordering::Release); } }
                    let _guard = BusyGuard;
                    let _ = sender.send(spellcheck::suggestions(&language, &text));
                }).is_ok() { tip.pending = Some((word, receiver)); }
                else { WORKER_BUSY.store(false, Ordering::Release); }
            } else { WORKER_BUSY.store(false, Ordering::Release); }
        }
        if tip.pending.is_none() && tip.queued.is_none() && tip.shown.is_none() { KillTimer(owner, TIMER); }
        true
    }
}

pub(super) unsafe fn click(owner: HWND, state: *mut WindowData) {
    unsafe {
        let shown = (*state).spell_tip.borrow_mut().shown.take();
        SendMessageW((*state).edit, 2201, 0, 0);
        KillTimer(owner, TIMER);
        let Some(shown) = shown else { return; };
        if !current(state, &shown.word) { return; }
        let edit = (*state).edit;
        let Some(start) = scintilla_offsets::utf16_from_byte(edit, shown.word.start) else { return; };
        let Some(end) = scintilla_offsets::utf16_from_byte(edit, shown.word.start + shown.word.text.len()) else { return; };
        let Ok(original) = read_edit(edit) else { return; };
        let mut expected = original.clone();
        let end_byte = shown.word.start + shown.word.text.len();
        if !expected.is_char_boundary(shown.word.start) || !expected.is_char_boundary(end_byte) || end_byte > expected.len() { return; }
        expected.replace_range(shown.word.start..end_byte, &shown.replacement);
        match replace_verified(owner, state, (start as usize, end as usize), &shown.replacement, &expected, &original) {
            Ok(()) => {
                auto_spelling::clear_range(edit, shown.word.start, shown.word.start + shown.replacement.len());
                (*state).spell_tip.borrow_mut().last_correction = Some(shown.word);
            }
            Err(error) => alert(owner, &error),
        }
    }
}

/// Undoing a correction restores the previously verified misspelling's marker.
pub(super) unsafe fn after_history(state: *mut WindowData) {
    unsafe {
        let tip = (*state).spell_tip.borrow();
        let Some(word) = tip.last_correction.as_ref() else { return; };
        if active_tab_id(state).as_deref() != Some(&word.tab)
            || spelling_ui::ignored(&word.tab, &word.language).iter().any(|ignored| ignored.to_lowercase() == word.text.to_lowercase()) { return; }
        let edit = (*state).edit;
        let end = word.start + word.text.len();
        if auto_spelling::text_at(edit, word.start, end).as_deref() != Some(word.text.as_str())
            || SendMessageW(edit, 2266, word.start, 1) != word.start as isize
            || SendMessageW(edit, 2267, word.start, 1) != end as isize { return; }
        let previous = SendMessageW(edit, 2501, 0, 0);
        SendMessageW(edit, 2500, INDICATOR, 0);
        SendMessageW(edit, 2504, word.start, word.text.len() as isize);
        SendMessageW(edit, 2500, previous as usize, 0);
    }
}
