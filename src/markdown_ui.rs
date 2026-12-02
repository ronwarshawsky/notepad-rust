//! An opt-in WebView2 preview. The editor and its recovery data remain plain text.
use super::*;
use std::cell::{Cell, RefCell};
use std::sync::{Arc, Condvar, Mutex};
use webview2_com::{
    CoTaskMemPWSTR, CreateCoreWebView2ControllerCompletedHandler,
    CreateCoreWebView2EnvironmentCompletedHandler, Microsoft::Web::WebView2::Win32::*,
    NavigationStartingEventHandler, WebResourceRequestedEventHandler,
};
use windows62::{
    Win32::{
        Foundation::{E_OUTOFMEMORY, E_POINTER, HWND as WebHwnd, RECT as WebRect},
        System::Com::{COINIT_APARTMENTTHREADED, CoInitializeEx, CoUninitialize},
        UI::Shell::SHCreateMemStream,
    },
    core::{PCWSTR, PWSTR, w},
};

const PREVIEW_TIMER: usize = 0x4d44;
const RESULT_TIMER: usize = 0x4d45;
thread_local! { static COM_READY: Cell<bool> = const { Cell::new(false) }; }

struct Job {
    generation: u64,
    source: String,
    directory: Option<PathBuf>,
    theme: Theme,
}
struct Queue {
    latest: Option<Job>,
    stopped: bool,
}
struct Worker {
    queue: Arc<(Mutex<Queue>, Condvar)>,
    result: Arc<Mutex<Option<(u64, Vec<u8>)>>>,
    thread: std::thread::JoinHandle<()>,
}
impl Worker {
    fn start() -> Result<Self, String> {
        let queue = Arc::new((
            Mutex::new(Queue {
                latest: None,
                stopped: false,
            }),
            Condvar::new(),
        ));
        let worker_queue = queue.clone();
        let result = Arc::new(Mutex::new(None));
        let worker_result = result.clone();
        let thread = std::thread::Builder::new()
            .name("nr-markdown-preview".into())
            .spawn(move || {
                loop {
                    let job = {
                        let (lock, wake) = &*worker_queue;
                        let mut queue = match lock.lock() {
                            Ok(queue) => queue,
                            Err(_) => return,
                        };
                        while queue.latest.is_none() && !queue.stopped {
                            queue = match wake.wait(queue) {
                                Ok(queue) => queue,
                                Err(_) => return,
                            };
                        }
                        if queue.stopped {
                            return;
                        }
                        queue.latest.take().expect("a preview job is available")
                    };
                    let page = render_page(&job.source, job.directory.as_deref(), job.theme);
                    match worker_result.lock() {
                        Ok(mut result) => *result = Some((job.generation, page)),
                        Err(_) => return,
                    }
                }
            })
            .map_err(|error| format!("Could not start the Markdown renderer: {error}"))?;
        Ok(Self {
            queue,
            result,
            thread,
        })
    }
    fn submit(&self, job: Job) -> Result<(), &'static str> {
        let (lock, wake) = &*self.queue;
        let mut queue = lock
            .lock()
            .map_err(|_| "The Markdown renderer is unavailable.")?;
        if queue.stopped {
            return Err("The Markdown renderer has stopped.");
        }
        queue.latest = Some(job);
        wake.notify_one();
        Ok(())
    }
}
impl Drop for Worker {
    fn drop(&mut self) {
        let (lock, wake) = &*self.queue;
        if let Ok(mut queue) = lock.lock() {
            queue.stopped = true;
            queue.latest = None;
            wake.notify_one();
        }
    }
}

struct Preview {
    owner: HWND,
    alive: Rc<Cell<bool>>,
    content: Rc<RefCell<Vec<u8>>>,
    controller: Option<ICoreWebView2Controller>,
    view: Option<ICoreWebView2>,
    generation: u64,
    worker: Worker,
}

pub unsafe fn register(instance: windows_sys::Win32::Foundation::HINSTANCE) -> Result<(), String> {
    unsafe {
        let mut class: WNDCLASSW = std::mem::zeroed();
        class.lpfnWndProc = Some(proc);
        class.hInstance = instance;
        class.hCursor = LoadCursorW(ptr::null_mut(), IDC_ARROW);
        class.hbrBackground = (COLOR_WINDOW + 1) as _;
        let name = wide("RustNotepadMarkdownPreview");
        class.lpszClassName = name.as_ptr();
        if RegisterClassW(&class) == 0 {
            return Err("Could not register Markdown preview.".into());
        }
        Ok(())
    }
}

