//! Playlist graphics schema and bounded background preparation.
use std::{
    collections::{BTreeMap, BTreeSet},
    num::NonZeroU32,
    path::{Path, PathBuf},
    sync::{Arc, Mutex as StdMutex, PoisonError},
    time::Duration,
};

use anyhow::{Context, Result, anyhow, ensure};
use ff_engine::ClipGraphics;
use ff_graphics::{
    bitmap::StraightRgbaBitmap,
    ffmpeg::{
        scene::CpuScene,
        sources::{
            animation::AnimationOptions,
            html::{HtmlRenderOptions, HtmlTarget},
            preparation::ScaleFilter,
        },
    },
    playback::{AnimationPreset, AnimationSpec, AnimationTrack, Easing, Repeat, Transition},
    playlist::{Action, ClipSchedule, Event, Limits},
    scene::{ClipWindow, LayerId, LayerSpec, Scope},
    source::Completion,
    style::{RgbaColor, TextPosition, TextScroll, TextStyle, TextWeight},
    surface::{Resource, ResourceKey},
    text::rasterize_overlay_text_bounded,
};
use log::warn;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use tokio::{
    sync::{Mutex, Notify, Semaphore},
    task::JoinHandle,
};
use tokio_util::sync::CancellationToken;

pub(crate) mod automation;
pub(crate) mod manual;

use crate::{file::norm_abs_path, player::utils::Media};

const DEFAULT_HTML_FPS: u32 = 60;
const DEFAULT_CAPTURE_INTERVAL_MS: u64 = 100;
const MIN_HTML_FPS: u32 = 1;
const MAX_HTML_FPS: u32 = 120;
const MIN_CAPTURE_INTERVAL_MS: u64 = 16;
const MAX_CAPTURE_INTERVAL_MS: u64 = 1000;

#[derive(Deserialize)]
struct GraphicEvent {
    at: f64,
    #[serde(flatten)]
    action: GraphicAction,
}

#[derive(Clone, Debug, Default, Deserialize, Serialize)]
struct TextGraphicSettings {
    // Automation placeholders may resolve to numbers; keep them as text.
    #[serde(default, deserialize_with = "stringify_scalar")]
    text: String,
    #[serde(default)]
    font_family: Option<String>,
    #[serde(default)]
    font_weight: Option<String>,
    #[serde(default = "default_text_font_size")]
    font_size: f32,
    #[serde(default = "default_text_line_spacing")]
    line_spacing: f32,
    #[serde(default = "default_text_color")]
    text_color: String,
    #[serde(default = "full_opacity")]
    text_opacity: f64,
    #[serde(default)]
    background: Option<TextGraphicBackground>,
    #[serde(default)]
    scroll: Option<TextGraphicScroll>,
    #[serde(default)]
    use_filename: bool,
    #[serde(default)]
    filename_regex: Option<String>,
}

fn default_text_font_size() -> f32 {
    24.0
}

fn default_text_line_spacing() -> f32 {
    4.0
}

fn default_text_color() -> String {
    "#ffffff".to_string()
}

#[derive(Clone, Debug, Deserialize, Serialize)]
struct TextGraphicBackground {
    #[serde(default = "default_text_background_color")]
    color: String,
    #[serde(default = "default_text_background_opacity")]
    opacity: f64,
    #[serde(default = "default_text_background_padding")]
    padding: u32,
}

fn default_text_background_color() -> String {
    "#000000".to_string()
}

fn default_text_background_opacity() -> f64 {
    0.8
}

fn default_text_background_padding() -> u32 {
    4
}

#[derive(Clone, Debug, Deserialize, Serialize)]
struct TextGraphicScroll {
    #[serde(default)]
    direction: String,
    #[serde(default = "default_text_scroll_speed")]
    speed: u32,
    #[serde(default = "default_text_scroll_repeat")]
    repeat: i32,
}

fn default_text_scroll_speed() -> u32 {
    100
}

fn default_text_scroll_repeat() -> i32 {
    -1
}

#[derive(Clone, Default, Deserialize)]
struct AnimationConfig {
    #[serde(rename = "in")]
    in_animation: Option<AnimationPart>,
    continuous: Option<AnimationPart>,
    out: Option<AnimationPart>,
}

#[derive(Clone, Deserialize)]
struct AnimationPart {
    preset: String,
    #[serde(default)]
    duration: f64,
    #[serde(default = "default_easing")]
    easing: String,
    #[serde(default)]
    distance: i32,
}

fn default_easing() -> String {
    "ease_out".into()
}

fn stringify_scalar<'de, D>(deserializer: D) -> Result<String, D::Error>
where
    D: serde::Deserializer<'de>,
{
    let value = Value::deserialize(deserializer)?;
    Ok(match value {
        Value::String(text) => text,
        Value::Number(number) => number.to_string(),
        Value::Bool(flag) => flag.to_string(),
        _ => String::new(),
    })
}

fn animation_part(part: Option<AnimationPart>) -> Result<AnimationSpec> {
    let Some(part) = part else {
        return Ok(AnimationSpec::default());
    };
    let preset = match part.preset.as_str() {
        "none" => AnimationPreset::None,
        "fade" => AnimationPreset::Fade,
        "slide_left" => AnimationPreset::SlideLeft,
        "slide_right" => AnimationPreset::SlideRight,
        "slide_up" => AnimationPreset::SlideUp,
        "slide_down" => AnimationPreset::SlideDown,
        "slide_fade_left" => AnimationPreset::SlideFadeLeft,
        "slide_fade_right" => AnimationPreset::SlideFadeRight,
        "slide_fade_up" => AnimationPreset::SlideFadeUp,
        "slide_fade_down" => AnimationPreset::SlideFadeDown,
        "zoom_in" => AnimationPreset::ZoomIn,
        "zoom_out" => AnimationPreset::ZoomOut,
        "pulse" => AnimationPreset::Pulse,
        "float" => AnimationPreset::Float,
        "sway" => AnimationPreset::Sway,
        "scroll" => AnimationPreset::Marquee,
        "scroll_vertical" => AnimationPreset::MarqueeVertical,
        _ => anyhow::bail!("unknown graphics animation preset"),
    };
    let easing = match part.easing.as_str() {
        "linear" => Easing::Linear,
        "ease_in" => Easing::EaseIn,
        "ease_out" => Easing::EaseOut,
        "ease_in_out" => Easing::EaseInOut,
        "ease_in_out_sine" => Easing::EaseInOutSine,
        "ease_out_quint" => Easing::EaseOutQuint,
        "smooth" => Easing::Smooth,
        "ease_out_back" => Easing::EaseOutBack,
        "ease_out_elastic" => Easing::EaseOutElastic,
        "ease_out_bounce" => Easing::EaseOutBounce,
        _ => anyhow::bail!("unknown graphics animation easing"),
    };
    ensure!(
        part.duration.is_finite() && part.duration >= 0.0,
        "invalid graphics animation duration"
    );
    Ok(AnimationSpec {
        preset,
        duration_us: microseconds(part.duration)? as u64,
        easing,
        distance: part.distance,
    })
}

fn animation_track(config: Option<AnimationConfig>) -> Result<AnimationTrack> {
    let config = config.unwrap_or_default();
    Ok(AnimationTrack {
        in_animation: animation_part(config.in_animation)?,
        continuous: animation_part(config.continuous)?,
        out_animation: animation_part(config.out)?,
    })
}

#[derive(Deserialize)]
struct AnimationSettings {
    animation: Option<Box<AnimationConfig>>,
}

pub(super) fn animation_track_from_settings(settings: &Value) -> Result<AnimationTrack> {
    let settings: AnimationSettings = serde_json::from_value(settings.clone())?;

    animation_track(settings.animation.map(|value| *value))
}

#[derive(Deserialize)]
#[serde(tag = "action", rename_all = "snake_case")]
enum GraphicAction {
    Take {
        layer: u64,
        source: String,
        #[serde(default)]
        text: Option<Box<TextGraphicSettings>>,
        #[serde(default = "high_quality_default")]
        high_quality: bool,
        #[serde(default)]
        scale_filter: Option<GraphicScaleFilter>,
        #[serde(default)]
        html_fps: Option<u32>,
        #[serde(default)]
        capture_interval_ms: Option<u64>,
        #[serde(default)]
        size: Option<(u32, u32)>,
        #[serde(default)]
        crop: Option<(u32, u32, u32, u32)>,
        #[serde(default)]
        position: (i32, i32),
        #[serde(default = "full_opacity")]
        opacity: f64,
        #[serde(default)]
        z_index: i32,
        #[serde(default)]
        fade_in: f64,
        #[serde(default)]
        hold: Option<f64>,
        #[serde(default)]
        duration: Option<f64>,
        #[serde(default)]
        fade_out: f64,
        #[serde(default = "forever")]
        source_repeat: Repetitions,
        #[serde(default)]
        source_end: SourceEnd,
        #[serde(default)]
        animation: Option<Box<AnimationConfig>>,
    },
    Update {
        layer: u64,
        #[serde(default)]
        position: Option<(i32, i32)>,
        #[serde(default)]
        opacity: Option<f64>,
        #[serde(default)]
        z_index: Option<i32>,
    },
    Stop {
        layer: u64,
    },
    Visibility {
        layer: u64,
        visible: bool,
    },
    Clear {
        layer: u64,
    },
    ClearAll,
}

#[derive(Deserialize)]
#[serde(untagged)]
enum Repetitions {
    Count(NonZeroU32),
    Keyword(Forever),
}

#[derive(Deserialize)]
#[serde(rename_all = "snake_case")]
enum Forever {
    Forever,
}

impl Default for Repetitions {
    fn default() -> Self {
        Self::Count(NonZeroU32::MIN)
    }
}

#[derive(Clone, Copy, Default, Deserialize, PartialEq, Eq, PartialOrd, Ord)]
#[serde(rename_all = "snake_case")]
enum SourceEnd {
    #[default]
    Hide,
    HoldLast,
}

