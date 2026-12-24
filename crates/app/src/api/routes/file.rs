use std::{env, io};

use axum::{
    Json,
    extract::{Multipart, Path, Query, State},
    http::{HeaderMap, StatusCode, header::AUTHORIZATION},
    response::Response,
};
use protect_axum::authorities::AuthDetails;
use real::RealIp;
use serde::Deserialize;
use tokio::fs;

use crate::{
    api::{
        auth::decode_jwt,
        file_access::{FileAccessData, FileAccessResponse, check_file_access, prune_file_access},
        routes::{AuthUser, FileObj, ImportObj, ensure_any_authority, stream_file},
        state::AppState,
    },
    db::{handles, models::Role},
    file::{
        MoveObject, PathObject, UploadAbortQuery, UploadStatus, UploadStatusQuery, local,
        norm_abs_path,
        selection::{BrowseRequest, Listing, SelectionMediaInfo},
        transfer::{self, TransferKind, TransferSnapshot},
    },
    player::utils::import::import_file,
    utils::errors::ServiceError,
};

#[derive(Debug, Deserialize)]
pub struct FileQuery {
    #[serde(default)]
    access: Option<String>,
}

#[derive(Debug, Deserialize)]
pub struct FileAccessRequest {
    filename: String,
}

/// Request body for probing the durations of several files at once.
#[derive(Debug, Deserialize)]
pub struct MediaInfoBatchRequest {
    #[serde(default)]
    pub sources: Vec<String>,
}

#[derive(Debug, Deserialize)]
pub struct MediaFavoriteRequest {
    path: String,
}

/// Request body for starting a background copy/move/delete job.
#[derive(Debug, Deserialize)]
pub struct TransferRequest {
    pub kind: String,
    pub source: String,
    #[serde(default)]
    pub target: Option<String>,
    #[serde(default)]
    pub recursive: bool,
}

/// ### File Operations
///
/// **Get File/Folder List**
///
/// ```BASH
/// curl -X POST http://127.0.0.1:8787/api/file/1/browse -H 'Content-Type: application/json'
/// -d '{ "source": "/" }' -H 'Authorization: Bearer <TOKEN>'
/// ```
///
/// A non-empty `search` field switches the listing to a recursive,
/// case-insensitive name search below the source path.
pub async fn file_browser(
    State(state): State<AppState>,
    Path(id): Path<i32>,
    user: AuthUser,
    details: AuthDetails<Role>,
    Json(data): Json<PathObject>,
) -> Result<Json<PathObject>, ServiceError> {
    ensure_any_authority(
        &details,
        &[&Role::GlobalAdmin, &Role::ChannelAdmin, &Role::User],
    )?;
    user.ensure_channel_or_admin(id)?;

    let manager = {
        let guard = state.controller.read().await;
        guard.get(id)
    }
    .ok_or_else(|| ServiceError::BadRequest(format!("Channel {id} not found!")))?;

    match manager.storage.browser(&data).await {
        Ok(obj) => Ok(Json(obj)),
        Err(e) => Err(e),
    }
}

/// ### Browsable Drives
///
/// Lists the filesystem roots that can be browsed: existing drive letters on
/// Windows, the filesystem root on Unix.
pub async fn get_drives(
    State(_state): State<AppState>,
    Path(id): Path<i32>,
    user: AuthUser,
    details: AuthDetails<Role>,
) -> Result<Json<Vec<String>>, ServiceError> {
    ensure_any_authority(
        &details,
        &[&Role::GlobalAdmin, &Role::ChannelAdmin, &Role::User],
    )?;
    user.ensure_channel_or_admin(id)?;

    Ok(Json(local::drives().await))
}

pub async fn browse_selection(
    State(state): State<AppState>,
    Path(id): Path<i32>,
    user: AuthUser,
    details: AuthDetails<Role>,
    Json(data): Json<BrowseRequest>,
) -> Result<Json<Listing>, ServiceError> {
    ensure_any_authority(
        &details,
        &[&Role::GlobalAdmin, &Role::ChannelAdmin, &Role::User],
    )?;
    user.ensure_channel_or_admin(id)?;

    let manager = state
        .controller
        .read()
        .await
        .get(id)
        .ok_or_else(|| ServiceError::BadRequest(format!("Channel {id} not found!")))?;

    Ok(Json(manager.storage.browse_selection(&data).await?))
}