pub unsafe fn open(owner: HWND, parent: *mut WindowData) -> Result<(), String> {
    unsafe {
        if !(*parent).markdown_preview.is_null() {
            SetForegroundWindow((*parent).markdown_preview);
            return Ok(());
        }
        COM_READY.with(|ready| -> Result<(), String> {
            if !ready.get() {
                CoInitializeEx(None, COINIT_APARTMENTTHREADED)
                    .ok()
                    .map_err(|error| format!("Could not initialize Markdown preview: {error}"))?;
                ready.set(true);
            }
            Ok(())
        })?;
        let hwnd = CreateWindowExW(
            0,
            wide("RustNotepadMarkdownPreview").as_ptr(),
            wide("Markdown preview - NR").as_ptr(),
            WS_OVERLAPPEDWINDOW | WS_CLIPCHILDREN,
            CW_USEDEFAULT,
            CW_USEDEFAULT,
            900,
            700,
            owner,
            ptr::null_mut(),
            GetModuleHandleW(ptr::null()),
            ptr::null(),
        );
        if hwnd.is_null() {
            return Err("Could not create Markdown preview window.".into());
        }
        (*parent).markdown_preview = hwnd;
        set_caption_theme(hwnd, (*parent).theme);
        ShowWindow(hwnd, SW_SHOW);
        if let Err(error) = initialize(hwnd) {
            DestroyWindow(hwnd);
            return Err(error);
        }
        Ok(())
    }
}

pub unsafe fn uninitialize() {
    COM_READY.with(|ready| {
        if ready.replace(false) {
            unsafe {
                CoUninitialize();
            }
        }
    });
}

unsafe fn state(hwnd: HWND) -> *mut Preview {
    unsafe { GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut Preview }
}

unsafe fn initialize(hwnd: HWND) -> Result<(), String> {
    unsafe {
        let current = state(hwnd);
        let alive = (*current).alive.clone();
        let handler = CreateCoreWebView2EnvironmentCompletedHandler::create(Box::new(
            move |status, environment| {
                if !alive.get() {
                    return Ok(());
                }
                let environment =
                    match status.and_then(|_| environment.ok_or_else(|| E_POINTER.into())) {
                        Ok(value) => value,
                        Err(error) => {
                            alert(
                                hwnd,
                                &format!("Could not start the WebView2 runtime: {error}"),
                            );
                            return Ok(());
                        }
                    };
                let alive_controller = alive.clone();
                let environment_for_controller = environment.clone();
                let handler = CreateCoreWebView2ControllerCompletedHandler::create(Box::new(
                    move |status, controller| {
                        if !alive_controller.get() {
                            if let Some(controller) = controller {
                                let _ = controller.Close();
                            }
                            return Ok(());
                        }
                        let result = status
                            .and_then(|_| controller.ok_or_else(|| E_POINTER.into()))
                            .and_then(|controller| {
                                configure(hwnd, &environment_for_controller, controller)
                            });
                        if let Err(error) = result {
                            alert(
                                hwnd,
                                &format!("Could not initialize Markdown preview: {error}"),
                            );
                        }
                        Ok(())
                    },
                ));
                if let Err(error) =
                    environment.CreateCoreWebView2Controller(WebHwnd(hwnd), &handler)
                {
                    alert(hwnd, &format!("Could not start Markdown preview: {error}"));
                }
                Ok(())
            },
        ));
        let data_dir = match std::env::var_os("NR_WEBVIEW_DATA_DIR") {
            Some(path) => PathBuf::from(path),
            None => PathBuf::from(
                std::env::var_os("LOCALAPPDATA")
                    .ok_or("LOCALAPPDATA is unavailable for WebView2.")?,
            )
            .join("RustNotepad")
            .join("WebView2"),
        };
        let data_wide: Vec<u16> =
            std::os::windows::ffi::OsStrExt::encode_wide(data_dir.as_os_str())
                .chain(Some(0))
                .collect();
        CreateCoreWebView2EnvironmentWithOptions(
            PCWSTR::null(),
            PCWSTR(data_wide.as_ptr()),
            None,
            &handler,
        )
        .map_err(|error| format!("Could not start the WebView2 runtime: {error}"))?;
        Ok(())
    }
}

