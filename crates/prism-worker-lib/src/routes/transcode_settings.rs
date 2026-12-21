use axum::extract::State;
use axum::Json;
use prism_core::{EncoderPreference, TranscodeSettings, TranscodeSettingsUpdate};
use prism_db::repos::worker;
use prism_protocol::TranscodeSettingsDto;

use crate::auth::AdminUser;
use crate::error::AppResult;
use crate::state::WorkerState;

fn response(settings: TranscodeSettings) -> Json<TranscodeSettingsDto> {
    Json(TranscodeSettingsDto {
        hw_accel_preference: settings.hw_accel_preference,
        encoder_preferences: vec![
            EncoderPreference::Auto,
            EncoderPreference::Software,
            EncoderPreference::PreferVideoToolbox,
            EncoderPreference::PreferNvenc,
            EncoderPreference::PreferQsv,
            EncoderPreference::PreferVaapi,
            EncoderPreference::PreferAmf,
        ],
        max_concurrent_transcodes: settings.max_concurrent_transcodes,
        hls_segment_duration_secs: settings.hls_segment_duration_secs,
        idle_timeout_minutes: settings.idle_timeout_minutes,
        temp_cache_max_mb: settings.temp_cache_max_mb,
        max_output_mib: settings.max_output_mib,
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
    Json(request): Json<TranscodeSettingsUpdate>,
) -> AppResult<Json<TranscodeSettingsDto>> {
    Ok(response(
        worker::update_transcode_settings(state.db.pool(), Some(request)).await?,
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
