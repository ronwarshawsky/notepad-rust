//! Modeless, on-demand spelling using the installed Windows provider.
use super::*;
use rust_notepad::spellcheck::{self, Correction, Issue};
use std::sync::mpsc::{self, Receiver, TryRecvError};
use windows_sys::Win32::Foundation::HINSTANCE;
use windows_sys::Win32::Globalization::GetUserDefaultLocaleName;
use windows_sys::Win32::Graphics::Gdi::{RedrawWindow, RDW_ALLCHILDREN, RDW_ERASE, RDW_INVALIDATE};

const LANGUAGE: usize = 501;
const WORD: usize = 502;
const SUGGESTIONS: usize = 503;
const REPLACEMENT: usize = 504;
const CHECK: usize = 505;
const SKIP: usize = 506;
const REPLACE: usize = 507;
const STATUS: usize = 508;
const IGNORE_ALL: usize = 509;
const ADD_DICTIONARY: usize = 510;
const REMOVE_DICTIONARY: usize = 511;
const TIMER: usize = 1;

thread_local! {
    // Document-local, in-memory ignores follow a tab when its window changes.
    static IGNORED: RefCell<HashMap<String, HashMap<String, Vec<String>>>> = RefCell::new(HashMap::new());
}

pub(super) fn forget_tab(tab: &str) {
    IGNORED.with(|ignored| { ignored.borrow_mut().remove(tab); });
}

struct Finding { issue: Issue, word: String, suggestions: Vec<String> }
#[derive(Clone, Copy)]
enum DictionaryAction { Add, Remove }
impl DictionaryAction {
    fn confirmation(self) -> &'static str {
        match self { Self::Add => "Added to the Windows dictionary.", Self::Remove => "Removed from the Windows dictionary." }
    }
}
enum WorkerResult { Checked(Option<Finding>), DictionaryUpdated { cursor: u32, action: DictionaryAction } }
struct DialogState {
    owner: HWND,
    tab: String,
    snapshot: String,
    language: String,
    finding: Option<Finding>,
    pending: Option<Receiver<Result<WorkerResult, String>>>,
    dictionary_notice: Option<DictionaryAction>,
}

pub unsafe fn register(instance: HINSTANCE) -> Result<(), String> {
    unsafe {
        let name = wide("RustNotepadSpelling");
        let mut class: WNDCLASSW = std::mem::zeroed();
        class.lpfnWndProc = Some(proc);
        class.hInstance = instance;
        class.hCursor = LoadCursorW(ptr::null_mut(), IDC_ARROW);
        class.hbrBackground = (COLOR_WINDOW + 1) as _;
        class.lpszClassName = name.as_ptr();
        if RegisterClassW(&class) == 0 { return Err("Could not register the spelling window.".into()); }
        Ok(())
    }
}

pub unsafe fn open(owner: HWND, parent: *mut WindowData) -> Result<(), String> {
    unsafe {
        if !(*parent).display_safe.get() { return Err("This tab cannot be checked safely.".into()); }
        if !(*parent).spelling.is_null() { SetForegroundWindow((*parent).spelling); return Ok(()); }
        if !persist_edit(owner, parent) { return Err("The current tab could not be preserved.".into()); }
        let mut bounds = std::mem::zeroed();
        if GetWindowRect(owner, &mut bounds) == 0 { return Err("Could not locate the editor window.".into()); }
        let x = bounds.left + ((bounds.right - bounds.left - 540) / 2).max(0);
        let y = bounds.top + ((bounds.bottom - bounds.top - 340) / 2).max(0);
        let dialog = CreateWindowExW(WS_EX_DLGMODALFRAME | WS_EX_CONTROLPARENT,
            wide("RustNotepadSpelling").as_ptr(), wide("Check spelling").as_ptr(),
            WS_CAPTION | WS_SYSMENU | WS_POPUP, x, y, 540, 340, owner, ptr::null_mut(), GetModuleHandleW(ptr::null()), ptr::null());
        if dialog.is_null() { return Err("Could not open the spelling window.".into()); }
        (*parent).spelling = dialog;
        ShowWindow(dialog, SW_SHOW);
        SetFocus(GetDlgItem(dialog, LANGUAGE as i32));
        Ok(())
    }
}