unsafe fn configure(
    hwnd: HWND,
    environment: &ICoreWebView2Environment,
    controller: ICoreWebView2Controller,
) -> windows62::core::Result<()> {
    unsafe {
        let current = state(hwnd);
        let view = controller.CoreWebView2()?;
        let settings = view.Settings()?;
        settings.SetIsScriptEnabled(false)?;
        settings.SetAreDevToolsEnabled(false)?;
        settings.SetAreDefaultContextMenusEnabled(false)?;
        let content = (*current).content.clone();
        let environment = environment.clone();
        view.AddWebResourceRequestedFilter(
            w!("https://nr.invalid/*"),
            COREWEBVIEW2_WEB_RESOURCE_CONTEXT_DOCUMENT,
        )?;
        let mut token = 0;
        view.add_WebResourceRequested(
            &WebResourceRequestedEventHandler::create(Box::new(move |_, args| {
                if let Some(args) = args {
                    let bytes = content.borrow();
                    let stream = SHCreateMemStream(Some(&bytes))
                        .ok_or_else(|| windows62::core::Error::from_hresult(E_OUTOFMEMORY))?;
                    let response = environment.CreateWebResourceResponse(
                        &stream,
                        200,
                        w!("OK"),
                        w!("Content-Type: text/html; charset=utf-8\r\nCache-Control: no-store\r\n"),
                    )?;
                    args.SetResponse(&response)?;
                }
                Ok(())
            })),
            &mut token,
        )?;
        view.add_NavigationStarting(
            &NavigationStartingEventHandler::create(Box::new(move |_, args| {
                if let Some(args) = args {
                    let mut uri = PWSTR::null();
                    args.Uri(&mut uri)?;
                    let uri = CoTaskMemPWSTR::from(uri).to_string();
                    if !uri.starts_with("https://nr.invalid/") {
                        args.SetCancel(true)?;
                        let mut user_initiated = windows62::core::BOOL(0);
                        args.IsUserInitiated(&mut user_initiated)?;
                        if user_initiated.as_bool()
                            && (uri.starts_with("https://")
                                || uri.starts_with("http://")
                                || uri.starts_with("mailto:"))
                        {
                            let target = wide(&uri);
                            let result = windows_sys::Win32::UI::Shell::ShellExecuteW(
                                hwnd,
                                wide("open").as_ptr(),
                                target.as_ptr(),
                                ptr::null(),
                                ptr::null(),
                                SW_SHOWNORMAL,
                            );
                            if result as isize <= 32 {
                                alert(hwnd, "Windows could not open this link.");
                            }
                        }
                    }
                }
                Ok(())
            })),
            &mut token,
        )?;
        (*current).controller = Some(controller);
        (*current).view = Some(view);
        resize(hwnd);
        refresh(hwnd);
        Ok(())
    }
}

unsafe fn resize(hwnd: HWND) {
    unsafe {
        let current = state(hwnd);
        if current.is_null() {
            return;
        }
        if let Some(controller) = &(*current).controller {
            let mut rect = std::mem::zeroed();
            GetClientRect(hwnd, &mut rect);
            let _ = controller.SetBounds(WebRect {
                left: 0,
                top: 0,
                right: rect.right,
                bottom: rect.bottom,
            });
            let _ = controller.SetIsVisible(true);
        }
    }
}

unsafe fn refresh(hwnd: HWND) {
    unsafe {
        let current = state(hwnd);
        if current.is_null() || (*current).view.is_none() {
            return;
        }
        let parent = data((*current).owner);
        if parent.is_null() {
            return;
        }
        let source = match read_edit((*parent).edit) {
            Ok(text) => text,
            Err(error) => {
                alert(hwnd, error);
                return;
            }
        };
        let directory = {
            let editor = (*parent).editor.borrow();
            editor
                .windows()
                .iter()
                .find(|window| window.id == (*parent).id)
                .and_then(|window| window.tabs.get(window.active_tab))
                .and_then(|tab| tab.path.as_ref())
                .and_then(|path| path.parent())
                .map(PathBuf::from)
        };
        (*current).generation = (*current).generation.wrapping_add(1);
        let job = Job {
            generation: (*current).generation,
            source,
            directory,
            theme: (*parent).theme,
        };
        if let Err(error) = (*current).worker.submit(job) {
            alert(hwnd, error);
            return;
        }
        SetTimer(hwnd, RESULT_TIMER, 100, None);
    }
}

