//! Limit the shell's NR window list without hiding or moving editor windows.
use std::{cell::RefCell, collections::VecDeque};
use windows62::Win32::{
    Foundation::HWND as ShellHwnd,
    System::Com::{CoCreateInstance, CLSCTX_INPROC_SERVER},
    UI::Shell::{ITaskbarList, TaskbarList},
};
use windows_sys::Win32::Foundation::HWND;

const LIMIT: usize = 20;

#[derive(Clone, Copy)]
struct Entry { hwnd: HWND, ready: bool, listed: bool, added: bool }

#[derive(Default)]
struct State { entries: VecDeque<Entry>, disabled: bool }

impl State {
    fn register(&mut self, hwnd: HWND, active: bool) {
        if !self.entries.iter().any(|entry| entry.hwnd == hwnd) {
            let entry = Entry { hwnd, ready: false, listed: true, added: false };
            if active { self.entries.push_back(entry); } else { self.entries.push_front(entry); }
        }
    }
    fn activate(&mut self, hwnd: HWND) -> bool {
        let Some(index) = self.entries.iter().position(|entry| entry.hwnd == hwnd) else { return false; };
        if index + 1 == self.entries.len() { return false; }
        let entry = self.entries.remove(index).expect("entry exists");
        self.entries.push_back(entry);
        true
    }
    fn button_created(&mut self, hwnd: HWND) {
        if let Some(entry) = self.entries.iter_mut().find(|entry| entry.hwnd == hwnd) {
            entry.ready = true;
            entry.listed = true;
        }
    }
    fn shell_restarted(&mut self) {
        self.disabled = false;
        for entry in &mut self.entries { entry.ready = false; entry.listed = true; entry.added = false; }
    }
    fn plan(&self) -> Vec<(HWND, bool)> {
        if self.disabled {
            return self.entries.iter().filter(|entry| entry.ready && !entry.listed)
                .map(|entry| (entry.hwnd, true)).collect();
        }
        let boundary = self.entries.len().saturating_sub(LIMIT);
        let mut remove = Vec::new();
        let mut add = Vec::new();
        for (index, entry) in self.entries.iter().enumerate() {
            if !entry.ready { continue; }
            let desired = index >= boundary;
            if entry.listed && !desired { remove.push((entry.hwnd, false)); }
            if !entry.listed && desired { add.push((entry.hwnd, true)); }
        }
        remove.extend(add);
        remove
    }
}

thread_local! { static STATE: RefCell<State> = RefCell::new(State::default()); }

pub fn register(hwnd: HWND, active: bool) { STATE.with(|state| state.borrow_mut().register(hwnd, active)); }
pub fn activate(hwnd: HWND) -> bool { STATE.with(|state| state.borrow_mut().activate(hwnd)) }
pub fn button_created(hwnd: HWND) { STATE.with(|state| state.borrow_mut().button_created(hwnd)); }
pub fn shell_restarted() { STATE.with(|state| state.borrow_mut().shell_restarted()); }

pub unsafe fn forget(hwnd: HWND) {
    let added = STATE.with(|state| {
        let mut state = state.borrow_mut();
        state.entries.iter().position(|entry| entry.hwnd == hwnd)
            .and_then(|index| state.entries.remove(index)).is_some_and(|entry| entry.added)
    });
    if added {
        if let Ok(shell) = unsafe { shell() } { let _ = unsafe { shell.DeleteTab(ShellHwnd(hwnd)) }; }
    }
}

unsafe fn shell() -> windows62::core::Result<ITaskbarList> {
    let shell: ITaskbarList = unsafe { CoCreateInstance(&TaskbarList, None, CLSCTX_INPROC_SERVER)? };
    unsafe { shell.HrInit()?; }
    Ok(shell)
}

