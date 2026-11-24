use std::{fmt, str::FromStr, sync::atomic::Ordering};

use log::*;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};
use sqlx::{Pool, Sqlite};

use crate::{
    db::{handles, models::TextPreset},
    player::{
        controller::ChannelManager,
        utils::{get_delta, get_media_map},
    },
    utils::{
        config::{PlayoutConfig, ProcessMode},
        errors::ServiceError,
        text::text_config,
    },
};

#[derive(Debug, Deserialize, Serialize, Clone)]
pub struct ControlParams {
    pub control: PlayerCtl,
}

#[derive(Debug, Default, Serialize, Deserialize, Clone, Eq, PartialEq)]
#[serde(rename_all = "snake_case")]
pub enum ProcessCtl {
    #[default]
    Status,
    Start,
    Stop,
    Restart,
}

impl FromStr for ProcessCtl {
    type Err = String;

    fn from_str(input: &str) -> Result<Self, Self::Err> {
        match input.to_lowercase().as_str() {
            "status" => Ok(Self::Status),
            "start" => Ok(Self::Start),
            "stop" => Ok(Self::Stop),
            "restart" => Ok(Self::Restart),
            _ => Err(format!("Command '{input}' not found!")),
        }
    }
}

impl fmt::Display for ProcessCtl {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        match *self {
            Self::Status => write!(f, "status"),
            Self::Start => write!(f, "start"),
            Self::Stop => write!(f, "stop"),
            Self::Restart => write!(f, "restart"),
        }
    }
}

#[derive(Debug, Default, Serialize, Deserialize, Clone, Eq, PartialEq)]
#[serde(rename_all = "snake_case")]
pub enum PlayerCtl {
    Back,
    Next,
    #[default]
    Reset,
}

impl FromStr for PlayerCtl {
    type Err = String;

    fn from_str(input: &str) -> Result<Self, Self::Err> {
        match input.to_lowercase().as_str() {
            "back" => Ok(Self::Back),
            "next" => Ok(Self::Next),
            "reset" => Ok(Self::Reset),
            _ => Err(format!("Command '{input}' not found!")),
        }
    }
}

impl fmt::Display for PlayerCtl {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        match *self {
            Self::Back => write!(f, "back"),
            Self::Next => write!(f, "next"),
            Self::Reset => write!(f, "reset"),
        }
    }
}

#[derive(Debug, Deserialize, Serialize, Clone)]
pub struct Process {
    pub command: ProcessCtl,
}

pub async fn send_message(
    manager: ChannelManager,
    message: TextPreset,
) -> Result<Map<String, Value>, ServiceError> {
    let mut data_map = Map::new();

    let text = (!message.text.trim().is_empty()).then(|| message.text.clone());
    if text.is_none() && !message.use_filename {
        manager.text_overlay.clear();
        data_map.insert("message".to_string(), json!("text overlay cleared"));
        return Ok(data_map);
    }

    manager
        .text_overlay
        .set(Some(text_config(&message, text, message.use_filename)));
    data_map.insert("message".to_string(), json!("text overlay updated"));
    Ok(data_map)
}

