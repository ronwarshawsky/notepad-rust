//! Check recently completed words without scanning idle documents.
use super::*;
use rust_notepad::spellcheck::{self, Issue};
use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::{self, Receiver, TryRecvError};
use windows_sys::Win32::Globalization::GetUserDefaultLocaleName;

const TIMER: usize = 0x4e57;
const INDICATOR: usize = 8;
const MAX_WORD_BYTES: usize = 256;
const MAX_PENDING: usize = 64;
pub(super) static WORKER_BUSY: AtomicBool = AtomicBool::new(false);
static DICTIONARY_VERSION: AtomicU64 = AtomicU64::new(0);

struct Word { tab: String, start: usize, text: String, language: String }
struct Mark { start: usize, text: String }
struct SavedMarks { version: u64, marks: Vec<Mark> }
thread_local! { static MARKS: RefCell<HashMap<String, SavedMarks>> = RefCell::new(HashMap::new()); }
pub(super) struct AutoSpelling {
    queued: VecDeque<Word>,
    pending: Option<(Word, u64, Receiver<Result<Vec<Issue>, String>>)>,
    displayed_tab: Option<String>,
}
impl AutoSpelling {
    pub(super) fn new() -> Self { Self { queued: VecDeque::new(), pending: None, displayed_tab: None } }
}

pub(super) unsafe fn text_at(edit: HWND, start: usize, end: usize) -> Option<String> {
    if end <= start || end - start > MAX_WORD_BYTES { return None; }
    let mut bytes = Vec::with_capacity(end - start);
    for position in start..end { bytes.push(unsafe { SendMessageW(edit, 2007, position, 0) } as u8); } // SCI_GETCHARAT
    String::from_utf8(bytes).ok()
}

/// Inspect only a bounded neighborhood around a spelling result.
pub(super) unsafe fn technical_at(edit: HWND, start: usize, end: usize) -> bool {
    unsafe {
        let length = SendMessageW(edit, 2006, 0, 0).max(0) as usize;
        if start >= end || end > length { return false; }
        let mut left = start.saturating_sub(1024);
        let mut right = end.saturating_add(1024).min(length);
        while left < start && SendMessageW(edit, 2007, left, 0) & 0xc0 == 0x80 { left += 1; }
        while right < length && SendMessageW(edit, 2007, right, 0) & 0xc0 == 0x80 { right += 1; }
        let pointer = SendMessageW(edit, 2643, left, (right - left) as isize) as *const u8;
        if pointer.is_null() { return false; }
        let Ok(text) = std::str::from_utf8(std::slice::from_raw_parts(pointer, right - left)) else { return false; };
        let relative_start = start - left;
        let relative_end = end - left;
        let Some(prefix) = text.get(..relative_start) else { return false; };
        let Some(suffix) = text.get(relative_end..) else { return false; };
        let begin = prefix.rfind(char::is_whitespace).map_or(0, |i| i + text[i..].chars().next().unwrap().len_utf8());
        let finish = suffix.find(char::is_whitespace).map_or(text.len(), |i| relative_end + i);
        if (begin == 0 && left != 0) || (finish == text.len() && right != length) { return false; }
        rust_notepad::spell_context::technical_token(&text[begin..finish])
            || ((left == 0 || prefix.contains(['\r', '\n']))
                && rust_notepad::spell_context::quoted_path_contains(text, relative_start, relative_end))
    }
}

pub(super) unsafe fn clear_range(edit: HWND, start: usize, end: usize) {
    if end <= start { return; }
    unsafe {
        let previous = SendMessageW(edit, 2501, 0, 0); // SCI_GETINDICATORCURRENT
        SendMessageW(edit, 2500, INDICATOR, 0);
        SendMessageW(edit, 2505, start, (end - start) as isize);
        SendMessageW(edit, 2500, previous as usize, 0);
    }
}

unsafe fn clear_technical_near(edit: HWND, caret: usize) {
    unsafe {
        let length = SendMessageW(edit, 2006, 0, 0).max(0) as usize;
        let mut position = caret.saturating_sub(1024);
        let limit = caret.saturating_add(1024).min(length);
        while position < limit {
            let marked = SendMessageW(edit, 2507, INDICATOR, position as isize) != 0;
            let end = SendMessageW(edit, 2509, INDICATOR, position as isize).max(0) as usize;
            if end <= position { break; }
            if marked && technical_at(edit, position, end.min(length)) {
                clear_range(edit, position, end.min(length));
            }
            position = end;
        }
    }
}

/// Remove only matching underlines when a word is ignored or added to the dictionary.
pub(super) unsafe fn forget_word(state: *mut WindowData, word: &str) {
    unsafe {
        let edit = (*state).edit;
        let length = SendMessageW(edit, 2006, 0, 0).max(0) as usize;
        let mut position = 0;
        while position < length {
            let value = SendMessageW(edit, 2507, INDICATOR, position as isize);
            let end = SendMessageW(edit, 2509, INDICATOR, position as isize).max(0) as usize;
            if end <= position { break; }
            if value != 0 {
                let start_word = SendMessageW(edit, 2266, position, 1).max(0) as usize;
                let end_word = SendMessageW(edit, 2267, position, 1).max(0) as usize;
                if text_at(edit, start_word, end_word).is_some_and(|text| text.to_lowercase() == word.to_lowercase()) {
                    clear_range(edit, position, end);
                }
            }
            position = end;
        }
    }
}