fn render_page(source: &str, directory: Option<&std::path::Path>, theme: Theme) -> Vec<u8> {
    let (background, foreground, accent) = match theme {
        Theme::Light => ("#ffffff", "#202124", "#0757a6"),
        Theme::Dark => ("#111317", "#eceff4", "#88bfff"),
        Theme::Gray => ("#4e5359", "#f4f4f4", "#add8ff"),
    };
    let body = rust_notepad::markdown::render_with_base(source, directory);
    format!("<!doctype html><html><head><meta charset=\"utf-8\"><meta http-equiv=\"Content-Security-Policy\" content=\"default-src 'none'; style-src 'unsafe-inline'; img-src data:; base-uri 'none'; form-action 'none'\"><style>body{{background:{background};color:{foreground};font:16px/1.55 'Segoe UI',sans-serif;max-width:1000px;padding:1.5em;margin:auto;overflow-wrap:anywhere}}a{{color:{accent}}}pre{{overflow:auto;padding:1em;border:1px solid currentColor}}code{{font-family:Consolas,monospace}}blockquote{{border-left:4px solid;padding-left:1em;margin-left:0}}table{{border-collapse:collapse}}td,th{{border:1px solid;padding:.35em .6em}}img{{max-width:100%}}</style></head><body>{body}</body></html>").into_bytes()
}

unsafe fn receive_result(hwnd: HWND) {
    unsafe {
        let current = state(hwnd);
        if current.is_null() {
            return;
        }
        let result = match (*current).worker.result.lock() {
            Ok(mut result) => result.take(),
            Err(_) => {
                KillTimer(hwnd, RESULT_TIMER);
                alert(hwnd, "The Markdown renderer stopped unexpectedly.");
                return;
            }
        };
        if let Some((generation, page)) = result {
            if generation != (*current).generation {
                return;
            }
            KillTimer(hwnd, RESULT_TIMER);
            if page.len() > u32::MAX as usize {
                alert(hwnd, "The Markdown preview is too large to display.");
                return;
            }
            *(*current).content.borrow_mut() = page;
            let Some(view) = &(*current).view else {
                return;
            };
            let uri = wide(&format!("https://nr.invalid/preview?{generation}"));
            if let Err(error) = view.Navigate(PCWSTR(uri.as_ptr())) {
                alert(hwnd, &format!("Could not update Markdown preview: {error}"));
            }
        } else if (*current).worker.thread.is_finished() {
            KillTimer(hwnd, RESULT_TIMER);
            alert(hwnd, "The Markdown renderer stopped unexpectedly.");
        }
    }
}

unsafe extern "system" fn proc(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    unsafe {
        if msg == WM_CREATE {
            let worker = match Worker::start() {
                Ok(worker) => worker,
                Err(_) => return -1,
            };
            let preview = Preview {
                owner: GetWindow(hwnd, GW_OWNER),
                alive: Rc::new(Cell::new(true)),
                content: Rc::new(RefCell::new(Vec::new())),
                controller: None,
                view: None,
                generation: 0,
                worker,
            };
            SetWindowLongPtrW(
                hwnd,
                GWLP_USERDATA,
                Box::into_raw(Box::new(preview)) as isize,
            );
            return 0;
        }
        let current = state(hwnd);
        if current.is_null() {
            return DefWindowProcW(hwnd, msg, wparam, lparam);
        }
        match msg {
            WM_SIZE => {
                resize(hwnd);
                return 0;
            }
            APP_THEME_CHANGED | APP_MARKDOWN_CHANGED => {
                if msg == APP_THEME_CHANGED {
                    let parent = data((*current).owner);
                    if !parent.is_null() {
                        set_caption_theme(hwnd, (*parent).theme);
                    }
                }
                SetTimer(hwnd, PREVIEW_TIMER, 300, None);
                return 0;
            }
            WM_TIMER if wparam == PREVIEW_TIMER => {
                KillTimer(hwnd, PREVIEW_TIMER);
                refresh(hwnd);
                return 0;
            }
            WM_TIMER if wparam == RESULT_TIMER => {
                receive_result(hwnd);
                return 0;
            }
            WM_CLOSE => {
                (*current).alive.set(false);
                DestroyWindow(hwnd);
                return 0;
            }
            WM_DESTROY => {
                (*current).alive.set(false);
                return 0;
            }
            WM_NCDESTROY => {
                (*current).alive.set(false);
                if let Some(controller) = (*current).controller.take() {
                    let _ = controller.Close();
                }
                (*current).view.take();
                let parent = data((*current).owner);
                if !parent.is_null() && (*parent).markdown_preview == hwnd {
                    (*parent).markdown_preview = ptr::null_mut();
                }
                SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0);
                drop(Box::from_raw(current));
            }
            _ => {}
        }
        DefWindowProcW(hwnd, msg, wparam, lparam)
    }
}