fn forever() -> Repetitions {
    Repetitions::Keyword(Forever::Forever)
}

impl Repetitions {
    fn count(&self) -> u32 {
        match self {
            Self::Count(count) => count.get(),
            Self::Keyword(Forever::Forever) => 0,
        }
    }

    fn playback(&self) -> Repeat {
        match self {
            Self::Count(count) => Repeat::Count(*count),
            Self::Keyword(Forever::Forever) => Repeat::Forever,
        }
    }
}

fn high_quality_default() -> bool {
    true
}

/// Per-layer resampling kernel; `high_quality` remains the legacy switch.
#[derive(Clone, Copy, Deserialize)]
#[serde(rename_all = "snake_case")]
enum GraphicScaleFilter {
    Fast,
    Bilinear,
    Bicubic,
    Lanczos,
    Nearest,
}

impl From<GraphicScaleFilter> for ScaleFilter {
    fn from(filter: GraphicScaleFilter) -> Self {
        match filter {
            GraphicScaleFilter::Fast => Self::Fast,
            GraphicScaleFilter::Bilinear => Self::Bilinear,
            GraphicScaleFilter::Bicubic => Self::Bicubic,
            GraphicScaleFilter::Lanczos => Self::Lanczos,
            GraphicScaleFilter::Nearest => Self::Nearest,
        }
    }
}

fn full_opacity() -> f64 {
    1.0
}

pub(crate) fn validate_events(data: &Value) -> Result<()> {
    let events: Vec<GraphicEvent> =
        serde_json::from_value(data.clone()).context("invalid graphics event")?;
    ensure!(
        events.len() <= Limits::default().events,
        "graphics event limit exceeded ({})",
        Limits::default().events
    );

    Ok(())
}

fn microseconds(seconds: f64) -> Result<i64> {
    let micros = (seconds * 1_000_000.0).round();
    ensure!(
        seconds.is_finite() && seconds >= 0.0 && micros < i64::MAX as f64,
        "graphics times must be finite, nonnegative seconds within range"
    );

    Ok(micros as i64)
}

/// Two bounded workers and one replaceable pending clip per channel. Completed
/// clips never publish through a later occurrence's weak completion ticket.
#[derive(Debug)]
pub(crate) struct GraphicsPreparer {
    preparation: ff_graphics::preparation::PreparationService,
    active: Arc<Semaphore>,
    state: Arc<StdMutex<PreparationState>>,
    wake: Arc<Notify>,
}

type PreparationOperation = Box<dyn FnOnce(CancellationToken) + Send + 'static>;

struct PreparationState {
    accepting: bool,
    jobs: Vec<Arc<PreparationJob>>,
    pending: Option<PreparationOperation>,
    dispatcher: Option<JoinHandle<()>>,
}

impl std::fmt::Debug for PreparationState {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("PreparationState")
            .field("accepting", &self.accepting)
            .field("jobs", &self.jobs.len())
            .field("pending", &self.pending.is_some())
            .finish_non_exhaustive()
    }
}

#[derive(Debug)]
struct PreparationJob {
    cancellation: CancellationToken,
    task: Mutex<Option<JoinHandle<()>>>,
}

impl GraphicsPreparer {
    pub(crate) fn new() -> Self {
        Self {
            preparation: Default::default(),
            active: Arc::new(Semaphore::new(2)),
            state: Arc::new(StdMutex::new(PreparationState {
                accepting: true,
                jobs: Vec::new(),
                pending: None,
                dispatcher: None,
            })),
            wake: Arc::new(Notify::new()),
        }
    }

    pub(crate) fn preparation(&self) -> ff_graphics::preparation::PreparationService {
        self.preparation.clone()
    }

    pub(crate) fn resume(&self) {
        // Remember the channel's intent even while the old text worker is
        // finishing. Admission retries recovery after that worker exits.
        self.preparation.resume();
        self.state
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .accepting = true;
    }

    pub(crate) fn cancel(&self) {
        self.preparation.cancel();
        let mut state = self.state.lock().unwrap_or_else(PoisonError::into_inner);
        state.accepting = false;
        state.pending = None;
        for job in &state.jobs {
            job.cancellation.cancel();
        }
        self.wake.notify_one();
    }

    pub(crate) async fn join(&self, channel: i32) {
        let preparation = self.preparation.clone();
        let stopped = tokio::task::spawn_blocking(move || preparation.join(Duration::from_secs(2)))
            .await
            .unwrap_or(false);
        if !stopped {
            warn!(channel = channel; "Graphics preparation still stopping; retaining its worker slot");
        }
        self.join_with_timeout(channel, Duration::from_secs(2))
            .await;
    }

    async fn join_with_timeout(&self, channel: i32, wait: Duration) {
        let jobs = self
            .state
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .jobs
            .clone();
        let deadline = tokio::time::Instant::now() + wait;
        for job in jobs {
            let mut slot = job.task.lock().await;
            let Some(task) = slot.as_mut() else {
                continue;
            };
            match tokio::time::timeout_at(deadline, task).await {
                Ok(result) => {
                    *slot = None;
                    if let Err(error) = result {
                        warn!(channel = channel; "Playlist graphics preparation failed: {error}");
                    }
                }
                Err(_) => {
                    // Retain every handle and permit while non-interruptible I/O
                    // finishes, including across channel restarts.
                    warn!(channel = channel; "Playlist graphics preparation is still stopping; retaining active worker slots");
                    break;
                }
            }
        }
    }

    fn cancel_clips(&self) {
        let mut state = self.state.lock().unwrap_or_else(PoisonError::into_inner);
        state.pending = None;
        for job in &state.jobs {
            job.cancellation.cancel();
        }
    }

    fn spawn(&self, operation: impl FnOnce(CancellationToken) + Send + 'static) -> bool {
        let mut state = self.state.lock().unwrap_or_else(PoisonError::into_inner);
        if !state.accepting {
            return false;
        }
        for job in &state.jobs {
            job.cancellation.cancel();
        }
        // Replacing this closure immediately drops an obsolete clip's JSON,
        // paths and weak completion ticket. No blocking task exists for it yet.
        state.pending = Some(Box::new(operation));
        if state.dispatcher.is_none() {
            state.dispatcher = Some(tokio::spawn(Self::dispatch(
                self.state.clone(),
                self.active.clone(),
                self.preparation.clone(),
                self.wake.clone(),
            )));
        }
        self.wake.notify_one();

        true
    }

    async fn dispatch(
        shared: Arc<StdMutex<PreparationState>>,
        active: Arc<Semaphore>,
        preparation: ff_graphics::preparation::PreparationService,
        wake: Arc<Notify>,
    ) {
        loop {
            let notified = wake.notified();
            let waiting = {
                let mut state = shared.lock().unwrap_or_else(PoisonError::into_inner);
                state.jobs.retain(|job| {
                    let Ok(mut task) = job.task.try_lock() else {
                        return true;
                    };
                    if task.as_ref().is_some_and(|task| !task.is_finished()) {
                        return true;
                    }
                    task.take();

                    false
                });
                if state.pending.is_none() && state.jobs.is_empty() {
                    // Retire the coordinator too. Admission starts another one
                    // under this same lock if a new clip arrives after cleanup.
                    state.dispatcher = None;

                    return;
                }
                if state.accepting
                    && state.pending.is_some()
                    && state.jobs.len() < 2
                    && preparation.ready()
                    && let Ok(permit) = active.clone().try_acquire_owned()
                    && let Ok(job_permit) = preparation.budget().job()
                    && let Some(operation) = state.pending.take()
                {
                    let cancellation = CancellationToken::new();
                    let worker_cancellation = cancellation.clone();
                    let finished = wake.clone();
                    let task = tokio::spawn(async move {
                        let result = tokio::task::spawn_blocking(move || {
                            let _permit = permit;
                            let _job_permit = job_permit;
                            if !worker_cancellation.is_cancelled() {
                                operation(worker_cancellation);
                            }
                        })
                        .await;
                        if let Err(error) = result {
                            warn!("Playlist graphics preparation worker failed: {error}");
                        }
                        finished.notify_one();
                    });
                    state.jobs.push(Arc::new(PreparationJob {
                        cancellation,
                        task: Mutex::new(Some(task)),
                    }));
                }
                // Reap the final completed handles too, even if no new
                // clip arrives and completion wakes us just before the
                // wrapper task changes to its finished state.
                (state.accepting && state.pending.is_some()) || !state.jobs.is_empty()
            };
            if waiting {
                // Also recover when shared text/decoder work releases a
                // budget slot; it has no notification for this dispatcher.
                tokio::select! {
                    _ = notified => {},
                    _ = tokio::time::sleep(Duration::from_millis(10)) => {},
                }
            } else {
                notified.await;
            }
        }
    }