pub async fn control_state(
    conn: &Pool<Sqlite>,
    manager: &ChannelManager,
    command: &PlayerCtl,
) -> Result<Map<String, Value>, ServiceError> {
    // Keep the asynchronous manager lock until navigation is committed: a new
    // engine must not replace this control while playlist/DB updates are pending.
    // The engine's reservation also excludes live activation within this run.
    let playback_control = manager.playback_control.lock().await;
    let navigation = match playback_control.begin_navigation() {
        Ok(navigation) => navigation,
        Err(ff_engine::NavigationBlocked::Live) => {
            return Ok(Map::from_iter([
                ("operation".to_string(), json!("ignored")),
                ("reason".to_string(), json!("live_ingest_active")),
            ]));
        }
        Err(ff_engine::NavigationBlocked::Busy) => {
            return Err(ServiceError::Conflict(
                "A navigation command is already being processed".to_string(),
            ));
        }
    };
    let config = manager.config.read().await.clone();

    if config.processing.mode == ProcessMode::Rundown {
        return control_rundown_state(conn, &config, command, navigation).await;
    }

    let id = config.general.channel_id;
    let current_date = manager.current_date.lock().await.clone();
    let current_list = manager.current_list.lock().await.clone();
    let index = manager.current_index.load(Ordering::SeqCst);
    let mut data_map = Map::new();
    let mut shift = 0.0;
    let mut previous_index = None;

    match command {
        PlayerCtl::Back => {
            if index > 1 && current_list.len() > 1 {
                let media = current_list[index - 2].clone();
                (shift, _) = get_delta(&config, &media.begin.unwrap_or(0.0));

                info!(channel = id; "Move to last clip");

                previous_index = Some(index - 2);

                data_map.insert("operation".to_string(), json!("move_to_last"));
                data_map.insert("shifted_seconds".to_string(), json!(shift));
                data_map.insert("media".to_string(), get_media_map(media));
            }
        }

        PlayerCtl::Next => {
            if index < current_list.len() {
                let media = current_list[index].clone();
                (shift, _) = get_delta(&config, &media.begin.unwrap_or(0.0));

                info!(channel = id; "Move to next clip");

                data_map.insert("operation".to_string(), json!("move_to_next"));
                data_map.insert("shifted_seconds".to_string(), json!(shift));
                data_map.insert("media".to_string(), get_media_map(media));
            }
        }

        PlayerCtl::Reset => {
            info!(channel = id; "Reset playout to original state");

            data_map.insert("operation".to_string(), json!("reset_playout_state"));
        }
    }

    handles::update_stat(conn, id, &Some(current_date), shift).await?;
    manager.channel.lock().await.time_shift = shift;
    if let Some(index) = previous_index {
        manager.current_index.store(index, Ordering::SeqCst);
    }
    if *command == PlayerCtl::Reset {
        manager.list_init.store(true, Ordering::SeqCst);
    }
    navigation.commit();
    drop(playback_control);

    Ok(data_map)
}

/// Rundown mode navigation: translate the transport commands into moves of the
/// persisted queue cursor. A committed navigation interrupts the current clip;
/// the takeover flag makes the iterator serve the new head from its beginning
/// and anchor the cursor at the real start. A command that cannot move the
/// cursor (no head, no previous or following item) releases the navigation
/// without committing, so the queue is never drained by a stale skip.
async fn control_rundown_state(
    conn: &Pool<Sqlite>,
    config: &PlayoutConfig,
    command: &PlayerCtl,
    navigation: ff_engine::PlaylistNavigation,
) -> Result<Map<String, Value>, ServiceError> {
    let id = config.general.channel_id;
    let state = handles::select_rundown_state(conn, id).await;
    let head_position = match state.head_item_id {
        Some(head_id) => handles::select_rundown_item_position(conn, id, head_id).await?,
        None => None,
    };

    let mut data_map = Map::new();

    match command {
        PlayerCtl::Back => {
            if let Some(position) = head_position {
                let previous = handles::select_rundown_items(conn, id, None)
                    .await?
                    .into_iter()
                    .rev()
                    .find(|item| item.position < position);

                if let Some(item) = previous {
                    handles::set_rundown_head(conn, id, Some(item.id), epoch_now(), false, true)
                        .await?;
                    data_map.insert("operation".to_string(), json!("move_to_last"));
                }
            }
        }

        PlayerCtl::Next => {
            if let Some(position) = head_position {
                let next = handles::select_rundown_items(conn, id, Some(position + 1))
                    .await?
                    .into_iter()
                    .next();

                if let Some(item) = next {
                    handles::set_rundown_head(conn, id, Some(item.id), epoch_now(), false, true)
                        .await?;
                    data_map.insert("operation".to_string(), json!("move_to_next"));
                }
            }
        }

        PlayerCtl::Reset => {
            if let Some(head_id) = state.head_item_id {
                handles::set_rundown_head(conn, id, Some(head_id), epoch_now(), false, true)
                    .await?;
                data_map.insert("operation".to_string(), json!("reset_playout_state"));
            }
        }
    }

    if !data_map.is_empty() {
        navigation.commit();
    }

    Ok(data_map)
}

