use std::{
    mem,
    sync::{
        Arc, Mutex, PoisonError, Weak,
        atomic::{AtomicBool, Ordering},
    },
};

use crate::utils::pipeline_queue::PipelineActivity;

#[derive(Debug, Clone, Default)]
struct PlaybackPosition {
    active: bool,
    primed: bool,
    start_video_pts: i64,
    start_audio_pts: i64,
    seek_seconds: f64,
    fps: f64,
    sample_rate: f64,
    position_seconds: f64,
}

#[derive(Debug, Default)]
struct NavigationState {
    live_active: bool,
    live_listener_id: Option<i32>,
    reserved: bool,
    requested: bool,
    activity: Vec<Weak<PipelineActivity>>,
    #[cfg(feature = "tokio")]
    live_observers: Vec<tokio::sync::mpsc::UnboundedSender<(bool, Option<i32>)>>,
}

#[derive(Debug, Clone, Default)]
pub struct PlaybackControl {
    ingest: crate::LiveIngestControl,
    skip_current: Arc<AtomicBool>,
    restart: Arc<AtomicBool>,
    shutdown: Arc<AtomicBool>,
    navigation: Arc<Mutex<NavigationState>>,
    position: Arc<Mutex<PlaybackPosition>>,
}

impl PlaybackControl {
    pub fn live_ingest(&self) -> crate::LiveIngestControl {
        self.ingest.clone()
    }

    pub(crate) fn observe_activity(&self, activity: &Arc<PipelineActivity>) {
        let mut state = self
            .navigation
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        state
            .activity
            .retain(|observer| observer.strong_count() > 0);
        state.activity.push(Arc::downgrade(activity));
    }

    fn notify_activity(&self) {
        let mut state = self
            .navigation
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        state.activity.retain(|observer| {
            if let Some(activity) = observer.upgrade() {
                activity.notify();
                true
            } else {
                false
            }
        });
    }

    /// Observe actual live takeover/end transitions without polling.
    #[cfg(feature = "tokio")]
    pub fn subscribe_live_status(
        &self,
    ) -> tokio::sync::mpsc::UnboundedReceiver<(bool, Option<i32>)> {
        let (sender, receiver) = tokio::sync::mpsc::unbounded_channel();
        self.navigation
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .live_observers
            .push(sender);

        receiver
    }

    #[cfg(any(feature = "tokio", test))]
    pub(crate) fn request_shutdown(&self) {
        self.shutdown.store(true, Ordering::SeqCst);
        self.notify_activity();
    }

    pub(crate) fn is_shutdown(&self) -> bool {
        self.shutdown.load(Ordering::SeqCst)
    }

    /// Unconditionally interrupt playback, including live ingest (e.g. shutdown).
    pub fn skip_current(&self) {
        self.skip_current.store(true, Ordering::SeqCst);
        self.notify_activity();
    }

    pub fn restart_playout(&self) {
        self.restart.store(true, Ordering::SeqCst);
        self.notify_activity();
    }

    pub fn live_active(&self) -> bool {
        self.live_status().0
    }

    /// Snapshot the live takeover state without observing an ID from a
    /// different session. The listener ID is absent when no live source is on
    /// air or when a caller activates the legacy unlabelled session.
    pub fn live_status(&self) -> (bool, Option<i32>) {
        let state = self
            .navigation
            .lock()
            .unwrap_or_else(PoisonError::into_inner);

        (state.live_active, state.live_listener_id)
    }

    /// Reserve playlist navigation before changing playlist or persisted state.
    /// Live activation cannot overtake this reservation. Dropping it without
    /// committing releases it without requesting a skip.
    pub fn begin_navigation(&self) -> Result<PlaylistNavigation, NavigationBlocked> {
        if self.is_shutdown() {
            return Err(NavigationBlocked::Busy);
        }

        let mut state = self
            .navigation
            .lock()
            .unwrap_or_else(PoisonError::into_inner);

        if state.live_active {
            return Err(NavigationBlocked::Live);
        }

        if state.reserved {
            return Err(NavigationBlocked::Busy);
        }

        state.reserved = true;

        Ok(PlaylistNavigation {
            control: self.clone(),
        })
    }

    /// Mark an actual live takeover. Keep the returned lease for the entire
    /// session, including across playlist calls; dropping it clears the status.
    /// A reserved or not-yet-consumed navigation request must finish first.
    pub fn try_activate_live(&self) -> Option<LiveSession> {
        self.activate_live(None)
    }

    pub fn try_activate_live_for_listener(&self, listener_id: i32) -> Option<LiveSession> {
        self.activate_live(Some(listener_id))
    }

    fn activate_live(&self, listener_id: Option<i32>) -> Option<LiveSession> {
        let mut state = self
            .navigation
            .lock()
            .unwrap_or_else(PoisonError::into_inner);

        if state.live_active || state.reserved || state.requested {
            return None;
        }

        state.live_active = true;
        state.live_listener_id = listener_id;
        #[cfg(feature = "tokio")]
        state
            .live_observers
            .retain(|observer| observer.send((true, listener_id)).is_ok());

        Some(LiveSession {
            control: self.clone(),
        })
    }