unsafe fn field(hwnd: HWND, id: usize) -> Result<String, String> {
    unsafe {
        let control = GetDlgItem(hwnd, id as i32);
        let length = GetWindowTextLengthW(control);
        if length < 0 { return Err("Could not read the spelling field.".into()); }
        let mut buffer = vec![0u16; length as usize + 1];
        if GetWindowTextW(control, buffer.as_mut_ptr(), buffer.len() as i32) != length {
            return Err("Could not read the spelling field.".into());
        }
        String::from_utf16(&buffer[..length as usize]).map_err(|_| "The spelling field contains invalid Unicode.".into())
    }
}

unsafe fn status(hwnd: HWND, text: &str) { unsafe { SetWindowTextW(GetDlgItem(hwnd, STATUS as i32), wide(text).as_ptr()); } }
unsafe fn ready(hwnd: HWND, enabled: bool) {
    unsafe {
        EnableWindow(GetDlgItem(hwnd, CHECK as i32), i32::from(enabled));
        EnableWindow(GetDlgItem(hwnd, SKIP as i32), 0);
        EnableWindow(GetDlgItem(hwnd, REPLACE as i32), 0);
        EnableWindow(GetDlgItem(hwnd, IGNORE_ALL as i32), 0);
        EnableWindow(GetDlgItem(hwnd, ADD_DICTIONARY as i32), 0);
        EnableWindow(GetDlgItem(hwnd, REMOVE_DICTIONARY as i32), i32::from(enabled));
    }
}

unsafe fn scan(hwnd: HWND, state: &mut DialogState, cursor: u32) -> Result<(), String> {
    unsafe {
        if state.pending.is_some() { return Ok(()); }
        let parent = data(state.owner);
        if parent.is_null() || !(*parent).display_safe.get() { return Err("The editor is no longer available.".into()); }
        if !persist_edit(state.owner, parent) { return Err("The current tab could not be preserved.".into()); }
        let tab = active_tab_id(parent).ok_or("The current tab is no longer available.")?;
        let snapshot = read_edit((*parent).edit).map_err(str::to_owned)?;
        let language = field(hwnd, LANGUAGE)?.trim().to_owned();
        if language.is_empty() { return Err("Enter a Windows language tag, such as en-US.".into()); }
        let ignored = IGNORED.with(|words| words.borrow().get(&tab)
            .and_then(|languages| languages.get(&language.to_ascii_lowercase())).cloned().unwrap_or_default());
        state.tab = tab;
        state.snapshot = snapshot.clone();
        state.language = language.clone();
        state.finding = None;
        SendMessageW(GetDlgItem(hwnd, SUGGESTIONS as i32), LB_RESETCONTENT, 0, 0);
        SetWindowTextW(GetDlgItem(hwnd, WORD as i32), wide("").as_ptr());
        SetWindowTextW(GetDlgItem(hwnd, REPLACEMENT as i32), wide("").as_ptr());
        ready(hwnd, false);
        status(hwnd, "Checking spelling…");
        let (sender, receiver) = mpsc::channel();
        let worker = std::thread::Builder::new().name("nr-spellcheck".into()).spawn(move || {
            let result = (|| {
                let issues = spellcheck::check_with_ignored(&language, &snapshot, &ignored)?;
                let Some(issue) = issues.into_iter().find(|issue| issue.start.saturating_add(issue.length) > cursor) else { return Ok(WorkerResult::Checked(None)); };
                let units: Vec<u16> = snapshot.encode_utf16().collect();
                let start = issue.start as usize;
                let end = start + issue.length as usize;
                let word = String::from_utf16(units.get(start..end).ok_or("Invalid spelling range")?).map_err(|_| "Invalid spelling range")?;
                let suggestions = match &issue.correction {
                    Correction::Suggestions => spellcheck::suggestions(&language, &word)?,
                    Correction::Replace(text) => vec![text.clone()],
                    Correction::Delete => vec![String::new()],
                    Correction::None => Vec::new(),
                };
                Ok(WorkerResult::Checked(Some(Finding { issue, word, suggestions })))
            })();
            let _ = sender.send(result);
        });
        if let Err(error) = worker {
            ready(hwnd, true);
            return Err(format!("Could not start the spelling check: {error}"));
        }
        state.pending = Some(receiver);
        if SetTimer(hwnd, TIMER, 100, None) == 0 {
            state.pending = None;
            ready(hwnd, true);
            return Err("Could not monitor the spelling check.".into());
        }
        Ok(())
    }
}

