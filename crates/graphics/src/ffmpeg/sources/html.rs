//! Live HTML graphics rendered by CEF off-screen rendering. Each source owns
//! one windowless browser; `OnPaint` delivers BGRA pixels directly to the
//! capture worker, so no DevTools screencast or PNG decode is involved.
use std::{
    panic::{AssertUnwindSafe, catch_unwind},
    path::Path,
    sync::{
        Arc,
        atomic::{AtomicBool, AtomicU64, Ordering},
    },
    thread,
    time::{Duration, Instant},
};

use anyhow::{Context, Result, ensure};
use arc_swap::ArcSwapOption;
use url::Url;

use crate::{
    ffmpeg::cef::{CefBrowser, CefPaint, frame_rate},
    preparation::{Cancellation, MediaTask, PreparationService, PreparationWeak, ResourceBudget},
    surface::{ColorEncoding, Resource, ResourceKey, SurfaceDescriptor},
};

use crate::ffmpeg::{
    compositor::{
        metadata::yuva_descriptor,
        overlay::{OverlayFrame, alpha_bounds, chroma_alpha},
        scene::CpuScene,
    },
    text::bgra_to_yuva420p,
};

use super::animation::PreparedSurface;
use super::preparation::Crop;

/// The rendered page is bounded to keep screenshots and composition bounded.
const MAX_SIZE: u32 = 8192;
const DEFAULT_SIZE: (u32, u32) = (1280, 720);
/// Cooperative preparation deadline, matching the other source preparations.
const PREPARE_TIMEOUT: Duration = Duration::from_secs(10);
/// Browser-rendered frames arrive asynchronously; wait this long for the next one.
const FRAME_WAIT: Duration = Duration::from_millis(100);

#[derive(Clone, Copy, Debug)]
pub enum HtmlTarget<'a> {
    File(&'a Path),
    Url(&'a str),
}

#[derive(Clone, Copy, Debug)]
pub struct HtmlRenderOptions {
    pub frame_rate: i32,
    pub capture_interval: Duration,
}

impl HtmlRenderOptions {
    pub fn new(frame_rate: i32, capture_interval: Duration) -> Self {
        Self {
            frame_rate: frame_rate.clamp(1, 120),
            capture_interval,
        }
    }
}

impl Default for HtmlRenderOptions {
    fn default() -> Self {
        Self {
            frame_rate: frame_rate(),
            capture_interval: FRAME_WAIT,
        }
    }
}

impl HtmlTarget<'_> {
    fn navigate_url(self) -> Result<String> {
        match self {
            Self::File(path) => {
                let url = Url::from_file_path(path)
                    .map_err(|_| anyhow::anyhow!("invalid HTML file path {path:?}"))?;

                Ok(url.to_string())
            }
            Self::Url(url) => {
                ensure!(
                    url.to_ascii_lowercase().starts_with("http://")
                        || url.to_ascii_lowercase().starts_with("https://"),
                    "HTML graphic URLs must use http or https"
                );

                Ok(url.to_string())
            }
        }
    }
}

struct Shared {
    latest: ArcSwapOption<OverlayFrame>,
    inactive: AtomicBool,
    failed: AtomicBool,
    frames_since_wake: AtomicU64,
    wake_seq: AtomicU64,
    stall_reported: AtomicBool,
}

pub(in crate::ffmpeg) struct HtmlSource {
    shared: Arc<Shared>,
    browser: Arc<CefBrowser>,
    poster: Arc<OverlayFrame>,
    task: MediaTask,
    wanted: AtomicBool,
}

struct CaptureTarget {
    budget: ResourceBudget,
    width: u32,
    height: u32,
    crop: Option<Crop>,
    capture_interval: Duration,
}

