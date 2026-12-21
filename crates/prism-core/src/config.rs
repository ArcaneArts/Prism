use std::net::SocketAddr;
use std::path::PathBuf;

use serde::{de::IntoDeserializer, Deserialize, Serialize};
use utoipa::ToSchema;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct WorkerRuntimeConfig {
    pub bind_addr: SocketAddr,
    pub data_dir: PathBuf,
    /// Optional external PostgreSQL connection URL. When `None`, the worker
    /// boots and supervises its own embedded real PostgreSQL subprocess inside `data_dir/pgdata`.
    pub database_url: Option<String>,
    pub display_name: String,
    pub master_key_hex: Option<String>,
    pub transcode_temp_dir: Option<PathBuf>,
    pub artifacts_dir: Option<PathBuf>,
    pub tmdb_api_base_url: Option<String>,
    pub musicbrainz_api_base_url: Option<String>,
    pub coverart_api_base_url: Option<String>,
    pub openlibrary_api_base_url: Option<String>,
    pub audnexus_api_base_url: Option<String>,
    /// Audible's catalog search, used to find an audiobook's ASIN for Audnexus.
    #[serde(default)]
    pub audible_api_base_url: Option<String>,
    /// LRCLIB synced lyrics.
    #[serde(default)]
    pub lrclib_api_base_url: Option<String>,
    /// Keyless catalogs: Deezer and iTunes for music, TVmaze for TV without a TMDB key.
    pub deezer_api_base_url: Option<String>,
    pub itunes_api_base_url: Option<String>,
    pub tvmaze_api_base_url: Option<String>,
    /// Cast receiver app ID used when Admin → Server has none (`PRISM_CAST_APP_ID`).
    #[serde(default)]
    pub cast_receiver_app_id: Option<String>,
}

impl Default for WorkerRuntimeConfig {
    fn default() -> Self {
        Self {
            bind_addr: "127.0.0.1:8420".parse().expect("valid default bind addr"),
            data_dir: PathBuf::from(".prism-data"),
            database_url: None,
            display_name: "Prism Worker".to_string(),
            master_key_hex: None,
            transcode_temp_dir: None,
            artifacts_dir: None,
            tmdb_api_base_url: None,
            musicbrainz_api_base_url: None,
            coverart_api_base_url: None,
            openlibrary_api_base_url: None,
            audnexus_api_base_url: None,
            audible_api_base_url: None,
            lrclib_api_base_url: None,
            deezer_api_base_url: None,
            itunes_api_base_url: None,
            tvmaze_api_base_url: None,
            cast_receiver_app_id: None,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct RelayLinkConfig {
    pub enabled: bool,
    pub relay_url: String,
    pub worker_secret: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum EncoderPreference {
    Auto,
    Software,
    #[serde(rename = "prefer_videotoolbox")]
    PreferVideoToolbox,
    PreferNvenc,
    PreferQsv,
    PreferVaapi,
    PreferAmf,
}

fn stored_encoder<'de, Decoder: serde::Deserializer<'de>>(
    decoder: Decoder,
) -> Result<EncoderPreference, Decoder::Error> {
    let value = String::deserialize(decoder)?;
    let parsed: Result<EncoderPreference, Decoder::Error> =
        EncoderPreference::deserialize(value.into_deserializer());
    Ok(parsed.unwrap_or(EncoderPreference::Software))
}

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
#[serde(default)]
pub struct TranscodeSettings {
    #[serde(deserialize_with = "stored_encoder")]
    pub hw_accel_preference: EncoderPreference,
    pub max_concurrent_transcodes: u32,
    pub hls_segment_duration_secs: u32,
    pub idle_timeout_minutes: u32,
    #[serde(deserialize_with = "stored_cache_mib")]
    pub temp_cache_max_mb: u64,
    pub max_output_mib: u64,
}

const CACHE_MIB: std::ops::RangeInclusive<u64> = 1..=1_048_576;

fn stored_cache_mib<'de, Decoder: serde::Deserializer<'de>>(
    decoder: Decoder,
) -> Result<u64, Decoder::Error> {
    let value = u64::deserialize(decoder)?;
    Ok(if CACHE_MIB.contains(&value) {
        value
    } else {
        TranscodeSettings::default().temp_cache_max_mb
    })
}

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct TranscodeSettingsUpdate {
    #[schema(minimum = 1, maximum = 32)]
    pub max_concurrent_transcodes: u32,
    #[schema(minimum = 2, maximum = 8)]
    pub hls_segment_duration_secs: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schema(minimum = 1, maximum = 120)]
    pub idle_timeout_minutes: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schema(minimum = 1, maximum = 1048576)]
    pub temp_cache_max_mb: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schema(minimum = 0, maximum = 1048576)]
    pub max_output_mib: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hw_accel_preference: Option<EncoderPreference>,
    #[serde(default, skip_serializing, rename = "encoder_preferences")]
    #[schema(ignore)]
    _echoed_preferences: Option<Vec<EncoderPreference>>,
}

impl From<&TranscodeSettings> for TranscodeSettingsUpdate {
    fn from(settings: &TranscodeSettings) -> Self {
        Self {
            max_concurrent_transcodes: settings.max_concurrent_transcodes,
            hls_segment_duration_secs: settings.hls_segment_duration_secs,
            idle_timeout_minutes: Some(settings.idle_timeout_minutes),
            temp_cache_max_mb: Some(settings.temp_cache_max_mb),
            max_output_mib: Some(settings.max_output_mib),
            hw_accel_preference: Some(settings.hw_accel_preference),
            _echoed_preferences: None,
        }
    }
}

impl TranscodeSettingsUpdate {
    pub fn validate(&self) -> crate::Result<()> {
        if !(1..=32).contains(&self.max_concurrent_transcodes) {
            return Err(crate::PrismError::BadRequest(
                "Choose between 1 and 32 simultaneous conversions".into(),
            ));
        }
        if !(2..=8).contains(&self.hls_segment_duration_secs) {
            return Err(crate::PrismError::BadRequest(
                "Choose a segment length between 2 and 8 seconds".into(),
            ));
        }
        if self
            .idle_timeout_minutes
            .is_some_and(|minutes| !(1..=120).contains(&minutes))
        {
            return Err(crate::PrismError::BadRequest(
                "Choose an idle timeout between 1 and 120 minutes".into(),
            ));
        }
        if self
            .temp_cache_max_mb
            .is_some_and(|mib| !CACHE_MIB.contains(&mib))
        {
            return Err(crate::PrismError::BadRequest(
                "Choose a replay cache between 1 and 1048576 MiB".into(),
            ));
        }
        if self.max_output_mib.is_some_and(|mib| mib > 1_048_576) {
            return Err(crate::PrismError::BadRequest(
                "Choose an output limit of 1 to 1048576 MiB per conversion, or 0 for no limit"
                    .into(),
            ));
        }
        Ok(())
    }
}

impl Default for TranscodeSettings {
    fn default() -> Self {
        Self {
            hw_accel_preference: EncoderPreference::Auto,
            max_concurrent_transcodes: 2,
            hls_segment_duration_secs: 4,
            idle_timeout_minutes: 15,
            temp_cache_max_mb: 4096,
            max_output_mib: 0,
        }
    }
}