unsafe fn change_dictionary(hwnd: HWND, state: &mut DialogState, action: DictionaryAction) -> Result<(), String> {
    unsafe {
        if state.pending.is_some() { return Ok(()); }
        let (word, cursor, language) = match action {
            DictionaryAction::Add => {
                if !still_current(hwnd, state) { return Err("The tab or language changed. Check again.".into()); }
                let finding = state.finding.as_ref().ok_or("Check the document first.")?;
                (finding.word.clone(), finding.issue.start + finding.issue.length, state.language.clone())
            }
            DictionaryAction::Remove => {
                let parent = data(state.owner);
                if parent.is_null() || !(*parent).display_safe.get() { return Err("The editor is no longer available.".into()); }
                if !persist_edit(state.owner, parent) { return Err("The current tab could not be preserved.".into()); }
                let tab = active_tab_id(parent).ok_or("The current tab is no longer available.")?;
                let snapshot = read_edit((*parent).edit).map_err(str::to_owned)?;
                let language = field(hwnd, LANGUAGE)?.trim().to_owned();
                if language.is_empty() { return Err("Enter a Windows language tag, such as en-US.".into()); }
                let (start, end) = edit_selection((*parent).edit);
                if start == end { return Err("Select the word in the editor that you want to remove from the Windows dictionary.".into()); }
                let units: Vec<u16> = snapshot.encode_utf16().collect();
                let selection = units.get(start as usize..end as usize).ok_or("The selected text is no longer available.")?;
                let word = String::from_utf16(selection).map_err(|_| "The selection splits a Unicode character.")?;
                state.tab = tab;
                state.snapshot = snapshot;
                state.language = language.clone();
                state.finding = None;
                (word, start, language)
            }
        };
        // Arm the receiver before starting a worker with a dictionary side effect.
        if SetTimer(hwnd, TIMER, 100, None) == 0 {
            state.finding = None;
            ready(hwnd, true);
            return Err("Could not monitor the dictionary update.".into());
        }
        ready(hwnd, false);
        status(hwnd, match action { DictionaryAction::Add => "Adding the word to the Windows dictionary…", DictionaryAction::Remove => "Removing the selected word from the Windows dictionary…" });
        let (sender, receiver) = mpsc::channel();
        match std::thread::Builder::new().name("nr-dictionary".into()).spawn(move || {
            let result = match action { DictionaryAction::Add => spellcheck::add_to_dictionary(&language, &word),
                DictionaryAction::Remove => spellcheck::remove_from_dictionary(&language, &word) }
                .map(|()| WorkerResult::DictionaryUpdated { cursor, action });
            let _ = sender.send(result);
        }) {
            Ok(_) => { state.pending = Some(receiver); Ok(()) }
            Err(error) => { KillTimer(hwnd, TIMER); ready(hwnd, true); Err(format!("Could not start the dictionary update: {error}")) }
        }
    }
}

unsafe fn still_current(hwnd: HWND, state: &DialogState) -> bool {
    unsafe {
        let parent = data(state.owner);
        !parent.is_null() && (*parent).display_safe.get() && active_tab_id(parent).as_deref() == Some(&state.tab)
            && read_edit((*parent).edit).ok().as_deref() == Some(&state.snapshot)
            && field(hwnd, LANGUAGE).ok().as_deref().map(str::trim) == Some(state.language.as_str())
    }
}