    pub(crate) fn take_skip_current(&self) -> bool {
        self.skip_current.swap(false, Ordering::SeqCst)
    }

    pub(crate) fn take_restart(&self) -> bool {
        self.restart.swap(false, Ordering::SeqCst)
    }

    pub(crate) fn take_navigation(&self) -> bool {
        let mut state = self
            .navigation
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        if state.live_active || state.reserved {
            return false;
        }
        mem::take(&mut state.requested)
    }

    pub(crate) fn begin_clip_position(
        &self,
        start_video_pts: i64,
        start_audio_pts: i64,
        seek_seconds: f64,
        fps: f64,
        sample_rate: f64,
    ) {
        let mut position = self.position.lock().unwrap_or_else(PoisonError::into_inner);
        // Keep continuity for looped/internal re-opens of the same scheduled clip.
        if position.active && !position.primed {
            return;
        }
        let seek_seconds = seek_seconds.max(0.0);
        *position = PlaybackPosition {
            active: true,
            primed: false,
            start_video_pts,
            start_audio_pts,
            seek_seconds,
            fps: if fps.is_finite() && fps > 0.0 {
                fps
            } else {
                1.0
            },
            sample_rate: if sample_rate.is_finite() && sample_rate > 0.0 {
                sample_rate
            } else {
                1.0
            },
            // Position reported to status is "seconds played in this clip" (0-based).
            position_seconds: 0.0,
        };
        log::debug!(
            "clip position begin: start_video_pts={}, start_audio_pts={}, seek={:.3}, fps={:.3}, sample_rate={:.1}",
            start_video_pts,
            start_audio_pts,
            seek_seconds,
            fps,
            sample_rate
        );
    }

    pub(crate) fn update_clip_position(&self, video_pts: i64, audio_pts: i64) {
        let mut position = self.position.lock().unwrap_or_else(PoisonError::into_inner);
        if !position.active {
            return;
        }

        let video_seconds = (video_pts - position.start_video_pts).max(0) as f64 / position.fps;
        let audio_seconds =
            (audio_pts - position.start_audio_pts).max(0) as f64 / position.sample_rate;
        let elapsed = video_seconds.max(audio_seconds);
        // Report played amount within the current clip, not absolute source position.
        let next = elapsed.max(0.0);
        if next.is_finite() && next >= position.position_seconds {
            if position.position_seconds <= 0.001 || next - position.position_seconds >= 5.0 {
                log::trace!(
                    "clip position update: played={:.3}s seek={:.3} video={:.3}s audio={:.3}s vpts={} apts={}",
                    next,
                    position.seek_seconds,
                    video_seconds,
                    audio_seconds,
                    video_pts,
                    audio_pts
                );
            }
            position.position_seconds = next;
        }
    }

    pub(crate) fn finish_clip_position(&self, video_pts: i64, audio_pts: i64) {
        self.update_clip_position(video_pts, audio_pts);
        let mut position = self.position.lock().unwrap_or_else(PoisonError::into_inner);
        log::debug!(
            "clip position finish: played={:.3}s seek={:.3} vpts={} apts={}",
            position.position_seconds,
            position.seek_seconds,
            video_pts,
            audio_pts
        );
        position.active = false;
        position.primed = false;
    }

    /// Current rendered playout position in seconds for the active clip.
    /// This is based on output timeline progress, not wall-clock schedule.
    pub fn clip_position_seconds(&self) -> Option<f64> {
        let position = self.position.lock().unwrap_or_else(PoisonError::into_inner);
        (position.active || position.primed).then_some(position.position_seconds.max(0.0))
    }

    /// Prime position at clip handoff so status does not fall back to wall-clock.
    pub fn prime_clip_position(&self, seek_seconds: f64) {
        let mut position = self.position.lock().unwrap_or_else(PoisonError::into_inner);
        let seek_seconds = seek_seconds.max(0.0);
        // Mark as primed but not active for reporting; real position starts on first frame.
        position.active = false;
        position.primed = true;
        position.position_seconds = 0.0;
        position.seek_seconds = seek_seconds;
        position.start_video_pts = 0;
        position.start_audio_pts = 0;
        log::debug!(
            "clip position prime: seek={:.3} (reported=0.0)",
            seek_seconds
        );
    }
}

#[derive(Debug, PartialEq, Eq)]
pub enum NavigationBlocked {
    Live,
    Busy,
}

pub struct PlaylistNavigation {
    control: PlaybackControl,
}

impl PlaylistNavigation {
    pub fn commit(self) {
        let mut state = self
            .control
            .navigation
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        state.requested = true;
        // Drop releases the reservation after this lock, making the request
        // visible only after the caller has completed all state updates.
    }
}

impl Drop for PlaylistNavigation {
    fn drop(&mut self) {
        self.control
            .navigation
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .reserved = false;
        self.control.notify_activity();
    }
}

pub struct LiveSession {
    control: PlaybackControl,
}