pub(super) fn dictionary_changed() { DICTIONARY_VERSION.fetch_add(1, Ordering::AcqRel); }
pub(super) fn dictionary_version() -> u64 { DICTIONARY_VERSION.load(Ordering::Acquire) }
pub(super) fn forget_tab(tab: &str) { MARKS.with(|marks| { marks.borrow_mut().remove(tab); }); }
pub(super) unsafe fn forget_displayed(state: *mut WindowData, tab: &str) {
    unsafe {
        let mut auto = (*state).auto_spelling.borrow_mut();
        if auto.displayed_tab.as_deref() == Some(tab) { auto.displayed_tab = None; }
        auto.queued.retain(|word| word.tab != tab);
    }
}

/// Preserve only existing indicator ranges when the shared editor switches tabs.
pub(super) unsafe fn before_render(state: *mut WindowData) {
    unsafe {
        let Some(tab) = (*state).auto_spelling.borrow().displayed_tab.clone() else { return; };
        let edit = (*state).edit;
        let length = SendMessageW(edit, 2006, 0, 0).max(0) as usize;
        let mut marks = Vec::new();
        let mut position = 0;
        while position < length && marks.len() < 1024 {
            let value = SendMessageW(edit, 2507, INDICATOR, position as isize);
            let end = SendMessageW(edit, 2509, INDICATOR, position as isize).max(0) as usize;
            if end <= position { break; }
            if value != 0 {
                if let Some(text) = text_at(edit, position, end) { marks.push(Mark { start: position, text }); }
            }
            position = end;
        }
        MARKS.with(|saved| {
            let mut saved = saved.borrow_mut();
            if marks.is_empty() { saved.remove(&tab); }
            else { saved.insert(tab, SavedMarks { version: DICTIONARY_VERSION.load(Ordering::Acquire), marks }); }
        });
    }
}

pub(super) unsafe fn after_render(state: *mut WindowData, exact: bool) {
    unsafe {
        let tab = active_tab_id(state);
        (*state).auto_spelling.borrow_mut().displayed_tab = tab.clone();
        if !exact { return; }
        let Some(tab) = tab else { return; };
        let edit = (*state).edit;
        MARKS.with(|saved| {
            let saved = saved.borrow();
            let Some(saved) = saved.get(&tab) else { return; };
            if saved.version != DICTIONARY_VERSION.load(Ordering::Acquire) { return; }
            let previous = SendMessageW(edit, 2501, 0, 0);
            SendMessageW(edit, 2080, INDICATOR, 1);
            SendMessageW(edit, 2082, INDICATOR, 0x000000dd);
            SendMessageW(edit, 2500, INDICATOR, 0);
            for mark in &saved.marks {
                let end = mark.start + mark.text.len();
                if text_at(edit, mark.start, end).as_deref() == Some(mark.text.as_str()) {
                    SendMessageW(edit, 2504, mark.start, mark.text.len() as isize);
                }
            }
            SendMessageW(edit, 2500, previous as usize, 0);
        });
    }
}

/// Clear an old underline as soon as the affected word is edited.
pub(super) unsafe fn before_edit(edit: HWND) {
    unsafe {
        let start = SendMessageW(edit, 2143, 0, 0).max(0) as usize; // SCI_GETSELECTIONSTART
        let end = SendMessageW(edit, 2145, 0, 0).max(0) as usize; // SCI_GETSELECTIONEND
        let length = SendMessageW(edit, 2006, 0, 0).max(0) as usize;
        for position in [start.saturating_sub(1), start, end.saturating_sub(1), end] {
            if position < length && SendMessageW(edit, 2507, INDICATOR, position as isize) != 0 {
                let mark_start = SendMessageW(edit, 2508, INDICATOR, position as isize).max(0) as usize;
                let mark_end = SendMessageW(edit, 2509, INDICATOR, position as isize).max(0) as usize;
                clear_range(edit, mark_start, mark_end);
            }
        }
        clear_range(edit, start, end);
    }
}

