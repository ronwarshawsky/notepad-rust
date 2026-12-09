# NR — Rust Notepad

A Windows text editor built in Rust for working with many notes, tabs, and windows. NR keeps its own session so you can return to your open work, including unsaved text.

> **Development software:** NR is a work in progress, not yet a full replacement for Windows Notepad. Keep independent backups of important text. See [current limitations](#current-limitations).

![NR showing a sample session with several tabs in the light theme](docs/screenshots/nr-light.png)

## What you can do

- **Keep working across restarts.** NR stores windows, tabs, and their text in its own SQLite session. Starting NR reopens the stored session; when many windows are being restored, already-open editors can process input while the rest continue opening.
- **Keep NR available in the notification area.** NR stays resident by default after its last editor window closes. Click its notification icon to reopen the session, or right-click it for **Open all windows**, **Close all windows**, **Open new window**, and **Exit NR**. Windows may place the icon under **Show hidden icons**. Disable this behavior with **Settings → Keep NR in the notification area**; sign-in startup is a separate setting.
- **Continue working around a confirmation.** You can open a new window from the notification icon or reopen saved windows while a close-tab confirmation remains open in another window.
- **Organize notes.** Open multiple tabs per window, use the close button on a tab, or choose **File → Split tabs into windows**. Use the **Tabs ▾** button beside the tab arrows to select a tab in the current window. The active tab has blue text; hover over a file tab to see its full path. Unsaved tabs prompt before saving or discarding on close.
- **Find a tab.** Choose **View → View All Tabs…** to search tab titles and file paths across the NR session. Select **Search content** to include the current text of saved and unsaved tabs. Click a row or navigate the list with the arrow, Page Up/Down, Home, and End keys to preview the selected tab after a short delay. All Tabs keeps focus and stays open; resize it as needed to see the editor behind it. Double-click a result or press Enter to open it, closing All Tabs unless **Keep on top** is selected. The Size column shows the current text's UTF-8 byte size, which can differ from the saved file size. Sort by clicking a column header; click again to reverse the order. NR remembers the window and original column sizes. **Close selected tab** closes the selected result using the usual save or discard confirmation for unsaved changes.
- **Keep the taskbar list short.** The Windows taskbar shows up to 20 recently activated NR windows. All open and stored windows remain available through **View → View All Tabs…**; opening an older window there moves it into the taskbar list. The recent order starts fresh when NR restarts.
- **Move tabs.** Drag a tab onto another tab to reorder it, onto another NR window's tab strip to move it there, or out of the tab strip to create a separate window. You can drop it over the editor even when the source window fills the screen. Hold the drag near an edge to scroll overflowing tabs. Its position and content are saved with the session.
- **Find and replace text.** Use **Edit → Find** (`Ctrl+F`) or **Replace** (`Ctrl+H`); `F3` and `Shift+F3` move between matches.
- **Edit text with color emoji.** The editor uses Windows DirectWrite to display supported emoji in color while keeping the text editable.
- **Check spelling.** Use **Edit → Check spelling…** to review the document with an installed Windows language provider, review suggestions, skip a word, ignore all its occurrences in the current tab and language, add a word to the Windows dictionary, remove a selected word from it, or enter a replacement. Ignored words remain ignored for that tab while NR is running; dictionary changes affect other applications using that Windows dictionary. This is an on-demand check; automatic underlining and autocorrect are not yet available.
- **Jump to a line.** Use **Edit → Go to line** (`Ctrl+G`) to navigate to a logical document line.
- **Insert the time and date.** Use **Edit → Time/date** (`F5`) to insert the current local time and date at the selection. Opening a file whose first line is `.LOG` appends a timestamp in the editor; save the tab to write it to the file.
- **Undo and redo.** Use `Ctrl+Z` and `Ctrl+Y` for per-tab editing history. History is kept in memory while NR is running; document contents remain in the recovery session across restarts.
- **Make the editor comfortable.** Choose a white, black, or gray theme and a font; toggle word wrap and the status bar; and zoom with **Ctrl++**, **Ctrl+-**, or **Ctrl+mouse wheel**. Emoji are displayed in color when supported by Windows and its fonts.
- **Work with text files.** Open and save UTF-8 and UTF-16 files. The editor supports CRLF, LF, CR, and mixed line endings, with explicit conversion under **Edit → Convert line endings**.
- **Save imported changes deliberately.** If an imported file has no recorded original version, NR asks whether to replace the file, choose another path, or cancel. Once saved, later saves check whether the file changed externally.
- **Format Markdown source.** Use the formatting icons centered on the menu row for headings, lists, bold, italic, strikethrough, links, and inserting tables; hover over an icon for its name. In narrow windows, additional commands appear under **More**, or under **View → Formatting** when there is very little space. Select the source text before applying inline formatting or a link; insert tables on a blank line. Use `Ctrl+B`, `Ctrl+I`, or `Ctrl+Shift+X` for bold, italic, or strikethrough. Formatting changes are undoable per tab.
- **Preview Markdown.** Choose **View → Markdown preview…** to render the current tab in a separate window while editing its source. The preview supports CommonMark, tables, task lists, strikethrough, footnotes, and relative local images in saved files. It follows the selected theme and opens clicked web links in your default browser.
- **Reopen recent files.** Choose **File → Recent files…** to search, open, or remove paths from NR's history. Clearing the history does not delete files or open tabs.
- **Print notes.** Use **File → Print** (`Ctrl+P`), **Page setup**, and **Headers and footers** for printer, paper, orientation, margins, selection, page ranges, and printed page fields. A progress window lets you request cancellation while a job is being prepared or spooled; the printer or driver determines when that request can take effect.
- **Import recoverable notes.** Copy available Microsoft Notepad session records or older Notepad Manager backups into NR without writing to the original Notepad cache. Import results include a report; not all records are recoverable.
- **Review Notepad recovery candidates.** Use **File → Open Notepad recovery candidates…** to open stable, checksum-valid, nonempty Notepad temporary and backup snapshots as labeled unsaved copies. They may be stale, incomplete, or duplicates; inspect them before keeping or discarding them. NR leaves the source cache unchanged and does not reopen the same snapshot while its copy remains in the session.

![NR displaying the same sample session in the dark theme](docs/screenshots/nr-dark.png)

*Light and dark theme screenshots use sample text. Theme selection is under **Settings → Theme**.*

## Get started

NR currently builds from source on Windows with the MSVC Rust toolchain and Windows SDK (including the C++ compiler and resource compiler). Build from the repository root:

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

`deploy-nr.cmd` builds the x64 release, asks a running NR process to exit normally so its session is retained, installs the executable under `%LOCALAPPDATA%\Programs\NR`, and starts it. Finish any open NR dialog or auxiliary window before deploying; the script will not force-stop NR. `start-nr.cmd` opens the windows of the matching resident session, starts the installed copy, or starts a verified copy of the x64 release build if NR is not installed. It reports an error if another NR process owns a different session in the same Windows session. `CARGO_TARGET_DIR` and `NR_INSTALL_DIR` can override the build and install locations.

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

## Session recovery

NR creates a verified SQLite snapshot when it starts, every five minutes while the session changes, and when it exits normally. Snapshots are stored beside the session database in `session.sqlite.backups`. NR retains the 12 most recent recovery points and the newest point from each of the last 30 UTC days. Older snapshots can contain tabs that were later closed; they are retained until their recovery point ages out. Backup errors are shown in NR.

If the session database is missing or damaged, NR offers its verified recovery points first. Choosing one preserves the original database and any SQLite sidecars as recovery evidence. If you do not choose an NR recovery point, you can import available Microsoft Notepad cache candidates as a separate best-effort recovery. Those candidates may be stale, incomplete, or duplicated, and they cannot reconstruct newer or NR-only edits. Cancelling leaves the original files in place. If the entire NR data and backup directory is deleted, NR cannot recover its own snapshots from that directory.

**Exit NR** and **Close all windows** preserve the session; they do not discard unsaved tabs. A forced process termination can restore only data committed before termination, so an edit or save still in progress may be lost. Session snapshots are local files and can contain sensitive text, including text from tabs that were subsequently closed.

## Scalability and performance

In one background-desktop run on the development workstation, a release build of NR reopened a synthetic session of **100 windows with 100 tabs each** and inspected each window's active tab in approximately **5.6 seconds** after restart. A separate **11.8-second** measurement covered the first launch, inspecting the windows, closing them to the resident host, reopening them, and inspecting them again. Listing and filtering the 10,000 tabs took approximately **0.16 seconds** in that run. Each synthetic tab contained a short text label. These are single-run observations, not general performance guarantees. The tests are in [gui_runtime.rs](tests/gui_runtime.rs).

**A matched comparison with Windows Notepad has not yet been performed.** An isolated Notepad trial reached eight windows and 800 tabs, but a graphics-runtime crash prevented completion; the sandbox and restart method differed from the NR run. Details and limitations are in [the comparison report](docs/windows-notepad-comparison.md). No claim is made that NR is faster, more scalable, or uses less CPU or memory than Notepad. A useful comparison should use the same Windows version, hardware, document contents, number of windows and tabs, and startup state; record app versions and configuration; repeat each run; and report startup and recovery times, responsiveness, CPU, memory, and whether all expected content was restored.

## Current limitations

- NR does not yet support every Windows Notepad option or establish compatibility with Notepad's concurrent cache-writing protocol.
- East Asian input-method composition has not yet been validated against a real installed IME with the color editor.
- Markdown preview requires the Microsoft Edge WebView2 Runtime. Raw HTML is shown as text, and remote images are not loaded. The toolbar edits Markdown source; the rendered preview is read-only and does not yet provide formatted editing.
- NR does not yet expose its tabs through an MCP server or provide an agent interface for searching note contents or managing tabs. The All Tabs search covers titles and file paths.
- Notepad session import is a best-effort, read-only snapshot. Records may be missing, damaged, or changing while Notepad is running. Temporary and backup recovery candidates may be stale or incomplete even when their checksums and repeated reads agree. Historical backup candidates may not contain the latest text; a clean saved-file tab without cached content is imported from the current file, not a verified historical copy.
- Saving over symbolic links or files with multiple hard links is refused; **Save as** can write to a different path.
- Testing does not establish behavior after power loss, a general persistence-time guarantee, or performance for every workload. See the [validation history](docs/validation-history.md) for the scope of earlier checks.

## License

NR is licensed under the [MIT License](LICENSE). Adapted Notepad Manager code retains its separate MIT copyright and permission notice in [NOTEPAD-MANAGER-LICENSE](NOTEPAD-MANAGER-LICENSE). The bundled Scintilla editor component has its own [license](vendor/scintilla/License.txt).
