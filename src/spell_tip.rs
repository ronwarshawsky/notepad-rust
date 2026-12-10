//! A clickable suggestion for an underlined word, using Scintilla's call tip.
use super::*;
use rust_notepad::{scintilla_offsets, spellcheck};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, TryRecvError};
use std::time::{Duration, Instant};
use windows_sys::Win32::Globalization::GetUserDefaultLocaleName;

const TIMER: usize = 0x4e58;
const MENU_TIMER: usize = 0x4e59;
const DICTIONARY_TIMER: usize = 0x4e5b;
const INDICATOR: usize = 8;
static WORKER_BUSY: AtomicBool = AtomicBool::new(false);
static MENU_BUSY: AtomicBool = AtomicBool::new(false);

#[derive(Clone)]
struct Word { tab: String, start: usize, marked: usize, text: String, language: String, before: Option<(usize, String)>, after: Option<String> }
#[derive(Clone)]
struct Candidate { start: usize, source: String, replacement: String }
struct Suggestion { word: Word, candidate: Candidate, outside_since: Option<Instant> }
struct MenuRequest { word: Word, point: isize }
pub(super) struct SpellTip {
    queued: Option<Word>,
    pending: Option<(Word, Receiver<Result<Vec<Candidate>, String>>)>,
    shown: Option<Suggestion>,
    last_correction: Option<Word>,
    menu_queued: Option<MenuRequest>,
    menu_pending: Option<(MenuRequest, Receiver<Result<Vec<Candidate>, String>>)>,
    dictionary_pending: Option<Receiver<Result<String, String>>>,
}
impl SpellTip {
    pub(super) fn new() -> Self { Self { queued: None, pending: None, shown: None, last_correction: None, menu_queued: None, menu_pending: None, dictionary_pending: None } }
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
        let length = SendMessageW(edit, 2006, 0, 0).max(0) as usize;
        let before = if start > 1 && SendMessageW(edit, 2007, start - 1, 0) == b' ' as isize {
            let begin = SendMessageW(edit, 2266, start - 1, 1).max(0) as usize;
            auto_spelling::text_at(edit, begin, start - 1).map(|word| (begin, word))
        } else { None };
        let after = if end + 1 < length && SendMessageW(edit, 2007, end, 0) == b' ' as isize {
            let finish = SendMessageW(edit, 2267, end + 1, 1).max(0) as usize;
            auto_spelling::text_at(edit, end + 1, finish)
        } else { None };
        Some(Word { tab, start, marked: position, text, language, before, after })
    }
}