/// **Get media durations for many files**
///
/// Returns the durations in the order of the input `sources`; unprovable
/// sources report `0.0`. Used by the media browser to fill durations in the
/// background after a folder listing was served without probing.
///
/// ```BASH
/// curl -X POST http://127.0.0.1:8787/api/file/1/media-info-batch
/// -H 'Content-Type: application/json' -H 'Authorization: Bearer <TOKEN>'
/// -d '{"sources": ["clip-a.mp4", "clip-b.mp4"]}'
/// ```
pub async fn media_info_batch(
    State(state): State<AppState>,
    Path(id): Path<i32>,
    user: AuthUser,
    details: AuthDetails<Role>,
    Json(data): Json<MediaInfoBatchRequest>,
) -> Result<Json<Vec<f64>>, ServiceError> {
    ensure_any_authority(
        &details,
        &[&Role::GlobalAdmin, &Role::ChannelAdmin, &Role::User],
    )?;
    user.ensure_channel_or_admin(id)?;

    let manager = state
        .controller
        .read()
        .await
        .get(id)
        .ok_or_else(|| ServiceError::BadRequest(format!("Channel {id} not found!")))?;

    Ok(Json(
        manager
            .storage
            .selection_media_info_batch(&data.sources)
            .await?,
    ))
}

pub async fn selection_media_info(
    State(state): State<AppState>,
    Path(id): Path<i32>,
    user: AuthUser,
    details: AuthDetails<Role>,
    Json(data): Json<BrowseRequest>,
) -> Result<Json<SelectionMediaInfo>, ServiceError> {
    ensure_any_authority(
        &details,
        &[&Role::GlobalAdmin, &Role::ChannelAdmin, &Role::User],
    )?;
    user.ensure_channel_or_admin(id)?;
    let manager = state
        .controller
        .read()
        .await
        .get(id)
        .ok_or_else(|| ServiceError::BadRequest(format!("Channel {id} not found!")))?;
    let info = manager.storage.selection_media_info(&data.source).await?;

    Ok(Json(info))
}

/// **Create Folder**
///
/// ```BASH
/// curl -X POST http://127.0.0.1:8787/api/file/1/create-folder -H 'Content-Type: application/json'
/// -d '{"source": "<FOLDER PATH>"}' -H 'Authorization: Bearer <TOKEN>'
/// ```
pub async fn add_dir(
    State(state): State<AppState>,
    Path(id): Path<i32>,
    user: AuthUser,
    details: AuthDetails<Role>,
    Json(data): Json<PathObject>,
) -> Result<StatusCode, ServiceError> {
    ensure_any_authority(
        &details,
        &[&Role::GlobalAdmin, &Role::ChannelAdmin, &Role::User],
    )?;
    user.ensure_channel_or_admin(id)?;

    let manager = {
        let guard = state.controller.read().await;
        guard.get(id)
    }
    .ok_or_else(|| ServiceError::BadRequest(format!("Channel {id} not found!")))?;

    manager.storage.mkdir(&data).await?;
    state.broadcaster.notify_media_change(id).await;

    Ok(StatusCode::OK)
}

/// **Rename File/Folder**
///
/// ```BASH
/// curl -X POST http://127.0.0.1:8787/api/file/1/rename -H 'Content-Type: application/json'
/// -d '{"source": "<SOURCE>", "target": "<TARGET>"}' -H 'Authorization: Bearer <TOKEN>'
/// ```
pub async fn move_rename(
    State(state): State<AppState>,
    Path(id): Path<i32>,
    user: AuthUser,
    details: AuthDetails<Role>,
    Json(data): Json<MoveObject>,
) -> Result<Json<MoveObject>, ServiceError> {
    ensure_any_authority(
        &details,
        &[&Role::GlobalAdmin, &Role::ChannelAdmin, &Role::User],
    )?;
    user.ensure_channel_or_admin(id)?;

    let manager = {
        let guard = state.controller.read().await;
        guard.get(id)
    }
    .ok_or_else(|| ServiceError::BadRequest(format!("Channel {id} not found!")))?;

    match manager.storage.rename(&data).await {
        Ok(obj) => {
            state.broadcaster.notify_media_change(id).await;

            Ok(Json(obj))
        }
        Err(e) => Err(e),
    }
}