pub(super) unsafe fn completed(owner: HWND, state: *mut WindowData, character: u32) {
    unsafe {
        let Some(ch) = char::from_u32(character) else { return; };
        if !(ch.is_whitespace() || (ch.is_ascii_punctuation() && ch != '\'' && ch != '-')) { return; }
        if (*state).ime_composing.get() || !(*state).display_safe.get() { return; }
        let edit = (*state).edit;
        let caret = SendMessageW(edit, 2008, 0, 0);
        if caret <= 0 { return; }
        if matches!(ch, '_' | '/' | '\\' | '"') { clear_technical_near(edit, caret as usize); }
        let mut end = SendMessageW(edit, 2417, caret as usize, 0).max(0) as usize; // SCI_POSITIONBEFORE
        if ch == '\r' && end > 0 && SendMessageW(edit, 2007, end, 0) == b'\n' as isize {
            end = SendMessageW(edit, 2417, end, 0).max(0) as usize;
        }
        let start = SendMessageW(edit, 2266, end, 1).max(0) as usize;
        let Some(text) = text_at(edit, start, end) else { return; };
        let Some(tab) = active_tab_id(state) else { return; };
        let mut locale = [0u16; 85];
        let count = GetUserDefaultLocaleName(locale.as_mut_ptr(), locale.len() as i32);
        if count <= 1 { return; }
        let language = String::from_utf16_lossy(&locale[..count as usize - 1]);
        let mut auto = (*state).auto_spelling.borrow_mut();
        if auto.queued.len() == MAX_PENDING { auto.queued.pop_front(); }
        auto.queued.push_back(Word { tab, start, text, language });
        if SetTimer(owner, TIMER, 250, None) == 0 { auto.queued.clear(); }
    }
}

fn utf16_byte(text: &str, offset: u32) -> Option<usize> {
    let mut units = 0u32;
    for (byte, ch) in text.char_indices() {
        if units == offset { return Some(byte); }
        units += ch.len_utf16() as u32;
    }
    (units == offset).then_some(text.len())
}

unsafe fn current(state: *mut WindowData, word: &Word) -> bool {
    unsafe {
        if !(*state).display_safe.get() || active_tab_id(state).as_deref() != Some(&word.tab) { return false; }
        if spelling_ui::ignored(&word.tab, &word.language).iter().any(|ignored| ignored.to_lowercase() == word.text.to_lowercase()) { return false; }
        let edit = (*state).edit;
        let end = word.start + word.text.len();
        if SendMessageW(edit, 2006, 0, 0) <= end as isize { return false; }
        if text_at(edit, word.start, end).as_deref() != Some(word.text.as_str()) { return false; }
        if technical_at(edit, word.start, end) { return false; }
        SendMessageW(edit, 2266, word.start, 1) == word.start as isize
            && SendMessageW(edit, 2267, word.start, 1) == end as isize
    }
}

pub(super) unsafe fn timer(owner: HWND, state: *mut WindowData, id: usize) -> bool {
    if id != TIMER { return false; }
    unsafe {
        let mut auto = (*state).auto_spelling.borrow_mut();
        if let Some((word, version, receiver)) = auto.pending.take() {
            match receiver.try_recv() {
                Err(TryRecvError::Empty) => auto.pending = Some((word, version, receiver)),
                Ok(Ok(issues)) if version == DICTIONARY_VERSION.load(Ordering::Acquire) && current(state, &word) => {
                    let edit = (*state).edit;
                    clear_range(edit, word.start, word.start + word.text.len());
                    let previous = SendMessageW(edit, 2501, 0, 0);
                    SendMessageW(edit, 2080, INDICATOR, 1); // INDIC_SQUIGGLE
                    SendMessageW(edit, 2082, INDICATOR, 0x000000dd); // red, COLORREF
                    SendMessageW(edit, 2500, INDICATOR, 0);
                    for issue in issues {
                        if let (Some(start), Some(end)) = (utf16_byte(&word.text, issue.start),
                            issue.start.checked_add(issue.length).and_then(|end| utf16_byte(&word.text, end))) {
                            if end > start { SendMessageW(edit, 2504, word.start + start, (end - start) as isize); }
                        }
                    }
                    SendMessageW(edit, 2500, previous as usize, 0);
                }
                _ => {}
            }
        }
        if auto.pending.is_none() && !auto.queued.is_empty()
            && WORKER_BUSY.compare_exchange(false, true, Ordering::AcqRel, Ordering::Relaxed).is_ok() {
            let word = auto.queued.pop_front().unwrap();
            if current(state, &word) {
                let ignored = spelling_ui::ignored(&word.tab, &word.language);
                let version = DICTIONARY_VERSION.load(Ordering::Acquire);
                let text = word.text.clone();
                let language = word.language.clone();
                let (sender, receiver) = mpsc::channel();
                if std::thread::Builder::new().name("nr-auto-spellcheck".into()).spawn(move || {
                    struct BusyGuard;
                    impl Drop for BusyGuard { fn drop(&mut self) { WORKER_BUSY.store(false, Ordering::Release); } }
                    let _guard = BusyGuard;
                    let _ = sender.send(spellcheck::check_with_ignored(&language, &text, &ignored));
                }).is_ok() { auto.pending = Some((word, version, receiver)); }
                else { WORKER_BUSY.store(false, Ordering::Release); }
            } else { WORKER_BUSY.store(false, Ordering::Release); }
        }
        if auto.pending.is_none() && auto.queued.is_empty() { KillTimer(owner, TIMER); }
        true
    }
}