impl HtmlSource {
    fn start(
        browser: Arc<CefBrowser>,
        poster: Arc<OverlayFrame>,
        target: CaptureTarget,
        service: &PreparationService,
    ) -> Result<Self> {
        let shared = Arc::new(Shared {
            latest: ArcSwapOption::new(Some(poster.clone())),
            inactive: AtomicBool::new(true),
            failed: AtomicBool::new(false),
            frames_since_wake: AtomicU64::new(0),
            wake_seq: AtomicU64::new(0),
            stall_reported: AtomicBool::new(false),
        });
        let state = shared.clone();
        let capture_browser = browser.clone();
        let context = CaptureContext {
            browser: capture_browser,
            shared: state,
            budget: target.budget,
            width: target.width,
            height: target.height,
            crop: target.crop,
            capture_interval: target.capture_interval,
        };
        let task = service.spawn_media(move |stop| {
            if catch_unwind(AssertUnwindSafe(|| {
                run_capture_loop(context, stop);
            }))
            .is_err()
            {
                log::error!(
                    "HTML graphic capture worker crashed; the layer retains its last captured frame"
                );
            }
        })?;
        let watchdog = shared.clone();
        service.spawn_media(move |stop| {
            let mut observed_wake = 0;
            let mut observed_frames = 0;
            while !stop.is_cancelled() {
                thread::sleep(Duration::from_secs(10));
                if watchdog.inactive.load(Ordering::Acquire) {
                    continue;
                }
                let wake = watchdog.wake_seq.load(Ordering::Acquire);
                let frames = watchdog.frames_since_wake.load(Ordering::Acquire);
                if wake != observed_wake {
                    observed_wake = wake;
                    observed_frames = frames;
                    watchdog.stall_reported.store(false, Ordering::Release);
                    continue;
                }
                if frames == observed_frames
                    && !watchdog.stall_reported.swap(true, Ordering::AcqRel)
                {
                    log::warn!("HTML graphic produced no frames for over 10 s");
                }
                observed_frames = frames;
            }
        })?;

        Ok(Self {
            shared,
            browser,
            poster,
            task,
            wanted: AtomicBool::new(false),
        })
    }

    pub(in crate::ffmpeg) fn at(&self, _elapsed_us: i64) -> Option<Arc<OverlayFrame>> {
        self.wanted.store(true, Ordering::Release);
        if self.shared.inactive.swap(false, Ordering::AcqRel) {
            self.shared.frames_since_wake.store(0, Ordering::Release);
            self.shared.wake_seq.fetch_add(1, Ordering::AcqRel);
            self.browser.set_visible(true);
            self.task.wake();
        }

        self.shared.latest.load_full()
    }

    pub(in crate::ffmpeg) fn poster(&self) -> Arc<OverlayFrame> {
        self.poster.clone()
    }

    pub(in crate::ffmpeg) fn prewarm(&self, elapsed_us: i64) {
        self.at(elapsed_us);
    }

    pub(in crate::ffmpeg) fn begin_frame(&self, _epoch: i64) {
        self.wanted.store(false, Ordering::Release);
    }

    pub(in crate::ffmpeg) fn end_frame(&self) {
        if !self.wanted.load(Ordering::Acquire) {
            self.suspend();
        }
    }

    pub(in crate::ffmpeg) fn suspend(&self) {
        self.begin_frame(i64::MIN);
        if !self.shared.inactive.swap(true, Ordering::AcqRel) {
            self.browser.set_visible(false);
            self.task.wake();
        }
    }

    /// Reload the page without retiming the layer or replacing the source.
    pub(in crate::ffmpeg) fn reload(&self) {
        self.shared.failed.store(false, Ordering::Release);
        self.shared.stall_reported.store(false, Ordering::Release);
        self.browser.reload();
        self.task.wake();
    }

    pub(in crate::ffmpeg) fn stop(&self) {
        self.shared.inactive.store(true, Ordering::Release);
        self.task.cancel();
    }
}

struct PreparedFrame {
    surface: Arc<OverlayFrame>,
    descriptor: SurfaceDescriptor,
}

struct CaptureContext {
    browser: Arc<CefBrowser>,
    shared: Arc<Shared>,
    budget: ResourceBudget,
    width: u32,
    height: u32,
    crop: Option<Crop>,
    capture_interval: Duration,
}

fn run_capture_loop(context: CaptureContext, stop: Cancellation) {
    let CaptureContext {
        browser,
        shared,
        budget,
        width,
        height,
        crop,
        capture_interval,
    } = context;
    log::info!("HTML graphic CEF capture worker started");
    let mut first_frame = true;
    let mut capture_started = Instant::now();

    while !stop.is_cancelled() {
        if shared.inactive.load(Ordering::Acquire) {
            loop {
                thread::park_timeout(capture_interval);
                if stop.is_cancelled() || !shared.inactive.load(Ordering::Acquire) {
                    break;
                }
            }
            first_frame = true;
            capture_started = Instant::now();

            continue;
        }

        let Some(paint) = browser.wait_for_paint(capture_interval) else {
            continue;
        };

        match paint_frame(&paint, Some(&budget), width, height, crop) {
            Ok(asset) => {
                let overlay = asset.surface;
                shared.frames_since_wake.fetch_add(1, Ordering::AcqRel);
                shared.failed.store(false, Ordering::Release);
                shared.stall_reported.store(false, Ordering::Release);
                shared.latest.store(Some(overlay));
                if first_frame {
                    first_frame = false;
                    log::info!(
                        "first HTML graphic CEF frame received in {} ms",
                        capture_started.elapsed().as_millis()
                    );
                }
            }
            Err(error) if !shared.failed.swap(true, Ordering::AcqRel) => {
                log::warn!("HTML graphic CEF frame failed; retaining ready pixels: {error:#}");
            }
            Err(_) => {}
        }
    }

    log::info!("HTML graphic CEF capture worker stopped");
}

