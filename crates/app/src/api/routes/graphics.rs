use axum::{
    Json,
    extract::{Path, State},
    http::{
        StatusCode,
        header::{CONTENT_DISPOSITION, CONTENT_TYPE},
    },
    response::IntoResponse,
};
use protect_axum::authorities::AuthDetails;
use serde::Deserialize;
use serde_json::{Value, json};

use crate::{
    api::{
        routes::{AuthUser, ensure_any_authority},
        state::AppState,
    },
    db::{handles, models::Role},
    player::{
        controller::ChannelManager,
        graphics::{automation, manual},
    },
    utils::{config::GraphicsAutomation, errors::ServiceError},
};

#[derive(Deserialize)]
pub struct GraphicsRequest {
    revision: u64,
    #[serde(flatten)]
    data: Value,
}

async fn channel_manager(
    state: &AppState,
    id: i32,
    user: &AuthUser,
    details: &AuthDetails<Role>,
) -> Result<ChannelManager, ServiceError> {
    ensure_any_authority(
        details,
        &[&Role::GlobalAdmin, &Role::ChannelAdmin, &Role::User],
    )?;
    user.ensure_channel_or_admin(id)?;

    state
        .controller
        .read()
        .await
        .get(id)
        .ok_or_else(|| ServiceError::BadRequest(format!("Channel {id} not found")))
}

pub async fn get_font_families(
    _user: AuthUser,
    details: AuthDetails<Role>,
) -> Result<Json<Vec<String>>, ServiceError> {
    ensure_any_authority(
        &details,
        &[&Role::GlobalAdmin, &Role::ChannelAdmin, &Role::User],
    )?;
    let families = tokio::task::spawn_blocking(ff_engine::available_font_families)
        .await
        .map_err(|_| ServiceError::InternalServerError)?;
    Ok(Json(families))
}

#[derive(Deserialize)]
pub struct TemplateRequest {
    name: String,
    layers: Vec<Value>,
}

fn ensure_template_authority(details: &AuthDetails<Role>) -> Result<(), ServiceError> {
    ensure_any_authority(
        details,
        &[&Role::GlobalAdmin, &Role::ChannelAdmin, &Role::User],
    )
}

pub async fn get_graphics_templates(
    user: AuthUser,
    details: AuthDetails<Role>,
    _state: State<AppState>,
) -> Result<Json<Value>, ServiceError> {
    ensure_template_authority(&details)?;
    let _ = user;
    let templates = handles::select_graphics_templates(&_state.pool).await?;
    Ok(Json(json!(
        templates
            .into_iter()
            .map(|template| {
                json!({
                    "id": template.id,
                    "name": template.name,
                    "created": template.created,
                    "layers": handles::template_layers(&template.settings.0),
                })
            })
            .collect::<Vec<_>>()
    )))
}

pub async fn save_graphics_template(
    user: AuthUser,
    details: AuthDetails<Role>,
    State(state): State<AppState>,
    Json(request): Json<TemplateRequest>,
) -> Result<Json<Value>, ServiceError> {
    ensure_template_authority(&details)?;
    let _ = user;
    let id = handles::upsert_graphics_template(&state.pool, &request.name, &request.layers)
        .await
        .map_err(|error| ServiceError::BadRequest(error.to_string()))?;
    Ok(Json(json!({ "id": id })))
}

pub async fn delete_graphics_template(
    user: AuthUser,
    details: AuthDetails<Role>,
    State(state): State<AppState>,
    Path(id): Path<i32>,
) -> Result<Json<&'static str>, ServiceError> {
    ensure_template_authority(&details)?;
    let _ = user;
    handles::delete_graphics_template(&state.pool, id)
        .await
        .map_err(|error| ServiceError::BadRequest(error.to_string()))?;
    Ok(Json("Success"))
}

/// Download a template as a JSON attachment for backup or sharing.
pub async fn download_graphics_template(
    user: AuthUser,
    details: AuthDetails<Role>,
    State(state): State<AppState>,
    Path(id): Path<i32>,
) -> Result<impl IntoResponse, ServiceError> {
    ensure_template_authority(&details)?;
    let _ = user;
    let templates = handles::select_graphics_templates(&state.pool).await?;
    let template = templates
        .into_iter()
        .find(|template| template.id == id)
        .ok_or_else(|| ServiceError::BadRequest("Unknown graphics template".into()))?;
    let safe_name: String = template
        .name
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '-' || c == '_' {
                c
            } else {
                '_'
            }
        })
        .collect();

    let disposition = format!("attachment; filename=\"{safe_name}.json\"");
    let headers = [
        (CONTENT_TYPE, "application/json".to_string()),
        (CONTENT_DISPOSITION, disposition),
    ];

    Ok((
        StatusCode::OK,
        headers,
        Json(json!({
            "name": template.name,
            "created": template.created,
            "layers": handles::template_layers(&template.settings.0),
        })),
    ))
}

pub async fn graphics_status(
    State(state): State<AppState>,
    Path(id): Path<i32>,
    user: AuthUser,
    details: AuthDetails<Role>,
) -> Result<Json<Value>, ServiceError> {
    let manager = channel_manager(&state, id, &user, &details).await?;

    Ok(Json(manual::status(&manager).await?))
}

#[derive(Deserialize)]
pub struct AutomationPreviewRequest {
    source: String,
    title: Option<String>,
    #[serde(default)]
    ad: bool,
    config: Option<GraphicsAutomation>,
}

pub async fn automation_preview(
    State(state): State<AppState>,
    Path(id): Path<i32>,
    user: AuthUser,
    details: AuthDetails<Role>,
    Json(request): Json<AutomationPreviewRequest>,
) -> Result<Json<Value>, ServiceError> {
    let manager = channel_manager(&state, id, &user, &details).await?;
    let config = manager.config.read().await;
    let submitted = request.config.as_ref();
    let automation_config = submitted.unwrap_or(&config.graphics_automation);

    if submitted.is_some() {
        automation::validate(automation_config).map_err(ServiceError::BadRequest)?;
    }

    let preview = automation::preview(
        automation_config,
        &request.source,
        request.title.as_deref(),
        request.ad,
    );

    Ok(Json(match preview {
        Some(preview) => json!({
            "rule": preview.rule,
            "captures": preview.captures,
            "events": preview.events,
        }),
        None => json!({ "rule": null, "captures": {}, "events": [] }),
    }))
}

pub async fn graphics_command(
    State(state): State<AppState>,
    Path(id): Path<i32>,
    user: AuthUser,
    details: AuthDetails<Role>,
    Json(request): Json<GraphicsRequest>,
) -> Result<Json<Value>, ServiceError> {
    let manager = channel_manager(&state, id, &user, &details).await?;
    let revision = manual::command(manager, request.revision, request.data).await?;

    Ok(Json(json!({"revision": revision})))
}
