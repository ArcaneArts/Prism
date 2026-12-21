use chrono::{DateTime, Utc};
use prism_core::{PrismError, Result, TranscodeSettings, TranscodeSettingsUpdate};
use sqlx::{FromRow, PgPool};

#[derive(Debug, Clone, FromRow)]
pub struct WorkerConfigRow {
    pub worker_id: String,
    pub display_name: String,
    pub public_key_ed25519: Vec<u8>,
    pub encrypted_private_key: Vec<u8>,
    pub direct_endpoints: serde_json::Value,
    pub relay_config: Option<serde_json::Value>,
    pub provider_secrets_encrypted: Option<Vec<u8>>,
    pub transcode_settings: serde_json::Value,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

pub async fn get_worker_config(pool: &PgPool) -> Result<Option<WorkerConfigRow>> {
    sqlx::query_as::<_, WorkerConfigRow>(
        r#"
        SELECT worker_id, display_name, public_key_ed25519, encrypted_private_key,
               direct_endpoints, relay_config, provider_secrets_encrypted,
               transcode_settings, created_at, updated_at
        FROM worker_config
        WHERE id = 1
        "#,
    )
    .fetch_optional(pool)
    .await
    .map_err(|e| PrismError::Database(format!("get_worker_config failed: {e}")))
}

pub async fn init_worker_config(
    pool: &PgPool,
    worker_id: &str,
    display_name: &str,
    public_key: &[u8],
    encrypted_private_key: &[u8],
) -> Result<WorkerConfigRow> {
    sqlx::query_as::<_, WorkerConfigRow>(
        r#"
        INSERT INTO worker_config (id, worker_id, display_name, public_key_ed25519, encrypted_private_key)
        VALUES (1, $1, $2, $3, $4)
        ON CONFLICT (id) DO UPDATE SET updated_at = NOW()
        RETURNING worker_id, display_name, public_key_ed25519, encrypted_private_key,
                  direct_endpoints, relay_config, provider_secrets_encrypted,
                  transcode_settings, created_at, updated_at
        "#,
    )
    .bind(worker_id)
    .bind(display_name)
    .bind(public_key)
    .bind(encrypted_private_key)
    .fetch_one(pool)
    .await
    .map_err(|e| PrismError::Database(format!("init_worker_config failed: {e}")))
}

pub async fn update_display_name(pool: &PgPool, display_name: &str) -> Result<()> {
    sqlx::query("UPDATE worker_config SET display_name = $1, updated_at = NOW() WHERE id = 1")
        .bind(display_name)
        .execute(pool)
        .await
        .map_err(|e| PrismError::Database(format!("update_display_name failed: {e}")))?;
    Ok(())
}

pub async fn transcode_settings(pool: &PgPool) -> Result<TranscodeSettings> {
    let settings = sqlx::query_scalar::<_, sqlx::types::Json<TranscodeSettings>>(
        "SELECT transcode_settings FROM worker_config WHERE id = 1",
    )
    .fetch_one(pool)
    .await
    .map_err(|error| PrismError::Database(format!("read transcode settings failed: {error}")))?
    .0;
    TranscodeSettingsUpdate::from(&settings).validate()?;
    Ok(settings)
}

pub async fn update_transcode_settings(
    pool: &PgPool,
    settings: Option<TranscodeSettingsUpdate>,
) -> Result<TranscodeSettings> {
    if let Some(settings) = &settings {
        settings.validate()?;
    }
    sqlx::query_scalar::<_, sqlx::types::Json<TranscodeSettings>>(
        "UPDATE worker_config SET transcode_settings =
            CASE WHEN $1::jsonb IS NULL THEN
                transcode_settings - 'max_concurrent_transcodes' - 'hls_segment_duration_secs'
                    - 'idle_timeout_minutes' - 'temp_cache_max_mb' - 'max_output_mib' - 'hw_accel_preference'
            ELSE transcode_settings || $1 END,
            updated_at = NOW() WHERE id = 1 RETURNING transcode_settings",
    )
    .bind(settings.map(sqlx::types::Json))
    .fetch_one(pool)
    .await
    .map(|row| row.0)
    .map_err(|error| PrismError::Database(format!("save transcode settings failed: {error}")))
}

pub async fn update_provider_secrets(pool: &PgPool, encrypted_blob: Option<&[u8]>) -> Result<()> {
    sqlx::query(
        "UPDATE worker_config SET provider_secrets_encrypted = $1, updated_at = NOW() WHERE id = 1",
    )
    .bind(encrypted_blob)
    .execute(pool)
    .await
    .map_err(|e| PrismError::Database(format!("update_provider_secrets failed: {e}")))?;
    Ok(())
}

pub async fn update_relay_config(
    pool: &PgPool,
    relay_config: Option<&serde_json::Value>,
) -> Result<()> {
    sqlx::query("UPDATE worker_config SET relay_config = $1, updated_at = NOW() WHERE id = 1")
        .bind(relay_config)
        .execute(pool)
        .await
        .map_err(|e| PrismError::Database(format!("update_relay_config failed: {e}")))?;
    Ok(())
}
