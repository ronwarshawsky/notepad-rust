//! Bounded background checks for the foreground editor's viewport and paste.
use super::*;
use rust_notepad::spellcheck::{self, Issue};
use std::sync::atomic::Ordering;
use std::sync::mpsc::{self, Receiver, TryRecvError};
use windows_sys::Win32::Globalization::GetUserDefaultLocaleName;

const TIMER: usize = 0x4e5a;
const INDICATOR: usize = 8;
const MAX_BATCH: usize = 16 * 1024;
const MAX_ROWS: usize = 128;

#[derive(Clone)]
struct Segment { start: usize, text: String }
struct Job { tab: String, generation: u64, dictionary: u64, segments: Vec<Segment> }
struct Paste { tab: String, generation: u64, next: usize, end: usize }
pub(super) struct VisibleSpelling {
    view_generation: Option<u64>,
    paste: Option<Paste>,
    pending: Option<(Job, Receiver<Result<Vec<(usize, usize)>, String>>)>,
}
impl VisibleSpelling {
    pub(super) fn new() -> Self { Self { view_generation: None, paste: None, pending: None } }
}

unsafe fn active(owner: HWND, state: *mut WindowData) -> bool {
    unsafe { !state.is_null() && !(*state).edit.is_null() && (*state).display_safe.get() && GetForegroundWindow() == owner }
}

pub(super) unsafe fn schedule(owner: HWND, state: *mut WindowData) {
    unsafe {
        if state.is_null() || GetForegroundWindow() != owner || (*state).loading.get() { return; }
        let mut visible = (*state).visible_spelling.borrow_mut();
        visible.view_generation = Some((*state).history_generation.get());
        if SetTimer(owner, TIMER, 350, None) == 0 { visible.view_generation = None; }
    }
}

pub(super) unsafe fn pasted(owner: HWND, state: *mut WindowData, start: usize, end: usize) {
    unsafe {
        if end <= start || !active(owner, state) { return; }
        let Some(tab) = active_tab_id(state) else { return; };
        let mut visible = (*state).visible_spelling.borrow_mut();
        let generation = (*state).history_generation.get();
        visible.paste = Some(Paste { tab, generation, next: start, end });
        visible.view_generation = Some(generation);
        if SetTimer(owner, TIMER, 350, None) == 0 { visible.paste = None; visible.view_generation = None; }
    }
}

unsafe fn read_range(edit: HWND, start: usize, end: usize) -> Option<String> {
    unsafe {
        let length = usize::try_from(SendMessageW(edit, 2006, 0, 0)).ok()?;
        if start >= end || end > length || end - start > MAX_BATCH { return None; }
        let pointer = SendMessageW(edit, 2643, start, (end - start) as isize) as *const u8; // SCI_GETRANGEPOINTER
        if pointer.is_null() { return None; }
        std::str::from_utf8(std::slice::from_raw_parts(pointer, end - start)).ok().map(str::to_owned)
    }
}

unsafe fn viewport(edit: HWND) -> Vec<Segment> {
    unsafe {
        let mut rect = std::mem::zeroed();
        if GetClientRect(edit, &mut rect) == 0 || rect.right <= 0 || rect.bottom <= 0 { return Vec::new(); }
        let height = SendMessageW(edit, 2279, 0, 0); // SCI_TEXTHEIGHT
        if height <= 0 { return Vec::new(); }
        let mut segments = Vec::new();
        let mut previous_end = 0usize;
        let mut total = 0usize;
        let rows = ((rect.bottom as usize / height as usize) + 1).min(MAX_ROWS);
        for row in 0..rows {
            let y = (row as isize * height + height / 2).min(rect.bottom as isize - 1);
            let first = SendMessageW(edit, 2022, 0, y); // SCI_POSITIONFROMPOINT
            let last = SendMessageW(edit, 2022, (rect.right - 1) as usize, y);
            if first < 0 || last <= first { continue; }
            let mut start = first as usize;
            let mut end = last as usize;
            let word_start = SendMessageW(edit, 2266, start, 1).max(0) as usize;
            let word_end = SendMessageW(edit, 2267, end, 1).max(0) as usize;
            if start.saturating_sub(word_start) <= 256 { start = word_start; }
            else { start = SendMessageW(edit, 2267, start, 1).max(0) as usize; }
            if word_end.saturating_sub(end) <= 256 { end = word_end; }
            else { end = SendMessageW(edit, 2266, end, 1).max(0) as usize; }
            start = start.max(previous_end);
            let remaining = MAX_BATCH.saturating_sub(total);
            if remaining == 0 { break; }
            if end.saturating_sub(start) > remaining {
                end = start + remaining;
                while end > start && SendMessageW(edit, 2007, end, 0) & 0xc0 == 0x80 { end -= 1; }
                let boundary = SendMessageW(edit, 2266, end, 1).max(0) as usize;
                if boundary > start { end = boundary; }
            }
            if let Some(text) = read_range(edit, start, end) {
                total += text.len();
                previous_end = end;
                segments.push(Segment { start, text });
            }
        }
        segments
    }
}

fn byte_offset(text: &str, units: u32) -> Option<usize> {
    let mut offset = 0u32;
    for (byte, ch) in text.char_indices() {
        if offset == units { return Some(byte); }
        offset += ch.len_utf16() as u32;
    }
    (offset == units).then_some(text.len())
}

