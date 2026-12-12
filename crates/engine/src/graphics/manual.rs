//! Channel-owned manual program graphics. Preparation is supplied by the application.
use std::{
    fmt,
    sync::{
        Arc, Mutex, PoisonError,
        atomic::{AtomicI64, Ordering},
    },
};

use anyhow::{Result, anyhow, ensure};
use ff_graphics::scene::SceneRevision;
use ffmpeg_next::frame;

use super::clip::{ClipGraphics, ClipSceneFrame};

/// Sanity cap for concurrent manual layers, kept far beyond operator use so
/// the count itself never limits a broadcast. A layer's real cost is its
/// prepared graphics, which the preparation and memory budgets bound; this
/// only stops a runaway client from growing state without end.
pub const MAX_MANUAL_LAYERS: usize = 1024;

#[derive(Clone)]
struct Layer {
    id: u64,
    origin: i64,
    graphics: ClipGraphics,
    scene: SceneRevision,
    running: bool,
    rendered: bool,
}

#[derive(Default)]
struct State {
    revision: u64,
    layers: Vec<Layer>,
    snapshots: Vec<Arc<ManualFrame>>,
}

#[derive(Clone, Default)]
pub struct ManualGraphics {
    state: Arc<Mutex<State>>,
    clock: Arc<AtomicI64>,
}

impl fmt::Debug for ManualGraphics {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ManualGraphics").finish_non_exhaustive()
    }
}

#[derive(Clone, Debug)]
pub struct ManualLayerStatus {
    pub id: u64,
    pub running: bool,
    pub visible: bool,
    pub active: bool,
    pub position: (i32, i32),
    pub opacity: f64,
    pub z: i32,
}

pub struct ManualChange<'a> {
    pub id: Option<u64>,
    pub operation: &'a str,
    pub position: Option<(i32, i32)>,
    pub opacity: Option<f64>,
    pub z: Option<i32>,
    pub fade_times_us: Option<(u64, u64)>,
}

pub(crate) struct ManualFrame {
    frames: Vec<Option<ClipSceneFrame>>,
}

impl ManualFrame {
    pub(crate) fn blend(&self, target: &mut frame::Video) {
        for frame in self.frames.iter().flatten() {
            frame.blend(target);
        }
    }
}

impl ManualGraphics {
    /// A new playout timeline starts at zero; ordinary Clear commands retain its clock.
    pub(crate) fn reset_program_clock(&self) {
        self.clock.store(0, Ordering::Release);
    }

    pub fn revision(&self) -> u64 {
        self.state
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .revision
    }

    pub fn status(&self) -> (u64, Vec<ManualLayerStatus>) {
        let state = self.state.lock().unwrap_or_else(PoisonError::into_inner);
        let layers = state
            .layers
            .iter()
            .filter_map(|slot| {
                let layer = slot.scene.layers.first()?;
                Some(ManualLayerStatus {
                    id: slot.id,
                    running: slot.running,
                    visible: layer.visible && layer.presentation.is_visible(),
                    active: slot.rendered && layer.visible,
                    position: layer.spec.position,
                    opacity: layer.spec.opacity,
                    z: layer.spec.z,
                })
            })
            .collect();

        (state.revision, layers)
    }

    pub fn take(&self, expected: u64, id: u64, graphics: ClipGraphics) -> Result<u64> {
        let scene = graphics
            .initial_scene()
            .ok_or_else(|| anyhow!("graphic is not ready"))?;
        ensure!(
            scene.layers.len() == 1,
            "a manual take requires one ready layer"
        );
        let mut state = self.state.lock().unwrap_or_else(PoisonError::into_inner);
        ensure!(
            state.revision == expected,
            "graphics revision changed; refresh before retrying"
        );
        ensure!(
            state.layers.len() < MAX_MANUAL_LAYERS || state.layers.iter().any(|slot| slot.id == id),
            "manual layer limit exceeded ({MAX_MANUAL_LAYERS})"
        );
        state.layers.retain(|slot| slot.id != id);
        state.layers.push(Layer {
            id,
            origin: self.clock.load(Ordering::Acquire),
            graphics,
            scene,
            running: true,
            rendered: false,
        });
        state
            .layers
            .sort_by_key(|slot| (slot.scene.layers[0].spec.z, slot.id));
        state.snapshots.retain(|frame| Arc::strong_count(frame) > 1);
        state.revision += 1;

        Ok(state.revision)
    }