    fn merge_graphics(explicit: Option<&Value>, automation: Option<&Value>) -> Option<Arc<Value>> {
        let (Some(explicit), Some(automation)) = (explicit, automation) else {
            return explicit.or(automation).cloned().map(Arc::new);
        };
        let (Some(explicit_events), Some(automation_events)) =
            (explicit.as_array(), automation.as_array())
        else {
            return Some(Arc::new(explicit.clone()));
        };
        if automation_events.is_empty() {
            return Some(Arc::new(explicit.clone()));
        }

        // A matched rule owns its text layers: its interpolated text content
        // replaces the clip's text content while the clip keeps its own
        // positioning and styling. Text layers the rule introduces without a
        // clip counterpart keep the rule's take as-is.
        let mut rule_text: BTreeMap<u64, Value> = BTreeMap::new();
        for event in automation_events {
            if let Some(layer) = text_take_layer(event)
                && let Some(content) = event.get("text").and_then(|text| text.get("text")).cloned()
            {
                rule_text.entry(layer).or_insert(content);
            }
        }

        let mut merged: Vec<Value> =
            Vec::with_capacity(explicit_events.len() + automation_events.len());
        let mut dominated = BTreeSet::new();

        for event in explicit_events {
            let dominated_here =
                text_take_layer(event).is_some_and(|layer| rule_text.contains_key(&layer));
            if dominated_here {
                let layer = text_take_layer(event).expect("layer checked above");
                dominated.insert(layer);
                let mut event = event.clone();
                if let Some(settings) = event.get_mut("text").and_then(Value::as_object_mut) {
                    settings.insert(
                        "text".to_string(),
                        rule_text.get(&layer).expect("layer checked above").clone(),
                    );
                } else {
                    event["text"] = json!({ "text": rule_text.get(&layer).cloned() });
                }
                merged.push(event);
            } else {
                merged.push(event.clone());
            }
        }

        for event in automation_events {
            if text_take_layer(event).is_some_and(|layer| dominated.contains(&layer)) {
                continue;
            }
            merged.push(event.clone());
        }

        let mut events = Vec::with_capacity(merged.len());
        let mut seen = BTreeSet::new();

        for event in &merged {
            let key = (
                event
                    .get("action")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_string(),
                event.get("layer").and_then(Value::as_u64),
                event
                    .get("at")
                    .and_then(Value::as_f64)
                    .map(f64::to_bits)
                    .unwrap_or(0),
            );
            if seen.insert(key) {
                events.push(event.clone());
            }
        }

        events.sort_by(|left, right| {
            let left_at = left.get("at").and_then(Value::as_f64);
            let right_at = right.get("at").and_then(Value::as_f64);

            left_at
                .partial_cmp(&right_at)
                .unwrap_or(std::cmp::Ordering::Equal)
        });

        Some(Arc::new(Value::Array(events)))
    }

    fn apply_filename_text(data: &Value, node: &Media) -> Value {
        let mut data = data.clone();
        let Some(events) = data.as_array_mut() else {
            return data;
        };

        for event in events.iter_mut() {
            let is_take = event.get("action").and_then(Value::as_str) == Some("take");
            let Some(text) = event.get_mut("text").and_then(Value::as_object_mut) else {
                continue;
            };
            if is_take && text.get("use_filename").and_then(Value::as_bool) == Some(true) {
                let filename = filename_text(
                    &node.source,
                    text.get("filename_regex").and_then(Value::as_str),
                );

                if !filename.trim().is_empty() {
                    text.insert("text".to_string(), Value::String(filename));
                }
            }
        }

        data
    }

    pub(crate) fn for_clip(
        &self,
        node: &Media,
        root: &Path,
        canvas: (u32, u32),
        channel: i32,
        browser: Option<PathBuf>,
        automation: Option<&Value>,
    ) -> Option<ClipGraphics> {
        self.cancel_clips();
        let explicit_graphics = node
            .graphics
            .as_deref()
            .map(|graphics| Self::apply_filename_text(graphics, node));
        let data = Self::merge_graphics(explicit_graphics.as_ref(), automation)?;
        if data.is_null() || data.as_array().is_some_and(Vec::is_empty) {
            return None;
        }
        let position_us = match microseconds(node.graphics_elapsed) {
            Ok(position) => position,
            Err(error) => {
                warn!(channel = channel; "Playlist graphics omitted: {error:#}");
                return None;
            }
        };
        let duration_us = match microseconds(node.out - node.seek + node.graphics_elapsed) {
            Ok(duration) if duration > 0 => duration,
            _ => {
                warn!(channel = channel; "Playlist graphics omitted: invalid clip duration");
                return None;
            }
        };
        let data = Arc::new(Self::apply_filename_text(data.as_ref(), node));
        let root = root.to_path_buf();
        let (pending, completion) = ClipGraphics::deferred();
        let preparation = self.preparation.clone();
        let started = self.spawn(move |cancellation| {
            if cancellation.is_cancelled() || completion.is_cancelled() {
                return;
            }
            let result = prepare_scene_budgeted(
                &data,
                &root,
                SceneRequest {
                    canvas,
                    duration_us,
                    channel,
                    browser,
                    omissions: None,
                },
                || cancellation.is_cancelled() || completion.is_cancelled(),
                Some(preparation),
            );
            if cancellation.is_cancelled() || completion.is_cancelled() {
                return;
            }

            match result {
                Ok((renderer, schedule, _)) => {
                    completion.publish(ClipGraphics::new(renderer, schedule));
                }
                Err(error) => {
                    warn!(channel = channel; "Playlist graphics omitted: {error:#}");
                }
            }
        });
        if !started {
            warn!(channel = channel; "Playlist graphics omitted: channel preparation is stopping");
            return None;
        }

        Some(pending.at_position(position_us))
    }
}

impl Drop for GraphicsPreparer {
    fn drop(&mut self) {
        self.cancel();
        let mut state = self.state.lock().unwrap_or_else(PoisonError::into_inner);
        // The dispatcher never owns a blocking operation outside the tracked jobs.
        // Abort only this idle/coordinating future; running jobs retain their leases.
        if let Some(dispatcher) = state.dispatcher.take() {
            dispatcher.abort();
        }
    }
}

#[derive(PartialEq, Eq, PartialOrd, Ord)]
struct Asset {
    source: AssetSource,
    html: bool,
    size: Option<(u32, u32)>,
    crop: Option<(u32, u32, u32, u32)>,
    source_repeat: u32,
    source_end: SourceEnd,
    filter: ScaleFilter,
    frame_rate: u32,
    capture_interval: Duration,
}

#[derive(PartialEq, Eq, PartialOrd, Ord)]
enum AssetSource {
    Local(PathBuf),
    Remote(String),
    Text(String),
}

#[cfg(test)]
fn prepare_scene(
    data: &Value,
    root: &Path,
    canvas: (u32, u32),
    duration_us: i64,
    channel: i32,
    cancelled: impl Fn() -> bool,
) -> Result<(CpuScene, ClipSchedule)> {
    prepare_scene_budgeted(
        data,
        root,
        SceneRequest {
            canvas,
            duration_us,
            channel,
            browser: None,
            omissions: None,
        },
        cancelled,
        Some(ff_graphics::preparation::PreparationService::default()),
    )
    .map(|(renderer, schedule, _)| (renderer, schedule))
}

struct SceneRequest<'a> {
    canvas: (u32, u32),
    duration_us: i64,
    channel: i32,
    browser: Option<PathBuf>,
    /// Collects the reason each omitted graphic source failed. Manual layers
    /// must surface them; playlist clips only warn and omit the layer.
    omissions: Option<&'a mut Vec<String>>,
}

type PreparedAnimations = Vec<(LayerId, AnimationTrack)>;

/// Layer of a graphics event that takes a text layer, if any.
fn text_take_layer(event: &Value) -> Option<u64> {
    let take = event.get("action").and_then(Value::as_str) == Some("take");
    let text_source = event
        .get("source")
        .and_then(Value::as_str)
        .is_some_and(|source| source.to_ascii_lowercase().starts_with("text://"));
    let layer = event.get("layer").and_then(Value::as_u64)?;

    (take && text_source).then_some(layer)
}

/// Text content derived from a media source: the first capture group of the
/// configured regex, or the whole source when it does not match.
pub(super) fn filename_text(source: &str, regex: Option<&str>) -> String {
    let source = source.trim();
    // The regex always runs against the plain file name, never the full path.
    // `fancy-regex` supports lookarounds, which the `regex` crate rejects.
    let name = std::path::Path::new(source)
        .file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_else(|| source.to_string());
    regex
        .and_then(|pattern| fancy_regex::Regex::new(pattern).ok())
        .and_then(|regex| regex.captures(&name).ok().flatten())
        .and_then(|captures| captures.get(1).or_else(|| captures.get(0)))
        .map(|capture| capture.as_str().to_string())
        .unwrap_or(name)
}

