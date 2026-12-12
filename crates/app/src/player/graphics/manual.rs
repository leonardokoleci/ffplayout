//! Persist desired layer settings independently of transient playback resources.
use std::sync::atomic::Ordering;

use ff_engine::{ClipGraphics, MAX_MANUAL_LAYERS};
use log::{debug, warn};
use serde_json::{Value, json};
use sqlx::types::Json;

mod preparation;
mod runtime;
mod settings;

use crate::{
    db::{handles, models::GraphicLayer},
    player::controller::ChannelManager,
    utils::errors::ServiceError,
};

pub(crate) use runtime::{ManualState, begin_restore, stop_runtime};

/// Swap the content of running manual text layers that use the clip filename.
/// The stored definition is untouched; only the runtime layer is re-prepared.
/// Fill a use-filename text layer with the current clip's filename before
/// validation/preparation, so Take/Start work without a stored text. Explicit
/// or automation-provided content is kept.
pub(super) async fn resolve_filename_text(
    manager: &ChannelManager,
    row: &mut GraphicLayer,
    bare_event: bool,
) {
    let uses_filename = row
        .settings
        .get("text")
        .and_then(|text| text.get("use_filename"))
        .and_then(Value::as_bool)
        == Some(true);
    // A bare-event take (automation) carries its own content, which wins over
    // the clip filename; editor takes always resolve the filename when enabled.
    if !uses_filename || bare_event {
        return;
    }

    let source = manager
        .current_media
        .lock()
        .await
        .as_ref()
        .map(|media| media.source.clone())
        .unwrap_or_default();
    let content = super::filename_text(
        &source,
        row.settings
            .get("text")
            .and_then(|text| text.get("filename_regex"))
            .and_then(Value::as_str),
    );
    if content.trim().is_empty() {
        return;
    }

    if let Some(text) = row
        .settings
        .as_object_mut()
        .and_then(|object| object.get_mut("text"))
        .and_then(Value::as_object_mut)
    {
        text.insert("text".to_string(), Value::String(content));
    }
}

pub(crate) async fn update_filename_text(manager: &ChannelManager, source: &str) {
    let Ok((_, rows)) = handles::select_graphic_layers(&manager.db_pool, manager.id).await else {
        return;
    };

    for row in rows {
        let settings = row.settings.as_object();
        let is_text_layer = settings.is_some_and(|settings| {
            settings
                .get("source")
                .and_then(Value::as_str)
                .is_some_and(|source| source.to_ascii_lowercase().starts_with("text://"))
        });
        let uses_filename = settings
            .and_then(|settings| settings.get("text"))
            .and_then(|text| text.get("use_filename"))
            .and_then(Value::as_bool)
            == Some(true);

        if !row.running {
            debug!(channel = manager.id;
                "Clip filename layer {} skipped: not running",
                row.layer_id
            );
            continue;
        }
        if !is_text_layer || !uses_filename {
            debug!(channel = manager.id;
                "Clip filename layer {} skipped: not a use-filename text layer",
                row.layer_id
            );
            continue;
        }
        let settings = settings.expect("text layer checked above");

        let content = super::filename_text(
            source,
            settings
                .get("text")
                .and_then(|text| text.get("filename_regex"))
                .and_then(Value::as_str),
        );
        if content.trim().is_empty() {
            continue;
        }

        // The runtime still shows the same content; skip re-preparation.
        if manager
            .manual_state
            .loaded_text(row.layer_id)
            .is_some_and(|current| current == content)
        {
            debug!(channel = manager.id;
                "Clip filename layer {} unchanged: {content:?}",
                row.layer_id
            );
            continue;
        }

        let mut updated = row.clone();
        if let Some(text) = updated
            .settings
            .as_object_mut()
            .and_then(|object| object.get_mut("text"))
            .and_then(Value::as_object_mut)
        {
            text.insert("text".to_string(), Value::String(content.clone()));
        }

        let _operation = manager.manual_state.operations.lock().await;
        let root = manager.storage.root.read().await.clone();
        if let Err(error) = settings::validate(&updated.settings, &root) {
            manager.manual_state.set_error(
                row.layer_id,
                &ServiceError::BadRequest(format!("Invalid graphic settings: {error:#}")),
            );
            continue;
        }

        match preparation::prepare(manager, updated.settings.0.clone()).await {
            Ok(prepared) => {
                if let Err(error) = runtime::activate(manager, &updated, Some(prepared)) {
                    warn!(channel = manager.id; "Clip filename text layer {} failed: {error}", row.layer_id);
                    manager.manual_state.set_error(row.layer_id, &error);
                } else {
                    debug!(channel = manager.id; "Clip filename text layer {} updated: {content:?}", row.layer_id);
                }
            }
            Err(error) => {
                warn!(channel = manager.id; "Clip filename text layer {} failed: {error}", row.layer_id);
                manager.manual_state.set_error(row.layer_id, &error);
            }
        }
    }
}