    pub fn change(&self, expected: u64, change: ManualChange<'_>) -> Result<u64> {
        let ManualChange {
            id,
            operation,
            position,
            opacity,
            z,
            fade_times_us,
        } = change;
        ensure!(
            matches!(
                operation,
                "update" | "start" | "stop" | "reload" | "clear" | "clear_all" | "visibility"
            ),
            "unknown graphics operation"
        );
        ensure!(
            opacity.is_none_or(|value| value.is_finite() && (0.0..=1.0).contains(&value)),
            "invalid opacity"
        );
        let mut state = self.state.lock().unwrap_or_else(PoisonError::into_inner);
        ensure!(
            state.revision == expected,
            "graphics revision changed; refresh before retrying"
        );

        if operation == "clear_all" {
            state.layers.clear();
        } else {
            let slot = state
                .layers
                .iter_mut()
                .find(|slot| Some(slot.id) == id)
                .ok_or_else(|| anyhow!("unknown manual layer"))?;

            if operation == "clear" {
                state.layers.retain(|slot| Some(slot.id) != id);
            } else {
                let mut layers = slot.scene.layers.to_vec();
                let layer = &mut layers[0];

                if let Some((fade_in_us, fade_out_us)) = fade_times_us {
                    layer
                        .presentation
                        .set_control_fades(fade_in_us, fade_out_us);
                }

                match operation {
                    "start" => {
                        slot.origin = self.clock.load(Ordering::Acquire);
                        slot.running = true;
                        slot.rendered = false;
                        layer.presentation.restart(0);
                        layer.visible = true;
                    }
                    "stop" => {
                        slot.running = false;
                        layer.presentation.stop(
                            self.clock
                                .load(Ordering::Acquire)
                                .saturating_sub(slot.origin),
                        );
                    }
                    "reload" => slot.graphics.reload_live_sources(),
                    _ => {
                        if let Some(value) = position {
                            layer.spec.position = value;
                        }

                        if let Some(value) = opacity {
                            layer.spec.opacity = value;
                        }

                        if let Some(value) = z {
                            layer.spec.z = value;
                        }
                    }
                }

                slot.scene.layers = layers.into();
            }
        }

        state
            .layers
            .sort_by_key(|slot| (slot.scene.layers[0].spec.z, slot.id));
        state.snapshots.retain(|frame| Arc::strong_count(frame) > 1);
        state.revision += 1;

        Ok(state.revision)
    }

    pub fn clear(&self) {
        let mut state = self.state.lock().unwrap_or_else(PoisonError::into_inner);
        state.layers.clear();
        state.snapshots.clear();
        state.revision += 1;
    }

    pub(crate) fn frame_at(&self, now: i64) -> Result<Option<Arc<ManualFrame>>, ()> {
        self.clock.store(now, Ordering::Release);
        let mut state = self.state.try_lock().map_err(|_| ())?;

        if state.layers.is_empty() {
            state.snapshots.clear();

            return Ok(None);
        }

        for snapshot in &mut state.snapshots {
            if let Some(slot) = Arc::get_mut(snapshot) {
                slot.frames.clear();
            }
        }

        // One prepared frame per active layer; the vector sizes itself to
        // the live layer count instead of a fixed slot array.
        let mut frames = Vec::with_capacity(state.layers.len());

        for slot in &mut state.layers {
            let frame = slot
                .graphics
                .frame_scene(&slot.scene, now.saturating_sub(slot.origin))
                .filter(ClipSceneFrame::visible);
            slot.rendered = frame.is_some();

            frames.push(frame);
        }

        if frames.iter().all(Option::is_none) {
            return Ok(None);
        }

        for snapshot in &mut state.snapshots {
            if let Some(slot) = Arc::get_mut(snapshot) {
                slot.frames = frames;

                return Ok(Some(snapshot.clone()));
            }
        }

        let snapshot = Arc::new(ManualFrame { frames });

        if state.snapshots.len() < 32 {
            state.snapshots.push(snapshot.clone());
        }

        Ok(Some(snapshot))
    }
}