fn prepare_scene_budgeted(
    data: &Value,
    root: &Path,
    request: SceneRequest,
    cancelled: impl Fn() -> bool,
    preparation: Option<ff_graphics::preparation::PreparationService>,
) -> Result<(CpuScene, ClipSchedule, PreparedAnimations)> {
    let SceneRequest {
        canvas,
        duration_us,
        channel,
        browser,
        omissions,
    } = request;
    let mut omissions = omissions;
    let array = data
        .as_array()
        .context("graphics must be an array of events")?;
    ensure!(
        array.len() <= Limits::default().events,
        "graphics event limit exceeded (256)"
    );
    let parsed: Vec<GraphicEvent> =
        serde_json::from_value(data.clone()).context("invalid graphics event")?;
    let mut renderer = CpuScene::new(64, 256 * 1024 * 1024);
    if let Some(preparation) = &preparation {
        renderer = renderer.with_preparation(preparation);
    }
    let mut assets: BTreeMap<Asset, Option<Arc<Resource>>> = BTreeMap::new();
    let mut layers: BTreeMap<u64, Option<LayerSpec>> = BTreeMap::new();
    let mut events = Vec::new();
    let mut animations = Vec::new();
    let mut last_at = 0;
    for (index, event) in parsed.into_iter().enumerate() {
        ensure!(!cancelled(), "graphics preparation cancelled");
        let at_us = microseconds(event.at).with_context(|| format!("graphics event {index}"))?;
        ensure!(at_us >= last_at, "graphics events must be ordered by at");
        last_at = at_us;
        if at_us >= duration_us {
            continue;
        }
        let action = match event.action {
            GraphicAction::Take {
                layer,
                source,
                text,
                high_quality,
                scale_filter,
                html_fps,
                capture_interval_ms,
                size,
                crop,
                mut position,
                opacity,
                z_index,
                fade_in,
                hold,
                mut duration,
                fade_out,
                source_repeat,
                source_end,
                mut animation,
            } => {
                ensure!(
                    duration.is_none() || hold.is_none(),
                    "use duration or hold, not both"
                );
                if let Some((_, _, width, height)) = crop {
                    ensure!(
                        (2..=8192).contains(&width)
                            && (2..=8192).contains(&height)
                            && width.is_multiple_of(2)
                            && height.is_multiple_of(2),
                        "graphics crop must be even and within 2..8192"
                    );
                }
                let lowered = source.to_ascii_lowercase();
                let html = graphic_source_is_html(&source);
                // An explicit filter wins; events predating it keep the
                // legacy boolean switch mapped onto the same code paths.
                let filter = scale_filter
                    .map(ScaleFilter::from)
                    .unwrap_or_else(|| ScaleFilter::from_quality(high_quality));
                let frame_rate = html_fps.unwrap_or(DEFAULT_HTML_FPS);
                let capture_interval_ms =
                    capture_interval_ms.unwrap_or(DEFAULT_CAPTURE_INTERVAL_MS);

                ensure!(
                    (MIN_HTML_FPS..=MAX_HTML_FPS).contains(&frame_rate),
                    "html_fps must be within {MIN_HTML_FPS}..={MAX_HTML_FPS}"
                );
                ensure!(
                    (MIN_CAPTURE_INTERVAL_MS..=MAX_CAPTURE_INTERVAL_MS)
                        .contains(&capture_interval_ms),
                    "capture_interval_ms must be within {MIN_CAPTURE_INTERVAL_MS}..={MAX_CAPTURE_INTERVAL_MS}"
                );

                let capture_interval = Duration::from_millis(capture_interval_ms);
                let (frame_rate, capture_interval) = if html {
                    (frame_rate, capture_interval)
                } else {
                    (
                        DEFAULT_HTML_FPS,
                        Duration::from_millis(DEFAULT_CAPTURE_INTERVAL_MS),
                    )
                };
                let asset_source = if lowered.starts_with("text://") {
                    ensure!(
                        text.is_some(),
                        "A text graphic source requires text settings"
                    );
                    let settings_json = serde_json::to_string(text.as_ref().unwrap())?;
                    Ok(AssetSource::Text(settings_json))
                } else if source.contains("://") {
                    if lowered.starts_with("http://") || lowered.starts_with("https://") {
                        // A remote source is always rendered as an HTML page.
                        Ok(AssetSource::Remote(source.clone()))
                    } else {
                        Err(anyhow!("remote graphic sources must use http or https"))
                    }
                } else {
                    norm_abs_path(root, &source)
                        .map(|(path, _, _)| AssetSource::Local(path))
                        .map_err(|error| anyhow!("{error}"))
                };
                let resource = match asset_source {
                    Err(error) => {
                        warn!(channel = channel; "Playlist graphic {source:?} omitted: {error:#}");
                        if let Some(errors) = omissions.as_deref_mut() {
                            errors.push(format!("{source:?}: {error:#}"));
                        }
                        None
                    }
                    Ok(asset_source) => {
                        let asset = Asset {
                            source: asset_source,
                            html,
                            size,
                            crop,
                            source_repeat: source_repeat.count(),
                            filter,
                            source_end,
                            frame_rate,
                            capture_interval,
                        };
                        if let Some(resource) = assets.get(&asset) {
                            resource.clone()
                        } else {
                            ensure!(assets.len() < 64, "graphics asset limit exceeded (64)");
                            let key = ResourceKey {
                                id: assets.len() as u64 + 1,
                                revision: assets.len() as u64 + 1,
                            };
                            let resource = match prepare_source(
                                &mut renderer,
                                key,
                                &asset,
                                source_repeat.playback(),
                                browser.as_deref(),
                                &cancelled,
                            ) {
                                Ok(resource) => Some(resource),
                                Err(error) => {
                                    warn!(channel = channel; "Playlist graphic {source:?} omitted: {error:#}");
                                    if let Some(errors) = omissions.as_deref_mut() {
                                        errors.push(format!("{source:?}: {error:#}"));
                                    }
                                    None
                                }
                            };
                            assets.insert(asset, resource.clone());

                            resource
                        }
                    }
                };
                let Some(resource) = resource else {
                    layers.entry(layer).or_insert(None);
                    continue;
                };

                let mut clip_window: Option<ClipWindow> = None;
                if let Some(settings) = text.as_deref()
                    && let Some(scroll) = settings.scroll.as_ref()
                {
                    let direction = scroll.direction.as_str();
                    let vertical = matches!(direction, "up" | "down");
                    let positive = matches!(direction, "left_to_right" | "down");

                    if vertical || matches!(direction, "left_to_right" | "right_to_left") {
                        let text_size = if vertical {
                            i64::from(resource.descriptor.height)
                        } else {
                            i64::from(resource.descriptor.width)
                        };
                        // An explicit size becomes the visible window the text
                        // scrolls inside; without one, the canvas is the window.
                        let (window_size, box_origin) = match size {
                            Some((box_width, box_height)) => {
                                let width = if vertical {
                                    i64::from(box_height)
                                } else {
                                    i64::from(box_width)
                                };
                                let origin = if vertical { position.1 } else { position.0 };
                                clip_window = Some((position.0, position.1, box_width, box_height));
                                (width, origin)
                            }
                            None => {
                                let canvas_size = if vertical { canvas.1 } else { canvas.0 };
                                (i64::from(canvas_size), 0)
                            }
                        };
                        let travel = window_size + text_size;
                        let signed = if positive { travel } else { -travel };
                        let speed = u64::from(scroll.speed).max(1) as f64;
                        let pass_seconds = travel as f64 / speed;
                        let start = if positive {
                            i64::from(box_origin) - text_size
                        } else {
                            i64::from(box_origin) + window_size
                        };
                        let start = start.clamp(i64::from(i32::MIN), i64::from(i32::MAX)) as i32;
                        position = if vertical {
                            (position.0, start)
                        } else {
                            (start, position.1)
                        };

                        let mut config = animation.as_deref().cloned().unwrap_or_default();
                        config.continuous = Some(AnimationPart {
                            preset: if vertical {
                                "scroll_vertical".to_string()
                            } else {
                                "scroll".to_string()
                            },
                            duration: pass_seconds,
                            easing: "linear".to_string(),
                            distance: signed.clamp(i64::from(i32::MIN), i64::from(i32::MAX)) as i32,
                        });
                        animation = Some(Box::new(config));

                        if hold.is_none() && duration.is_none() && scroll.repeat >= 0 {
                            duration = Some(pass_seconds * scroll.repeat.max(1) as f64);
                        }
                    }
                }

                let mut transition = Transition {
                    fade_in_us: microseconds(fade_in)? as u64,
                    hold_us: hold
                        .map(microseconds)
                        .transpose()?
                        .map(|value| value as u64),
                    fade_out_us: microseconds(fade_out)? as u64,
                };
                if let Some(duration) = duration {
                    transition = transition.within(microseconds(duration)? as u64);
                }
                transition.validate()?;
                let remaining = (duration_us - at_us) as u64;
                if transition.hold_us.is_none()
                    || transition.active_duration() > u128::from(remaining)
                {
                    transition = transition.within(remaining);
                }
                let spec = LayerSpec {
                    id: LayerId(layer),
                    resource: resource.key,
                    z: z_index,
                    scope: Scope::default(),
                    canvas,
                    position,
                    opacity,
                    clip: clip_window,
                };
                layers.insert(layer, Some(spec));
                let animation = animation_track(animation.map(|value| *value))?;
                if animation != AnimationTrack::default() {
                    animations.push((LayerId(layer), animation));
                }

                Action::Take {
                    layer: spec,
                    transition,
                }
            }
            GraphicAction::Update {
                layer,
                position,
                opacity,
                z_index,
            } => {
                let Some(spec) = layers
                    .get_mut(&layer)
                    .context("graphics update refers to an unknown layer")?
                else {
                    continue;
                };
                if let Some(position) = position {
                    spec.position = position;
                }
                if let Some(opacity) = opacity {
                    spec.opacity = opacity;
                }
                if let Some(z_index) = z_index {
                    spec.z = z_index;
                }

                Action::Update(*spec)
            }
            GraphicAction::Stop { layer } => {
                if matches!(layers.get(&layer), Some(None)) {
                    continue;
                }
                Action::Stop(LayerId(layer))
            }
            GraphicAction::Visibility { layer, visible } => {
                if matches!(layers.get(&layer), Some(None)) {
                    continue;
                }
                Action::Visibility {
                    layer: LayerId(layer),
                    visible,
                }
            }
            GraphicAction::Clear { layer } => {
                if matches!(layers.remove(&layer), Some(None)) {
                    continue;
                }
                Action::Clear(LayerId(layer))
            }
            GraphicAction::ClearAll => {
                layers.clear();
                Action::ClearAll
            }
        };
        events.push(Event { at_us, action });
    }
    let resources = assets.into_values().flatten().collect::<Vec<_>>();
    let mut schedule = ClipSchedule::compile(duration_us, &events, &resources, Limits::default())?;
    for (layer, animation) in &animations {
        schedule = schedule.with_animation(*layer, *animation);
    }

    Ok((renderer, schedule, animations))
}

