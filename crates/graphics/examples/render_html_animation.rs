use std::{
    ffi::OsStr,
    fs,
    path::{Path, PathBuf},
    process::Command,
    sync::{Arc, mpsc},
    thread,
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

use anyhow::{Context, Result, bail, ensure};
use clap::Parser;
use headless_chrome::{
    Browser, LaunchOptions, Tab,
    protocol::cdp::{Emulation, Page, types::Event},
};
use url::Url;

const READY_SCRIPT: &str = "document.readyState === 'complete' && \
    Array.from(document.images).every(image => image.complete && image.naturalWidth > 0) && \
    performance.getEntriesByType('resource').every(resource => resource.responseEnd > 0) && \
    (!document.fonts || document.fonts.status === 'loaded')";

#[derive(Parser)]
#[command(about = "Render an HTML animation into a frame-accurate alpha video")]
struct Args {
    /// Local HTML file or http(s) URL.
    #[arg(long)]
    html: String,

    /// Output movie, for example lower_third.mov.
    #[arg(long)]
    output: PathBuf,

    #[arg(long, default_value_t = 1920)]
    width: u32,

    #[arg(long, default_value_t = 1080)]
    height: u32,

    #[arg(long, default_value_t = 25.0)]
    fps: f64,

    /// Number of frames to render; at 25 fps, 250 frames is 10 seconds.
    #[arg(long, default_value_t = 250)]
    frames: u32,

    /// Headless browser executable; defaults to FFP_HTML_BROWSER or an installed browser.
    #[arg(long)]
    browser: Option<PathBuf>,
}

fn main() -> Result<()> {
    let args = Args::parse();
    ensure!(
        args.width > 0 && args.height > 0,
        "width and height must be positive"
    );
    ensure!(
        args.fps.is_finite() && args.fps > 0.0 && args.fps <= 120.0,
        "fps must be between 0 and 120"
    );
    ensure!(args.frames > 0, "frames must be positive");
    let html_path = Path::new(&args.html);
    let url = if html_path.is_file() {
        Url::from_file_path(html_path)
            .map_err(|_| anyhow::anyhow!("invalid HTML path {:?}", html_path))?
    } else {
        Url::parse(&args.html)?
    };
    ensure!(
        matches!(url.scheme(), "file" | "http" | "https"),
        "HTML must be a local file or an http(s) URL"
    );

    let workdir = std::env::temp_dir().join(format!(
        "ffplayout-html-render-{}-{}",
        std::process::id(),
        SystemTime::now().duration_since(UNIX_EPOCH)?.as_nanos()
    ));
    fs::create_dir_all(&workdir).context("creating frame directory")?;
    let result = render(&args, &url, &workdir);
    let _ = fs::remove_dir_all(&workdir);
    result
}

fn render(args: &Args, url: &Url, workdir: &Path) -> Result<()> {
    let browser = launch_browser(args)?;
    let tab = browser.new_tab()?;
    tab.set_default_timeout(Duration::from_secs(15));
    tab.call_method(Emulation::SetDeviceMetricsOverride {
        width: args.width,
        height: args.height,
        device_scale_factor: 1.0,
        mobile: false,
        scale: None,
        screen_width: None,
        screen_height: None,
        position_x: None,
        position_y: None,
        dont_set_visible_size: None,
        screen_orientation: None,
        viewport: None,
        display_feature: None,
        device_posture: None,
    })?;
    tab.set_transparent_background_color()?;

    let (budget_tx, budget_rx) = mpsc::channel();
    let listener = Arc::new(move |event: &Event| {
        if matches!(event, Event::EmulationVirtualTimeBudgetExpired(_)) {
            let _ = budget_tx.send(());
        }
    });
    tab.add_event_listener(listener.clone())?;

    tab.navigate_to(url.as_str())?;
    tab.wait_until_navigated()?;
    set_virtual_time(&tab, Emulation::VirtualTimePolicy::Pause, None)?;
    wait_until_ready(&tab)?;
    tab.evaluate(
        "document.getAnimations().forEach(animation => { animation.currentTime = 0; });",
        false,
    )?;

    let frame_ms = 1000.0 / args.fps;
    for index in 0..args.frames {
        while budget_rx.try_recv().is_ok() {}
        set_virtual_time(&tab, Emulation::VirtualTimePolicy::Advance, Some(frame_ms))?;
        budget_rx
            .recv_timeout(Duration::from_secs(10))
            .context("waiting for virtual time budget")?;
        let png =
            tab.capture_screenshot(Page::CaptureScreenshotFormatOption::Png, None, None, true)?;
        let image = image::load_from_memory(&png).context("decoding screenshot")?;
        ensure!(
            image.width() == args.width && image.height() == args.height,
            "screenshot is {}x{}, expected {}x{}",
            image.width(),
            image.height(),
            args.width,
            args.height
        );
        fs::write(workdir.join(format!("frame_{index:06}.png")), png).context("writing frame")?;
    }
    drop(listener);

    encode(args, workdir)
}

fn set_virtual_time(
    tab: &Tab,
    policy: Emulation::VirtualTimePolicy,
    budget: Option<f64>,
) -> Result<()> {
    let starvation = matches!(policy, Emulation::VirtualTimePolicy::Advance).then_some(1000);
    tab.call_method(Emulation::SetVirtualTimePolicy {
        policy,
        budget,
        max_virtual_time_task_starvation_count: starvation,
        initial_virtual_time: None,
    })?;

    Ok(())
}

fn wait_until_ready(tab: &Tab) -> Result<()> {
    let deadline = Instant::now() + Duration::from_secs(15);
    loop {
        let result = tab.evaluate(READY_SCRIPT, false)?;
        if result
            .value
            .as_ref()
            .is_some_and(|value| value.as_bool() == Some(true))
        {
            return Ok(());
        }
        if Instant::now() >= deadline {
            bail!("page did not finish loading images and fonts");
        }
        thread::sleep(Duration::from_millis(50));
    }
}

fn launch_browser(args: &Args) -> Result<Browser> {
    let mut builder = LaunchOptions::default_builder();
    let env_browser = std::env::var_os("FFP_HTML_BROWSER");
    let configured = args
        .browser
        .as_deref()
        .or_else(|| env_browser.as_deref().map(Path::new));
    if let Some(path) = configured {
        builder.path(Some(path.to_path_buf()));
    }
    builder.window_size(Some((args.width, args.height)));
    builder.args(vec![
        OsStr::new("--disable-gpu"),
        OsStr::new("--hide-scrollbars"),
        OsStr::new("--mute-audio"),
        OsStr::new("--no-first-run"),
        OsStr::new("--disable-background-timer-throttling"),
        OsStr::new("--disable-backgrounding-occluded-windows"),
        OsStr::new("--disable-renderer-backgrounding"),
    ]);
    let options = builder
        .build()
        .map_err(|error| anyhow::anyhow!("building browser options failed: {error}"))?;

    Browser::new(options).context("launching Chrome, Chromium or Edge")
}

fn encode(args: &Args, workdir: &Path) -> Result<()> {
    let frames = workdir.join("frame_%06d.png");
    let output = Command::new("ffmpeg")
        .args([
            OsStr::new("-y"),
            OsStr::new("-framerate"),
            OsStr::new(&args.fps.to_string()),
            OsStr::new("-i"),
            frames.as_os_str(),
            OsStr::new("-frames:v"),
            OsStr::new(&args.frames.to_string()),
            OsStr::new("-c:v"),
            OsStr::new("qtrle"),
            OsStr::new("-pix_fmt"),
            OsStr::new("argb"),
            args.output.as_os_str(),
        ])
        .output()
        .context("running ffmpeg")?;
    ensure!(
        output.status.success(),
        "ffmpeg failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );

    Ok(())
}
