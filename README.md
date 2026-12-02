# NR — Rust Notepad

A Windows text editor built in Rust for working with many notes, tabs, and windows. NR keeps its own session so you can return to your open work, including unsaved text.

> **Development software:** NR is a work in progress, not yet a full replacement for Windows Notepad. Keep independent backups of important text. See [current limitations](#current-limitations).

![NR showing a sample session with several tabs in the light theme](docs/screenshots/nr-light.png)

## What you can do

- **Keep working across restarts.** NR stores windows, tabs, and their text in its own SQLite session. Starting NR reopens the stored session.
- **Organize notes.** Open multiple tabs per window, use the close button on a tab, or choose **File → Split tabs into windows**. Unsaved tabs prompt before saving or discarding on close.
- **Find a tab.** Choose **View → View All Tabs…** to search across the NR session. Double-click a result to open its window and select the tab.
- **Move tabs.** Drag a tab onto another tab to reorder it, onto another NR window's tab strip to move it there, or outside its window to create a separate window. Hold the drag near an edge to scroll overflowing tabs. Its position and content are saved with the session.
- **Find and replace text.** Use **Edit → Find** (`Ctrl+F`) or **Replace** (`Ctrl+H`); `F3` and `Shift+F3` move between matches.
- **Check spelling.** Use **Edit → Check spelling…** to review the document with an installed Windows language provider, review suggestions, skip a word, or enter a replacement. This is an on-demand check; automatic underlining and autocorrect are not yet available.
- **Jump to a line.** Use **Edit → Go to line** (`Ctrl+G`) to navigate to a logical document line.
- **Insert the time and date.** Use **Edit → Time/date** (`F5`) to insert the current local time and date at the selection. Opening a file whose first line is `.LOG` appends a timestamp in the editor; save the tab to write it to the file.
- **Undo and redo.** Use `Ctrl+Z` and `Ctrl+Y` for per-tab editing history. History is kept in memory while NR is running; document contents remain in the recovery session across restarts.
- **Make the editor comfortable.** Choose a white, black, or gray theme and a font; toggle word wrap and the status bar; and zoom with **Ctrl++**, **Ctrl+-**, or **Ctrl+mouse wheel**.
- **Work with text files.** Open and save UTF-8 and UTF-16 files. The editor supports CRLF, LF, CR, and mixed line endings, with explicit conversion under **Edit → Convert line endings**.
- **Preview Markdown.** Choose **View → Markdown preview…** to render the current tab in a separate window while editing its source. The preview supports CommonMark, tables, task lists, strikethrough, footnotes, and relative local images in saved files. It follows the selected theme and opens clicked web links in your default browser.
- **Reopen recent files.** Choose **File → Recent files…** to search, open, or remove paths from NR's history. Clearing the history does not delete files or open tabs.
- **Print notes.** Use **File → Print** (`Ctrl+P`), **Page setup**, and **Headers and footers** for printer, paper, orientation, margins, selection, page ranges, and printed page fields. A progress window lets you request cancellation while a job is being prepared or spooled; the printer or driver determines when that request can take effect.
- **Import recoverable notes.** Copy available Microsoft Notepad session records or older Notepad Manager backups into NR without writing to the original Notepad cache. Import results include a report; not all records are recoverable.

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
| Word wrap / status bar | **View → Word wrap** / **Status bar** |
| Theme / font | **Settings → Theme** / **Font…** |
| Zoom | **View → Zoom in/out**, `Ctrl++`, `Ctrl+-`, or `Ctrl+mouse wheel`; `Ctrl+0` restores 100% |

Word wrap is remembered per window; windows created by splitting tabs inherit it. The status bar setting applies across NR windows. It shows logical line and column numbers, character and selection counts, detected line endings, encoding, and zoom. Wrapped visual lines do not change logical line numbers. Columns and character counts use Unicode scalar values. Zoom is per window and resets when the window is reopened; the selected font applies across windows and is remembered.

Closing a tab removes it from NR's recovery session after you save or discard any unsaved changes; cancelling leaves the tab open. Closing a window preserves its tabs for the next start. Closing a tab does not delete its saved file or any older session backup.

## Scalability and performance

In one background-desktop run on the development workstation, a debug build of NR reopened a synthetic session of **100 windows with 100 tabs each** and inspected each window's active tab in approximately **5.0 seconds** on the first launch and **5.5 seconds** after restart. Listing, filtering, and opening a result among the 10,000 tabs took approximately **0.94 seconds** in that run. Each synthetic tab contained a short text label. These are single-run observations, not general performance guarantees. Inactive tab contents were not individually checked through the UI in that test. The test is in [gui_runtime.rs](tests/gui_runtime.rs).

**A matched comparison with Windows Notepad has not yet been performed.** No claim is made that NR is faster, more scalable, or uses less CPU or memory than Notepad. A useful comparison should use the same Windows version, hardware, document contents, number of windows and tabs, and startup state; record app versions and configuration; repeat each run; and report startup and recovery times, responsiveness, CPU, memory, and whether all expected content was restored.

## Current limitations

- NR does not yet support every Windows Notepad option or establish compatibility with Notepad's concurrent cache-writing protocol.
- Markdown preview requires the Microsoft Edge WebView2 Runtime. Raw HTML is shown as text, and remote images are not loaded. The editor works with Markdown source; it does not provide a formatted editing toolbar.
- Notepad session import is a best-effort, read-only snapshot. Records may be missing, damaged, or changing while Notepad is running. Historical backup candidates may not contain the latest text; a clean saved-file tab without cached content is imported from the current file, not a verified historical copy.
- Saving over symbolic links or files with multiple hard links is refused; **Save as** can write to a different path.
- Testing does not establish behavior after power loss, a general persistence-time guarantee, or performance for every workload. See the [validation history](docs/validation-history.md) for the scope of earlier checks.

## License

NR is licensed under the [MIT License](LICENSE). Adapted Notepad Manager code retains its separate MIT copyright and permission notice in [NOTEPAD-MANAGER-LICENSE](NOTEPAD-MANAGER-LICENSE).