fn prepare_text(
    renderer: &mut CpuScene,
    key: ResourceKey,
    settings: &TextGraphicSettings,
    size: Option<(u32, u32)>,
    crop: Option<(u32, u32, u32, u32)>,
) -> Result<Arc<Resource>> {
    // Scrolling text rasterizes at its natural extents; the placed box is only
    // the clip window and a crop would truncate the ticker, so it is ignored.
    // Static text keeps wrapping inside the placed box.
    let scroll_active = settings
        .scroll
        .as_ref()
        .is_some_and(|scroll| scroll.direction != "none");
    let (width, height) = if scroll_active {
        (16384_u32, 8192_u32)
    } else {
        let (box_width, box_height) = size.unwrap_or((8192, 8192));
        (box_width.min(8192), box_height.min(8192))
    };
    let text = settings.text.trim();
    ensure!(!text.is_empty(), "A text graphic must contain text");
    let style = text_style(settings);
    let mut bitmap = rasterize_overlay_text_bounded(&style, text, width, height, None)?;

    if let (Some((crop_x, crop_y, crop_width, crop_height)), false) = (crop, scroll_active) {
        let source_width = bitmap.width;
        let source_height = bitmap.height;
        let crop_x = crop_x.min(source_width.saturating_sub(1));
        let crop_y = crop_y.min(source_height.saturating_sub(1));
        let crop_width = crop_width.min(source_width.saturating_sub(crop_x));
        let crop_height = crop_height.min(source_height.saturating_sub(crop_y));
        let mut cropped = vec![0_u8; crop_width as usize * crop_height as usize * 4];
        for y in 0..crop_height as usize {
            let source_start =
                ((crop_y as usize + y) * source_width as usize + crop_x as usize) * 4;
            let source_end = source_start + crop_width as usize * 4;
            let target_start = y * crop_width as usize * 4;
            cropped[target_start..target_start + crop_width as usize * 4]
                .copy_from_slice(&bitmap.pixels[source_start..source_end]);
        }
        bitmap = StraightRgbaBitmap {
            pixels: cropped,
            width: crop_width,
            height: crop_height,
        };
    }

    ensure!(
        bitmap.width.is_multiple_of(2) && bitmap.height.is_multiple_of(2),
        "text bitmap dimensions must be even"
    );
    renderer.prepare_text_bitmap(key, &bitmap)
}

fn text_style(settings: &TextGraphicSettings) -> TextStyle {
    let text_color = parse_text_color(&settings.text_color, settings.text_opacity);
    let background = settings.background.as_ref().map(|background| {
        let color = parse_text_color(&background.color, background.opacity);
        ff_graphics::style::TextBackgroundConfig {
            color,
            padding: background.padding,
        }
    });
    let scroll = settings.scroll.as_ref().map_or(TextScroll::None, |scroll| {
        match scroll.direction.as_str() {
            "left_to_right" => TextScroll::LeftToRight {
                pixels_per_second: scroll.speed,
            },
            "right_to_left" => TextScroll::RightToLeft {
                pixels_per_second: scroll.speed,
            },
            _ => TextScroll::None,
        }
    });

    TextStyle {
        font_family: settings.font_family.clone(),
        font_weight: text_weight(&settings.font_weight),
        font_size: settings.font_size,
        line_spacing: settings.line_spacing,
        text_color,
        opacity: 1.0,
        position_x: TextPosition::Pixels(0),
        position_y: TextPosition::Pixels(0),
        background,
        scroll,
        scroll_repeat: settings.scroll.as_ref().map_or(-1, |scroll| scroll.repeat),
        fade_in_seconds: 0.0,
        fade_out_seconds: 0.0,
    }
}

fn text_weight(weight: &Option<String>) -> TextWeight {
    match weight.as_deref() {
        Some("semibold") => TextWeight::Semibold,
        Some("bold") => TextWeight::Bold,
        _ => TextWeight::Normal,
    }
}

fn parse_text_color(color: &str, opacity: f64) -> RgbaColor {
    let hex = color.trim().trim_start_matches('#');
    let mut rgb = [255_u8; 3];
    if hex.len() == 6
        && let Ok(value) = u32::from_str_radix(hex, 16)
    {
        rgb = [
            ((value >> 16) & 0xff) as u8,
            ((value >> 8) & 0xff) as u8,
            (value & 0xff) as u8,
        ];
    }
    let alpha = (opacity.clamp(0.0, 1.0) * 255.0).round() as u8;
    RgbaColor {
        r: rgb[0],
        g: rgb[1],
        b: rgb[2],
        a: alpha,
    }
}

fn graphic_source_is_html(source: &str) -> bool {
    let lowered = source.to_ascii_lowercase();

    if lowered.starts_with("http://") || lowered.starts_with("https://") {
        return true;
    }

    let path = source
        .split(['?', '#'])
        .next()
        .unwrap_or(source)
        .to_ascii_lowercase();

    path.ends_with(".html") || path.ends_with(".htm")
}

/// Opens regular local files through non-nesting demuxers with bounded decoded storage. The channel
/// storage adapter resolved and checked the path before reaching this worker.
fn prepare_source(
    renderer: &mut CpuScene,
    key: ResourceKey,
    asset: &Asset,
    repeat: Repeat,
    browser: Option<&Path>,
    cancelled: &impl Fn() -> bool,
) -> Result<Arc<Resource>> {
    if let AssetSource::Text(settings) = &asset.source {
        let settings: TextGraphicSettings = serde_json::from_str(settings)?;
        return prepare_text(renderer, key, &settings, asset.size, asset.crop);
    }
    if asset.html {
        let target = match &asset.source {
            AssetSource::Local(path) => HtmlTarget::File(path),
            AssetSource::Remote(url) => HtmlTarget::Url(url),
            AssetSource::Text(_) => {
                return Err(anyhow!("text graphic sources are prepared separately"));
            }
        };

        return renderer.prepare_html(
            key,
            target,
            asset.size,
            asset.crop,
            HtmlRenderOptions::new(asset.frame_rate as i32, asset.capture_interval),
            browser,
            cancelled,
        );
    }
    let AssetSource::Local(path) = &asset.source else {
        return Err(anyhow!("remote graphic sources must use http or https"));
    };
    if path
        .extension()
        .is_some_and(|extension| extension.eq_ignore_ascii_case("png"))
    {
        return renderer.prepare_png_with_filter(key, path, asset.size, asset.crop, asset.filter);
    }
    renderer.prepare_animation(
        key,
        path,
        AnimationOptions {
            filter: asset.filter,
            size: asset.size,
            crop: asset.crop,
            repeat,
            completion: match asset.source_end {
                SourceEnd::Hide => Completion::Hide,
                SourceEnd::HoldLast => Completion::HoldLast,
            },
        },
        cancelled,
    )
}

#[cfg(test)]
mod tests {
    use serde_json::json;
    use tokio::time::timeout;

    use super::*;