pub(crate) async fn status(manager: &ChannelManager) -> Result<Value, ServiceError> {
    let config = match manager.running_config() {
        Some(config) => (*config).clone(),
        None => manager.config.read().await.clone(),
    };
    let canvas = config
        .program
        .as_ref()
        .map_or((config.output.width, config.output.height), |program| {
            (program.width, program.height)
        });
    let (revision, rows) = handles::select_graphic_layers(&manager.db_pool, manager.id).await?;
    let (_, live) = manager.manual_graphics.status();
    let layers: Vec<_> = rows
        .into_iter()
        .map(|row| {
            let active = live
                .iter()
                .any(|layer| layer.id == row.layer_id as u64 && layer.active);

            json!({
                "layer": row.layer_id,
                "name": row.name,
                "settings": row.settings,
                "running": row.running,
                "visible": row.visible,
                "active": active,
                "position": row.settings.get("position").cloned().unwrap_or(json!([0,0])),
                "opacity": row.settings.get("opacity").cloned().unwrap_or(json!(1.0)),
                "z_index": row.settings.get("z_index").cloned().unwrap_or(json!(0)),
                "error": manager.manual_state.error(row.layer_id),
            })
        })
        .collect();

    Ok(json!({
        "revision": revision,
        "running": manager.is_alive.load(Ordering::SeqCst),
        "canvas": canvas,
        "layers": layers,
    }))
}

pub(crate) async fn command(
    manager: ChannelManager,
    expected: u64,
    data: Value,
) -> Result<u64, ServiceError> {
    command_inner(manager, Some(expected), data).await
}

pub(crate) async fn command_current(
    manager: ChannelManager,
    data: Value,
) -> Result<u64, ServiceError> {
    command_inner(manager, None, data).await
}

