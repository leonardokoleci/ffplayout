//! Source and layer timing on the canonical program clock, never wall time.
use std::f64::consts::{PI, TAU};
use std::num::NonZeroU32;

use anyhow::{Result, ensure};

/// How far a continuous `Fade` dips (0.4 => oscillates between 1.0 and 0.6).
const CONTINUOUS_FADE_DEPTH: f64 = 0.4;
/// Default zoom amount (fraction of full size) when `distance` is 0.
const DEFAULT_ZOOM: f64 = 0.2;
/// Default pulse amount (fraction of full size) when `distance` is 0.
const DEFAULT_PULSE: f64 = 0.05;

/// Animation presets.
///
/// * `distance` is in pixels for slide / float / sway presets.
/// * `distance` is a percentage (20 => 20 %) for zoom / pulse presets.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AnimationPreset {
    None,
    Fade,
    SlideLeft,
    SlideRight,
    SlideUp,
    SlideDown,
    /// Slide combined with a fade.
    SlideFadeLeft,
    SlideFadeRight,
    SlideFadeUp,
    SlideFadeDown,
    /// Grow from smaller to full size while fading in (reverse on exit).
    ZoomIn,
    /// Shrink from larger to full size while fading in (reverse on exit).
    ZoomOut,
    /// Continuous only: gentle scale breathing.
    Pulse,
    /// Continuous only: smooth vertical bobbing (sine wave, ignores easing).
    Float,
    /// Continuous only: smooth horizontal swaying (sine wave, ignores easing).
    Sway,
    /// Continuous only: linear horizontal marquee. A negative `distance` moves
    /// right-to-left, a positive one left-to-right; easing is ignored so the
    /// speed stays constant. One loop covers `|distance|` pixels.
    Marquee,
    /// Continuous only: linear vertical marquee. A negative `distance` moves
    /// bottom-to-top, a positive one top-to-bottom. One loop covers
    /// `|distance|` pixels.
    MarqueeVertical,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Easing {
    Linear,
    /// Cubic ease-in.
    EaseIn,
    /// Cubic ease-out.
    EaseOut,
    /// Cubic ease-in-out.
    EaseInOut,
    /// Sinusoidal ease-in-out: the gentlest classic curve.
    EaseInOutSine,
    /// Quintic ease-out: fast start, very long soft landing.
    EaseOutQuint,
    /// Smootherstep: zero velocity *and* acceleration at both ends.
    Smooth,
    /// Slight overshoot, then settle (may exceed 1.0 briefly).
    EaseOutBack,
    /// Springy settle (may exceed 1.0 briefly).
    EaseOutElastic,
    /// Bouncing settle.
    EaseOutBounce,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct AnimationSpec {
    pub preset: AnimationPreset,
    pub duration_us: u64,
    pub easing: Easing,
    pub distance: i32,
}

impl Default for AnimationSpec {
    fn default() -> Self {
        Self {
            preset: AnimationPreset::None,
            duration_us: 0,
            easing: Easing::EaseOut,
            distance: 0,
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct AnimationTrack {
    pub in_animation: AnimationSpec,
    pub continuous: AnimationSpec,
    pub out_animation: AnimationSpec,
}

/// Total presentations, including the first, rather than additional repetitions.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Repeat {
    Count(NonZeroU32),
    Forever,
}

impl Default for Repeat {
    fn default() -> Self {
        Self::Count(NonZeroU32::MIN)
    }
}

/// A static graphic normally holds until stopped; an explicit hold gives it a
/// finite visible duration.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Transition {
    pub fade_in_us: u64,
    pub hold_us: Option<u64>,
    pub fade_out_us: u64,
}

impl Transition {
    /// Fit fades inside a total presentation duration. Short presentations
    /// shorten both fades proportionally rather than extending the lifetime.
    pub fn within(mut self, duration_us: u64) -> Self {
        let fades = u128::from(self.fade_in_us) + u128::from(self.fade_out_us);
        if fades > u128::from(duration_us) {
            self.fade_in_us =
                (u128::from(duration_us) * u128::from(self.fade_in_us) / fades) as u64;
            self.fade_out_us = duration_us - self.fade_in_us;
        }
        self.hold_us = Some(duration_us - self.fade_in_us - self.fade_out_us);

        self
    }

    pub fn validate(self) -> Result<()> {
        ensure!(
            self.active_duration() <= i64::MAX as u128,
            "transition duration is too large"
        );

        Ok(())
    }

    pub fn active_duration(self) -> u128 {
        u128::from(self.fade_in_us)
            + u128::from(self.hold_us.unwrap_or(0))
            + u128::from(self.fade_out_us)
    }

    fn opacity(self, elapsed: u128) -> Option<f64> {
        if self.hold_us.is_some() && elapsed >= self.active_duration() {
            return None;
        }

        let entrance = u128::from(self.fade_in_us);
        if entrance > 0 && elapsed < entrance {
            return Some(elapsed as f64 / entrance as f64);
        }
        if let Some(hold) = self.hold_us {
            let exit = entrance + u128::from(hold);
            if elapsed >= exit {
                return Some(1.0 - (elapsed - exit) as f64 / self.fade_out_us.max(1) as f64);
            }
        }

        Some(1.0)
    }
}

#[derive(Clone, Copy, Debug)]
struct VisibilityFade {
    start_us: i64,
    from: f64,
    visible: bool,
    duration_us: u64,
}

impl VisibilityFade {
    fn opacity(self, program_us: i64) -> f64 {
        let target = f64::from(self.visible);
        let elapsed = (i128::from(program_us) - i128::from(self.start_us)).max(0) as u128;

        if self.duration_us == 0 || elapsed >= u128::from(self.duration_us) {
            return target;
        }

        self.from + (target - self.from) * elapsed as f64 / self.duration_us as f64
    }
}

#[derive(Clone, Copy, Debug)]
struct StopFade {
    start_us: i64,
    opacity: f64,
    duration_us: u64,
    control_fade: bool,
}

/// Everything an animation contributes at one instant. Offsets are sub-pixel so
/// the renderer can interpolate instead of snapping to whole pixels.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct AnimationSample {
    pub offset: (f64, f64),
    pub opacity: f64,
    pub scale: f64,
}

impl AnimationSample {
    pub const IDENTITY: Self = Self {
        offset: (0.0, 0.0),
        opacity: 1.0,
        scale: 1.0,
    };
}

#[derive(Clone, Copy, Debug)]
pub struct Presentation {
    start_us: i64,
    transition: Transition,
    stopped: Option<StopFade>,
    visibility: Option<VisibilityFade>,
    control_fades: Option<(u64, u64)>,
    animation: AnimationTrack,
}

impl Presentation {
    /// Fit the presentation to a finite source/clip boundary. Evaluate Stop
    /// against the fitted envelope so its exit cannot brighten it.
    pub fn opacity_before_end(self, program_us: i64, end_us: i64) -> Option<f64> {
        if program_us >= end_us || program_us < self.start_us {
            return None;
        }
        let transition = self.transition;
        let active = transition.active_duration();
        let remaining = i128::from(end_us) - i128::from(self.start_us);

        if transition.hold_us.is_some()
            && u128::try_from(remaining)
                .ok()
                .is_some_and(|value| value >= active)
        {
            return self.opacity(program_us);
        }

        let mut fitted = Self::new(
            self.start_us,
            transition.within(u64::try_from(remaining).ok()?),
        )
        .ok()?;
        fitted.control_fades = self.control_fades;

        if let Some(stop) = self.stopped {
            // Stop already captured its exit duration. A later control update
            // may shorten it at a source boundary, but must not replace it.
            fitted.control_fades = stop
                .control_fade
                .then_some((fitted.transition.fade_in_us, stop.duration_us));
            fitted.stop(stop.start_us);
        }

        fitted.visibility = self.visibility;

        fitted.opacity(program_us)
    }

    pub fn new(start_us: i64, transition: Transition) -> Result<Self> {
        transition.validate()?;

        Ok(Self {
            start_us,
            transition,
            stopped: None,
            visibility: None,
            control_fades: None,
            animation: AnimationTrack::default(),
        })
    }

    /// Start a fresh occurrence with the same transition and source settings.
    pub fn restart(&mut self, start_us: i64) {
        self.start_us = start_us;
        self.stopped = None;
        self.visibility = None;
    }

    /// Update subsequent Show/Hide and Stop commands without changing the
    /// source anchor, scheduled presentations or a fade already in progress.
    pub fn set_control_fades(&mut self, fade_in_us: u64, fade_out_us: u64) {
        self.control_fades = Some((fade_in_us, fade_out_us));
    }

    pub fn with_animation(mut self, animation: AnimationTrack) -> Self {
        self.animation = animation;
        self
    }

    /// Full animation state (offset, opacity, scale) on the program clock.
    ///
    /// Phases join seamlessly: the entrance ends at the identity pose, the
    /// continuous phase starts from the identity pose, and the exit is the
    /// time-reverse of the entrance curve.
    pub fn animation_sample(self, program_us: i64) -> AnimationSample {
        if let Some(stop) = self.stopped {
            let elapsed = program_us.saturating_sub(stop.start_us).max(0) as u128;
            return sample(self.animation.out_animation, elapsed, Phase::Out);
        }

        let elapsed = self.elapsed_us(program_us).max(0) as u128;
        let entrance = u128::from(self.animation.in_animation.duration_us);
        if elapsed < entrance {
            sample(self.animation.in_animation, elapsed, Phase::In)
        } else {
            sample(
                self.animation.continuous,
                elapsed - entrance,
                Phase::Continuous,
            )
        }
    }

    /// Sub-pixel animation offset. Prefer this over `animation_offset` so
    /// motion is not quantised to whole pixels.
    pub fn animation_offset_f64(self, program_us: i64) -> (f64, f64) {
        self.animation_sample(program_us).offset
    }

    /// Whole-pixel offset, kept for callers that cannot use sub-pixel values.
    pub fn animation_offset(self, program_us: i64) -> (i32, i32) {
        let (x, y) = self.animation_offset_f64(program_us);
        (x.round() as i32, y.round() as i32)
    }

    pub fn animation_opacity(self, program_us: i64) -> f64 {
        self.animation_sample(program_us).opacity
    }

    /// Uniform scale factor (1.0 = natural size).
    pub fn animation_scale(self, program_us: i64) -> f64 {
        self.animation_sample(program_us).scale
    }

    /// Requested visibility; an outgoing fade may still be on screen.
    pub fn is_visible(self) -> bool {
        self.visibility.is_none_or(|fade| fade.visible)
    }

    /// Source-local time since take. Presentations and visibility do not restart
    /// the source; a new take constructs a new presentation anchor.
    pub fn elapsed_us(self, program_us: i64) -> i64 {
        program_us.saturating_sub(self.start_us)
    }

    /// Initial entrance only: source playback is independent of later visibility changes.
    pub fn is_entering(self, program_us: i64) -> bool {
        self.stopped.is_none()
            && program_us >= self.start_us
            && (i128::from(program_us) - i128::from(self.start_us))
                < i128::from(self.transition.fade_in_us)
    }

    /// None means absent/finished; Some(0) is a transparent entrance.
    pub fn opacity(self, program_us: i64) -> Option<f64> {
        let opacity = self.scheduled_opacity(program_us)?;

        Some(opacity * self.visibility.map_or(1.0, |fade| fade.opacity(program_us)))
    }

    fn scheduled_opacity(self, program_us: i64) -> Option<f64> {
        if program_us < self.start_us {
            return None;
        }
        if let Some(stop) = self.stopped
            && program_us >= stop.start_us
        {
            let elapsed = (i128::from(program_us) - i128::from(stop.start_us)) as u128;
            let duration = u128::from(stop.duration_us);

            if duration == 0 || elapsed >= duration || stop.opacity == 0.0 {
                return None;
            }

            return Some(stop.opacity * (1.0 - elapsed as f64 / duration as f64));
        }

        self.transition
            .opacity((i128::from(program_us) - i128::from(self.start_us)) as u128)
    }

    /// Earliest positive-opacity microsecond for entrance preparation.
    /// Stopped presentations never schedule another entrance; a still-visible
    /// exit fade remains the caller's normal visible-frame responsibility.
    pub fn next_visible_us(self, program_us: i64) -> Option<i64> {
        if self.stopped.is_some() {
            return None;
        }
        if self
            .opacity(program_us)
            .is_some_and(|opacity| opacity > 0.0)
        {
            return Some(program_us);
        }
        let start = i128::from(self.start_us);
        let now = i128::from(program_us);
        let mut next = start;
        if now >= start {
            if self.transition.hold_us.is_some() {
                let active = self.transition.active_duration() as i128;
                if active == 0 || now >= start.saturating_add(active) {
                    return None;
                }
            } else {
                next = now;
            }
        }
        // The entrance itself is transparent when a fade-in is configured.
        if self.transition.fade_in_us > 0 {
            next += 1;
        }
        let next = i64::try_from(next).ok()?;

        self.opacity(next)
            .filter(|opacity| *opacity > 0.0)
            .map(|_| next)
    }

    /// Idempotent: repeated stops never prolong an exit or restart a fade.
    pub fn stop(&mut self, program_us: i64) {
        if self.stopped.is_none() {
            let opacity = self.scheduled_opacity(program_us).unwrap_or(0.0);
            let mut duration = self.control_fades.map_or(
                self.animation
                    .out_animation
                    .duration_us
                    .max(self.transition.fade_out_us),
                |(_, fade_out_us)| fade_out_us,
            );
            if let Some(hold_us) = self.transition.hold_us {
                let active = u128::from(self.transition.fade_in_us)
                    .saturating_add(u128::from(hold_us))
                    .saturating_add(u128::from(self.transition.fade_out_us));
                let elapsed = (i128::from(program_us) - i128::from(self.start_us)).max(0) as u128;
                duration = u128::from(duration).min(active.saturating_sub(elapsed)) as u64;
            }
            self.stopped = Some(StopFade {
                start_us: program_us,
                opacity,
                duration_us: duration,
                control_fade: self.control_fades.is_some(),
            });
        }
    }
}

// ---------------------------------------------------------------------------
// Easing and animation evaluation
// ---------------------------------------------------------------------------

/// Map linear progress 0..=1 to eased progress. Back/Elastic/Bounce curves may
/// overshoot 1.0 on purpose; callers clamp opacity but not motion.
pub fn eased(value: f64, easing: Easing) -> f64 {
    let t = value.clamp(0.0, 1.0);
    match easing {
        Easing::Linear => t,
        Easing::EaseIn => t * t * t,
        Easing::EaseOut => 1.0 - (1.0 - t).powi(3),
        Easing::EaseInOut => {
            if t < 0.5 {
                4.0 * t * t * t
            } else {
                1.0 - (-2.0 * t + 2.0).powi(3) / 2.0
            }
        }
        Easing::EaseInOutSine => 0.5 - 0.5 * (PI * t).cos(),
        Easing::EaseOutQuint => 1.0 - (1.0 - t).powi(5),
        Easing::Smooth => t * t * t * (t * (6.0 * t - 15.0) + 10.0),
        Easing::EaseOutBack => {
            const C1: f64 = 1.701_58;
            const C3: f64 = C1 + 1.0;
            let u = t - 1.0;
            1.0 + C3 * u.powi(3) + C1 * u.powi(2)
        }
        Easing::EaseOutElastic => {
            if t == 0.0 || t == 1.0 {
                t
            } else {
                2f64.powf(-10.0 * t) * ((t * 10.0 - 0.75) * (TAU / 3.0)).sin() + 1.0
            }
        }
        Easing::EaseOutBounce => bounce_out(t),
    }
}

fn bounce_out(t: f64) -> f64 {
    const N: f64 = 7.5625;
    const D: f64 = 2.75;
    if t < 1.0 / D {
        N * t * t
    } else if t < 2.0 / D {
        let t = t - 1.5 / D;
        N * t * t + 0.75
    } else if t < 2.5 / D {
        let t = t - 2.25 / D;
        N * t * t + 0.9375
    } else {
        let t = t - 2.625 / D;
        N * t * t + 0.984_375
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Phase {
    In,
    Continuous,
    Out,
}

/// Direction unit vector and whether the slide also fades.
fn slide_axis(preset: AnimationPreset) -> Option<(f64, f64, bool)> {
    use AnimationPreset::*;
    match preset {
        SlideLeft => Some((-1.0, 0.0, false)),
        SlideRight => Some((1.0, 0.0, false)),
        SlideUp => Some((0.0, -1.0, false)),
        SlideDown => Some((0.0, 1.0, false)),
        SlideFadeLeft => Some((-1.0, 0.0, true)),
        SlideFadeRight => Some((1.0, 0.0, true)),
        SlideFadeUp => Some((0.0, -1.0, true)),
        SlideFadeDown => Some((0.0, 1.0, true)),
        _ => Option::None,
    }
}

fn scale_amount(spec: AnimationSpec) -> f64 {
    if spec.distance != 0 {
        return f64::from(spec.distance) / 100.0;
    }
    if spec.preset == AnimationPreset::Pulse {
        DEFAULT_PULSE
    } else {
        DEFAULT_ZOOM
    }
}

fn sample(spec: AnimationSpec, elapsed: u128, phase: Phase) -> AnimationSample {
    use AnimationPreset::*;

    let distance = f64::from(spec.distance);
    let mut out = AnimationSample::IDENTITY;

    if phase == Phase::Continuous {
        if spec.duration_us == 0 {
            return out;
        }
        // One full period, wrapping seamlessly: the sine wave starts and ends
        // at rest, so there is no jump at the loop point or after the entrance.
        let turn = (elapsed % u128::from(spec.duration_us)) as f64 / spec.duration_us as f64;
        let weight = eased(0.5 - 0.5 * (TAU * turn).cos(), spec.easing);
        let swing = (TAU * turn).sin();

        match spec.preset {
            Fade => out.opacity = 1.0 - CONTINUOUS_FADE_DEPTH * weight,
            Pulse => out.scale = 1.0 + scale_amount(spec) * weight,
            Float => out.offset = (0.0, distance * swing),
            Sway => out.offset = (distance * swing, 0.0),
            Marquee => {
                // Linear, constant-speed travel; the layer jumps back to its
                // start edge when a pass completes (classic marquee wrap).
                let turn =
                    (elapsed % u128::from(spec.duration_us)) as f64 / spec.duration_us as f64;
                out.offset = (distance * turn, 0.0);
            }
            MarqueeVertical => {
                let turn =
                    (elapsed % u128::from(spec.duration_us)) as f64 / spec.duration_us as f64;
                out.offset = (0.0, distance * turn);
            }
            preset => {
                if let Some((dx, dy, fade)) = slide_axis(preset) {
                    out.offset = (dx * distance * weight, dy * distance * weight);
                    if fade {
                        out.opacity = 1.0 - CONTINUOUS_FADE_DEPTH * weight;
                    }
                }
            }
        }
        out.opacity = out.opacity.clamp(0.0, 1.0);
        return out;
    }

    // Entrance / exit. `present` is 1.0 when fully shown. The exit is the
    // time-reversal of the entrance so both use the same curve.
    let t = if spec.duration_us == 0 {
        1.0
    } else {
        elapsed.min(u128::from(spec.duration_us)) as f64 / spec.duration_us as f64
    };
    let present = match phase {
        Phase::In => eased(t, spec.easing),
        _ => eased(1.0 - t, spec.easing),
    };
    let displaced = 1.0 - present;

    match spec.preset {
        None | Pulse | Float | Sway => {}
        Fade => out.opacity = present,
        ZoomIn => {
            out.scale = (1.0 - scale_amount(spec) * displaced).max(0.0);
            out.opacity = present;
        }
        ZoomOut => {
            out.scale = (1.0 + scale_amount(spec) * displaced).max(0.0);
            out.opacity = present;
        }
        preset => {
            if let Some((dx, dy, fade)) = slide_axis(preset) {
                out.offset = (dx * distance * displaced, dy * distance * displaced);
                if fade {
                    out.opacity = present;
                }
            }
        }
    }
    out.opacity = out.opacity.clamp(0.0, 1.0);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn approx(a: f64, b: f64) {
        assert!((a - b).abs() < 1e-9, "{a} != {b}");
    }

    #[test]
    fn animation_track_evaluates_phases_on_program_time() {
        let mut presentation = Presentation::new(0, Transition::default())
            .unwrap()
            .with_animation(AnimationTrack {
                in_animation: AnimationSpec {
                    preset: AnimationPreset::SlideRight,
                    duration_us: 100,
                    easing: Easing::Linear,
                    distance: 100,
                },
                continuous: AnimationSpec {
                    preset: AnimationPreset::SlideLeft,
                    duration_us: 100,
                    easing: Easing::Linear,
                    distance: 20,
                },
                out_animation: AnimationSpec {
                    preset: AnimationPreset::Fade,
                    duration_us: 100,
                    easing: Easing::Linear,
                    distance: 0,
                },
            });

        assert_eq!(presentation.animation_offset(0), (100, 0));
        // The continuous phase now starts from rest, so it joins the entrance
        // without a jump, swings to full distance mid-period, and returns.
        assert_eq!(presentation.animation_offset(100), (0, 0));
        assert_eq!(presentation.animation_offset(150), (-20, 0));
        assert_eq!(presentation.animation_offset(199), (0, 0));
        assert_eq!(presentation.animation_opacity(0), 1.0);
        presentation.stop(200);
        assert_eq!(presentation.animation_opacity(250), 0.5);
    }

    #[test]
    fn all_easings_start_at_zero_and_end_at_one() {
        for easing in [
            Easing::Linear,
            Easing::EaseIn,
            Easing::EaseOut,
            Easing::EaseInOut,
            Easing::EaseInOutSine,
            Easing::EaseOutQuint,
            Easing::Smooth,
            Easing::EaseOutBack,
            Easing::EaseOutElastic,
            Easing::EaseOutBounce,
        ] {
            approx(eased(0.0, easing), 0.0);
            approx(eased(1.0, easing), 1.0);
        }
    }

    #[test]
    fn smooth_easings_are_monotonic() {
        for easing in [
            Easing::Linear,
            Easing::EaseIn,
            Easing::EaseOut,
            Easing::EaseInOut,
            Easing::EaseInOutSine,
            Easing::EaseOutQuint,
            Easing::Smooth,
        ] {
            let mut previous = 0.0;
            for step in 0..=1000 {
                let value = eased(step as f64 / 1000.0, easing);
                assert!(value + 1e-12 >= previous, "{easing:?} decreased");
                previous = value;
            }
        }
    }

    #[test]
    fn overshoot_easings_never_push_opacity_out_of_range() {
        let spec = AnimationSpec {
            preset: AnimationPreset::SlideFadeUp,
            duration_us: 1_000,
            easing: Easing::EaseOutBack,
            distance: 40,
        };
        let p = Presentation::new(0, Transition::default())
            .unwrap()
            .with_animation(AnimationTrack {
                in_animation: spec,
                ..Default::default()
            });
        for time in 0..=1_000 {
            let opacity = p.animation_opacity(time);
            assert!((0.0..=1.0).contains(&opacity));
        }
    }

    #[test]
    fn entrance_continuous_and_loop_point_are_seamless() {
        let p = Presentation::new(0, Transition::default())
            .unwrap()
            .with_animation(AnimationTrack {
                in_animation: AnimationSpec {
                    preset: AnimationPreset::SlideRight,
                    duration_us: 100,
                    easing: Easing::EaseOut,
                    distance: 50,
                },
                continuous: AnimationSpec {
                    preset: AnimationPreset::Float,
                    duration_us: 400,
                    easing: Easing::Linear,
                    distance: 10,
                },
                out_animation: AnimationSpec::default(),
            });
        // Entrance ends exactly where the continuous phase begins.
        approx(p.animation_offset_f64(100).0, 0.0);
        approx(p.animation_offset_f64(100).1, 0.0);
        // The loop wraps with no discontinuity.
        approx(p.animation_offset_f64(100).1, p.animation_offset_f64(500).1);
        // Peak of the bob is the configured distance.
        approx(p.animation_offset_f64(200).1, 10.0);
    }

    #[test]
    fn exit_is_the_time_reverse_of_the_entrance() {
        let spec = AnimationSpec {
            preset: AnimationPreset::SlideFadeLeft,
            duration_us: 1_000,
            easing: Easing::Smooth,
            distance: 80,
        };
        let entering_presentation = Presentation::new(0, Transition::default())
            .unwrap()
            .with_animation(AnimationTrack {
                in_animation: spec,
                continuous: AnimationSpec::default(),
                out_animation: spec,
            });
        let mut leaving_presentation = entering_presentation;
        leaving_presentation.stop(5_000);
        for step in 0..=10 {
            let t = step * 100;
            let entering = entering_presentation.animation_sample(t);
            let leaving = leaving_presentation.animation_sample(5_000 + 1_000 - t);
            approx(entering.offset.0, leaving.offset.0);
            approx(entering.opacity, leaving.opacity);
        }
    }

    #[test]
    fn zoom_scales_while_fading_and_ends_at_natural_size() {
        let p = Presentation::new(0, Transition::default())
            .unwrap()
            .with_animation(AnimationTrack {
                in_animation: AnimationSpec {
                    preset: AnimationPreset::ZoomIn,
                    duration_us: 100,
                    easing: Easing::Linear,
                    distance: 20,
                },
                ..Default::default()
            });
        approx(p.animation_scale(0), 0.8);
        approx(p.animation_opacity(0), 0.0);
        approx(p.animation_scale(50), 0.9);
        approx(p.animation_scale(100), 1.0);
        approx(p.animation_opacity(100), 1.0);
    }

    #[test]
    fn pulse_breathes_around_natural_size() {
        let p = Presentation::new(0, Transition::default())
            .unwrap()
            .with_animation(AnimationTrack {
                continuous: AnimationSpec {
                    preset: AnimationPreset::Pulse,
                    duration_us: 1_000,
                    easing: Easing::Linear,
                    distance: 10,
                },
                ..Default::default()
            });
        approx(p.animation_scale(0), 1.0);
        approx(p.animation_scale(500), 1.1);
        approx(p.animation_scale(1_000), 1.0);
    }

    #[test]
    fn source_boundaries_fit_fades_and_manual_stop_without_extending_or_brightening() {
        let requested = Transition {
            fade_in_us: 1_000_000,
            fade_out_us: 1_000_000,
            ..Default::default()
        };
        let p = Presentation::new(0, requested.within(5_000_000)).unwrap();
        let fitted = Presentation::new(0, requested.within(600_000)).unwrap();
        for time in [0, 100_000, 300_000, 500_000, 600_000, 900_000] {
            assert_eq!(p.opacity_before_end(time, 600_000), fitted.opacity(time));
        }
        let mut stopped = p;
        stopped.stop(100_000);
        stopped.set_control_fades(10_000, 5_000_000);
        let mut fitted = fitted;
        fitted.stop(100_000);
        for time in [100_000, 200_000, 300_000, 400_000, 500_000] {
            assert_eq!(
                stopped.opacity_before_end(time, 600_000),
                fitted.opacity(time)
            );
        }
        // A later source end must not extend an already completed presentation.
        assert_eq!(p.opacity_before_end(5_000_000, 9_000_000), None);
    }

    #[test]
    fn total_duration_includes_fades_and_short_durations_shorten_them() {
        let transition = Transition {
            fade_in_us: 1_000_000,
            fade_out_us: 1_000_000,
            ..Default::default()
        }
        .within(10_000_000);
        assert_eq!(transition.hold_us, Some(8_000_000));
        let p = Presentation::new(0, transition).unwrap();
        for (at, expected) in [
            (0, 0.0),
            (500_000, 0.5),
            (1_000_000, 1.0),
            (9_000_000, 1.0),
            (9_500_000, 0.5),
        ] {
            assert_eq!(p.opacity(at), Some(expected));
        }
        assert_eq!(p.opacity(10_000_000), None);
        let short = transition.within(1_000_000);
        assert_eq!(short.fade_in_us, 500_000);
        assert_eq!(short.fade_out_us, 500_000);
        assert_eq!(short.hold_us, Some(0));
        let p = Presentation::new(0, short).unwrap();
        assert_eq!(p.opacity(250_000), Some(0.5));
        assert_eq!(p.opacity(500_000), Some(1.0));
        assert_eq!(p.opacity(750_000), Some(0.5));
        assert_eq!(p.opacity(1_000_000), None);
    }

    #[test]
    fn next_visibility_respects_finite_holds_stops_and_clock_limits() {
        let mut p = Presentation::new(
            1_000,
            Transition {
                fade_in_us: 100,
                hold_us: Some(200),
                fade_out_us: 100,
            },
        )
        .unwrap();
        assert_eq!(p.next_visible_us(-500), Some(1_001));
        assert_eq!(p.next_visible_us(1_000), Some(1_001));
        assert_eq!(p.next_visible_us(1_050), Some(1_050));
        assert_eq!(p.next_visible_us(1_400), None);
        p.stop(1_050);
        assert_eq!(p.next_visible_us(1_100), None);
        let p = Presentation::new(
            i64::MAX,
            Transition {
                fade_in_us: 10,
                ..Default::default()
            },
        )
        .unwrap();
        assert_eq!(p.next_visible_us(i64::MAX - 1), None);
        let p = Presentation::new(10, Transition::default()).unwrap();
        assert_eq!(p.next_visible_us(-10), Some(10));
        assert_eq!(p.next_visible_us(10), Some(10));
        let p = Presentation::new(
            0,
            Transition {
                hold_us: Some(0),
                ..Default::default()
            },
        )
        .unwrap();
        assert_eq!(p.next_visible_us(0), None);
    }

    #[test]
    fn static_graphic_holds_and_stops_from_its_current_opacity() {
        let mut presentation = Presentation::new(
            0,
            Transition {
                fade_in_us: 1_000_000,
                fade_out_us: 2_000_000,
                ..Default::default()
            },
        )
        .unwrap();
        assert_eq!(presentation.opacity(-1), None);
        assert_eq!(presentation.opacity(0), Some(0.0));
        presentation.stop(500_000);
        assert_eq!(presentation.opacity(500_000), Some(0.5));
        assert_eq!(presentation.opacity(1_500_000), Some(0.25));
        presentation.stop(1_500_000);
        assert_eq!(presentation.opacity(2_500_000), None);
    }

    #[test]
    fn program_fps_does_not_change_the_opacity_function() {
        let p = Presentation::new(
            0,
            Transition {
                fade_in_us: 1_000_000,
                ..Default::default()
            },
        )
        .unwrap();
        for fps in [24_i64, 25, 30, 50, 60] {
            for frame in [0, fps / 2, fps] {
                let time = frame * 1_000_000 / fps;
                let expected = time as f64 / 1_000_000.0;
                assert_eq!(p.opacity(time), Some(expected));
            }
        }

        assert_eq!(p.opacity(i64::MAX), Some(1.0));
    }

    #[test]
    fn stopping_an_automatic_exit_cannot_extend_its_deadline() {
        let mut p = Presentation::new(
            0,
            Transition {
                fade_in_us: 100,
                hold_us: Some(100),
                fade_out_us: 100,
            },
        )
        .unwrap();
        assert_eq!(p.opacity(250), Some(0.5));
        p.stop(250);
        assert_eq!(p.opacity(275), Some(0.25));
        assert_eq!(p.opacity(300), None);
    }

    #[test]
    fn instant_transitions_and_invalid_durations_have_explicit_semantics() {
        let mut p = Presentation::new(0, Transition::default()).unwrap();
        assert_eq!(p.opacity(0), Some(1.0));
        p.stop(1);
        assert_eq!(p.opacity(1), None);
        assert!(
            Presentation::new(
                0,
                Transition {
                    fade_in_us: u64::MAX,
                    ..Default::default()
                }
            )
            .is_err()
        );
    }
}