/// **Copy File/Folder**
///
/// Copies a file or folder (recursively) to the target path. A target that
/// points to an existing folder copies the source into that folder.
///
/// ```BASH
/// curl -X POST http://127.0.0.1:8787/api/file/1/copy -H 'Content-Type: application/json'
/// -d '{"source": "<SOURCE>", "target": "<TARGET>"}' -H 'Authorization: Bearer <TOKEN>'
/// ```
pub async fn copy(
    State(state): State<AppState>,
    Path(id): Path<i32>,
    user: AuthUser,
    details: AuthDetails<Role>,
    Json(data): Json<MoveObject>,
) -> Result<Json<MoveObject>, ServiceError> {
    ensure_any_authority(
        &details,
        &[&Role::GlobalAdmin, &Role::ChannelAdmin, &Role::User],
    )?;
    user.ensure_channel_or_admin(id)?;

    let manager = {
        let guard = state.controller.read().await;
        guard.get(id)
    }
    .ok_or_else(|| ServiceError::BadRequest(format!("Channel {id} not found!")))?;

    match manager.storage.copy(&data).await {
        Ok(obj) => {
            state.broadcaster.notify_media_change(id).await;

            Ok(Json(obj))
        }
        Err(e) => Err(e),
    }
}

/// **Remove File/Folder**
///
/// ```BASH
/// curl -X POST http://127.0.0.1:8787/api/file/1/remove -H 'Content-Type: application/json'
/// -d '{"source": "<SOURCE>"}' -H 'Authorization: Bearer <TOKEN>'
/// ```
pub async fn remove(
    State(state): State<AppState>,
    Path(id): Path<i32>,
    user: AuthUser,
    details: AuthDetails<Role>,
    Json(data): Json<PathObject>,
) -> Result<StatusCode, ServiceError> {
    ensure_any_authority(
        &details,
        &[&Role::GlobalAdmin, &Role::ChannelAdmin, &Role::User],
    )?;
    user.ensure_channel_or_admin(id)?;

    let manager = {
        let guard = state.controller.read().await;
        guard.get(id)
    }
    .ok_or_else(|| ServiceError::BadRequest(format!("Channel {id} not found!")))?;

    let recursive = data.recursive;

    match manager.storage.remove(&data.source, recursive).await {
        Ok(_) => {
            state.broadcaster.notify_media_change(id).await;

            Ok(StatusCode::OK)
        }
        Err(e) => Err(e),
    }
}

/// **Upload File**
///
/// ```BASH
/// curl -X PUT 'http://127.0.0.1:8787/api/file/1/upload?path=folder' \
/// -H 'Authorization: Bearer <TOKEN>' -F 'fileName=file.mp4' -F 'start=0' \
/// -F 'end=1024' -F 'size=1024' -F 'batch_id=<ID>' \
/// -F 'chunk=@chunk.bin;type=application/octet-stream'
/// ```
pub async fn upload_status(
    State(state): State<AppState>,
    Path(id): Path<i32>,
    user: AuthUser,
    details: AuthDetails<Role>,
    Query(query): Query<UploadStatusQuery>,
) -> Result<Json<UploadStatus>, ServiceError> {
    ensure_any_authority(
        &details,
        &[&Role::GlobalAdmin, &Role::ChannelAdmin, &Role::User],
    )?;
    user.ensure_channel_or_admin(id)?;

    let manager = {
        let guard = state.controller.read().await;
        guard.get(id)
    }
    .ok_or_else(|| ServiceError::BadRequest(format!("Channel {id} not found!")))?;

    Ok(Json(manager.storage.upload_status(&query, user.id).await?))
}

pub async fn upload_file(
    State(state): State<AppState>,
    Path(id): Path<i32>,
    Query(obj): Query<FileObj>,
    user: AuthUser,
    details: AuthDetails<Role>,
    payload: Multipart,
) -> Result<StatusCode, ServiceError> {
    ensure_any_authority(
        &details,
        &[&Role::GlobalAdmin, &Role::ChannelAdmin, &Role::User],
    )?;
    user.ensure_channel_or_admin(id)?;

    let manager = {
        let guard = state.controller.read().await;
        guard.get(id)
    }
    .ok_or_else(|| ServiceError::BadRequest(format!("Channel {id} not found!")))?;

    let finalized = manager.storage.upload(payload, &obj.path, user.id).await?;

    if finalized {
        state.broadcaster.notify_media_change(id).await;
    }

    Ok(StatusCode::OK)
}