fn check(language: &str, segments: &[Segment], ignored: &[String]) -> Result<Vec<(usize, usize)>, String> {
    let mut source = String::new();
    let mut ranges = Vec::with_capacity(segments.len());
    let mut units = 0u32;
    for segment in segments {
        let start = units;
        units += segment.text.encode_utf16().count() as u32;
        ranges.push((start, units));
        source.push_str(&segment.text);
        source.push('\n');
        units += 1;
    }
    let issues: Vec<Issue> = spellcheck::check_with_ignored(language, &source, ignored)?;
    let mut marks = Vec::new();
    for issue in issues {
        let Some(end) = issue.start.checked_add(issue.length) else { continue; };
        for (segment, (start, limit)) in segments.iter().zip(&ranges) {
            if issue.start < *start || end > *limit { continue; }
            if let (Some(first), Some(last)) = (byte_offset(&segment.text, issue.start - start), byte_offset(&segment.text, end - start)) {
                if last > first { marks.push((segment.start + first, segment.start + last)); }
            }
            break;
        }
    }
    Ok(marks)
}

pub(super) unsafe fn timer(owner: HWND, state: *mut WindowData, id: usize) -> bool {
    if id != TIMER { return false; }
    unsafe {
        let mut visible = (*state).visible_spelling.borrow_mut();
        if !active(owner, state) {
            visible.view_generation = None; visible.paste = None; visible.pending = None;
            KillTimer(owner, TIMER);
            return true;
        }
        let tab = active_tab_id(state);
        let generation = (*state).history_generation.get();
        if let Some((job, receiver)) = visible.pending.take() {
            match receiver.try_recv() {
                Err(TryRecvError::Empty) => visible.pending = Some((job, receiver)),
                Ok(Ok(marks)) if tab.as_deref() == Some(&job.tab) && generation == job.generation
                    && auto_spelling::dictionary_version() == job.dictionary => {
                    let edit = (*state).edit;
                    if job.segments.iter().all(|segment| read_range(edit, segment.start, segment.start + segment.text.len()).as_deref() == Some(segment.text.as_str())) {
                        for segment in &job.segments { auto_spelling::clear_range(edit, segment.start, segment.start + segment.text.len()); }
                        let previous = SendMessageW(edit, 2501, 0, 0);
                        SendMessageW(edit, 2080, INDICATOR, 1);
                        SendMessageW(edit, 2082, INDICATOR, 0x000000dd);
                        SendMessageW(edit, 2500, INDICATOR, 0);
                        for (start, end) in marks {
                            if !auto_spelling::technical_at(edit, start, end) {
                                SendMessageW(edit, 2504, start, (end - start) as isize);
                            }
                        }
                        SendMessageW(edit, 2500, previous as usize, 0);
                    }
                }
                _ => {}
            }
        }
        if visible.pending.is_none() && (visible.view_generation.is_some() || visible.paste.is_some())
            && auto_spelling::WORKER_BUSY.compare_exchange(false, true, Ordering::AcqRel, Ordering::Relaxed).is_ok() {
            let mut segments = Vec::new();
            let edit = (*state).edit;
            if let Some(requested) = visible.view_generation.take() {
                if requested == generation { segments = viewport(edit); }
            } else if let Some(mut paste) = visible.paste.take() {
                if tab.as_deref() == Some(&paste.tab) && generation == paste.generation && paste.next < paste.end {
                    let mut end = paste.next.saturating_add(MAX_BATCH).min(paste.end);
                    if end < paste.end {
                        while end > paste.next && SendMessageW(edit, 2007, end, 0) & 0xc0 == 0x80 { end -= 1; }
                        let boundary = SendMessageW(edit, 2266, end, 1).max(0) as usize;
                        if boundary > paste.next { end = boundary; }
                        else { end = SendMessageW(edit, 2267, end, 1).max(end as isize) as usize; }
                    }
                    if let Some(text) = read_range(edit, paste.next, end) { segments.push(Segment { start: paste.next, text }); }
                    paste.next = end.max(paste.next + 1);
                    if paste.next < paste.end { visible.paste = Some(paste); }
                }
            }
            if let (Some(tab), false) = (tab, segments.is_empty()) {
                let mut locale = [0u16; 85];
                let count = GetUserDefaultLocaleName(locale.as_mut_ptr(), locale.len() as i32);
                if count > 1 {
                    let language = String::from_utf16_lossy(&locale[..count as usize - 1]);
                    let ignored = spelling_ui::ignored(&tab, &language);
                    let work = segments.clone();
                    let job = Job { tab, generation, dictionary: auto_spelling::dictionary_version(), segments };
                    let (sender, receiver) = mpsc::channel();
                    if std::thread::Builder::new().name("nr-visible-spellcheck".into()).spawn(move || {
                        struct BusyGuard;
                        impl Drop for BusyGuard { fn drop(&mut self) { auto_spelling::WORKER_BUSY.store(false, Ordering::Release); } }
                        let _guard = BusyGuard;
                        let _ = sender.send(check(&language, &work, &ignored));
                    }).is_ok() { visible.pending = Some((job, receiver)); }
                    else { auto_spelling::WORKER_BUSY.store(false, Ordering::Release); }
                } else { auto_spelling::WORKER_BUSY.store(false, Ordering::Release); }
            } else { auto_spelling::WORKER_BUSY.store(false, Ordering::Release); }
        }
        if visible.pending.is_none() && visible.view_generation.is_none() && visible.paste.is_none() { KillTimer(owner, TIMER); }
        true
    }
}