async fn command_inner(
    manager: ChannelManager,
    expected: Option<u64>,
    data: Value,
) -> Result<u64, ServiceError> {
    // Serialize DB state changes and runtime handoff, never frame rendering.
    let _operation = manager.manual_state.operations.lock().await;
    let (revision, mut rows) = handles::select_graphic_layers(&manager.db_pool, manager.id).await?;

    if expected.is_some_and(|expected| u64::try_from(revision).ok() != Some(expected)) {
        return Err(ServiceError::Conflict(
            "Graphics revision changed; refresh before retrying".into(),
        ));
    }

    let action = data
        .get("action")
        .and_then(Value::as_str)
        .ok_or_else(|| ServiceError::BadRequest("Missing action".into()))?;

    if action == "clear_all" {
        let revision = persist(&manager, revision, &[]).await?;
        manager.manual_graphics.clear();
        manager.manual_state.forget(None);

        return Ok(revision);
    }

    if action == "load" {
        let layers = data
            .get("layers")
            .and_then(Value::as_array)
            .ok_or_else(|| ServiceError::BadRequest("Missing template layers".into()))?;
        let mut rows = template_rows(layers)?;
        let root = manager.storage.root.read().await.clone();

        for row in &mut rows {
            resolve_filename_text(&manager, row, false).await;
            settings::validate(&row.settings, &root).map_err(|error| {
                ServiceError::BadRequest(format!("Invalid graphic settings: {error:#}"))
            })?;
        }

        let alive = manager.is_alive.load(Ordering::SeqCst);
        let epoch = manager.manual_state.epoch.load(Ordering::Acquire);
        let mut prepared = Vec::with_capacity(rows.len());

        if alive {
            for row in &rows {
                if row.running {
                    prepared.push(Some(
                        preparation::prepare(&manager, row.settings.0.clone()).await?,
                    ));
                } else {
                    prepared.push(None);
                }
            }

            if !manager.is_alive.load(Ordering::SeqCst)
                || manager.manual_state.epoch.load(Ordering::Acquire) != epoch
            {
                return Err(ServiceError::Conflict(
                    "Channel stopped during graphics preparation".into(),
                ));
            }
        }

        let revision = persist(&manager, revision, &rows).await?;
        manager.manual_graphics.clear();
        manager.manual_state.forget(None);

        if alive {
            for (row, prepared) in rows.iter().zip(prepared) {
                if !row.running {
                    continue;
                }

                if let Err(error) = runtime::activate(&manager, row, prepared) {
                    manager.manual_state.set_error(row.layer_id, &error);

                    return Err(error);
                }
            }
        }

        return Ok(revision);
    }

    let id = data
        .get("layer")
        .and_then(Value::as_i64)
        .filter(|id| (0..=9_007_199_254_740_991).contains(id))
        .ok_or_else(|| ServiceError::BadRequest("Invalid or missing layer ID".into()))?;
    let index = rows.iter().position(|row| row.layer_id == id);
    let already_started = action == "start"
        && index.is_some_and(|index| rows[index].running)
        && is_running(&manager, id);

    if action == "reload" {
        let index = index.ok_or_else(|| ServiceError::NotFound("Unknown graphic layer".into()))?;
        let row = rows[index].clone();
        if !has_runtime(&manager, id) {
            return Err(ServiceError::Conflict("Graphic layer is not loaded".into()));
        }
        runtime::change(&manager, &row, "reload")?;

        return Ok(revision as u64);
    }

    if action == "clear" {
        let index = index.ok_or_else(|| ServiceError::NotFound("Unknown graphic layer".into()))?;
        let row = rows.remove(index);
        let revision = persist(&manager, revision, &rows).await?;

        if has_runtime(&manager, id) {
            runtime::change(&manager, &row, "clear")?;
        }

        manager.manual_state.forget(Some(id));

        return Ok(revision);
    }

    let mut row = match index {
        Some(index) => rows[index].clone(),
        None if action == "take" || action == "save" => {
            if rows.len() >= MAX_MANUAL_LAYERS {
                return Err(ServiceError::Conflict(format!(
                    "Manual layer limit exceeded ({MAX_MANUAL_LAYERS})"
                )));
            }

            GraphicLayer {
                layer_id: id,
                name: String::new(),
                settings: Json(json!({})),
                running: false,
                visible: true,
            }
        }
        None => return Err(ServiceError::NotFound("Unknown graphic layer".into())),
    };
    configure_row(&mut row, action, &data)?;
    resolve_filename_text(&manager, &mut row, data.get("settings").is_none()).await;

    if action != "stop" && !(action == "visibility" && !row.visible) {
        let root = manager.storage.root.read().await.clone();
        settings::validate(&row.settings, &root).map_err(|error| {
            ServiceError::BadRequest(format!("Invalid graphic settings: {error:#}"))
        })?;
    }

    if already_started {
        return Ok(revision as u64);
    }

    let alive = manager.is_alive.load(Ordering::SeqCst);

    if action == "take" && !alive {
        return Err(ServiceError::Conflict(
            "Channel is not running; save settings first".into(),
        ));
    }

    let epoch = manager.manual_state.epoch.load(Ordering::Acquire);
    let resume = action == "start" && alive && is_running(&manager, id);
    let activate = !resume
        && alive
        && (matches!(action, "take" | "start")
            || (action != "visibility" && row.running && !has_runtime(&manager, id)));
    let prepared = if activate
        && (action == "take" || !manager.manual_state.loaded(&row) || !has_runtime(&manager, id))
    {
        Some(preparation::prepare(&manager, row.settings.0.clone()).await?)
    } else {
        None
    };

    if activate
        && (!manager.is_alive.load(Ordering::SeqCst)
            || manager.manual_state.epoch.load(Ordering::Acquire) != epoch)
    {
        return Err(ServiceError::Conflict(
            "Channel stopped during graphics preparation".into(),
        ));
    }

    if let Some(index) = index {
        rows[index] = row.clone();
    } else {
        rows.push(row.clone());
    }

    let revision = persist(&manager, revision, &rows).await?;
    let applied = apply(&manager, &row, action, activate, prepared);

    if let Err(error) = applied {
        manager.manual_state.set_error(id, &error);
        return Err(error);
    }

    Ok(revision)
}

/// Template layers become a fresh numbered layer set. The stored z-order is
/// normalized to the array order, which the editor sends top layer first.
/// Runtime state is preserved when present so templates can restore stopped or
/// hidden layers; older templates default to visible and requested-running.
fn template_rows(layers: &[Value]) -> Result<Vec<GraphicLayer>, ServiceError> {
    if layers.is_empty() {
        return Err(ServiceError::BadRequest(
            "Select at least one layer for the template".into(),
        ));
    }
    if layers.len() > MAX_MANUAL_LAYERS {
        return Err(ServiceError::Conflict(format!(
            "Manual layer limit exceeded ({MAX_MANUAL_LAYERS})"
        )));
    }

    let top = layers.len() as i64 - 1;

    layers
        .iter()
        .enumerate()
        .map(|(index, layer)| {
            let layer_id = index as i64 + 1;
            let mut settings = layer
                .get("settings")
                .filter(|settings| settings.is_object())
                .cloned()
                .unwrap_or_else(|| layer.clone());
            let object = settings.as_object_mut().ok_or_else(|| {
                ServiceError::BadRequest("Template layer settings must be objects".into())
            })?;
            let name = layer
                .get("name")
                .and_then(Value::as_str)
                .unwrap_or_default();

            if name.chars().count() > 200 {
                return Err(ServiceError::BadRequest("Invalid graphic name".into()));
            }

            let running = layer
                .get("running")
                .and_then(Value::as_bool)
                .unwrap_or(true);
            let visible = layer
                .get("visible")
                .and_then(Value::as_bool)
                .unwrap_or(true);

            object.insert("action".into(), json!("take"));
            object.insert("at".into(), json!(0));
            object.insert("layer".into(), json!(layer_id));
            object.insert("z_index".into(), json!(top - index as i64));

            Ok(GraphicLayer {
                layer_id,
                name: name.to_string(),
                settings: Json(settings),
                running,
                visible,
            })
        })
        .collect()
}