/// **Abort Upload**
///
/// Cancel a started upload and delete its partial data.
///
/// ```BASH
/// curl -X DELETE 'http://127.0.0.1:8787/api/file/1/upload?path=folder&file_name=file.mp4&batch_id=<ID>' \
/// -H 'Authorization: Bearer <TOKEN>'
/// ```
pub async fn upload_abort(
    State(state): State<AppState>,
    Path(id): Path<i32>,
    user: AuthUser,
    details: AuthDetails<Role>,
    Query(query): Query<UploadAbortQuery>,
) -> Result<StatusCode, ServiceError> {
    ensure_any_authority(
        &details,
        &[&Role::GlobalAdmin, &Role::ChannelAdmin, &Role::User],
    )?;
    user.ensure_channel_or_admin(id)?;

    let manager = {
        let guard = state.controller.read().await;
        guard.get(id)
    }
    .ok_or_else(|| ServiceError::BadRequest(format!("Channel {id} not found!")))?;

    manager.storage.upload_abort(&query, user.id).await?;

    Ok(StatusCode::OK)
}

pub async fn create_file_access_token(
    real_ip: RealIp,
    State(state): State<AppState>,
    Path(id): Path<i32>,
    user: AuthUser,
    details: AuthDetails<Role>,
    Json(request): Json<FileAccessRequest>,
) -> Result<Json<FileAccessResponse>, ServiceError> {
    ensure_any_authority(
        &details,
        &[&Role::GlobalAdmin, &Role::ChannelAdmin, &Role::User],
    )?;
    user.ensure_channel_or_admin(id)?;

    let manager = {
        let guard = state.controller.read().await;
        guard.get(id)
    }
    .ok_or_else(|| ServiceError::BadRequest(format!("Channel {id} not found!")))?;

    let root = manager.storage.root.read().await.clone();
    let (path, _, _) = norm_abs_path(&root, &request.filename)?;

    let metadata = match fs::metadata(&path).await {
        Ok(metadata) => metadata,
        Err(error) if error.kind() == io::ErrorKind::NotFound => {
            return Err(ServiceError::NotFound("File not found".to_string()));
        }
        Err(error) => return Err(error.into()),
    };
    if !metadata.is_file() {
        return Err(ServiceError::NotFound("File not found".to_string()));
    }

    let access_data = FileAccessData::new(real_ip.ip().to_string(), user.id, id, &path);
    let response = FileAccessResponse::from(&access_data);
    let mut tokens = state.file_access.tokens.lock().await;
    prune_file_access(&mut tokens);
    tokens.insert(access_data);

    Ok(Json(response))
}

/// **Get pinned media folders (Quick Access)**
///
/// Returns the paths of the folders the current user has pinned for
/// quick access in the media browser, for the given channel.
///
/// ```BASH
/// curl -X GET http://127.0.0.1:8787/api/file/1/favorites -H 'Authorization: Bearer <TOKEN>'
/// ```
pub async fn get_media_favorites(
    State(state): State<AppState>,
    Path(id): Path<i32>,
    user: AuthUser,
    details: AuthDetails<Role>,
) -> Result<Json<Vec<String>>, ServiceError> {
    ensure_any_authority(
        &details,
        &[&Role::GlobalAdmin, &Role::ChannelAdmin, &Role::User],
    )?;
    user.ensure_channel_or_admin(id)?;

    let paths = handles::select_media_favorites(&state.pool, user.id, id).await?;

    Ok(Json(paths))
}

/// **Pin a media folder for Quick Access**
///
/// The folder must exist on any browsable disk. Pinning is
/// per user and channel.
///
/// ```BASH
/// curl -X POST http://127.0.0.1:8787/api/file/1/favorites -H 'Content-Type: application/json'
/// -d '{"path": "C:/Videos"}' -H 'Authorization: Bearer <TOKEN>'
/// ```
pub async fn add_media_favorite(
    State(state): State<AppState>,
    Path(id): Path<i32>,
    user: AuthUser,
    details: AuthDetails<Role>,
    Json(data): Json<MediaFavoriteRequest>,
) -> Result<StatusCode, ServiceError> {
    ensure_any_authority(
        &details,
        &[&Role::GlobalAdmin, &Role::ChannelAdmin, &Role::User],
    )?;
    user.ensure_channel_or_admin(id)?;

    let manager = {
        let guard = state.controller.read().await;
        guard.get(id)
    }
    .ok_or_else(|| ServiceError::BadRequest(format!("Channel {id} not found!")))?;

    let root = manager.storage.root.read().await.clone();
    let (path, _, _) = norm_abs_path(&root, &data.path)?;
    let metadata = match fs::metadata(&path).await {
        Ok(metadata) => metadata,
        Err(error) if error.kind() == io::ErrorKind::NotFound => {
            return Err(ServiceError::BadRequest("Folder not found".to_string()));
        }
        Err(error) => return Err(error.into()),
    };

    if !metadata.is_dir() {
        return Err(ServiceError::BadRequest("Path is not a folder".to_string()));
    }

    handles::insert_media_favorite(&state.pool, user.id, id, &data.path).await?;

    Ok(StatusCode::OK)
}

