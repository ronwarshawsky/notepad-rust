# NR — Rust Notepad

A Windows text editor built in Rust for working with many notes, tabs, and windows. NR keeps its own session so you can return to your open work, including unsaved text.

> **Development software:** NR is a work in progress, not yet a full replacement for Windows Notepad. Keep independent backups of important text. See [current limitations](#current-limitations).

![NR showing a sample session with several tabs in the light theme](docs/screenshots/nr-light.png)

## What you can do

- **Keep working across restarts.** NR stores windows, tabs, and their text in its own SQLite session. Starting NR reopens the stored session; when many windows are being restored, already-open editors can process input while the rest continue opening.
- **Organize notes.** Open multiple tabs per window, use the close button on a tab, or choose **File → Split tabs into windows**. The active tab has blue text; hover over a file tab to see its full path. Unsaved tabs prompt before saving or discarding on close.
- **Find a tab.** Choose **View → View All Tabs…** to search across the NR session. Sort the table by tab, file path, or window by clicking a column header; click again to reverse the order. Double-click a result to open its window and select the tab.
- **Move tabs.** Drag a tab onto another tab to reorder it, onto another NR window's tab strip to move it there, or out of the tab strip to create a separate window. You can drop it over the editor even when the source window fills the screen. Hold the drag near an edge to scroll overflowing tabs. Its position and content are saved with the session.
- **Find and replace text.** Use **Edit → Find** (`Ctrl+F`) or **Replace** (`Ctrl+H`); `F3` and `Shift+F3` move between matches.
- **Check spelling.** Use **Edit → Check spelling…** to review the document with an installed Windows language provider, review suggestions, skip a word, ignore all its occurrences in the current tab and language, add a word to the Windows dictionary, remove a selected word from it, or enter a replacement. Ignored words remain ignored for that tab while NR is running; dictionary changes affect other applications using that Windows dictionary. This is an on-demand check; automatic underlining and autocorrect are not yet available.
- **Jump to a line.** Use **Edit → Go to line** (`Ctrl+G`) to navigate to a logical document line.
- **Insert the time and date.** Use **Edit → Time/date** (`F5`) to insert the current local time and date at the selection. Opening a file whose first line is `.LOG` appends a timestamp in the editor; save the tab to write it to the file.
- **Undo and redo.** Use `Ctrl+Z` and `Ctrl+Y` for per-tab editing history. History is kept in memory while NR is running; document contents remain in the recovery session across restarts.
- **Make the editor comfortable.** Choose a white, black, or gray theme and a font; toggle word wrap and the status bar; and zoom with **Ctrl++**, **Ctrl+-**, or **Ctrl+mouse wheel**.
- **Work with text files.** Open and save UTF-8 and UTF-16 files. The editor supports CRLF, LF, CR, and mixed line endings, with explicit conversion under **Edit → Convert line endings**.
- **Preview Markdown.** Choose **View → Markdown preview…** to render the current tab in a separate window while editing its source. The preview supports CommonMark, tables, task lists, strikethrough, footnotes, and relative local images in saved files. It follows the selected theme and opens clicked web links in your default browser.
- **Reopen recent files.** Choose **File → Recent files…** to search, open, or remove paths from NR's history. Clearing the history does not delete files or open tabs.
- **Print notes.** Use **File → Print** (`Ctrl+P`), **Page setup**, and **Headers and footers** for printer, paper, orientation, margins, selection, page ranges, and printed page fields. A progress window lets you request cancellation while a job is being prepared or spooled; the printer or driver determines when that request can take effect.
- **Import recoverable notes.** Copy available Microsoft Notepad session records or older Notepad Manager backups into NR without writing to the original Notepad cache. Import results include a report; not all records are recoverable.
- **Review Notepad recovery candidates.** Use **File → Open Notepad recovery candidates…** to open stable, checksum-valid, nonempty Notepad temporary and backup snapshots as labeled unsaved copies. They may be stale, incomplete, or duplicates; inspect them before keeping or discarding them. NR leaves the source cache unchanged and does not reopen the same snapshot while its copy remains in the session.

![NR displaying the same sample session in the dark theme](docs/screenshots/nr-dark.png)

*Light and dark theme screenshots use sample text. Theme selection is under **Settings → Theme**.*

## Get started

NR currently builds from source on Windows. Install a Windows Rust toolchain and build from the repository root:

```powershell
cargo build --release
```

Run `target\release\rust-notepad.exe`, or build and start it with:

```powershell
cargo run --release
```

For the same build and deployment workflow as Cap-it, run these commands from the repository root:

```cmd
build-msi.cmd
deploy-nr.cmd
start-nr.cmd
```

`build-msi.cmd` builds the x64 release and creates `target\installer\nr-<version>-x64.msi`. It requires the .NET SDK to install WiX 5.0.2 and its UI extension on the first run, or you can set `NR_WIX_EXE` to an existing WiX executable. The MSI includes a setup wizard and installs per user; it does not enable sign-in startup by itself.

`deploy-nr.cmd` builds the x64 release, closes NR windows normally so their session is retained, installs the executable under `%LOCALAPPDATA%\Programs\NR`, and starts it. Finish any open NR dialog or auxiliary window before deploying; the script will not force-stop NR. `start-nr.cmd` starts the installed copy, or a verified copy of the x64 release build if NR is not installed. Both commands recognize an already-running NR instance in the current Windows session. `CARGO_TARGET_DIR` and `NR_INSTALL_DIR` can override the build and install locations.

The default session database is `%LOCALAPPDATA%\RustNotepad\session.sqlite`. **Settings → Start NR when I sign in** is optional and is off unless enabled. NR stores its session independently of Microsoft Notepad.

## Everyday controls

| Action | Where to find it |
| --- | --- |
| New tab / window | **File → New tab** (`Ctrl+T`) / **New window** (`Ctrl+N`) |
| Open / save | **File → Open** (`Ctrl+O`) / **Save** (`Ctrl+S`) |
| Recent files | **File → Recent files…** |
| Markdown preview | **View → Markdown preview…** |
| Search open and stored tabs | **View → View All Tabs…** |
| Find / replace document text | **Edit → Find** (`Ctrl+F`) / **Replace** (`Ctrl+H`) |
| Split tabs into separate windows | **File → Split tabs into windows** |
| Word wrap / status bar | **View → Word wrap** (`Ctrl+Shift+W`) / **Status bar** |
| Theme / font | **Settings → Theme** / **Font…** |
| Zoom | **View → Zoom in/out**, `Ctrl++`, `Ctrl+-`, or `Ctrl+mouse wheel`; `Ctrl+0` restores 100% |

Word wrap is remembered per window; windows created by splitting tabs inherit it. The status bar setting applies across NR windows. It shows logical line and column numbers, character and selection counts, detected line endings, encoding, and zoom. Wrapped visual lines do not change logical line numbers. Columns and character counts use Unicode scalar values. Zoom is per window and resets when the window is reopened; the selected font applies across windows and is remembered.

Closing a tab removes it from NR's recovery session after you save or discard any unsaved changes; cancelling leaves the tab open. Closing a window preserves its tabs for the next start. Closing a tab does not delete its saved file or any older session backup.

## Scalability and performance

In one background-desktop run on the development workstation, a release build of NR reopened a synthetic session of **100 windows with 100 tabs each** and inspected each window's active tab in approximately **4.7 seconds** on the first launch and **4.6 seconds** after restart. Listing, filtering, and opening a result among the 10,000 tabs took approximately **0.17 seconds** in that run. A separate runtime check processed input in an already-open editor while other windows were restoring, opened a pending window through All Tabs, and verified all 10,000 stored tab texts afterward. Each synthetic tab contained a short text label. These are single-run observations, not general performance guarantees. The tests are in [gui_runtime.rs](tests/gui_runtime.rs).

**A matched comparison with Windows Notepad has not yet been performed.** No claim is made that NR is faster, more scalable, or uses less CPU or memory than Notepad. A useful comparison should use the same Windows version, hardware, document contents, number of windows and tabs, and startup state; record app versions and configuration; repeat each run; and report startup and recovery times, responsiveness, CPU, memory, and whether all expected content was restored.

## Current limitations

- NR does not yet support every Windows Notepad option or establish compatibility with Notepad's concurrent cache-writing protocol.
- Markdown preview requires the Microsoft Edge WebView2 Runtime. Raw HTML is shown as text, and remote images are not loaded. The editor works with Markdown source; it does not provide a formatted editing toolbar.
- Notepad session import is a best-effort, read-only snapshot. Records may be missing, damaged, or changing while Notepad is running. Temporary and backup recovery candidates may be stale or incomplete even when their checksums and repeated reads agree. Historical backup candidates may not contain the latest text; a clean saved-file tab without cached content is imported from the current file, not a verified historical copy.
- Saving over symbolic links or files with multiple hard links is refused; **Save as** can write to a different path.
- Testing does not establish behavior after power loss, a general persistence-time guarantee, or performance for every workload. See the [validation history](docs/validation-history.md) for the scope of earlier checks.

## License

NR is licensed under the [MIT License](LICENSE). Adapted Notepad Manager code retains its separate MIT copyright and permission notice in [NOTEPAD-MANAGER-LICENSE](NOTEPAD-MANAGER-LICENSE).
