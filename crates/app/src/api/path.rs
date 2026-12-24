use axum::{
    Router,
    extract::DefaultBodyLimit,
    routing::{delete, get, patch, post, put},
};

use crate::{
    api::{auth, routes::*, state::AppState},
    file::MAX_UPLOAD_REQUEST_SIZE,
    sse,
};

fn auth_routes() -> Router<AppState> {
    Router::new()
        .route("/login", post(auth::login))
        .route("/logout", post(auth::logout))
        .route("/refresh", post(auth::refresh))
        .route("/verify", post(auth::verify))
}

pub fn routes() -> Router<AppState> {
    let routes = Router::new()
        .route(
            "/api/moq/capabilities",
            get(|| async { axum::Json(serde_json::json!({"available": true})) }),
        )
        .nest("/auth", auth_routes())
        .nest(
            "/api",
            Router::new()
                .merge(sse::routes::api_routes())
                .route("/channel/{id}", get(get_channel).patch(patch_channel))
                .route("/channel", post(add_channel))
                .route("/channel/{id}", delete(remove_channel))
                .route("/channels", get(get_all_channels))
                .route("/global", get(get_global).put(update_global))
                .route(
                    "/graphics/{id}",
                    get(graphics_status).post(graphics_command),
                )
                .route(
                    "/graphics/{id}/automation/preview",
                    post(automation_preview),
                )
                .route("/graphics/fonts", get(get_font_families))
                .route(
                    "/graphics/templates",
                    get(get_graphics_templates).post(save_graphics_template),
                )
                .route("/graphics/templates/{id}", delete(delete_graphics_template))
                .route(
                    "/graphics/templates/{id}/download",
                    get(download_graphics_template),
                )
                .route("/control/{id}/playout", post(control_playout))
                .route("/control/{id}/audio", put(update_audio_effects))
                .route("/control/{id}/ingest", put(select_live_input))
                .route("/control/{id}/media/current", get(media_current))
                .route("/control/{id}/process", post(process_control))
                .route("/file/{id}/drives", get(get_drives))
                .route("/file/{id}/browse", post(file_browser))
                .route("/file/{id}/browse-selection", post(browse_selection))
                .route("/file/{id}/media-info", post(selection_media_info))
                .route("/file/{id}/media-info-batch", post(media_info_batch))
                .route("/file/{id}/create-folder", post(add_dir))
                .route("/file/{id}/rename", post(move_rename))
                .route("/file/{id}/copy", post(copy))
                .route("/file/{id}/transfer", post(start_transfer))
                .route("/file/{id}/transfer/{job_id}", get(transfer_status))
                .route("/file/{id}/transfers", get(transfer_status_all))
                .route("/file/{id}/transfer/{job_id}/cancel", post(cancel_transfer))
                .route("/file/{id}/remove", post(remove))
                .route(
                    "/file/{id}/upload",
                    get(upload_status)
                        .put(upload_file)
                        .delete(upload_abort)
                        .layer(DefaultBodyLimit::max(MAX_UPLOAD_REQUEST_SIZE)),
                )
                .route("/file/{id}/import", put(import_playlist))
                .route("/file/{id}/access-token", post(create_file_access_token))
                .route(
                    "/file/{id}/favorites",
                    get(get_media_favorites)
                        .post(add_media_favorite)
                        .delete(remove_media_favorite),
                )
                .route("/log/{id}", get(get_log))
                .route("/playlist/{id}", get(get_playlist))
                .route("/playlist/{id}", post(save_playlist))
                .route("/playlist/{id}/generate/{date}", post(gen_playlist))
                .route("/playlist/{id}/{date}", delete(del_playlist))
                .route(
                    "/playout/config/{id}",
                    get(get_playout_config).put(update_playout_config),
                )
                .route("/playout/outputs/{id}", get(get_playout_outputs))
                .route(
                    "/playout/outputs/{id}/{output}/retry",
                    post(retry_playout_output),
                )
                .route("/playout/codecs/{id}", get(get_playout_codecs))
                .route("/program/{id}", get(get_program))
                .route("/rundown/{id}", get(get_rundown))
                .route("/rundown/{id}/probe", post(probe_rundown))
                .route("/rundown/{id}/queue", post(replace_rundown_queue))
                .route("/rundown/{id}/item", post(add_rundown_item))
                .route("/rundown/{id}/stop", post(add_rundown_stop))
                .route(
                    "/rundown/{id}/items",
                    post(add_rundown_items).delete(delete_rundown_items),
                )
                .route(
                    "/rundown/{id}/item/{item_id}",
                    patch(edit_rundown_item).delete(delete_rundown_item),
                )
                .route("/rundown/{id}/move", post(move_rundown_item))
                .route("/rundown/{id}/jump", post(jump_rundown_item))
                .route("/setup", get(get_setup_status).post(complete_setup))
                .route("/system/{id}", get(get_system_stat))
                .route("/user", get(get_user))
                .route(
                    "/user/{id}",
                    get(get_by_name).put(update_user).delete(remove_user),
                )
                .route("/user", post(add_user))
                .route("/users", get(get_users)),
        )
        .nest("/data", sse::routes::data_routes())
        .route("/file/{id}/{*filename}", get(get_file))
        .route("/public/{id}/{public}/{*file_stem}", get(get_public));

    routes.merge(crate::moq::routes())
}