fn paint_frame(
    paint: &CefPaint,
    budget: Option<&ResourceBudget>,
    width: u32,
    height: u32,
    crop: Option<Crop>,
) -> Result<PreparedFrame> {
    ensure!(
        paint.width == width && paint.height == height,
        "CEF paint frame is {}x{}, expected {width}x{height}",
        paint.width,
        paint.height
    );
    ensure!(
        paint.bgra.len() == width as usize * height as usize * 4,
        "CEF paint buffer has {} bytes, expected {}",
        paint.bgra.len(),
        width as usize * height as usize * 4
    );

    let region = crop.unwrap_or((0, 0, width, height));
    let video = bgra_to_yuva420p(&paint.bgra, width, height, region)?;
    let (width, height) = (video.width(), video.height());
    let alpha = chroma_alpha(&video, width, height);
    let bounds = alpha_bounds(&video);
    let descriptor = yuva_descriptor(&video, bounds, alpha.len(), ColorEncoding::Bt601Limited)?;
    let lease = budget
        .map(|budget| budget.reserve(descriptor.storage_bytes))
        .transpose()
        .context("HTML graphic frame budget exhausted")?;

    Ok(PreparedFrame {
        surface: Arc::new(OverlayFrame {
            lease,
            frame: video,
            bounds,
            chroma_alpha: alpha,
            width,
            height,
            x: 0,
            y: 0,
            opacity: 255,
        }),
        descriptor,
    })
}

fn validate_geometry(width: u32, height: u32, crop: Option<Crop>) -> Result<()> {
    ensure!(
        width >= 2
            && height >= 2
            && width <= MAX_SIZE
            && height <= MAX_SIZE
            && width.is_multiple_of(2)
            && height.is_multiple_of(2),
        "HTML size must be even and within 2..{MAX_SIZE}"
    );

    if let Some((x, y, crop_width, crop_height)) = crop {
        ensure!(
            crop_width >= 2
                && crop_height >= 2
                && crop_width <= MAX_SIZE
                && crop_height <= MAX_SIZE
                && crop_width.is_multiple_of(2)
                && crop_height.is_multiple_of(2),
            "HTML crop size must be even and within 2..{MAX_SIZE}"
        );
        ensure!(
            u64::from(x) + u64::from(crop_width) <= u64::from(width)
                && u64::from(y) + u64::from(crop_height) <= u64::from(height),
            "HTML crop exceeds the rendered viewport"
        );
    }

    Ok(())
}

impl CpuScene {
    /// Prepare a live HTML graphic in a CEF off-screen browser: create the
    /// windowless browser, capture its first paint as the poster and start the
    /// capture worker. The browser is shared by the source and terminates with it.
    /// An optional crop selects a region of the rendered viewport; the layer
    /// shows exactly that region at its native pixel size.
    #[allow(clippy::too_many_arguments)]
    pub fn prepare_html(
        &mut self,
        key: ResourceKey,
        target: HtmlTarget<'_>,
        size: Option<(u32, u32)>,
        crop: Option<Crop>,
        options: HtmlRenderOptions,
        _browser: Option<&Path>,
        cancelled: impl Fn() -> bool,
    ) -> Result<Arc<Resource>> {
        let (width, height) = size.unwrap_or(DEFAULT_SIZE);
        validate_geometry(width, height, crop)?;
        let url = target.navigate_url()?;
        let started = Instant::now();
        let cancelled = || cancelled() || started.elapsed() > PREPARE_TIMEOUT;
        ensure!(!cancelled(), "HTML graphic preparation cancelled");
        if _browser.is_some() {
            log::warn!("FFP_HTML_BROWSER is ignored by the CEF HTML graphics backend");
        }
        let browser = CefBrowser::new(&url, width, height, options.frame_rate)?;
        let first_paint = browser
            .wait_for_paint(PREPARE_TIMEOUT)
            .context("waiting for the first CEF paint")?;
        let asset = paint_frame(&first_paint, self.budget.as_ref(), width, height, crop)?;
        let poster = asset.surface.clone();
        let Some(service) = self.preparation.as_ref().and_then(PreparationWeak::upgrade) else {
            // Without a channel service there is no worker slot; publish the
            // static capture rather than failing the take.
            return self.surfaces.insert(
                key,
                asset.descriptor,
                Arc::new(PreparedSurface::still(poster)),
            );
        };

        let live = HtmlSource::start(
            browser,
            poster,
            CaptureTarget {
                budget: service.budget(),
                width,
                height,
                crop,
                capture_interval: options.capture_interval,
            },
            &service,
        )?;
        let poster = live.poster();

        self.surfaces.insert(
            key,
            asset.descriptor,
            Arc::new(PreparedSurface::live(live, poster)),
        )
    }
}

