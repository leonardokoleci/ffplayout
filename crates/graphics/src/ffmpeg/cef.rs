use std::{
    cell::RefCell,
    collections::HashMap,
    env,
    ffi::{OsStr, c_int},
    path::PathBuf,
    ptr,
    sync::{
        Arc, Condvar, Mutex, OnceLock, PoisonError,
        atomic::{AtomicBool, Ordering},
        mpsc::{self, Receiver, Sender},
    },
    thread,
    time::Duration,
};

use anyhow::{Context, Result, anyhow, bail};
use cef::wrap_app;
use cef::wrap_client;
use cef::wrap_render_handler;
use cef::wrap_request_handler;
use cef::{
    App, Browser, BrowserSettings, Client, ImplApp, ImplBrowser, ImplBrowserHost, ImplClient,
    ImplCommandLine, ImplRenderHandler, ImplRequestHandler, RenderHandler, RequestHandler,
    Settings, TerminationStatus, WindowInfo, WrapApp, WrapClient, WrapRenderHandler,
    WrapRequestHandler, api_hash, args::Args, browser_host_create_browser_sync, execute_process,
    initialize, rc::Rc as _, sys,
};

const MESSAGE_PUMP_WAIT: Duration = Duration::from_millis(1);
const DEFAULT_FPS: i32 = 60;

wrap_app! {
    struct HtmlAppBuilder;

    impl App {
        fn on_before_command_line_processing(
            &self,
            _process_type: Option<&cef::CefStringUtf16>,
            command_line: Option<&mut cef::CommandLine>,
        ) {
            let Some(command_line) = command_line else {
                return;
            };
            for switch in [
                "no-startup-window",
                "noerrdialogs",
                "hide-crash-restore-bubble",
                "mute-audio",
                "disable-background-timer-throttling",
                "disable-backgrounding-occluded-windows",
                "disable-renderer-backgrounding",
            ] {
                command_line.append_switch(Some(&cef::CefString::from(switch)));
            }
        }
    }
}

fn build_app() -> App {
    HtmlAppBuilder::new()
}

fn ensure_cef_api_hash() {
    let _ = api_hash(sys::CEF_API_VERSION_LAST, 0);
}

#[derive(Clone)]
pub(crate) struct CefPaint {
    pub bgra: Vec<u8>,
    pub width: u32,
    pub height: u32,
}

type PaintSlot = Arc<(Mutex<Option<CefPaint>>, Condvar)>;

pub fn handle_cef_subprocess() {
    ensure_cef_api_hash();

    let args = Args::new();
    let Some(command_line) = args.as_cmd_line() else {
        return;
    };
    let process_type = cef::CefString::from("type");
    if command_line.has_switch(Some(&process_type)) != 1 {
        return;
    }

    let mut app = build_app();
    let code = execute_process(Some(args.as_main_args()), Some(&mut app), ptr::null_mut());
    std::process::exit(code);
}

struct CefRuntime {
    jobs: Sender<Box<dyn FnOnce() + Send + 'static>>,
}

static RUNTIME: OnceLock<CefRuntime> = OnceLock::new();
static INIT_LOCK: Mutex<()> = Mutex::new(());

thread_local! {
    static UI_BROWSERS: RefCell<HashMap<c_int, Browser>> = RefCell::new(HashMap::new());
}

pub(crate) fn frame_rate() -> i32 {
    env::var("FFP_HTML_FPS")
        .ok()
        .and_then(|value| value.parse::<i32>().ok())
        .filter(|fps| (1..=120).contains(fps))
        .unwrap_or(DEFAULT_FPS)
}

fn runtime() -> Result<&'static CefRuntime> {
    if let Some(runtime) = RUNTIME.get() {
        return Ok(runtime);
    }

    let _guard = INIT_LOCK.lock().unwrap_or_else(PoisonError::into_inner);

    if let Some(runtime) = RUNTIME.get() {
        return Ok(runtime);
    }

    let _ = RUNTIME.set(start_runtime()?);

    RUNTIME.get().context("starting CEF runtime")
}

fn start_runtime() -> Result<CefRuntime> {
    let (jobs, job_rx) = mpsc::channel();
    let (ready_tx, ready_rx) = mpsc::sync_channel(1);
    let worker_stop = Arc::new(AtomicBool::new(false));

    thread::Builder::new()
        .name("cef-message-pump".into())
        .spawn(move || {
            let args = Args::new();
            let mut app = build_app();
            ensure_cef_api_hash();
            let result = initialize_cef(&args, &mut app);
            if ready_tx.send(result).is_err() {
                return;
            }

            run_message_pump(job_rx, worker_stop);
        })
        .context("spawning CEF message pump")?;

    ready_rx
        .recv()
        .context("waiting for CEF initialization")?
        .context("initializing CEF")?;

    Ok(CefRuntime { jobs })
}