/// Apply the current MRU set. On failure, restore every entry removed by NR
/// where possible and leave the cap disabled until Explorer is recreated.
pub unsafe fn reconcile() -> Result<(), String> {
    let operations = STATE.with(|state| state.borrow().plan());
    if operations.is_empty() { return Ok(()); }
    let shell = match unsafe { shell() } {
        Ok(shell) => shell,
        Err(error) => {
            STATE.with(|state| state.borrow_mut().disabled = true);
            return Err(format!("Could not connect to the Windows taskbar: {error}. The 20-window limit is disabled; use View → View All Tabs if a window is missing from the taskbar."));
        }
    };
    for (hwnd, add) in operations {
        let result = if add { unsafe { shell.AddTab(ShellHwnd(hwnd)) } }
                     else { unsafe { shell.DeleteTab(ShellHwnd(hwnd)) } };
        if let Err(error) = result {
            let hidden = STATE.with(|state| {
                let mut state = state.borrow_mut();
                state.disabled = true;
                state.entries.iter().filter(|entry| entry.ready && !entry.listed).map(|entry| entry.hwnd).collect::<Vec<_>>()
            });
            let mut restore_failed = false;
            for hidden_hwnd in hidden {
                if unsafe { shell.AddTab(ShellHwnd(hidden_hwnd)) }.is_ok() {
                    STATE.with(|state| if let Some(entry) = state.borrow_mut().entries.iter_mut().find(|entry| entry.hwnd == hidden_hwnd) {
                        entry.listed = true; entry.added = true;
                    });
                } else { restore_failed = true; }
            }
            return Err(format!("Could not update the Windows taskbar: {error}. {}",
                if restore_failed { "Some windows may be missing from the taskbar; use View → View All Tabs to reach them." }
                else { "The 20-window limit has been disabled." }));
        }
        STATE.with(|state| if let Some(entry) = state.borrow_mut().entries.iter_mut().find(|entry| entry.hwnd == hwnd) {
            entry.listed = add;
            if add { entry.added = true; }
        });
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    fn handle(n: usize) -> HWND { n as HWND }
    #[test]
    #[ntest::timeout(5000)]
    fn last_twenty_follow_activation_and_refill_after_close() {
        let mut state = State::default();
        for n in 1..=23 { state.register(handle(n), true); state.button_created(handle(n)); }
        assert_eq!(state.plan(), vec![(handle(1), false), (handle(2), false), (handle(3), false)]);
        for entry in state.entries.iter_mut().take(3) { entry.listed = false; }
        assert!(state.activate(handle(1)));
        assert_eq!(state.plan(), vec![(handle(4), false), (handle(1), true)]);
        state.entries.remove(state.entries.iter().position(|entry| entry.hwnd == handle(23)).unwrap());
        assert_eq!(state.plan(), vec![(handle(1), true)]);
    }
    #[test]
    #[ntest::timeout(5000)]
    fn shell_restart_waits_for_each_new_taskbar_button() {
        let mut state = State::default();
        for n in 1..=21 { state.register(handle(n), true); state.button_created(handle(n)); }
        state.shell_restarted();
        assert!(state.plan().is_empty());
        state.button_created(handle(1));
        assert_eq!(state.plan(), vec![(handle(1), false)]);
    }
    #[test]
    #[ntest::timeout(5000)]
    fn background_restore_does_not_displace_active_window() {
        let mut state = State::default();
        state.register(handle(1), true);
        for n in 2..=25 { state.register(handle(n), false); }
        assert_eq!(state.entries.back().unwrap().hwnd, handle(1));
    }
    #[test]
    #[ntest::timeout(5000)]
    fn disabled_limit_retries_restoring_removed_entries() {
        let mut state = State::default();
        for n in 1..=22 { state.register(handle(n), true); state.button_created(handle(n)); }
        state.entries[0].listed = false;
        state.entries[1].listed = false;
        state.disabled = true;
        assert_eq!(state.plan(), vec![(handle(1), true), (handle(2), true)]);
    }
}