impl Drop for LiveSession {
    fn drop(&mut self) {
        let mut state = self
            .control
            .navigation
            .lock()
            .unwrap_or_else(PoisonError::into_inner);

        #[cfg(feature = "tokio")]
        {
            let listener_id = state.live_listener_id;
            state
                .live_observers
                .retain(|observer| observer.send((false, listener_id)).is_ok());
        }
        state.live_active = false;
        state.live_listener_id = None;
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Barrier;

    use super::*;

    #[test]
    fn navigation_skip_restart_and_shutdown_wake_the_input_scheduler() {
        let control = PlaybackControl::default();
        let activity = Arc::new(PipelineActivity::default());
        control.observe_activity(&activity);
        let mut previous = activity.snapshot();
        control.skip_current();
        assert_ne!(activity.snapshot(), previous);
        previous = activity.snapshot();
        control.restart_playout();
        assert_ne!(activity.snapshot(), previous);
        previous = activity.snapshot();
        control.begin_navigation().unwrap().commit();
        assert_ne!(activity.snapshot(), previous);
        previous = activity.snapshot();
        control.request_shutdown();
        assert_ne!(activity.snapshot(), previous);
    }

    #[test]
    #[cfg(feature = "tokio")]
    fn live_observers_receive_only_actual_takeovers_and_ends() {
        let control = PlaybackControl::default();
        let mut events = control.subscribe_live_status();
        let live = control.try_activate_live_for_listener(42).unwrap();
        assert_eq!(events.try_recv().unwrap(), (true, Some(42)));
        assert!(control.try_activate_live_for_listener(7).is_none());
        assert!(events.try_recv().is_err());
        drop(live);
        assert_eq!(events.try_recv().unwrap(), (false, Some(42)));
        drop(events);
        let live = control.try_activate_live().unwrap();
        assert!(control.navigation.lock().unwrap().live_observers.is_empty());
        drop(live);
    }

    #[test]
    fn live_listener_id_is_visible_only_during_its_session() {
        let control = PlaybackControl::default();
        assert_eq!(control.live_status(), (false, None));

        let live = control.try_activate_live_for_listener(42).unwrap();
        assert_eq!(control.live_status(), (true, Some(42)));
        assert!(control.try_activate_live_for_listener(7).is_none());
        assert_eq!(control.live_status(), (true, Some(42)));

        drop(live);
        assert_eq!(control.live_status(), (false, None));

        let unlabelled_live = control.try_activate_live().unwrap();
        assert_eq!(control.live_status(), (true, None));
        drop(unlabelled_live);
        assert_eq!(control.live_status(), (false, None));
    }

    #[test]
    fn shutdown_remains_effective_across_repeated_playback_checks() {
        let control = PlaybackControl::default();
        let _live = control.try_activate_live().unwrap();
        control.request_shutdown();
        assert!(matches!(
            control.begin_navigation(),
            Err(NavigationBlocked::Busy)
        ));

        for _ in 0..3 {
            assert!(
                crate::playout::check_playback_control(&control)
                    .unwrap_err()
                    .is::<crate::playout::PlaybackRestart>()
            );
        }
    }

    #[test]
    fn live_blocks_navigation_but_not_stop_or_restart() {
        let control = PlaybackControl::default();
        let live = control.try_activate_live().unwrap();
        assert!(control.live_active());
        assert!(matches!(
            control.begin_navigation(),
            Err(NavigationBlocked::Live)
        ));
        control.skip_current();
        control.restart_playout();
        assert!(control.take_skip_current());
        assert!(control.take_restart());
        assert!(!control.take_navigation());
        drop(live);
        assert!(!control.live_active());
        assert!(
            !control.take_navigation(),
            "ignored navigation must not be deferred"
        );
        assert!(control.begin_navigation().is_ok());
    }

    #[test]
    fn live_waits_for_navigation_to_commit_and_be_consumed() {
        let control = PlaybackControl::default();
        let navigation = control.begin_navigation().unwrap();
        assert!(control.try_activate_live().is_none());
        assert!(!control.take_navigation());
        navigation.commit();
        assert!(control.try_activate_live().is_none());
        assert!(control.take_navigation());
        assert!(
            !control.take_skip_current(),
            "navigation is a separate signal"
        );
        assert!(control.try_activate_live().is_some());
    }

    #[test]
    fn cancelled_navigation_releases_live_without_skipping() {
        let control = PlaybackControl::default();
        drop(control.begin_navigation().unwrap());
        assert!(!control.take_navigation());
        assert!(control.try_activate_live().is_some());
    }

    #[test]
    fn simultaneous_navigation_and_live_takeover_are_mutually_exclusive() {
        let control = PlaybackControl::default();
        let barrier = Arc::new(Barrier::new(2));
        let worker_control = control.clone();
        let worker_barrier = barrier.clone();
        let worker = std::thread::spawn(move || {
            worker_barrier.wait();
            let live = worker_control.try_activate_live();
            worker_barrier.wait();
            live
        });
        barrier.wait();
        let navigation = control.begin_navigation();
        barrier.wait();
        let live = worker.join().unwrap();
        assert_ne!(navigation.is_ok(), live.is_some());
    }
}
