"""Exercise the real command files and Windows UI in a background session."""
import ctypes as c
import ctypes.wintypes as w
import hashlib
import os
import pathlib
import sqlite3
import subprocess
import sys
import time
import uuid

root = pathlib.Path(__file__).resolve().parent.parent
area = root / 'target' / ('nr command runtime ' + uuid.uuid4().hex)
area.mkdir(parents=True)
env = os.environ.copy()
env['NR_SESSION_PATH'] = str(area / 'session.sqlite')
env['NR_INSTALL_DIR'] = str(area / 'installed')
env['NR_STARTUP_VALUE_NAME'] = 'NRCommandTest-' + uuid.uuid4().hex
env['CARGO_TARGET_DIR'] = str(root / 'target')
user = c.WinDLL('user32', use_last_error=True)
kernel = c.WinDLL('kernel32', use_last_error=True)
callback = c.WINFUNCTYPE(w.BOOL, w.HWND, w.LPARAM)
user.EnumWindows.argtypes = [callback, w.LPARAM]
user.GetClassNameW.argtypes = [w.HWND, w.LPWSTR, c.c_int]
user.GetWindowThreadProcessId.argtypes = [w.HWND, c.POINTER(w.DWORD)]
user.IsWindowVisible.argtypes = [w.HWND]
user.FindWindowExW.argtypes = [w.HWND, w.HWND, w.LPCWSTR, w.LPCWSTR]
user.FindWindowExW.restype = w.HWND
user.IsWindow.argtypes = [w.HWND]
user.PostMessageW.argtypes = [w.HWND, w.UINT, w.WPARAM, w.LPARAM]
user.SendMessageTimeoutW.argtypes = [w.HWND, w.UINT, w.WPARAM, w.LPARAM, w.UINT, w.UINT, c.POINTER(c.c_size_t)]
user.SendMessageTimeoutW.restype = c.c_ssize_t
kernel.OpenProcess.argtypes = [w.DWORD, w.BOOL, w.DWORD]
kernel.OpenProcess.restype = w.HANDLE
kernel.QueryFullProcessImageNameW.argtypes = [w.HANDLE, w.DWORD, w.LPWSTR, c.POINTER(w.DWORD)]
kernel.CloseHandle.argtypes = [w.HANDLE]

def run(command, expected=0):
    result = subprocess.run(['cmd.exe', '/d', '/c', str(root / command)], cwd=root, env=env,
                            capture_output=True, text=True, timeout=120)
    print(f'{command}: exit {result.returncode}', flush=True)
    if result.stdout: print(result.stdout.strip(), flush=True)
    if result.stderr: print(result.stderr.strip(), flush=True)
    if result.returncode != expected:
        raise AssertionError(f'{command}: expected exit {expected}, got {result.returncode}')

def process_path(pid):
    handle = kernel.OpenProcess(0x1000, False, pid)
    if not handle: return None
    try:
        buffer = c.create_unicode_buffer(32768); size = w.DWORD(len(buffer))
        return buffer.value if kernel.QueryFullProcessImageNameW(handle, 0, buffer, c.byref(size)) else None
    finally: kernel.CloseHandle(handle)

def windows():
    found = []
    @callback
    def collect(hwnd, _):
        name = c.create_unicode_buffer(128); user.GetClassNameW(hwnd, name, len(name))
        if name.value in ('RustNotepadWindow', '#32770') and user.IsWindowVisible(hwnd):
            owner = w.DWORD(); user.GetWindowThreadProcessId(hwnd, c.byref(owner))
            found.append((hwnd, owner.value, name.value))
        return True
    user.EnumWindows(collect, 0)
    return found

def wait_window(path, previous=None):
    deadline = time.monotonic() + 45
    while time.monotonic() < deadline:
        for hwnd, pid, cls in windows():
            if cls == 'RustNotepadWindow' and pid != previous and (process_path(pid) or '').casefold() == str(path).casefold():
                return hwnd, pid
        time.sleep(.05)
    raise AssertionError(f'NR window did not appear for {path}')

def send(hwnd, message, wparam=0, lparam=0):
    result = c.c_size_t()
    if not user.SendMessageTimeoutW(hwnd, message, wparam, lparam, 2, 5000, c.byref(result)):
        raise OSError(c.get_last_error(), f'window message {message} failed')
    return result.value

def set_text(hwnd, value):
    edit = user.FindWindowExW(hwnd, None, 'EDIT', None)
    if not edit: raise AssertionError('NR editor control not found')
    text = c.create_unicode_buffer(value)
    send(edit, 0x00b1, 0, -1)  # EM_SETSEL
    send(edit, 0x00c2, 1, c.addressof(text))  # EM_REPLACESEL