/// **Unpin a media folder**
///
/// ```BASH
/// curl -X DELETE http://127.0.0.1:8787/api/file/1/favorites -H 'Content-Type: application/json'
/// -d '{"path": "/subfolder"}' -H 'Authorization: Bearer <TOKEN>'
/// ```
pub async fn remove_media_favorite(
    State(state): State<AppState>,
    Path(id): Path<i32>,
    user: AuthUser,
    details: AuthDetails<Role>,
    Json(data): Json<MediaFavoriteRequest>,
) -> Result<StatusCode, ServiceError> {
    ensure_any_authority(
        &details,
        &[&Role::GlobalAdmin, &Role::ChannelAdmin, &Role::User],
    )?;
    user.ensure_channel_or_admin(id)?;

    handles::delete_media_favorite(&state.pool, user.id, id, &data.path).await?;

    Ok(StatusCode::OK)
}

/// **Start Background Transfer**
///
/// Starts a copy, move or delete as a background job and returns its
/// snapshot. Progress is available through the status endpoints, cancellation
/// through the cancel endpoint.
///
/// ```BASH
/// curl -X POST http://127.0.0.1:8787/api/file/1/transfer -H 'Content-Type: application/json'
/// -d '{"kind": "copy", "source": "<SOURCE>", "target": "<TARGET>"}' -H 'Authorization: Bearer <TOKEN>'
/// ```
pub async fn start_transfer(
    State(state): State<AppState>,
    Path(id): Path<i32>,
    user: AuthUser,
    details: AuthDetails<Role>,
    Json(data): Json<TransferRequest>,
) -> Result<Json<TransferSnapshot>, ServiceError> {
    ensure_any_authority(
        &details,
        &[&Role::GlobalAdmin, &Role::ChannelAdmin, &Role::User],
    )?;
    user.ensure_channel_or_admin(id)?;

    let kind = match data.kind.as_str() {
        "copy" => TransferKind::Copy,
        "move" => TransferKind::Move,
        "delete" => TransferKind::Delete,
        other => {
            return Err(ServiceError::BadRequest(format!(
                "Unknown transfer kind '{other}'"
            )));
        }
    };

    let manager = {
        let guard = state.controller.read().await;
        guard.get(id)
    }
    .ok_or_else(|| ServiceError::BadRequest(format!("Channel {id} not found!")))?;

    let root = manager.storage.root.read().await.clone();
    let snapshot = transfer::start_transfer(
        &root,
        id,
        user.id,
        kind,
        &data.source,
        data.target.as_deref(),
        data.recursive,
    )
    .await?;

    Ok(Json(snapshot))
}

/// **Transfer Status**
///
/// Snapshot of one background transfer job.
///
/// ```BASH
/// curl -X GET http://127.0.0.1:8787/api/file/1/transfer/<JOB_ID> -H 'Authorization: Bearer <TOKEN>'
/// ```
pub async fn transfer_status(
    State(_state): State<AppState>,
    Path((id, job_id)): Path<(i32, String)>,
    user: AuthUser,
    details: AuthDetails<Role>,
) -> Result<Json<TransferSnapshot>, ServiceError> {
    ensure_any_authority(
        &details,
        &[&Role::GlobalAdmin, &Role::ChannelAdmin, &Role::User],
    )?;
    user.ensure_channel_or_admin(id)?;

    let snapshot = transfer::transfer_snapshot(&job_id, id).await?;

    Ok(Json(snapshot))
}