fn cef_string(value: &OsStr) -> cef::CefStringUtf16 {
    let value = value.to_string_lossy();

    cef::CefString::from(value.as_ref())
}

fn initialize_cef(args: &Args, app: &mut App) -> Result<()> {
    let code = execute_process(Some(args.as_main_args()), Some(app), ptr::null_mut());
    if code >= 0 {
        bail!("CEF subprocess exited unexpectedly with code {code}");
    }

    let mut settings = Settings {
        no_sandbox: 1,
        windowless_rendering_enabled: 1,
        external_message_pump: 1,
        background_color: 0,
        ..Default::default()
    };
    if let Some(cache) = env::var_os("FFP_CEF_CACHE") {
        settings.cache_path = cef_string(&cache);
    }
    if let Some(resources) = env::var_os("FFP_CEF_RESOURCES") {
        let resources = PathBuf::from(resources);
        settings.resources_dir_path = cef_string(resources.as_os_str());
        settings.locales_dir_path = cef_string(resources.join("locales").as_os_str());
    }
    let helper = cef_helper_path();
    if let Some(helper) = helper.filter(|path| path.is_file()) {
        settings.browser_subprocess_path = cef_string(helper.as_os_str());
    }

    let initialized = initialize(
        Some(args.as_main_args()),
        Some(&settings),
        Some(app),
        ptr::null_mut(),
    );
    ensure_cef(
        initialized == 1,
        "CEF initialization returned {initialized}",
    )
}

fn cef_helper_path() -> Option<PathBuf> {
    env::var_os("FFP_HTML_CEF_HELPER")
        .map(PathBuf::from)
        .or_else(|| {
            std::env::current_exe()
                .ok()?
                .parent()
                .map(|parent| parent.join("ffplayout_cef_helper.exe"))
        })
}

fn run_message_pump(receiver: Receiver<Box<dyn FnOnce() + Send + 'static>>, stop: Arc<AtomicBool>) {
    while !stop.load(Ordering::Acquire) {
        while let Ok(job) = receiver.try_recv() {
            job();
        }
        cef::do_message_loop_work();
        thread::sleep(MESSAGE_PUMP_WAIT);
    }
}

fn on_ui<F, R>(job: F) -> Result<R>
where
    F: FnOnce() -> R + Send + 'static,
    R: Send + 'static,
{
    let runtime = runtime()?;
    let (tx, rx) = mpsc::sync_channel(1);
    runtime
        .jobs
        .send(Box::new(move || {
            let _ = tx.send(job());
        }))
        .map_err(|_| anyhow!("CEF message pump is no longer running"))?;

    rx.recv().map_err(|_| anyhow!("CEF UI job did not return"))
}

fn ensure_cef(condition: bool, message: impl Into<String>) -> Result<()> {
    if condition {
        Ok(())
    } else {
        bail!(message.into())
    }
}

pub(crate) struct CefBrowser {
    id: c_int,
    paint: PaintSlot,
}

impl CefBrowser {
    pub(crate) fn new(url: &str, width: u32, height: u32, fps: i32) -> Result<Arc<Self>> {
        let paint: PaintSlot = Arc::new((Mutex::new(None), Condvar::new()));
        let handler_paint = paint.clone();
        let url = url.to_owned();

        let id = on_ui(move || {
            let settings = BrowserSettings {
                windowless_frame_rate: fps,
                background_color: 0,
                ..Default::default()
            };
            let window_info = WindowInfo {
                windowless_rendering_enabled: 1,
                ..Default::default()
            };
            let url = cef::CefString::from(url.as_str());
            let mut client =
                OsrClientBuilder::build(OsrPaintHandler::new(handler_paint, width, height));
            let Some(browser) = browser_host_create_browser_sync(
                Some(&window_info),
                Some(&mut client),
                Some(&url),
                Some(&settings),
                None,
                None,
            ) else {
                return -1;
            };

            let id = browser.identifier();
            UI_BROWSERS.with(|browsers| {
                browsers.borrow_mut().insert(id, browser);
            });

            id
        })
        .context("creating CEF browser")?;

        ensure_cef(id != -1, "CEF refused to create an off-screen browser")?;

        let browser = Arc::new(Self { id, paint });
        browser.set_visible(true);

        Ok(browser)
    }