unsafe fn receive(hwnd: HWND, state: &mut DialogState) {
    unsafe {
        let Some(receiver) = state.pending.as_ref() else { return; };
        let result = match receiver.try_recv() {
            Ok(result) => result,
            Err(TryRecvError::Empty) => return,
            Err(TryRecvError::Disconnected) => Err("The Windows spelling check stopped unexpectedly.".into()),
        };
        KillTimer(hwnd, TIMER);
        state.pending = None;
        ready(hwnd, true);
        let current = still_current(hwnd, state);
        let notice = if matches!(&result, Ok(WorkerResult::DictionaryUpdated { .. })) { None } else { state.dictionary_notice.take() };
        match result {
            Err(error) => status(hwnd, &if let Some(action) = notice { format!("{} {error}", action.confirmation()) } else { error }),
            Ok(WorkerResult::DictionaryUpdated { cursor, action }) => {
                if !current { status(hwnd, &format!("{} The tab or language changed; check again.", action.confirmation())); }
                else {
                    state.dictionary_notice = Some(action);
                    if let Err(error) = scan(hwnd, state, cursor) {
                        state.dictionary_notice = None;
                        status(hwnd, &format!("{} {error}", action.confirmation()));
                    }
                }
            }
            Ok(WorkerResult::Checked(_)) if !current => status(hwnd, &if let Some(action) = notice { format!("{} The tab or language changed; check again.", action.confirmation()) } else { "The tab or language changed. Check again.".into() }),
            Ok(WorkerResult::Checked(None)) => status(hwnd, &if let Some(action) = notice { format!("{} No more spelling issues from the current position.", action.confirmation()) } else { "No more spelling issues from the current position.".into() }),
            Ok(WorkerResult::Checked(Some(finding))) => {
                let parent = data(state.owner);
                SendMessageW((*parent).edit, EM_SETSEL, finding.issue.start as usize, (finding.issue.start + finding.issue.length) as isize);
                SendMessageW((*parent).edit, EM_SCROLLCARET, 0, 0);
                SetWindowTextW(GetDlgItem(hwnd, WORD as i32), wide(&finding.word).as_ptr());
                let list = GetDlgItem(hwnd, SUGGESTIONS as i32);
                for suggestion in &finding.suggestions { SendMessageW(list, LB_ADDSTRING, 0, wide(suggestion).as_ptr() as isize); }
                if let Some(first) = finding.suggestions.first() {
                    SendMessageW(list, LB_SETCURSEL, 0, 0);
                    SetWindowTextW(GetDlgItem(hwnd, REPLACEMENT as i32), wide(first).as_ptr());
                }
                EnableWindow(GetDlgItem(hwnd, SKIP as i32), 1);
                EnableWindow(GetDlgItem(hwnd, REPLACE as i32), 1);
                EnableWindow(GetDlgItem(hwnd, IGNORE_ALL as i32), 1);
                EnableWindow(GetDlgItem(hwnd, ADD_DICTIONARY as i32), 1);
                status(hwnd, &if let Some(action) = notice { format!("{} Choose an action for the next word.", action.confirmation()) } else { "Choose a suggestion, replace, skip, or ignore this word.".into() });
                state.finding = Some(finding);
            }
        }
    }
}

unsafe fn replace(hwnd: HWND, state: &mut DialogState) -> Result<(), String> {
    unsafe {
        if !still_current(hwnd, state) { state.finding = None; ready(hwnd, true); return Err("The tab or language changed. Check again.".into()); }
        let finding = state.finding.as_ref().ok_or("Check the document first.")?;
        let replacement = field(hwnd, REPLACEMENT)?;
        let source: Vec<u16> = state.snapshot.encode_utf16().collect();
        let start = finding.issue.start as usize;
        let end = start + finding.issue.length as usize;
        let mut expected = source[..start].to_vec();
        expected.extend(replacement.encode_utf16());
        expected.extend_from_slice(&source[end..]);
        let expected = String::from_utf16(&expected).map_err(|_| "The replacement contains invalid Unicode.")?;
        let parent = data(state.owner);
        replace_verified(state.owner, parent, (start, end), &replacement, &expected, &state.snapshot)?;
        let cursor = u32::try_from(start + replacement.encode_utf16().count()).map_err(|_| "The document is too large.")?;
        scan(hwnd, state, cursor)
    }
}

