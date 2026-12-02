"""Start the actual MSI-installed NR through start-nr.cmd on the background desktop."""
import importlib.util
import os
import pathlib
import sys
import time
import uuid

sys.dont_write_bytecode = True
root = pathlib.Path(__file__).resolve().parent.parent
spec = importlib.util.spec_from_file_location('nr_commands', root / 'tests/nr-command-runtime.py')
commands = importlib.util.module_from_spec(spec)
spec.loader.exec_module(commands)
area = pathlib.Path(os.environ['NR_MSI_TEST_ROOT']).resolve()
if not area.is_relative_to((root / 'target').resolve()):
    raise RuntimeError('MSI test path is outside the workspace target directory')
commands.env['NR_INSTALL_DIR'] = str(area / 'installed')
commands.env['NR_SESSION_PATH'] = str(area / 'session.sqlite')
commands.env['NR_STARTUP_VALUE_NAME'] = 'NRMsiTest-' + uuid.uuid4().hex
exe = area / 'installed/rust-notepad.exe'
commands.run('start-nr.cmd')
window, pid = commands.wait_window(exe)
commands.set_text(window, 'MSI installed unsaved note')
commands.wait_texts(['MSI installed unsaved note'])
commands.user.PostMessageW(window, 0x0010, 0, 0)
deadline = time.monotonic() + 20
while any(owner == pid and cls == 'RustNotepadWindow' for _, owner, cls in commands.windows()):
    if time.monotonic() >= deadline: raise AssertionError('MSI-installed NR did not close normally')
    time.sleep(.05)
commands.wait_texts(['MSI installed unsaved note'])
print('MSI-installed application started and persisted unsaved text', flush=True)