async fn persist(
    manager: &ChannelManager,
    revision: i64,
    rows: &[GraphicLayer],
) -> Result<u64, ServiceError> {
    handles::store_graphic_layers(&manager.db_pool, manager.id, revision, rows)
        .await
        .map(|revision| revision as u64)
        .map_err(|error| ServiceError::Conflict(format!("Could not save graphic layers: {error}")))
}

/// A bare-event take (automation or control command) must not redefine an
/// existing text layer: keep the stored positioning and styling and swap only
/// the text content. New layers and explicit editor takes keep the payload.
fn merge_text_take(row: &GraphicLayer, bare_event: bool, incoming: Value) -> Value {
    let content = incoming
        .get("text")
        .and_then(|text| text.get("text"))
        .cloned();
    let stored_is_text_layer = row.settings.as_object().is_some_and(|settings| {
        settings
            .get("source")
            .and_then(Value::as_str)
            .is_some_and(|source| source.to_ascii_lowercase().starts_with("text://"))
    });

    if bare_event
        && let (Some(content), Some(object)) = (
            content,
            row.settings
                .as_object()
                .filter(|settings| !settings.is_empty() && stored_is_text_layer),
        )
        && object.get("text").and_then(Value::as_object).is_some()
    {
        let mut merged = row.settings.clone();
        if let Some(text) = merged
            .as_object_mut()
            .and_then(|object| object.get_mut("text"))
            .and_then(Value::as_object_mut)
        {
            text.insert("text".to_string(), content);
        }

        return merged.0;
    }

    incoming
}

fn configure_row(row: &mut GraphicLayer, action: &str, data: &Value) -> Result<(), ServiceError> {
    match action {
        "take" | "save" => {
            let bare_event = data.get("settings").is_none();
            let incoming = data
                .get("settings")
                .cloned()
                .unwrap_or_else(|| data.clone());
            let settings = merge_text_take(row, bare_event, incoming);
            row.settings = Json(settings);
            let object = row.settings.as_object_mut().ok_or_else(|| {
                ServiceError::BadRequest("Graphic settings must be an object".into())
            })?;
            if data.get("settings").is_none() {
                object.remove("revision");
                object.remove("name");
            }

            object.insert("action".into(), json!("take"));
            object.insert("at".into(), json!(0));
            object.insert("layer".into(), json!(row.layer_id));

            if let Some(name) = data.get("name") {
                row.name = name
                    .as_str()
                    .filter(|name| name.chars().count() <= 200)
                    .ok_or_else(|| ServiceError::BadRequest("Invalid graphic name".into()))?
                    .to_string();
            }

            if action == "take" {
                row.running = true;
                row.visible = true;
            }
        }
        "start" => {
            row.running = true;
            row.visible = true;
        }
        "stop" => row.running = false,
        "visibility" => {
            row.visible = data
                .get("visible")
                .and_then(Value::as_bool)
                .ok_or_else(|| ServiceError::BadRequest("Missing visibility".into()))?;
        }
        "update" => {
            for key in [
                "position",
                "opacity",
                "z_index",
                "fade_in",
                "fade_out",
                "animation",
            ] {
                if let Some(value) = data.get(key) {
                    row.settings[key] = value.clone();
                }
            }
        }
        _ => return Err(ServiceError::BadRequest("Unknown graphics action".into())),
    }

    Ok(())
}

fn has_runtime(manager: &ChannelManager, id: i64) -> bool {
    manager
        .manual_graphics
        .status()
        .1
        .iter()
        .any(|layer| layer.id == id as u64)
}

fn is_running(manager: &ChannelManager, id: i64) -> bool {
    manager
        .manual_graphics
        .status()
        .1
        .iter()
        .any(|layer| layer.id == id as u64 && layer.running)
}

fn apply(
    manager: &ChannelManager,
    row: &GraphicLayer,
    action: &str,
    activate: bool,
    prepared: Option<ClipGraphics>,
) -> Result<(), ServiceError> {
    if activate {
        return runtime::activate(manager, row, prepared);
    }

    if has_runtime(manager, row.layer_id) && matches!(action, "stop" | "update") {
        runtime::change(manager, row, action)?;

        if action == "update" {
            manager.manual_state.update_layout(row);
        }
    }

    Ok(())
}