fn epoch_now() -> f64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs_f64()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        db::models::Channel,
        player::utils::{Media, get_data_map},
        utils::{
            config::{LiveInput, PlayoutConfig},
            system::SystemStat,
        },
    };

    async fn manager() -> ChannelManager {
        let pool = sqlx::sqlite::SqlitePoolOptions::new()
            .max_connections(1)
            .connect("sqlite::memory:")
            .await
            .unwrap();
        sqlx::query(
            "CREATE TABLE channels (id INTEGER PRIMARY KEY, last_date TEXT, time_shift REAL)",
        )
        .execute(&pool)
        .await
        .unwrap();
        sqlx::query("INSERT INTO channels VALUES (1, '2026-09-08', 42.0)")
            .execute(&pool)
            .await
            .unwrap();
        // Any attempted write is a failure, even if values happen to match.
        sqlx::query("CREATE TRIGGER reject_stat_update BEFORE UPDATE ON channels BEGIN SELECT RAISE(ABORT, 'unexpected status write'); END")
            .execute(&pool).await.unwrap();
        let mut config = PlayoutConfig::default();
        config.general.channel_id = 1;
        config.playlist.start_sec = Some(0.0);
        let manager = ChannelManager::new(
            pool,
            Channel {
                id: 1,
                time_shift: 42.0,
                ..Channel::default()
            },
            config,
            tokio_util::sync::CancellationToken::new(),
            SystemStat::default(),
        )
        .await
        .unwrap();
        manager.current_index.store(2, Ordering::SeqCst);
        manager.list_init.store(false, Ordering::SeqCst);
        *manager.current_date.lock().await = "2026-09-08".into();
        *manager.current_list.lock().await = vec![Media::default(); 3];
        manager
    }

    async fn rundown_manager() -> ChannelManager {
        let pool = sqlx::sqlite::SqlitePoolOptions::new()
            .max_connections(1)
            .connect("sqlite::memory:")
            .await
            .unwrap();
        sqlx::query(
            "CREATE TABLE channels (id INTEGER PRIMARY KEY, last_date TEXT, time_shift REAL)",
        )
        .execute(&pool)
        .await
        .unwrap();
        sqlx::query("INSERT INTO channels VALUES (1, '2026-09-08', 42.0)")
            .execute(&pool)
            .await
            .unwrap();
        // Any attempted write is a failure, even if values happen to match:
        // rundown navigation must not touch the playlist time_shift state.
        sqlx::query("CREATE TRIGGER reject_stat_update BEFORE UPDATE ON channels BEGIN SELECT RAISE(ABORT, 'unexpected status write'); END")
            .execute(&pool).await.unwrap();
        sqlx::query(
            "CREATE TABLE rundown_items (
                id INTEGER PRIMARY KEY AUTOINCREMENT,
                channel_id INTEGER NOT NULL,
                position INTEGER NOT NULL,
                source TEXT NOT NULL,
                seek REAL NOT NULL DEFAULT 0.0,
                out REAL NOT NULL DEFAULT 0.0,
                duration REAL NOT NULL DEFAULT 0.0,
                duration_audio REAL NOT NULL DEFAULT 0.0,
                title TEXT,
                ad INTEGER NOT NULL DEFAULT 0,
                custom_filter TEXT NOT NULL DEFAULT '',
                audio TEXT NOT NULL DEFAULT '',
                created_at INTEGER NOT NULL DEFAULT (unixepoch()),
                updated_at INTEGER
            )",
        )
        .execute(&pool)
        .await
        .unwrap();
        sqlx::query(
            "CREATE TABLE rundown_state (
                channel_id INTEGER PRIMARY KEY,
                head_item_id INTEGER,
                head_start_epoch REAL NOT NULL DEFAULT 0.0,
                drained INTEGER NOT NULL DEFAULT 0,
                takeover INTEGER NOT NULL DEFAULT 0,
                revision INTEGER NOT NULL DEFAULT 0
            )",
        )
        .execute(&pool)
        .await
        .unwrap();
        let mut config = PlayoutConfig::default();
        config.general.channel_id = 1;
        config.playlist.start_sec = Some(0.0);
        config.processing.mode = ProcessMode::Rundown;

        ChannelManager::new(
            pool,
            Channel {
                id: 1,
                time_shift: 42.0,
                ..Channel::default()
            },
            config,
            tokio_util::sync::CancellationToken::new(),
            SystemStat::default(),
        )
        .await
        .unwrap()
    }

    async fn seed_rundown_item(manager: &ChannelManager, position: i64, duration: f64) -> i64 {
        let id: i64 = sqlx::query_scalar(
            "INSERT INTO rundown_items (channel_id, position, source, out, duration)
            VALUES (1, $1, 'clip.mp4', $2, $2) RETURNING id",
        )
        .bind(position)
        .bind(duration)
        .fetch_one(&manager.db_pool)
        .await
        .unwrap();

        id
    }

    #[tokio::test]
    async fn rundown_back_moves_head_to_the_previous_item() {
        let manager = rundown_manager().await;
        seed_rundown_item(&manager, 0, 30.0).await;
        let b = seed_rundown_item(&manager, 1, 30.0).await;
        let c = seed_rundown_item(&manager, 2, 30.0).await;
        handles::set_rundown_head(&manager.db_pool, 1, Some(c), 100.0, false, false)
            .await
            .unwrap();

        let response = control_state(&manager.db_pool, &manager, &PlayerCtl::Back)
            .await
            .unwrap();

        assert_eq!(response["operation"], "move_to_last");
        let state = handles::select_rundown_state(&manager.db_pool, 1).await;
        assert_eq!(state.head_item_id, Some(b));
        assert!(state.takeover);
        assert!(!state.drained);
    }

    #[tokio::test]
    async fn rundown_back_on_the_first_item_does_not_interrupt() {
        let manager = rundown_manager().await;
        let a = seed_rundown_item(&manager, 0, 30.0).await;
        let _b = seed_rundown_item(&manager, 1, 30.0).await;
        handles::set_rundown_head(&manager.db_pool, 1, Some(a), 100.0, false, false)
            .await
            .unwrap();

        let response = control_state(&manager.db_pool, &manager, &PlayerCtl::Back)
            .await
            .unwrap();

        assert!(response.get("operation").is_none());
        let state = handles::select_rundown_state(&manager.db_pool, 1).await;
        assert_eq!(state.head_item_id, Some(a));
        assert_eq!(state.head_start_epoch, 100.0);
        assert_eq!(state.revision, 1);
        assert!(
            manager
                .playback_control
                .lock()
                .await
                .try_activate_live()
                .is_some(),
            "a command that cannot move the cursor must not skip the current clip"
        );
    }

    #[tokio::test]
    async fn rundown_next_moves_head_to_the_following_item() {
        let manager = rundown_manager().await;
        let a = seed_rundown_item(&manager, 0, 30.0).await;
        let b = seed_rundown_item(&manager, 1, 30.0).await;
        handles::set_rundown_head(&manager.db_pool, 1, Some(a), 100.0, false, false)
            .await
            .unwrap();

        let response = control_state(&manager.db_pool, &manager, &PlayerCtl::Next)
            .await
            .unwrap();

        assert_eq!(response["operation"], "move_to_next");
        let state = handles::select_rundown_state(&manager.db_pool, 1).await;
        assert_eq!(state.head_item_id, Some(b));
        assert!(state.takeover);
    }

    #[tokio::test]
    async fn rundown_next_on_the_last_item_does_not_drain_the_queue() {
        let manager = rundown_manager().await;
        seed_rundown_item(&manager, 0, 30.0).await;
        let c = seed_rundown_item(&manager, 2, 30.0).await;
        handles::set_rundown_head(&manager.db_pool, 1, Some(c), 100.0, false, false)
            .await
            .unwrap();

        let response = control_state(&manager.db_pool, &manager, &PlayerCtl::Next)
            .await
            .unwrap();

        assert!(response.get("operation").is_none());
        let state = handles::select_rundown_state(&manager.db_pool, 1).await;
        assert_eq!(state.head_item_id, Some(c));
        assert!(!state.drained);
        assert!(
            manager
                .playback_control
                .lock()
                .await
                .try_activate_live()
                .is_some(),
            "the last item must not be skipped into the filler"
        );
    }

    #[tokio::test]
    async fn rundown_reset_restarts_the_current_item_from_a_drained_cursor() {
        let manager = rundown_manager().await;
        let c = seed_rundown_item(&manager, 2, 30.0).await;
        handles::set_rundown_head(&manager.db_pool, 1, Some(c), 100.0, true, false)
            .await
            .unwrap();

        let response = control_state(&manager.db_pool, &manager, &PlayerCtl::Reset)
            .await
            .unwrap();

        assert_eq!(response["operation"], "reset_playout_state");
        let state = handles::select_rundown_state(&manager.db_pool, 1).await;
        assert_eq!(state.head_item_id, Some(c));
        assert!(state.takeover);
        assert!(!state.drained);
    }

    #[tokio::test]
    async fn rundown_commands_without_a_head_do_not_interrupt() {
        let manager = rundown_manager().await;

        for command in [PlayerCtl::Back, PlayerCtl::Next, PlayerCtl::Reset] {
            let response = control_state(&manager.db_pool, &manager, &command)
                .await
                .unwrap();

            assert!(response.get("operation").is_none());
            assert!(
                manager
                    .playback_control
                    .lock()
                    .await
                    .try_activate_live()
                    .is_some(),
                "no head means no cursor move and no skip"
            );
        }

        let state = handles::select_rundown_state(&manager.db_pool, 1).await;
        assert_eq!(state.head_item_id, None);
    }

    #[tokio::test]
    async fn engine_control_replacement_waits_for_navigation_commit() {
        use std::{
            future::{Future, poll_fn},
            task::Poll,
        };
        let manager = manager().await;
        sqlx::query("DROP TRIGGER reject_stat_update")
            .execute(&manager.db_pool)
            .await
            .unwrap();
        // Pause navigation after it has reserved the current control but before
        // reading configuration or writing any state.
        let config = manager.config.write().await;
        let mut navigation = Box::pin(control_state(&manager.db_pool, &manager, &PlayerCtl::Reset));
        poll_fn(|cx| {
            assert!(navigation.as_mut().poll(cx).is_pending());
            Poll::Ready(())
        })
        .await;
        let mut replacement = Box::pin(manager.playback_control.lock());
        poll_fn(|cx| {
            assert!(
                replacement.as_mut().poll(cx).is_pending(),
                "new engine must wait for navigation"
            );
            Poll::Ready(())
        })
        .await;
        drop(config);
        assert_eq!(
            navigation.await.unwrap()["operation"],
            "reset_playout_state"
        );
        let mut current = replacement.await;
        assert_eq!(manager.channel.lock().await.time_shift, 0.0);
        *current = ff_engine::PlaybackControl::default();
        let live = current.try_activate_live().unwrap();
        drop(current);
        let response = control_state(&manager.db_pool, &manager, &PlayerCtl::Back)
            .await
            .unwrap();
        assert_eq!(response["reason"], "live_ingest_active");
        drop(live);
    }

    #[tokio::test]
    async fn cancelled_navigation_releases_engine_replacement_lock() {
        use std::{
            future::{Future, poll_fn},
            task::Poll,
        };
        let manager = manager().await;
        let config = manager.config.write().await;
        let mut navigation = Box::pin(control_state(&manager.db_pool, &manager, &PlayerCtl::Reset));
        poll_fn(|cx| {
            assert!(navigation.as_mut().poll(cx).is_pending());
            Poll::Ready(())
        })
        .await;
        drop(navigation);
        drop(config);
        let current = manager.playback_control.try_lock().unwrap();
        assert!(current.try_activate_live().is_some());
        assert_eq!(manager.channel.lock().await.time_shift, 42.0);
    }

    #[tokio::test]
    async fn live_navigation_is_ignored_without_memory_or_database_changes() {
        let manager = manager().await;
        let mut running = manager.config.read().await.clone();
        running.ingest.listeners.push(LiveInput {
            id: 17,
            enabled: true,
            name: "On air".to_string(),
            backend: "rtmp".to_string(),
            ..LiveInput::default()
        });
        let _running_config = manager.track_running_config(running);
        let control = manager.playback_control.lock().await.clone();
        let live = control.try_activate_live_for_listener(17).unwrap();
        for command in [PlayerCtl::Back, PlayerCtl::Next, PlayerCtl::Reset] {
            let response = control_state(&manager.db_pool, &manager, &command)
                .await
                .unwrap();
            assert_eq!(response["operation"], "ignored");
            assert_eq!(response["reason"], "live_ingest_active");
            assert_eq!(manager.current_index.load(Ordering::SeqCst), 2);
            assert!(!manager.list_init.load(Ordering::SeqCst));
            assert_eq!(manager.channel.lock().await.time_shift, 42.0);
        }
        assert_eq!(get_data_map(&manager).await["ingest"], true);
        assert_eq!(get_data_map(&manager).await["ingest_listener_id"], 17);
        assert_eq!(
            get_data_map(&manager).await["ingest_listener_name"],
            "On air"
        );
        assert_eq!(
            get_data_map(&manager).await["ingest_listener_backend"],
            "rtmp"
        );

        let mut saved = manager.config.read().await.clone();
        saved.ingest.listeners.push(LiveInput {
            id: 17,
            enabled: true,
            name: "Next listener".to_string(),
            backend: "srt".to_string(),
            ..LiveInput::default()
        });
        manager.update_config(saved).await.unwrap();
        assert_eq!(
            get_data_map(&manager).await["ingest_listener_name"],
            "Next listener"
        );
        assert_eq!(
            get_data_map(&manager).await["ingest_listener_backend"],
            "srt"
        );

        drop(live);
        assert_eq!(get_data_map(&manager).await["ingest"], false);
        assert!(get_data_map(&manager).await["ingest_listener_id"].is_null());
        assert!(
            control.try_activate_live().is_some(),
            "ignored commands must not queue navigation"
        );
    }

    #[tokio::test]
    async fn running_config_guard_does_not_clear_a_newer_playout() {
        let manager = manager().await;
        let first = manager.track_running_config(PlayoutConfig::default());
        let mut newer_config = PlayoutConfig::default();
        newer_config.ingest.listeners.push(LiveInput {
            id: 23,
            name: "New listener".to_string(),
            ..LiveInput::default()
        });
        let second = manager.track_running_config(newer_config);

        drop(first);
        assert_eq!(
            manager.running_listener_label(23).unwrap().0,
            "New listener"
        );

        drop(second);
        assert!(manager.running_config().is_none());
    }

    #[tokio::test]
    async fn failed_navigation_write_preserves_memory_and_releases_reservation() {
        let manager = manager().await;
        let control = manager.playback_control.lock().await.clone();
        for command in [PlayerCtl::Back, PlayerCtl::Next, PlayerCtl::Reset] {
            assert!(
                control_state(&manager.db_pool, &manager, &command)
                    .await
                    .is_err()
            );
            assert_eq!(manager.current_index.load(Ordering::SeqCst), 2);
            assert!(!manager.list_init.load(Ordering::SeqCst));
            assert_eq!(manager.channel.lock().await.time_shift, 42.0);
            assert!(control.try_activate_live().is_some());
        }
    }

    #[tokio::test]
    async fn navigation_without_live_still_persists_and_requests_a_clip_change() {
        let manager = manager().await;
        sqlx::query("DROP TRIGGER reject_stat_update")
            .execute(&manager.db_pool)
            .await
            .unwrap();
        let response = control_state(&manager.db_pool, &manager, &PlayerCtl::Reset)
            .await
            .unwrap();
        assert_eq!(response["operation"], "reset_playout_state");
        assert!(manager.list_init.load(Ordering::SeqCst));
        assert_eq!(manager.channel.lock().await.time_shift, 0.0);
        let shift: f64 = sqlx::query_scalar("SELECT time_shift FROM channels WHERE id = 1")
            .fetch_one(&manager.db_pool)
            .await
            .unwrap();
        assert_eq!(shift, 0.0);
        assert!(
            manager
                .playback_control
                .lock()
                .await
                .try_activate_live()
                .is_none(),
            "pending navigation must precede a live takeover"
        );
    }
}