    fn root() -> PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests_assets/storage/media_images")
    }

    fn compile(data: Value, duration_us: i64) -> Result<ClipSchedule> {
        let (_owner, completion) = ClipGraphics::deferred();
        let (_, schedule) = prepare_scene(&data, &root(), (1280, 720), duration_us, 1, || {
            completion.is_cancelled()
        })?;

        Ok(schedule)
    }

    fn opacity(schedule: &ClipSchedule, seconds: f64) -> Option<f64> {
        let frame = schedule.frame_at(Some(microseconds(seconds).unwrap()))?;

        frame
            .scene
            .evaluate(frame.position_us, Scope::default())
            .next()
            .map(|layer| layer.content.opacity)
    }

    #[test]
    fn text_source_prepares_a_native_bitmap_layer() {
        let schedule = compile(
            json!([{
                "at": 0,
                "action": "take",
                "layer": 1,
                "source": "text://",
                "text": {
                    "text": "Hello",
                    "font_family": null,
                    "font_weight": "bold",
                    "font_size": 24.0,
                    "line_spacing": 4.0,
                    "text_color": "#ffffff",
                    "text_opacity": 1.0,
                    "background": null,
                    "scroll": null,
                    "use_filename": false,
                    "filename_regex": null
                }
            }]),
            1_000_000,
        )
        .unwrap();

        let layers = &schedule.frame_at(Some(0)).unwrap().scene.layers;
        assert_eq!(layers.len(), 1);
        assert_eq!(layers[0].spec.id, LayerId(1));
        assert_eq!(layers[0].spec.position, (0, 0));
    }

    #[test]
    fn text_source_requires_text_settings_and_rejects_empty_text() {
        assert!(
            compile(
                json!([{"at":0,"action":"take","layer":1,"source":"text://"}]),
                1_000_000,
            )
            .is_err()
        );
        assert!(
            compile(
                json!([{
                    "at": 0,
                    "action": "take",
                    "layer": 1,
                    "source": "text://",
                    "text": {
                        "text": " ",
                        "font_family": null,
                        "font_weight": "normal",
                        "font_size": 24.0,
                        "line_spacing": 4.0,
                        "text_color": "#ffffff",
                        "text_opacity": 1.0,
                        "background": null,
                        "scroll": null,
                        "use_filename": false,
                        "filename_regex": null
                    }
                }]),
                1_000_000,
            )
            .is_err()
        );
    }

    #[test]
    fn animation_parser_accepts_all_runtime_presets_and_easings() {
        let config: AnimationConfig = serde_json::from_value(json!({
            "in": {"preset": "zoom_in", "duration": 0.25, "easing": "ease_out_back", "distance": 30},
            "continuous": {"preset": "pulse", "duration": 1.0, "easing": "ease_in_out_sine", "distance": 10},
            "out": {"preset": "slide_fade_down", "duration": 0.5, "easing": "ease_out_bounce"}
        }))
        .unwrap();
        let track = animation_track(Some(config)).unwrap();

        assert_eq!(track.in_animation.preset, AnimationPreset::ZoomIn);
        assert_eq!(track.in_animation.easing, Easing::EaseOutBack);
        assert_eq!(track.in_animation.distance, 30);
        assert_eq!(track.continuous.preset, AnimationPreset::Pulse);
        assert_eq!(track.continuous.easing, Easing::EaseInOutSine);
        assert_eq!(track.out_animation.preset, AnimationPreset::SlideFadeDown);
        assert_eq!(track.out_animation.easing, Easing::EaseOutBounce);
        assert!(
            animation_part(Some(AnimationPart {
                preset: "bounce".into(),
                duration: 1.0,
                easing: "linear".into(),
                distance: 0,
            }))
            .is_err()
        );
    }

    #[test]
    fn source_reuse_separates_scaling_filters_and_legacy_events_default_to_bilinear() {
        let schedule = compile(json!([
            {"at":0,"action":"take","layer":1,"source":"lower-third.png","size":[64,36]},
            {"at":0,"action":"take","layer":2,"source":"lower-third.png","size":[64,36],"high_quality":false},
            {"at":0,"action":"take","layer":3,"source":"lower-third.png","size":[64,36],"scale_filter":"fast"},
            {"at":0,"action":"take","layer":4,"source":"lower-third.png","size":[64,36],"scale_filter":"bicubic"},
            {"at":0,"action":"take","layer":5,"source":"lower-third.png","size":[64,36],"high_quality":true}
        ]), 1_000_000).unwrap();
        let frame = schedule.frame_at(Some(0)).unwrap();
        let layers = &frame.scene.layers;

        assert_eq!(layers.len(), 5);
        // Omitted and legacy-true events keep the default bilinear asset.
        assert_eq!(layers[0].resource.key, layers[4].resource.key);
        // Legacy-false and explicit-fast share the same fast asset.
        assert_eq!(layers[1].resource.key, layers[2].resource.key);
        assert_ne!(layers[0].resource.key, layers[1].resource.key);
        assert_ne!(layers[0].resource.key, layers[3].resource.key);
        assert_ne!(layers[1].resource.key, layers[3].resource.key);

        assert!(compile(json!([
            {"at":0,"action":"take","layer":1,"source":"lower-third.png","scale_filter":"sharp"}
        ]), 1_000_000).is_err());
        assert!(compile(json!([
            {"at":0,"action":"take","layer":1,"source":"lower-third.png","high_quality":"false"}
        ]), 1_000_000).is_err());
    }

    #[test]
    fn html_timing_fields_are_validated_and_ignored_for_non_html_assets() {
        let schedule = compile(
            json!([
                {"at":0,"action":"take","layer":1,"source":"lower-third.png","html_fps":30,"capture_interval_ms":200},
                {"at":0,"action":"take","layer":2,"source":"lower-third.png","html_fps":120,"capture_interval_ms":16},
                {"at":0,"action":"take","layer":3,"source":"lower-third.png"}
            ]),
            1_000_000,
        )
        .unwrap();
        let layers = &schedule.frame_at(Some(0)).unwrap().scene.layers;

        assert_eq!(layers.len(), 3);
        assert_eq!(layers[0].resource.key, layers[1].resource.key);
        assert_eq!(layers[1].resource.key, layers[2].resource.key);

        for event in [
            json!({"html_fps": 0}),
            json!({"html_fps": 121}),
            json!({"capture_interval_ms": 15}),
            json!({"capture_interval_ms": 1001}),
        ] {
            let mut take =
                json!({"at": 0, "action": "take", "layer": 1, "source": "lower-third.png"});
            take.as_object_mut()
                .unwrap()
                .extend(event.as_object().unwrap().clone());
            assert!(compile(json!([take]), 1_000_000).is_err());
        }
    }

    #[test]
    fn remote_and_query_suffixed_sources_are_classified_as_html() {
        assert!(graphic_source_is_html("https://example.invalid/overlay"));
        assert!(graphic_source_is_html(
            "https://example.invalid/overlay?token=abc#fragment"
        ));
        assert!(graphic_source_is_html("overlay.html?token=abc"));
        assert!(graphic_source_is_html("OVERLAY.HTM#fragment"));
        assert!(!graphic_source_is_html("clip.mp4?token=abc"));
        assert!(!graphic_source_is_html("ftp://example.invalid/overlay"));
    }

    #[test]
    fn total_duration_and_implicit_clip_end_include_both_png_fades() {
        let schedule = compile(json!([
            {"at":0,"action":"take","layer":1,"source":"lower-third.png","duration":4,"fade_in":1,"fade_out":1},
            {"at":4,"action":"take","layer":1,"source":"lower-third.png","fade_in":1,"fade_out":1}
        ]), 8_000_000).unwrap();
        assert_eq!(opacity(&schedule, 0.5), Some(0.5));
        assert_eq!(opacity(&schedule, 2.0), Some(1.0));
        assert_eq!(opacity(&schedule, 3.5), Some(0.5));
        assert_eq!(opacity(&schedule, 4.5), Some(0.5));
        assert_eq!(opacity(&schedule, 6.0), Some(1.0));
        assert_eq!(opacity(&schedule, 7.5), Some(0.5));
        assert!(schedule.frame_at(Some(8_000_000)).is_none());
        assert!(compile(json!([
            {"at":0,"action":"take","layer":1,"source":"lower-third.png","duration":4,"hold":2}
        ]), 8_000_000).is_err());
    }

    #[test]
    fn explicit_and_legacy_durations_fit_shortened_clips_before_stop_and_retake() {
        for extra in [json!({"duration":10}), json!({"hold":8})] {
            let mut take = json!({"at":0,"action":"take","layer":1,"source":"lower-third.png","fade_in":1,"fade_out":1});
            take.as_object_mut()
                .unwrap()
                .extend(extra.as_object().unwrap().clone());
            let schedule = compile(json!([take.clone()]), 5_000_000).unwrap();
            assert_eq!(opacity(&schedule, 4.5), Some(0.5));
            assert!(schedule.frame_at(Some(5_000_000)).is_none());
            let short = compile(
                json!([take.clone(), {"at":0.1,"action":"stop","layer":1},
                {"at":0.4,"action":"take","layer":1,"source":"lower-third.png"}]),
                600_000,
            )
            .unwrap();
            let before = opacity(&short, 0.1).unwrap();
            assert!((before - 1.0 / 3.0).abs() < 0.000001);
            assert!(opacity(&short, 0.3).unwrap() < before);
            assert_eq!(opacity(&short, 0.4), Some(1.0));
        }
    }

    #[test]
    fn animated_sources_retake_reuse_and_source_repeat_are_independent_from_fades() {
        let schedule = compile(json!([
            {"at":0,"action":"take","layer":1,"source":"animated-logo.gif","size":[16,16],"source_repeat":2,"source_end":"hold_last","fade_in":0.1,"hold":0.2,"fade_out":0.1},
            {"at":1,"action":"take","layer":1,"source":"animated-logo.gif","size":[16,16],"source_repeat":2,"source_end":"hold_last"},
            {"at":2,"action":"take","layer":2,"source":"animated-logo-video.mkv","size":[16,16],"source_repeat":"forever"}
        ]), 4_000_000).unwrap();
        assert!(opacity(&schedule, 0.2).is_some());
        assert_eq!(opacity(&schedule, 0.45), None);
        let first = schedule.frame_at(Some(200_000)).unwrap();
        let retake = schedule.frame_at(Some(1_100_000)).unwrap();
        assert!(Arc::ptr_eq(
            &first.scene.layers[0].resource,
            &retake.scene.layers[0].resource
        ));
        assert_eq!(
            retake.scene.layers[0].presentation.elapsed_us(1_100_000),
            100_000
        );
        let video = schedule.frame_at(Some(2_100_000)).unwrap();
        assert_eq!(video.scene.layers.len(), 2);
        assert!(compile(json!([{"at":0,"action":"take","layer":1,"source":"animated-logo.gif","source_repeat":0}]), 1_000_000).is_err());
        assert!(compile(json!([{"at":0,"action":"take","layer":1,"source":"animated-logo.gif","source_end":"invalid"}]), 1_000_000).is_err());
    }

    #[test]
    fn lower_third_and_retakes_reuse_the_asset_and_preserve_timing() {
        let schedule = compile(json!([
            {"at":0,"action":"take","layer":1,"source":"lower-third.png","size":[8,4],"opacity":0.5,"fade_in":1,"hold":1,"fade_out":1},
            {"at":7,"action":"take","layer":1,"source":"lower-third.png","size":[8,4],"opacity":0.5,"fade_out":0.5},
            {"at":7.5,"action":"update","layer":1,"opacity":0.25,"z_index":5,"position":[20,30]},
            {"at":8,"action":"stop","layer":1}
        ]), 10_000_000).unwrap();
        assert_eq!(opacity(&schedule, 0.5), Some(0.25));
        assert_eq!(opacity(&schedule, 3.5), None);
        assert_eq!(opacity(&schedule, 6.0), None);
        assert_eq!(opacity(&schedule, 7.0), Some(0.5));
        assert_eq!(opacity(&schedule, 8.25), Some(0.125));
        assert_eq!(opacity(&schedule, 8.5), None);
        let first = schedule.frame_at(Some(500_000)).unwrap();
        let second = schedule.frame_at(Some(7_500_000)).unwrap();
        assert!(Arc::ptr_eq(
            &first.scene.layers[0].resource,
            &second.scene.layers[0].resource
        ));
        assert_eq!(second.scene.layers[0].spec.position, (20, 30));
        assert_eq!(second.scene.layers[0].spec.z, 5);
    }

    #[test]
    fn finite_hold_ends_before_clip_boundary_and_late_events_do_not_load_assets() {
        let schedule = compile(json!([
            {"at":0,"action":"take","layer":1,"source":"lower-third.png","size":[8,4],"fade_in":0.5,"hold":0.5,"fade_out":0.5},
            {"at":20,"action":"take","layer":2,"source":"does-not-exist.png"}
        ]), 10_000_000).unwrap();
        assert_eq!(opacity(&schedule, 0.75), Some(1.0));
        assert_eq!(opacity(&schedule, 1.5), None);
        assert_eq!(opacity(&schedule, 9.25), None);
        assert!(schedule.frame_at(Some(10_000_000)).is_none());
    }

    #[test]
    fn retake_after_finite_exit_preserves_control_updates() {
        let schedule = compile(json!([
            {"at":0,"action":"take","layer":1,"source":"lower-third.png","size":[8,4],"fade_in":0.25,"hold":0.5,"fade_out":0.25},
            {"at":2,"action":"take","layer":1,"source":"lower-third.png","size":[8,4]},
            {"at":2.1,"action":"update","layer":1,"z_index":3}
        ]), 8_000_000).unwrap();
        assert_eq!(opacity(&schedule, 0.125), Some(0.5));
        assert_eq!(opacity(&schedule, 1.0), None);
        assert_eq!(opacity(&schedule, 2.0), Some(1.0));
        let updated = schedule.frame_at(Some(2_100_000)).unwrap();
        assert_eq!(updated.scene.layers[0].spec.z, 3);
    }

    #[test]
    fn missing_assets_do_not_disable_other_layers_and_paths_stay_inside_storage() {
        let schedule = compile(
            json!([
                {"at":0,"action":"take","layer":1,"source":"missing.png"},
                {"at":0,"action":"take","layer":2,"source":"lower-third.png","size":[8,4]},
                {"at":1,"action":"stop","layer":1},
                {"at":1,"action":"update","layer":1,"opacity":0.5},
                {"at":1,"action":"take","layer":3,"source":"../lower-third.png"},
                {"at":1,"action":"take","layer":4,"source":"ftp://example.invalid/image.png"}
            ]),
            2_000_000,
        )
        .unwrap();
        let selected = schedule.frame_at(Some(1_500_000)).unwrap();
        assert_eq!(selected.scene.layers.len(), 1);
        assert_eq!(selected.scene.layers[0].spec.id, LayerId(2));
    }

    #[test]
    fn html_assets_are_routed_to_the_browser_source() {
        // An odd size fails before any browser is launched; the layer is omitted
        // like any other bad source while the valid PNG layer keeps working.
        let schedule = compile(
            json!([
                {"at":0,"action":"take","layer":1,"source":"overlay.html","size":[3,4]},
                {"at":0,"action":"take","layer":2,"source":"lower-third.png","size":[8,4]}
            ]),
            2_000_000,
        )
        .unwrap();
        let selected = schedule.frame_at(Some(1_000_000)).unwrap();
        assert_eq!(selected.scene.layers.len(), 1);
        assert_eq!(selected.scene.layers[0].spec.id, LayerId(2));
        // A valid local HTML file resolves inside storage without launching a
        // browser: the odd size is rejected first and the layer is omitted.
        let schedule = compile(
            json!([{"at":0,"action":"take","layer":1,"source":"../lower-third.html","size":[8,4]}]),
            1_000_000,
        )
        .unwrap();
        assert!(schedule.frame_at(Some(500_000)).is_none());
        // Non-http(s) remote schemes are rejected the same way.
        let schedule = compile(
            json!([{"at":0,"action":"take","layer":1,"source":"ftp://example.invalid/overlay.html"}]),
            1_000_000,
        )
        .unwrap();
        assert!(schedule.frame_at(Some(500_000)).is_none());
    }

    #[test]
    fn malformed_graphics_roundtrip_without_breaking_a_playlist_and_affect_equality() {
        let mut media: Media = serde_json::from_value(json!({
            "source":"clip.mp4","in":12,"out":20,"duration":30,
            "graphics":{"invalid":"preserved"}
        }))
        .unwrap();
        let before = media.clone();
        assert!(Arc::ptr_eq(
            media.graphics.as_ref().unwrap(),
            before.graphics.as_ref().unwrap()
        ));
        media.graphics_elapsed = 3.0;
        assert_eq!(media, before);
        let serialized = serde_json::to_value(&media).unwrap();
        assert_eq!(serialized["graphics"], json!({"invalid":"preserved"}));
        assert!(serialized.get("graphics_elapsed").is_none());
        assert!(compile(media.graphics.as_deref().unwrap().clone(), 8_000_000).is_err());
        media.graphics = None;
        assert_ne!(media, before);
        assert!(
            serde_json::to_value(media)
                .unwrap()
                .get("graphics")
                .is_none()
        );
    }

    #[cfg(unix)]
    #[test]
    fn graphic_symlinks_cannot_escape_channel_storage() {
        let storage =
            std::env::temp_dir().join(format!("ffplayout-graphic-path-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir(&storage).unwrap();
        let outside = root().join("lower-third.png").canonicalize().unwrap();
        std::os::unix::fs::symlink(outside, storage.join("escape.png")).unwrap();
        let (_owner, completion) = ClipGraphics::deferred();
        let (_, schedule) = prepare_scene(
            &json!([{"at":0,"action":"take","layer":1,"source":"escape.png"}]),
            &storage,
            (1280, 720),
            1_000_000,
            1,
            || completion.is_cancelled(),
        )
        .unwrap();
        assert!(schedule.frame_at(Some(0)).is_none());
        std::fs::remove_dir_all(storage).unwrap();
    }

    #[test]
    fn bad_times_source_repeats_and_event_budgets_are_rejected_before_loading() {
        assert!(microseconds(f64::NAN).is_err());
        assert!(microseconds(f64::INFINITY).is_err());
        assert!(microseconds(-1.0).is_err());
        assert!(microseconds(1e20).is_err());
        assert!(compile(json!([{"at":-1,"action":"clear_all"}]), 1_000_000).is_err());
        assert!(
            compile(
                json!([{"at":1,"action":"clear_all"},{"at":0,"action":"clear_all"}]),
                2_000_000
            )
            .is_err()
        );
        for repeat in [json!(0), json!(-1), json!("unknown")] {
            assert!(compile(json!([{"at":0,"action":"take","layer":1,"source":"missing.png","source_repeat":repeat}]), 1_000_000).is_err());
        }
        assert!(
            compile(
                Value::Array(vec![json!({"at":0,"action":"clear_all"}); 257]),
                1_000_000
            )
            .is_err()
        );
        let (owner, completion) = ClipGraphics::deferred();
        drop(owner);
        assert!(
            prepare_scene(
                &json!([{"at":0,"action":"clear_all"}]),
                &root(),
                (1280, 720),
                1_000_000,
                1,
                || completion.is_cancelled()
            )
            .is_err()
        );
    }

    #[tokio::test]
    async fn no_graphics_starts_no_task_and_busy_preparation_queues_without_blocking() {
        let preparer = GraphicsPreparer::new();
        assert!(
            preparer
                .for_clip(&Media::default(), &root(), (1280, 720), 1, None, None)
                .is_none()
        );
        assert_eq!(preparer.active.available_permits(), 2);
        assert!(preparer.state.lock().unwrap().dispatcher.is_none());
        let _busy = preparer.active.clone().acquire_many_owned(2).await.unwrap();
        let node = Media {
            out: 10.0,
            graphics: Some(Arc::new(json!([{"at":0,"action":"clear_all"}]))),
            ..Media::default()
        };
        let pending = preparer.for_clip(&node, &root(), (1280, 720), 1, None, None);
        assert!(pending.is_some());
        assert!(preparer.state.lock().unwrap().pending.is_some());
        preparer.for_clip(&Media::default(), &root(), (1280, 720), 1, None, None);
        assert!(preparer.state.lock().unwrap().pending.is_none());
    }

    #[tokio::test]
    async fn two_workers_run_and_only_the_latest_waiting_clip_is_retained() {
        let preparer = GraphicsPreparer::new();
        let mut releases = Vec::new();
        let mut cancellations = Vec::new();

        for _ in 0..2 {
            let (started_tx, started_rx) = tokio::sync::oneshot::channel();
            let (release_tx, release_rx) = std::sync::mpsc::channel();
            assert!(preparer.spawn(move |cancellation| {
                let _ = started_tx.send(cancellation);
                release_rx.recv_timeout(Duration::from_secs(5)).unwrap();
            }));
            cancellations.push(
                timeout(Duration::from_secs(3), started_rx)
                    .await
                    .unwrap()
                    .unwrap(),
            );
            releases.push(release_tx);
        }
        assert_eq!(preparer.active.available_permits(), 0);
        assert!(cancellations[0].is_cancelled());
        let dropped = Arc::new(());
        let obsolete = dropped.clone();
        assert!(preparer.spawn(move |_| {
            let _keep = obsolete;
            panic!("an obsolete queued clip must never run");
        }));
        assert_eq!(Arc::strong_count(&dropped), 2);
        let (latest_tx, mut latest_rx) = tokio::sync::oneshot::channel();
        assert!(preparer.spawn(move |cancellation| {
            assert!(!cancellation.is_cancelled());
            let _ = latest_tx.send(());
        }));
        assert_eq!(
            Arc::strong_count(&dropped),
            1,
            "replaced job releases captured resources"
        );
        assert!(cancellations.iter().all(CancellationToken::is_cancelled));
        tokio::task::yield_now().await;
        assert!(matches!(
            latest_rx.try_recv(),
            Err(tokio::sync::oneshot::error::TryRecvError::Empty)
        ));
        releases.pop().unwrap().send(()).unwrap();
        timeout(Duration::from_secs(3), latest_rx)
            .await
            .unwrap()
            .unwrap();
        releases.pop().unwrap().send(()).unwrap();
        preparer.cancel();
        preparer.join(1).await;
        assert_eq!(preparer.active.available_permits(), 2);
        assert_eq!(preparer.preparation.budget().usage().2, 0);
    }

    #[tokio::test]
    async fn stop_discards_pending_work_and_keeps_both_blocked_workers_tracked() {
        let preparer = GraphicsPreparer::new();
        let mut releases = Vec::new();

        for _ in 0..2 {
            let (started_tx, started_rx) = tokio::sync::oneshot::channel();
            let (release_tx, release_rx) = std::sync::mpsc::channel();
            assert!(preparer.spawn(move |cancellation| {
                let _ = started_tx.send(cancellation);
                release_rx.recv_timeout(Duration::from_secs(5)).unwrap();
            }));
            timeout(Duration::from_secs(3), started_rx)
                .await
                .unwrap()
                .unwrap();
            releases.push(release_tx);
        }
        let captured = Arc::new(());
        let pending = captured.clone();
        assert!(preparer.spawn(move |_| {
            drop(pending);
            panic!("stopped pending job ran");
        }));
        preparer.cancel();
        assert_eq!(Arc::strong_count(&captured), 1);
        preparer
            .join_with_timeout(1, Duration::from_millis(5))
            .await;
        assert_eq!(preparer.active.available_permits(), 0);
        assert_eq!(preparer.state.lock().unwrap().jobs.len(), 2);
        assert!(!preparer.spawn(|_| panic!("stopped channel accepted work")));
        preparer.resume();
        let (done_tx, done_rx) = tokio::sync::oneshot::channel();
        assert!(preparer.spawn(move |_| {
            let _ = done_tx.send(());
        }));
        releases.pop().unwrap().send(()).unwrap();
        timeout(Duration::from_secs(3), done_rx)
            .await
            .unwrap()
            .unwrap();
        releases.pop().unwrap().send(()).unwrap();
        preparer.cancel();
        preparer.join(1).await;
        assert_eq!(preparer.active.available_permits(), 2);
        assert_eq!(preparer.preparation.budget().usage().2, 0);
    }

    #[tokio::test]
    async fn dropping_preparer_cancels_workers_and_drops_queued_captures() {
        let preparer = GraphicsPreparer::new();
        let shared = Arc::downgrade(&preparer.state);
        let active = preparer.active.clone();
        let budget = preparer.preparation.budget().clone();
        let mut releases = Vec::new();
        let mut cancellations = Vec::new();

        for _ in 0..2 {
            let (started_tx, started_rx) = tokio::sync::oneshot::channel();
            let (release_tx, release_rx) = std::sync::mpsc::channel();
            assert!(preparer.spawn(move |cancellation| {
                let _ = started_tx.send(cancellation);
                release_rx.recv_timeout(Duration::from_secs(5)).unwrap();
            }));
            cancellations.push(
                timeout(Duration::from_secs(3), started_rx)
                    .await
                    .unwrap()
                    .unwrap(),
            );
            releases.push(release_tx);
        }
        let captured = Arc::new(());
        let pending = captured.clone();
        assert!(preparer.spawn(move |_| {
            drop(pending);
            panic!("dropped preparer ran pending work");
        }));
        drop(preparer);
        assert_eq!(Arc::strong_count(&captured), 1);
        assert!(cancellations.iter().all(CancellationToken::is_cancelled));

        for release in releases {
            release.send(()).unwrap();
        }
        timeout(Duration::from_secs(3), async {
            while shared.upgrade().is_some()
                || active.available_permits() != 2
                || budget.usage().2 != 0
            {
                tokio::time::sleep(Duration::from_millis(1)).await;
            }
        })
        .await
        .unwrap();
    }

    #[tokio::test]
    async fn idle_dispatcher_retires_and_new_work_restarts_it_after_a_worker_panic() {
        let preparer = GraphicsPreparer::new();
        let (started_tx, started_rx) = tokio::sync::oneshot::channel();
        assert!(preparer.spawn(move |_| {
            let _ = started_tx.send(());
            panic!("simulated preparation failure");
        }));
        timeout(Duration::from_secs(3), started_rx)
            .await
            .unwrap()
            .unwrap();
        timeout(Duration::from_secs(3), async {
            loop {
                let idle = {
                    let state = preparer.state.lock().unwrap();
                    state.jobs.is_empty() && state.dispatcher.is_none()
                };
                if idle {
                    break;
                }
                tokio::time::sleep(Duration::from_millis(1)).await;
            }
        })
        .await
        .unwrap();
        assert_eq!(preparer.active.available_permits(), 2);
        assert_eq!(preparer.preparation.budget().usage().2, 0);
        let (done_tx, done_rx) = tokio::sync::oneshot::channel();
        assert!(preparer.spawn(move |_| {
            let _ = done_tx.send(());
        }));
        timeout(Duration::from_secs(3), done_rx)
            .await
            .unwrap()
            .unwrap();
        preparer.cancel();
        preparer.join(1).await;
        assert_eq!(preparer.active.available_permits(), 2);
        assert_eq!(preparer.preparation.budget().usage().2, 0);
    }

    #[tokio::test]
    async fn restart_recovers_automatically_after_a_slow_text_worker_finishes() {
        let preparer = GraphicsPreparer::new();
        let (entered_tx, entered_rx) = std::sync::mpsc::channel();
        let (release_tx, release_rx) = std::sync::mpsc::channel();
        let signals = Arc::new(StdMutex::new(Some((entered_tx, release_rx))));
        let deadline = tokio::time::Instant::now() + Duration::from_secs(3);
        let pending = loop {
            let signals = signals.clone();
            if let Ok(pending) = preparer.preparation.submit(move |_, _| {
                let (entered_tx, release_rx) = signals.lock().unwrap().take().unwrap();
                entered_tx.send(()).unwrap();
                release_rx.recv_timeout(Duration::from_secs(5)).unwrap();
                Ok(())
            }) {
                break pending;
            }
            // Nonblocking admission may race the freshly started worker's
            // queue lock; preserve the operation and retry test setup.
            assert!(tokio::time::Instant::now() < deadline);
            tokio::time::sleep(Duration::from_millis(1)).await;
        };
        entered_rx.recv_timeout(Duration::from_secs(2)).unwrap();
        preparer.cancel();
        assert!(!preparer.preparation.join(Duration::ZERO));
        preparer.resume();
        let (ran_tx, mut ran_rx) = tokio::sync::oneshot::channel();
        assert!(preparer.spawn(move |_| {
            let _ = ran_tx.send(());
        }));
        tokio::task::yield_now().await;
        assert!(matches!(
            ran_rx.try_recv(),
            Err(tokio::sync::oneshot::error::TryRecvError::Empty)
        ));
        release_tx.send(()).unwrap();
        timeout(Duration::from_secs(3), ran_rx)
            .await
            .unwrap()
            .unwrap();
        assert!(
            pending.result().is_none(),
            "old cancelled work must never publish into the restarted channel"
        );
        preparer.cancel();
        preparer.join(1).await;
        assert!(!preparer.spawn(|_| panic!("explicitly stopped channel must stay stopped")));
    }

    #[tokio::test]
    async fn channel_stop_tracks_old_job_and_restart_uses_only_the_spare_slot() {
        let (manager, pool) = crate::test_support::channel_manager().await;
        let storage = manager.storage.root.read().await.clone();
        let (started_tx, started_rx) = tokio::sync::oneshot::channel();
        let (release_tx, release_rx) = std::sync::mpsc::sync_channel(1);
        assert!(manager.graphics.spawn(move |cancellation| {
            let _ = started_tx.send(cancellation);
            // Simulate an in-progress file read which cannot be interrupted.
            let _ = release_rx.recv_timeout(Duration::from_secs(10));
        }));
        let cancellation = timeout(Duration::from_secs(5), started_rx)
            .await
            .unwrap()
            .unwrap();
        manager.stop_all(false).await;
        assert!(cancellation.is_cancelled());
        assert_eq!(manager.graphics.active.available_permits(), 1);
        let job = manager.graphics.state.lock().unwrap().jobs[0].clone();
        assert!(
            job.task.lock().await.is_some(),
            "a timed-out blocking job must stay tracked"
        );
        let restarted = manager.clone();
        assert!(Arc::ptr_eq(&manager.graphics, &restarted.graphics));
        restarted.graphics.resume();
        let (spare_tx, spare_rx) = tokio::sync::oneshot::channel();
        assert!(restarted.graphics.spawn(move |_| {
            let _ = spare_tx.send(());
        }));
        timeout(Duration::from_secs(3), spare_rx)
            .await
            .unwrap()
            .unwrap();
        release_tx.send(()).unwrap();
        restarted.graphics.join(manager.id).await;
        assert_eq!(manager.graphics.active.available_permits(), 2);
        assert!(job.task.lock().await.is_none());
        let (done_tx, done_rx) = tokio::sync::oneshot::channel();
        assert!(restarted.graphics.spawn(move |cancellation| {
            assert!(!cancellation.is_cancelled());
            let _ = done_tx.send(());
        }));
        timeout(Duration::from_secs(5), done_rx)
            .await
            .unwrap()
            .unwrap();
        restarted.graphics.join(manager.id).await;
        drop(restarted);
        drop(manager);
        pool.close().await;
        std::fs::remove_dir_all(storage).unwrap();
    }

    #[tokio::test]
    async fn playlist_save_load_and_graphics_only_edits_preserve_optional_data() {
        use crate::{
            player::utils::JsonPlaylist,
            utils::playlist::{read_playlist, write_playlist},
        };

        let (manager, pool) = crate::test_support::channel_manager().await;
        let config = manager.config.read().await.clone();
        let mut playlist = JsonPlaylist {
            date: "2026-11-02".into(),
            program: vec![Media {
                source: "clip.mp4".into(),
                out: 10.0,
                duration: 10.0,
                graphics: Some(Arc::new(
                    json!([{"at":1,"action":"take","layer":1,"source":"lower-third.png","opacity":0.5}]),
                )),
                ..Media::default()
            }],
            ..JsonPlaylist::default()
        };
        write_playlist(&config, playlist.clone()).await.unwrap();
        Arc::make_mut(playlist.program[0].graphics.as_mut().unwrap())[0]["opacity"] = json!(0.75);
        assert!(
            write_playlist(&config, playlist.clone())
                .await
                .unwrap()
                .contains("Update")
        );
        let loaded = read_playlist(&config, playlist.date.clone()).await.unwrap();
        assert_eq!(loaded.program[0].graphics, playlist.program[0].graphics);
        assert_eq!(loaded.program[0].graphics_elapsed, 0.0);
        let root = manager.storage.root.read().await.clone();
        drop(manager);
        pool.close().await;
        std::fs::remove_dir_all(root).unwrap();
    }
}