unsafe extern "system" fn proc(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    unsafe {
        if msg == WM_CREATE {
            let owner = GetWindow(hwnd, GW_OWNER);
            let state = Box::new(DialogState { owner, tab: String::new(), snapshot: String::new(), language: String::new(), finding: None, pending: None, dictionary_notice: None });
            SetWindowLongPtrW(hwnd, GWLP_USERDATA, Box::into_raw(state) as isize);
            let instance = GetModuleHandleW(ptr::null());
            let controls = [
                ("STATIC", "Language tag:", WS_CHILD | WS_VISIBLE, 16, 14, 100, 22, 0),
                ("EDIT", "", WS_CHILD | WS_VISIBLE | WS_TABSTOP | ES_AUTOHSCROLL as u32, 120, 11, 110, 25, LANGUAGE),
                ("BUTTON", "Check", WS_CHILD | WS_VISIBLE | WS_TABSTOP | BS_DEFPUSHBUTTON as u32, 245, 10, 75, 27, CHECK),
                ("BUTTON", "Remove selected from dictionary", WS_CHILD | WS_VISIBLE | WS_TABSTOP, 326, 10, 174, 27, REMOVE_DICTIONARY),
                ("STATIC", "Word:", WS_CHILD | WS_VISIBLE, 16, 50, 100, 20, 0),
                ("STATIC", "", WS_CHILD | WS_VISIBLE, 120, 50, 380, 20, WORD),
                ("STATIC", "Suggestions:", WS_CHILD | WS_VISIBLE, 16, 78, 100, 20, 0),
                ("LISTBOX", "", WS_CHILD | WS_VISIBLE | WS_TABSTOP | WS_VSCROLL | LBS_NOTIFY as u32, 120, 77, 380, 90, SUGGESTIONS),
                ("STATIC", "Replace with:", WS_CHILD | WS_VISIBLE, 16, 180, 100, 20, 0),
                ("EDIT", "", WS_CHILD | WS_VISIBLE | WS_TABSTOP | ES_AUTOHSCROLL as u32, 120, 177, 380, 25, REPLACEMENT),
                ("STATIC", "Enter a language tag and select Check to review the document.", WS_CHILD | WS_VISIBLE, 16, 214, 484, 32, STATUS),
                ("BUTTON", "Skip", WS_CHILD | WS_VISIBLE | WS_TABSTOP, 16, 258, 54, 28, SKIP),
                ("BUTTON", "Ignore all", WS_CHILD | WS_VISIBLE | WS_TABSTOP, 76, 258, 82, 28, IGNORE_ALL),
                ("BUTTON", "Add to Windows dictionary", WS_CHILD | WS_VISIBLE | WS_TABSTOP, 164, 258, 158, 28, ADD_DICTIONARY),
                ("BUTTON", "Replace", WS_CHILD | WS_VISIBLE | WS_TABSTOP, 328, 258, 82, 28, REPLACE),
                ("BUTTON", "Close", WS_CHILD | WS_VISIBLE | WS_TABSTOP, 416, 258, 84, 28, IDCANCEL as usize),
            ];
            for (class, text, style, x, y, width, height, id) in controls {
                let control = CreateWindowExW(if class == "EDIT" || class == "LISTBOX" { WS_EX_CLIENTEDGE } else { 0 },
                    wide(class).as_ptr(), wide(text).as_ptr(), style, x, y, width, height, hwnd, id as _, instance, ptr::null());
                if control.is_null() { return -1; }
                SendMessageW(control, WM_SETFONT, GetStockObject(DEFAULT_GUI_FONT) as usize, 1);
            }
            let mut locale = [0u16; 85];
            if GetUserDefaultLocaleName(locale.as_mut_ptr(), locale.len() as i32) > 0 {
                SetWindowTextW(GetDlgItem(hwnd, LANGUAGE as i32), locale.as_ptr());
            }
            let parent = data(owner);
            if !parent.is_null() { set_caption_theme(hwnd, (*parent).theme); }
            ready(hwnd, true);
            return 0;
        }
        let state = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut DialogState;
        if state.is_null() { return DefWindowProcW(hwnd, msg, wparam, lparam); }
        match msg {
            WM_TIMER if wparam == TIMER => { receive(hwnd, &mut *state); return 0; }
            WM_ERASEBKGND => {
                let parent = data((*state).owner);
                if !parent.is_null() && !(*parent).brushes[1].is_null() {
                    let mut rect = std::mem::zeroed();
                    GetClientRect(hwnd, &mut rect);
                    FillRect(wparam as _, &rect, (*parent).brushes[1]);
                    return 1;
                }
            }
            WM_CTLCOLOREDIT | WM_CTLCOLORLISTBOX | WM_CTLCOLORSTATIC => {
                let parent = data((*state).owner);
                if !parent.is_null() {
                    let colors = palette((*parent).theme);
                    let index = if msg == WM_CTLCOLORSTATIC { 1 } else { 0 };
                    SetTextColor(wparam as _, colors.text);
                    SetBkColor(wparam as _, colors.colors[index]);
                    return (*parent).brushes[index] as isize;
                }
            }
            APP_THEME_CHANGED => {
                let parent = data((*state).owner);
                if !parent.is_null() {
                    set_caption_theme(hwnd, (*parent).theme);
                    RedrawWindow(hwnd, ptr::null(), ptr::null_mut(), RDW_INVALIDATE | RDW_ERASE | RDW_ALLCHILDREN);
                }
                return 0;
            }
            WM_COMMAND => {
                let id = wparam & 0xffff;
                let code = (wparam >> 16) & 0xffff;
                if id == CHECK {
                    if let Err(error) = scan(hwnd, &mut *state, 0) { status(hwnd, &error); }
                } else if id == SKIP {
                    if !still_current(hwnd, &*state) {
                        (*state).finding = None;
                        ready(hwnd, true);
                        status(hwnd, "The tab or language changed. Check again.");
                    } else if let Some(finding) = (*state).finding.as_ref() {
                        let cursor = finding.issue.start + finding.issue.length;
                        if let Err(error) = scan(hwnd, &mut *state, cursor) { status(hwnd, &error); }
                    }
                } else if id == IGNORE_ALL {
                    if !still_current(hwnd, &*state) {
                        (*state).finding = None;
                        ready(hwnd, true);
                        status(hwnd, "The tab or language changed. Check again.");
                    } else if let Some(finding) = (*state).finding.as_ref() {
                        let cursor = finding.issue.start + finding.issue.length;
                        let word = finding.word.clone();
                        let language = (*state).language.to_ascii_lowercase();
                        IGNORED.with(|words| {
                            let mut words = words.borrow_mut();
                            let ignored = words.entry((*state).tab.clone()).or_default().entry(language).or_default();
                            if !ignored.contains(&word) { ignored.push(word); }
                        });
                        if let Err(error) = scan(hwnd, &mut *state, cursor) { status(hwnd, &error); }
                    }
                } else if id == ADD_DICTIONARY {
                    if let Err(error) = change_dictionary(hwnd, &mut *state, DictionaryAction::Add) { status(hwnd, &error); }
                } else if id == REMOVE_DICTIONARY {
                    if let Err(error) = change_dictionary(hwnd, &mut *state, DictionaryAction::Remove) { status(hwnd, &error); }
                } else if id == REPLACE {
                    if let Err(error) = replace(hwnd, &mut *state) { status(hwnd, &error); }
                } else if id == SUGGESTIONS && code == LBN_SELCHANGE as usize {
                    let index = SendMessageW(GetDlgItem(hwnd, SUGGESTIONS as i32), LB_GETCURSEL, 0, 0);
                    if index >= 0 {
                        if let Some(text) = (*state).finding.as_ref().and_then(|finding| finding.suggestions.get(index as usize)) {
                            SetWindowTextW(GetDlgItem(hwnd, REPLACEMENT as i32), wide(text).as_ptr());
                        }
                    }
                } else if id == IDCANCEL as usize { DestroyWindow(hwnd); }
                return 0;
            }
            WM_CLOSE => { DestroyWindow(hwnd); return 0; }
            WM_NCDESTROY => {
                KillTimer(hwnd, TIMER);
                let owner = (*state).owner;
                let parent = data(owner);
                if !parent.is_null() && (*parent).spelling == hwnd { (*parent).spelling = ptr::null_mut(); }
                SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0);
                drop(Box::from_raw(state));
            }
            _ => {}
        }
        DefWindowProcW(hwnd, msg, wparam, lparam)
    }
}