def wait_texts(expected):
    deadline = time.monotonic() + 20
    while time.monotonic() < deadline:
        try:
            with sqlite3.connect(pathlib.Path(env['NR_SESSION_PATH']).as_uri() + '?mode=ro', uri=True) as db:
                actual = [row[0] for row in db.execute('select text from tabs order by position')]
            if actual == expected: return
        except sqlite3.Error:
            pass
        time.sleep(.05)
    raise AssertionError('NR session did not contain the expected test notes')

def main():
    build_source = root / 'target/nr-deploy-build/x86_64-pc-windows-msvc/release/rust-notepad.exe'
    digest = hashlib.sha256(build_source.read_bytes()).hexdigest().upper()
    build = root / 'target/nr-run' / digest / 'rust-notepad.exe'
    installed = pathlib.Path(env['NR_INSTALL_DIR']) / 'rust-notepad.exe'
    actual_target = env['CARGO_TARGET_DIR']
    env['CARGO_TARGET_DIR'] = str(area / 'missing build')
    run('start-nr.cmd', 1)
    env['CARGO_TARGET_DIR'] = actual_target
    run('start-nr.cmd')
    hwnd, original_pid = wait_window(build)
    set_text(hwnd, 'first unsaved note')
    send(hwnd, 0x0111, 101)
    set_text(hwnd, 'second unsaved note')
    wait_texts(['first unsaved note', 'second unsaved note'])
    build_source.unlink()
    run('build-msi.cmd')
    if not build_source.is_file():
        raise AssertionError('rebuilding the package did not recreate the release executable')
    if not any(pid == original_pid and cls == 'RustNotepadWindow' for _, pid, cls in windows()):
        raise AssertionError('building the MSI interrupted the running NR instance')
    actual_install = env['NR_INSTALL_DIR']
    invalid_install = area / 'not-a-directory'
    invalid_install.write_text('test', encoding='utf-8')
    env['NR_INSTALL_DIR'] = str(invalid_install)
    run('deploy-nr.cmd', 1)
    env['NR_INSTALL_DIR'] = actual_install
    if invalid_install.read_text(encoding='utf-8') != 'test':
        raise AssertionError('a pre-existing file was changed during staging failure')
    if not any(pid == original_pid and cls == 'RustNotepadWindow' for _, pid, cls in windows()):
        raise AssertionError('a staging failure closed the running NR instance')
    wait_texts(['first unsaved note', 'second unsaved note'])
    run('deploy-nr.cmd')
    hwnd, deployed_pid = wait_window(installed, original_pid)
    wait_texts(['first unsaved note', 'second unsaved note'])
    for original, deployed in [('LICENSE', 'LICENSE.txt'), ('NOTEPAD-MANAGER-LICENSE', 'NOTEPAD-MANAGER-LICENSE.txt')]:
        if (root / original).read_bytes() != (installed.parent / deployed).read_bytes():
            raise AssertionError(f'deployed license differs from {original}')
    run('start-nr.cmd')
    if not any(pid == deployed_pid and cls == 'RustNotepadWindow' for _, pid, cls in windows()):
        raise AssertionError('start-nr.cmd did not preserve the running NR instance')
    if not user.PostMessageW(hwnd, 0x0111, 107, 0): raise OSError(c.get_last_error(), 'could not open Save As')
    deadline = time.monotonic() + 15
    dialog = None
    while time.monotonic() < deadline:
        dialog = next((h for h, pid, cls in windows() if pid == deployed_pid and cls == '#32770'), None)
        if dialog: break
        time.sleep(.05)
    if not dialog: raise AssertionError('Save As did not open')
    run('deploy-nr.cmd', 1)
    if not user.IsWindow(dialog): raise AssertionError('deployment interrupted the open Save As dialog')
    wait_texts(['first unsaved note', 'second unsaved note'])
    user.PostMessageW(dialog, 0x0111, 2, 0)
    deadline = time.monotonic() + 15
    while user.IsWindow(dialog):
        if time.monotonic() >= deadline: raise AssertionError('Save As did not cancel')
        time.sleep(.05)
    run('deploy-nr.cmd')
    hwnd, updated_pid = wait_window(installed, deployed_pid)
    wait_texts(['first unsaved note', 'second unsaved note'])
    backups = list(pathlib.Path(env['NR_INSTALL_DIR']).glob('.nr-previous-*.exe'))
    if len(backups) != 1: raise AssertionError('previous installed executable was not retained')
    user.PostMessageW(hwnd, 0x0010, 0, 0)
    deadline = time.monotonic() + 20
    while any(pid == updated_pid and cls == 'RustNotepadWindow' for _, pid, cls in windows()):
        if time.monotonic() >= deadline: raise AssertionError('test NR did not close normally')
        time.sleep(.05)
    wait_texts(['first unsaved note', 'second unsaved note'])
    (root / 'target/nr-command-last-installed.txt').write_text(str(installed), encoding='utf-8')
    print('Command integration passed; test artifacts:', area, flush=True)

if __name__ == '__main__':
    main()