/// **All Transfer Statuses**
///
/// Snapshots of all known background transfer jobs, for restoring the
/// progress panel after a page reload.
pub async fn transfer_status_all(
    State(_state): State<AppState>,
    Path(id): Path<i32>,
    user: AuthUser,
    details: AuthDetails<Role>,
) -> Result<Json<Vec<TransferSnapshot>>, ServiceError> {
    ensure_any_authority(
        &details,
        &[&Role::GlobalAdmin, &Role::ChannelAdmin, &Role::User],
    )?;
    user.ensure_channel_or_admin(id)?;

    Ok(Json(transfer::transfer_snapshots(id).await))
}

/// **Cancel Transfer**
///
/// Requests cancellation of a running background transfer.
///
/// ```BASH
/// curl -X POST http://127.0.0.1:8787/api/file/1/transfer/<JOB_ID>/cancel -H 'Authorization: Bearer <TOKEN>'
/// ```
pub async fn cancel_transfer(
    State(_state): State<AppState>,
    Path((id, job_id)): Path<(i32, String)>,
    user: AuthUser,
    details: AuthDetails<Role>,
) -> Result<StatusCode, ServiceError> {
    ensure_any_authority(
        &details,
        &[&Role::GlobalAdmin, &Role::ChannelAdmin, &Role::User],
    )?;
    user.ensure_channel_or_admin(id)?;

    transfer::cancel_transfer(&job_id, user.id).await?;

    Ok(StatusCode::OK)
}

/// **Get File**
///
/// Can be used for preview video files
///
/// ```BASH
/// curl -X GET http://127.0.0.1:8787/file/1/path/to/file.mp4
/// ```
pub async fn get_file(
    real_ip: RealIp,
    State(state): State<AppState>,
    Path((id, filename)): Path<(i32, String)>,
    Query(query): Query<FileQuery>,
    headers: HeaderMap,
) -> Result<Response, ServiceError> {
    let manager = {
        let guard = state.controller.read().await;
        guard.get(id)
    }
    .ok_or_else(|| ServiceError::BadRequest(format!("Channel {id} not found!")))?;

    let root = manager.storage.root.read().await.clone();
    let (path, _, _) = norm_abs_path(&root, &filename)?;

    if let Some(token) = headers
        .get(AUTHORIZATION)
        .and_then(|value| value.to_str().ok())
        .and_then(|value| value.strip_prefix("Bearer "))
    {
        let claims = decode_jwt(token).await?;
        let auth = AuthUser {
            id: claims.id,
            channels: claims.channels,
            role: claims.role,
        };
        auth.ensure_channel_or_admin(id)?;
    } else if let Some(access) = query.access.as_deref() {
        let mut tokens = state.file_access.tokens.lock().await;
        check_file_access(&mut tokens, access, &real_ip.ip().to_string(), id, &path)?;
    } else {
        return Err(ServiceError::Unauthorized("Missing token".to_string()));
    }

    stream_file(&path, &headers).await
}

/// **Import playlist**
///
/// Import text/m3u file and convert it to a playlist
/// lines with leading "#" will be ignore
///
/// ```BASH
/// curl -X PUT http://127.0.0.1:8787/api/file/1/import -H 'Authorization: Bearer <TOKEN>'
/// -F "file=@list.m3u"
/// ```
pub async fn import_playlist(
    State(state): State<AppState>,
    Path(id): Path<i32>,
    Query(obj): Query<ImportObj>,
    user: AuthUser,
    details: AuthDetails<Role>,
    mut payload: Multipart,
) -> Result<Json<String>, ServiceError> {
    ensure_any_authority(
        &details,
        &[&Role::GlobalAdmin, &Role::ChannelAdmin, &Role::User],
    )?;
    user.ensure_channel_or_admin(id)?;

    let manager = {
        let guard = state.controller.read().await;
        guard.get(id)
    }
    .ok_or_else(|| ServiceError::BadRequest(format!("Channel {id} not found!")))?;

    let channel_name = manager.channel.lock().await.name.clone();
    let playlists = manager.config.read().await.channel.playlists.clone();
    let file = obj.file.file_name().unwrap_or_default();
    let path = env::temp_dir().join(file);
    let path_clone = path.clone();

    if let Some(field) = payload.next_field().await? {
        let bytes = field.bytes().await?;
        fs::write(&path, &bytes).await?;
    } else {
        return Err(ServiceError::BadRequest("No file provided".into()));
    }

    let response = import_file(&playlists, &obj.date, Some(channel_name), &path_clone).await?;

    fs::remove_file(path).await?;

    Ok(Json(response))
}