    pub(crate) fn wait_for_paint(&self, timeout: Duration) -> Option<CefPaint> {
        let (lock, wake) = &*self.paint;
        let mut pending = lock.lock().ok()?;
        if pending.is_none() {
            pending = wake.wait_timeout(pending, timeout).ok()?.0;
        }

        pending.take()
    }

    pub(crate) fn set_visible(&self, visible: bool) {
        let id = self.id;
        let _ = on_ui(move || {
            UI_BROWSERS.with(|browsers| {
                if let Some(host) = browsers.borrow().get(&id).and_then(ImplBrowser::host) {
                    host.was_hidden(i32::from(!visible));
                }
            });
        });
    }

    /// Navigate the page again, restarting its scripts and replacing any
    /// renderer that CEF terminated after a crash.
    pub(crate) fn reload(&self) {
        let id = self.id;
        let _ = on_ui(move || {
            UI_BROWSERS.with(|browsers| {
                if let Some(browser) = browsers.borrow().get(&id) {
                    browser.reload_ignore_cache();
                }
            });
        });
    }
}

impl Drop for CefBrowser {
    fn drop(&mut self) {
        let id = self.id;
        let _ = on_ui(move || {
            UI_BROWSERS.with(|browsers| {
                if let Some(host) = browsers
                    .borrow_mut()
                    .remove(&id)
                    .and_then(|browser| browser.host())
                {
                    host.close_browser(1);
                }
            });
        });
    }
}

#[derive(Clone)]
struct OsrPaintHandler {
    paint: PaintSlot,
    width: u32,
    height: u32,
}

impl OsrPaintHandler {
    fn new(paint: PaintSlot, width: u32, height: u32) -> Self {
        Self {
            paint,
            width,
            height,
        }
    }
}

wrap_render_handler! {
    struct PaintHandlerBuilder {
        handler: OsrPaintHandler,
    }

    impl RenderHandler {
        fn view_rect(&self, _browser: Option<&mut Browser>, rect: Option<&mut cef::Rect>) {
            if let Some(rect) = rect {
                rect.width = self.handler.width as c_int;
                rect.height = self.handler.height as c_int;
            }
        }

        fn screen_info(
            &self,
            _browser: Option<&mut Browser>,
            screen_info: Option<&mut cef::ScreenInfo>,
        ) -> c_int {
            if let Some(screen_info) = screen_info {
                screen_info.device_scale_factor = 1.0;
                return 1;
            }

            0
        }

        fn on_paint(
            &self,
            _browser: Option<&mut Browser>,
            type_: cef::PaintElementType,
            _dirty_rects: Option<&[cef::Rect]>,
            buffer: *const u8,
            width: c_int,
            height: c_int,
        ) {
            if type_ != cef::PaintElementType::default()
                || buffer.is_null()
                || width <= 0
                || height <= 0
            {
                return;
            }

            let length = width as usize * height as usize * 4;
            let pixels = unsafe { std::slice::from_raw_parts(buffer, length) }.to_vec();
            let paint = CefPaint {
                bgra: pixels,
                width: width as u32,
                height: height as u32,
            };
            let (lock, wake) = &*self.handler.paint;
            if let Ok(mut latest) = lock.lock() {
                *latest = Some(paint);
                wake.notify_one();
            }
        }
    }
}

impl PaintHandlerBuilder {
    fn build(handler: OsrPaintHandler) -> RenderHandler {
        Self::new(handler)
    }
}

wrap_request_handler! {
    struct OsrRequestHandlerBuilder;

    impl RequestHandler {
        fn on_render_process_terminated(
            &self,
            browser: Option<&mut Browser>,
            _status: TerminationStatus,
            error_code: c_int,
            error_string: Option<&cef::CefString>,
        ) {
            let reason = error_string
                .map(std::string::ToString::to_string)
                .unwrap_or_default();
            log::warn!(
                "CEF render process terminated (code {error_code}): {reason}; reloading the page"
            );
            if let Some(browser) = browser {
                browser.reload_ignore_cache();
            }
        }
    }
}

impl OsrRequestHandlerBuilder {
    fn build() -> RequestHandler {
        Self::new()
    }
}

wrap_client! {
    struct OsrClientBuilder {
        render_handler: RenderHandler,
        request_handler: RequestHandler,
    }

    impl Client {
        fn render_handler(&self) -> Option<RenderHandler> {
            Some(self.render_handler.clone())
        }

        fn request_handler(&self) -> Option<RequestHandler> {
            Some(self.request_handler.clone())
        }
    }
}

impl OsrClientBuilder {
    fn build(handler: OsrPaintHandler) -> Client {
        Self::new(
            PaintHandlerBuilder::build(handler),
            OsrRequestHandlerBuilder::build(),
        )
    }
}