impl Drop for HtmlSource {
    fn drop(&mut self) {
        self.stop();
    }
}

#[cfg(test)]
mod tests {
    use std::{path::PathBuf, time::Duration};

    use super::*;

    fn storage() -> PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests_assets/storage")
    }

    #[test]
    fn html_render_options_are_bounded() {
        let options = HtmlRenderOptions::new(500, Duration::from_millis(50));

        assert_eq!(options.frame_rate, 120);
        assert_eq!(options.capture_interval, Duration::from_millis(50));
    }

    #[test]
    fn html_sizes_and_targets_are_validated_before_any_browser_is_launched() {
        let mut cpu = CpuScene::new(1, 1024 * 1024);
        let file = storage().join("html_test_page.html");
        for size in [Some((3, 4)), Some((0, 8)), Some((8194, 8))] {
            assert!(
                cpu.prepare_html(
                    ResourceKey { id: 1, revision: 1 },
                    HtmlTarget::File(&file),
                    size,
                    None,
                    HtmlRenderOptions::default(),
                    None,
                    || false,
                )
                .is_err()
            );
        }
        assert!(
            cpu.prepare_html(
                ResourceKey { id: 1, revision: 1 },
                HtmlTarget::Url("ftp://example.invalid/overlay.html"),
                Some((8, 8)),
                None,
                HtmlRenderOptions::default(),
                None,
                || false,
            )
            .is_err()
        );
    }

    #[test]
    fn html_crop_geometry_is_validated() {
        assert!(validate_geometry(8, 8, None).is_ok());
        assert!(validate_geometry(8, 8, Some((0, 0, 8, 8))).is_ok());
        assert!(validate_geometry(8, 8, Some((3, 1, 4, 6))).is_ok());

        for crop in [
            (0, 0, 8, 16),
            (0, 0, 3, 8),
            (0, 0, 8, 3),
            (0, 0, 0, 8),
            (8, 0, 2, 2),
            (0, 8, 2, 2),
            (u32::MAX, 0, 2, 2),
        ] {
            assert!(validate_geometry(8, 8, Some(crop)).is_err());
        }
    }

    /// Browser rendering depends on an installed Chrome/Chromium/Edge binary;
    /// the remaining behavior is exercised when one is available.
    #[test]
    fn local_html_file_prepares_a_live_endless_source() {
        let service = crate::preparation::PreparationService::default();
        let mut cpu = CpuScene::new(1, 64 * 1024 * 1024).with_preparation(&service);
        let Ok(resource) = cpu.prepare_html(
            ResourceKey { id: 1, revision: 1 },
            HtmlTarget::File(&storage().join("html_test_page.html")),
            Some((64, 32)),
            None,
            HtmlRenderOptions::default(),
            None,
            || false,
        ) else {
            eprintln!("skipping: CEF runtime is unavailable");
            assert!(service.shutdown(Duration::from_secs(1)));
            return;
        };
        let prepared = cpu.surfaces.get(&resource).unwrap();
        assert!(prepared.end_us().is_none(), "a live page never ends");
        let deadline = Instant::now() + Duration::from_secs(10);
        loop {
            if prepared.select(0, (0, 1, 0)).is_some() {
                break;
            }
            assert!(
                Instant::now() < deadline,
                "HTML source never produced pixels"
            );
            thread::sleep(Duration::from_millis(5));
        }
        cpu.stop_streams();
        assert!(service.shutdown(Duration::from_secs(2)));
    }
}
