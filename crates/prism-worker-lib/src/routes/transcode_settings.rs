use axum::extract::State;
use axum::Json;
use prism_core::TranscodeSettings;
use prism_db::repos::worker;
use prism_protocol::TranscodeSettingsDto;

use crate::auth::AdminUser;
use crate::error::AppResult;
use crate::state::WorkerState;

fn response(settings: TranscodeSettings) -> Json<TranscodeSettingsDto> {
    Json(TranscodeSettingsDto {
        max_concurrent_transcodes: settings.max_concurrent_transcodes,
        hls_segment_duration_secs: settings.hls_segment_duration_secs,
    })
}

pub async fn get(
    State(state): State<WorkerState>,
    _admin: AdminUser,
) -> AppResult<Json<TranscodeSettingsDto>> {
    Ok(response(worker::transcode_settings(state.db.pool()).await?))
}

pub async fn update(
    State(state): State<WorkerState>,
    _admin: AdminUser,
    Json(request): Json<TranscodeSettingsDto>,
) -> AppResult<Json<TranscodeSettingsDto>> {
    let settings = TranscodeSettings {
        max_concurrent_transcodes: request.max_concurrent_transcodes,
        hls_segment_duration_secs: request.hls_segment_duration_secs,
        ..Default::default()
    };
    Ok(response(
        worker::update_transcode_settings(state.db.pool(), Some(settings)).await?,
    ))
}

pub async fn reset(
    State(state): State<WorkerState>,
    _admin: AdminUser,
) -> AppResult<Json<TranscodeSettingsDto>> {
    Ok(response(
        worker::update_transcode_settings(state.db.pool(), None).await?,
    ))
}