fn candidates(word: &Word) -> Result<Vec<Candidate>, String> {
    let mut variants = Vec::new();
    let mut explore_pair = |start: usize, left: &str, right: &str| {
        if left.chars().count() < 2 || right.chars().count() < 2
            || !left.chars().all(char::is_alphabetic) || !right.chars().all(char::is_alphabetic) { return; }
        let joined = format!("{left}{right}");
        if joined.chars().count() > 128 || left.len() + right.len() + 1 > 256 { return; }
        let source = format!("{left} {right}");
        variants.push(Candidate { start, source: source.clone(), replacement: joined.clone() });
        let offsets: Vec<usize> = joined.char_indices().map(|(offset, _)| offset).chain(std::iter::once(joined.len())).collect();
        let boundary = left.chars().count();
        for distance in 1..=3 {
            for position in [boundary.checked_add(distance), boundary.checked_sub(distance)].into_iter().flatten() {
                if position < 2 || position + 2 >= offsets.len() { continue; }
                let offset = offsets[position];
                variants.push(Candidate { start, source: source.clone(), replacement: format!("{} {}", &joined[..offset], &joined[offset..]) });
            }
        }
    };
    if let Some((start, before)) = &word.before { explore_pair(*start, before, &word.text); }
    if let Some(after) = &word.after { explore_pair(word.start, &word.text, after); }
    // Check all bounded variants together off the UI thread, using the Windows
    // provider to reject candidates containing unrecognized words.
    let mut batch = String::new();
    let mut ranges = Vec::with_capacity(variants.len());
    let mut offset = 0u32;
    for variant in &variants {
        let start = offset;
        offset += variant.replacement.encode_utf16().count() as u32;
        ranges.push((start, offset));
        batch.push_str(&variant.replacement);
        batch.push('\n');
        offset += 1;
    }
    let mut results = Vec::new();
    if !variants.is_empty() {
        if let Ok(issues) = spellcheck::check(&word.language, &batch) {
            for (candidate, (start, end)) in variants.into_iter().zip(ranges) {
                if !issues.iter().any(|issue| issue.start < end && issue.start.saturating_add(issue.length) > start)
                    && !results.iter().any(|existing: &Candidate| existing.replacement == candidate.replacement) {
                    results.push(candidate);
                }
            }
        }
    }
    let ordinary = match spellcheck::suggestions(&word.language, &word.text) {
        Ok(suggestions) => suggestions,
        Err(_) if !results.is_empty() => Vec::new(),
        Err(error) => return Err(error),
    };
    for replacement in ordinary {
        if replacement.is_empty() || replacement.chars().count() > 128 || replacement.chars().any(char::is_control)
            || results.iter().any(|candidate| candidate.replacement == replacement) { continue; }
        results.push(Candidate { start: word.start, source: word.text.clone(), replacement });
    }
    Ok(results)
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
        tip.menu_queued = None;
        tip.menu_pending = None;
        KillTimer(owner, TIMER);
        KillTimer(owner, MENU_TIMER);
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

/// Request the normal editor menu with spelling choices added above its commands.
pub(super) unsafe fn request_context(edit: HWND, state: *mut WindowData, point: isize) -> bool {
    unsafe {
        let position = if point == -1 { SendMessageW(edit, 2008, 0, 0) } else {
            let mut local = windows_sys::Win32::Foundation::POINT {
                x: (point as u16 as i16) as i32,
                y: ((point >> 16) as u16 as i16) as i32,
            };
            if ScreenToClient(edit, &mut local) == 0 { return false; }
            SendMessageW(edit, 2023, local.x as usize, local.y as isize)
        };
        let Some(word) = word_at(state, position) else { return false; };
        let owner = GetParent(edit);
        cancel(owner, state);
        let mut tip = (*state).spell_tip.borrow_mut();
        tip.menu_queued = Some(MenuRequest { word, point });
        if SetTimer(owner, MENU_TIMER, 50, None) == 0 { tip.menu_queued = None; return false; }
        true
    }
}

unsafe fn menu_timer(owner: HWND, state: *mut WindowData) {
    unsafe {
        let mut finished = None;
        {
            let mut tip = (*state).spell_tip.borrow_mut();
            if let Some((request, receiver)) = tip.menu_pending.take() {
                match receiver.try_recv() {
                    Err(TryRecvError::Empty) => tip.menu_pending = Some((request, receiver)),
                    Ok(result) => finished = Some((request, result.unwrap_or_default())),
                    Err(TryRecvError::Disconnected) => finished = Some((request, Vec::new())),
                }
            }
            if finished.is_none() && tip.menu_pending.is_none() && tip.menu_queued.is_some()
                && MENU_BUSY.compare_exchange(false, true, Ordering::AcqRel, Ordering::Relaxed).is_ok() {
                let request = tip.menu_queued.take().unwrap();
                let work = request.word.clone();
                let (sender, receiver) = mpsc::channel();
                if std::thread::Builder::new().name("nr-spelling-menu".into()).spawn(move || {
                    struct BusyGuard;
                    impl Drop for BusyGuard { fn drop(&mut self) { MENU_BUSY.store(false, Ordering::Release); } }
                    let _guard = BusyGuard;
                    let _ = sender.send(candidates(&work));
                }).is_ok() { tip.menu_pending = Some((request, receiver)); }
                else { MENU_BUSY.store(false, Ordering::Release); finished = Some((request, Vec::new())); }
            }
            if tip.menu_pending.is_none() && tip.menu_queued.is_none() { KillTimer(owner, MENU_TIMER); }
        }
        if let Some((request, mut candidates)) = finished {
            if !current(state, &request.word) || GetForegroundWindow() != owner { return; }
            let edit = (*state).edit;
            candidates.retain(|candidate| auto_spelling::text_at(edit, candidate.start, candidate.start + candidate.source.len()).as_deref() == Some(candidate.source.as_str()));
            let labels: Vec<String> = candidates.iter().map(|candidate| candidate.replacement.clone()).collect();
            let selected = show_editor_context_menu(edit, state, request.point, Some(&labels));
            if IsWindow(owner) != 0 && data(owner) == state {
                match selected {
                    Some(EditorMenuChoice::Suggestion(index)) => {
                        if let Some(candidate) = candidates.get(index).cloned() { apply(owner, state, request.word, candidate); }
                    }
                    Some(EditorMenuChoice::AddToDictionary) if current(state, &request.word) => {
                        add_to_dictionary(owner, state, request.word);
                    }
                    _ => {}
                }
            }
        }
    }
}

unsafe fn add_to_dictionary(owner: HWND, state: *mut WindowData, word: Word) {
    unsafe {
        let mut tip = (*state).spell_tip.borrow_mut();
        if tip.dictionary_pending.is_some() { alert(owner, "A dictionary update is already in progress."); return; }
        if SetTimer(owner, DICTIONARY_TIMER, 100, None) == 0 { alert(owner, "Could not monitor the dictionary update."); return; }
        let (sender, receiver) = mpsc::channel();
        match std::thread::Builder::new().name("nr-context-dictionary".into()).spawn(move || {
            let result = spellcheck::add_to_dictionary(&word.language, &word.text).map(|()| {
                auto_spelling::dictionary_changed();
                word.text
            });
            let _ = sender.send(result);
        }) {
            Ok(_) => tip.dictionary_pending = Some(receiver),
            Err(error) => { KillTimer(owner, DICTIONARY_TIMER); alert(owner, &format!("Could not start the dictionary update: {error}")); }
        }
    }
}

pub(super) unsafe fn timer(owner: HWND, state: *mut WindowData, id: usize) -> bool {
    if id == DICTIONARY_TIMER {
        unsafe {
            let result = {
                let mut tip = (*state).spell_tip.borrow_mut();
                match tip.dictionary_pending.as_ref().map(Receiver::try_recv) {
                    Some(Err(TryRecvError::Empty)) => None,
                    Some(Ok(result)) => { tip.dictionary_pending = None; Some(result) },
                    _ => { tip.dictionary_pending = None; Some(Err("The dictionary update stopped unexpectedly.".into())) },
                }
            };
            if let Some(result) = result {
                KillTimer(owner, DICTIONARY_TIMER);
                match result { Ok(word) => auto_spelling::forget_word(state, &word), Err(error) => alert(owner, &error) }
            }
        }
        return true;
    }
    if id == MENU_TIMER { unsafe { menu_timer(owner, state); } return true; }
    if id != TIMER { return false; }
    unsafe {
        let mut tip = (*state).spell_tip.borrow_mut();
        let edit = (*state).edit;
        if let Some((word, receiver)) = tip.pending.take() {
            match receiver.try_recv() {
                Err(TryRecvError::Empty) => tip.pending = Some((word, receiver)),
                Ok(Ok(suggestions)) if current(state, &word) && pointer_over_word(edit, &word) => {
                    if let Some(candidate) = suggestions.into_iter().find(|candidate| {
                        auto_spelling::text_at(edit, candidate.start, candidate.start + candidate.source.len()).as_deref() == Some(candidate.source.as_str())
                    }) {
                        if let Ok(label) = std::ffi::CString::new(format!("Click to replace with: {}", candidate.replacement)) {
                            SendMessageW(edit, 2200, word.start, label.as_ptr() as isize); // SCI_CALLTIPSHOW
                            tip.shown = Some(Suggestion { word, candidate, outside_since: None });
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
                let work = word.clone();
                let (sender, receiver) = mpsc::channel();
                if std::thread::Builder::new().name("nr-spelling-tip".into()).spawn(move || {
                    struct BusyGuard;
                    impl Drop for BusyGuard { fn drop(&mut self) { WORKER_BUSY.store(false, Ordering::Release); } }
                    let _guard = BusyGuard;
                    let _ = sender.send(candidates(&work));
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
        apply(owner, state, shown.word, shown.candidate);
    }
}

unsafe fn apply(owner: HWND, state: *mut WindowData, word: Word, candidate: Candidate) {
    unsafe {
        if !current(state, &word) { return; }
        let edit = (*state).edit;
        let end_byte = candidate.start + candidate.source.len();
        if auto_spelling::text_at(edit, candidate.start, end_byte).as_deref() != Some(candidate.source.as_str()) { return; }
        let Some(start) = scintilla_offsets::utf16_from_byte(edit, candidate.start) else { return; };
        let Some(end) = scintilla_offsets::utf16_from_byte(edit, end_byte) else { return; };
        let Ok(original) = read_edit(edit) else { return; };
        let mut expected = original.clone();
        if !expected.is_char_boundary(candidate.start) || !expected.is_char_boundary(end_byte) || end_byte > expected.len() { return; }
        expected.replace_range(candidate.start..end_byte, &candidate.replacement);
        match replace_verified(owner, state, (start as usize, end as usize), &candidate.replacement, &expected, &original) {
            Ok(()) => {
                auto_spelling::clear_range(edit, candidate.start, candidate.start + candidate.replacement.len());
                (*state).spell_tip.borrow_mut().last_correction = Some(word);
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    #[ntest::timeout(30000)]
    fn recognized_join_is_offered_from_either_fragment() {
        let word = Word { tab: "test".into(), start: 2, marked: 2, text: "founda".into(), language: "en-US".into(),
            before: None, after: Some("tion".into()) };
        let choices = candidates(&word).unwrap();
        assert!(choices.iter().any(|choice| choice.source == "founda tion" && choice.replacement == "foundation"));
        assert!(choices.iter().any(|choice| choice.source == "founda" && choice.replacement == "found"));
        let word = Word { tab: "test".into(), start: 9, marked: 9, text: "tion".into(), language: "en-US".into(),
            before: Some((2, "founda".into())), after: None };
        assert!(candidates(&word).unwrap().iter().any(|choice| choice.start == 2 && choice.source == "founda tion" && choice.replacement == "foundation"));
        let word = Word { tab: "test".into(), start: 0, marked: 0, text: "quuxz".into(), language: "en-US".into(),
            before: None, after: Some("tion".into()) };
        assert!(!candidates(&word).unwrap().iter().any(|choice| choice.replacement == "quuxztion"));
    }

    #[test]
    #[ntest::timeout(30000)]
    fn misplaced_space_suggests_two_recognized_words_from_either_fragment() {
        let left = Word { tab: "test".into(), start: 0, marked: 0, text: "manu".into(), language: "en-US".into(),
            before: None, after: Some("alcommercial".into()) };
        assert!(candidates(&left).unwrap().iter().any(|choice| choice.source == "manu alcommercial" && choice.replacement == "manual commercial"));
        let right = Word { tab: "test".into(), start: 5, marked: 5, text: "alcommercial".into(), language: "en-US".into(),
            before: Some((0, "manu".into())), after: None };
        assert!(candidates(&right).unwrap().iter().any(|choice| choice.source == "manu alcommercial" && choice.replacement == "manual commercial"));
        assert!(!candidates(&left).unwrap().iter().any(|choice| choice.replacement == "manua lcommercial"));
    }
}
