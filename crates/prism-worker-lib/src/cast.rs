//! Casting: short-lived, single-file signed worker URLs for AirPlay and Chromecast receivers.
//!
//! Receivers cannot attach `Authorization: Bearer` headers or run client-side PrismCrypt
//! decryption, so a cast plays a worker-served stream URL (`/api/v1/cast/stream/{token}`, or
//! `/api/v1/cast/hls/{token}/index.m3u8` when container/codec transcoding is needed). Encrypted S3
//! media is decrypted or transcoded on the worker for the cast — a documented exception to the
//! 0-worker-bytes invariant.
//!
//! Security properties:
//! - Only the BLAKE3 hash of the 256-bit random token is stored in `cast_links`.
//! - Scoped to one `media_file_id` (and optional poster artifact of its `item_id`).
//! - Expires after 4 hours (`CAST_TTL_SECS`), revocable immediately via `DELETE /api/v1/cast/links/{id}`,
//!   and invalidated automatically if the originating session signs out or the user/profile loses access.

use std::time::Duration;

use axum::Json;
use axum::body::Body;
use axum::extract::{Path, State};
use axum::http::{HeaderMap, Method, StatusCode, header};
use axum::response::Response;
use chrono::{Duration as ChronoDuration, Utc};
use prism_core::{DriverKind, PrismError, RelPath};
use prism_db::repos::{
    cast as cast_repo, catalog as catalog_repo, phase2 as phase2_repo, profiles as profiles_repo,
    storage as storage_repo, users as users_repo,
};
use prism_protocol::{
    CastConfigResponse, CastDirectResponse, CastLinkResponse, CastReceiver, ClientCapabilitiesDto,
    CreateCastLinkRequest, S3DecryptionParamsDto, SubtitleTrackDto, UpdateCastSettingsRequest,
};
use prism_storage::{EncryptedS3Driver, PresignHeaders, StorageDriver};
use prism_transcode::{MediaStreamProfile, PlaybackDecision, TranscodeRequest, decide_playback};
use uuid::Uuid;

use crate::auth::{AdminUser, AuthUser};
use crate::error::AppResult;
use crate::routes::catalog::{ensure_item_allowed, guess_mime_from_filename, parse_range_header};
use crate::routes::playback::{load_file_key, pick_playable_file, srt_to_vtt};
use crate::state::{ResolvedDriver, WorkerState};

const CAST_TTL_SECS: i64 = 4 * 3600;
/// Where the worker serves Prism's Cast receiver page (register `<origin>/cast-receiver/` as the
/// app's receiver URL in the Google Cast console).
pub const RECEIVER_PATH: &str = "/cast-receiver/";

fn receiver_str(r: CastReceiver) -> &'static str {
    match r {
        CastReceiver::Chromecast => "chromecast",
        CastReceiver::Airplay => "airplay",
    }
}

fn receiver_capabilities(r: CastReceiver, max_bitrate_bps: Option<i64>) -> ClientCapabilitiesDto {
    match r {
        CastReceiver::Chromecast => ClientCapabilitiesDto {
            video_codecs: vec!["h264".into(), "vp9".into(), "av1".into()],
            audio_codecs: vec![
                "aac".into(),
                "mp3".into(),
                "opus".into(),
                "flac".into(),
                "vorbis".into(),
            ],
            containers: vec![
                "mp4".into(),
                "webm".into(),
                "mp3".into(),
                "flac".into(),
                "m4a".into(),
                "ogg".into(),
                "wav".into(),
            ],
            supports_s3_direct_decrypt: false,
            max_bitrate_bps,
        },
        CastReceiver::Airplay => ClientCapabilitiesDto {
            video_codecs: vec!["h264".into(), "hevc".into()],
            audio_codecs: vec!["aac".into(), "mp3".into(), "flac".into(), "alac".into()],
            containers: vec![
                "mp4".into(),
                "m4v".into(),
                "mov".into(),
                "mp3".into(),
                "flac".into(),
                "m4a".into(),
                "m4b".into(),
                "wav".into(),
            ],
            supports_s3_direct_decrypt: false,
            max_bitrate_bps,
        },
    }
}

fn request_origin(headers: &HeaderMap, state: &WorkerState) -> String {
    let proto = headers
        .get("x-forwarded-proto")
        .and_then(|v| v.to_str().ok())
        .filter(|s| *s == "http" || *s == "https")
        .unwrap_or("http");
    let host = headers
        .get("x-forwarded-host")
        .or_else(|| headers.get(header::HOST))
        .and_then(|v| v.to_str().ok())
        .map(str::trim)
        .filter(|s| !s.is_empty());
    match host {
        Some(h) => format!("{proto}://{h}"),
        None => format!("http://{}", state.config.bind_addr),
    }
}

async fn item_subtitle(state: &WorkerState, item: &catalog_repo::MediaItemRow) -> Option<String> {
    let pool = state.db.pool();
    match item.item_kind.as_str() {
        "episode" => {
            let ep: Option<(i32, i32)> = sqlx::query_as(
                "SELECT season_number, episode_number FROM episode_details WHERE item_id = $1",
            )
            .bind(item.id)
            .fetch_optional(pool)
            .await
            .ok()
            .flatten();
            let show_title: Option<String> = sqlx::query_scalar(
                "SELECT s.title FROM media_items p
                 LEFT JOIN media_items s ON s.id = COALESCE(CASE WHEN p.item_kind = 'series' THEN p.id END, p.parent_id)
                 WHERE p.id = $1",
            )
            .bind(item.parent_id)
            .fetch_optional(pool)
            .await
            .ok()
            .flatten();
            match (show_title, ep) {
                (Some(sh), Some((s, e))) => Some(format!("{sh} · S{s}E{e}")),
                (Some(sh), None) => Some(sh),
                (None, Some((s, e))) => Some(format!("S{s}E{e}")),
                (None, None) => None,
            }
        }
        "track" => phase2_repo::get_music_track_details(pool, item.id)
            .await
            .ok()
            .flatten()
            .and_then(|t| t.artist_name.or(t.album_artist)),
        "audiobook" => phase2_repo::get_audiobook_details(pool, item.id)
            .await
            .ok()
            .flatten()
            .and_then(|a| a.author),
        "podcast_episode" => phase2_repo::get_podcast_episode_details(pool, item.id)
            .await
            .ok()
            .flatten()
            .and_then(|p| p.show_name),
        _ => item.year.map(|y: i32| y.to_string()),
    }
}

/// `POST /api/v1/cast/links`: mints a short-lived, single-file signed URL for a receiver.
pub async fn create_link(
    State(state): State<WorkerState>,
    auth: AuthUser,
    headers: HeaderMap,
    Json(req): Json<CreateCastLinkRequest>,
) -> AppResult<(StatusCode, Json<CastLinkResponse>)> {
    let scope = auth.scope(&state).await?;
    let pool = state.db.pool();
    let item = catalog_repo::get_media_item(pool, req.item_id)
        .await?
        .ok_or_else(|| PrismError::NotFound("media item not found".into()))?;
    if !users_repo::check_library_access(pool, &auth.user, item.library_id, false).await? {
        return Err(PrismError::Forbidden("no access to library".into()).into());
    }
    let restrictions = ensure_item_allowed(&state, &auth, item.id).await?;
    let profile_id = auth.active_profile_id(&state).await?;

    let files = catalog_repo::list_media_files_for_item(pool, item.id).await?;
    let primary_file = pick_playable_file(&files, req.media_file_id)
        .ok_or_else(|| PrismError::NotFound("no playable media file attached to item".into()))?;

    let source = storage_repo::get_source(pool, primary_file.source_id)
        .await?
        .ok_or_else(|| PrismError::NotFound("source not found".into()))?;
    let driver_kind = if source.driver_kind == "s3" {
        DriverKind::S3
    } else {
        DriverKind::LocalFs
    };
    let custom = req.custom_receiver && req.receiver == CastReceiver::Chromecast;
    let mut caps = receiver_capabilities(req.receiver, restrictions.max_bitrate_bps);
    // Prism's receiver decrypts PrismCrypt itself, so encrypted S3 files that play as-is go
    // straight from the bucket to the device.
    caps.supports_s3_direct_decrypt = custom;
    let profile = MediaStreamProfile {
        driver_kind,
        is_encrypted_s3: primary_file.is_encrypted_s3,
        container: primary_file.container.clone(),
        video_codec: primary_file.video_codec.clone(),
        audio_codec: primary_file.audio_codec.clone(),
        bitrate_bps: primary_file.bitrate_bps,
        filename: primary_file.filename.clone(),
    };
    let decision = decide_playback(&profile, &caps);
    let direct = custom
        && driver_kind == DriverKind::S3
        && matches!(decision, PlaybackDecision::DirectS3 { .. });

    let link_id = Uuid::now_v7();
    let token = prism_crypto::generate_opaque_token();
    let token_hash = prism_crypto::hash_token(&token);
    let expires_at = Utc::now() + ChronoDuration::seconds(CAST_TTL_SECS);

    let prog = catalog_repo::get_progress(pool, scope, item.id).await?;
    let start_ms = prog
        .filter(|p| !p.completed && p.position_ms > 0)
        .map(|p| p.position_ms);

    let origin = request_origin(&headers, &state);
    let (url, content_type) = match decision {
        PlaybackDecision::WorkerHls { mode, .. } => {
            let rel_key = RelPath::parse(&primary_file.storage_key)?;
            let driver = state.resolve_source_driver(&source).await?;
            let (input_path, cleanup_input) = match driver {
                ResolvedDriver::Local(local) => (local.resolve_existing(&rel_key)?, false),
                ResolvedDriver::S3(s3) => {
                    let tmp_path = state
                        .transcode_dir
                        .join(format!("cast_{link_id}_{}", primary_file.filename));
                    let bytes = if primary_file.is_encrypted_s3 {
                        let fk = load_file_key(&state, primary_file.source_object_id).await?;
                        let enc = EncryptedS3Driver::new(s3);
                        let ct_size = primary_file
                            .ciphertext_size_bytes
                            .unwrap_or(primary_file.size_bytes)
                            as u64;
                        enc.read_decrypted_range(
                            &rel_key,
                            &fk,
                            ct_size,
                            0..primary_file.size_bytes as u64,
                        )
                        .await?
                    } else {
                        s3.read_range(&rel_key, 0..primary_file.size_bytes as u64)
                            .await?
                    };
                    tokio::fs::write(&tmp_path, &bytes).await.map_err(|e| {
                        PrismError::Transcode(format!("write cast temp input failed: {e}"))
                    })?;
                    (tmp_path, true)
                }
            };
            state
                .transcoder
                .start_session(TranscodeRequest {
                    session_id: link_id,
                    input_path,
                    cleanup_input_on_stop: cleanup_input,
                    mode,
                    start_position_ms: None,
                    max_bitrate_bps: caps.max_bitrate_bps,
                })
                .await?;
            (
                format!("{origin}/api/v1/cast/hls/{token}/index.m3u8"),
                "application/x-mpegURL".to_string(),
            )
        }
        PlaybackDecision::DirectS3 { .. } | PlaybackDecision::WorkerDirectStream { .. } => (
            format!("{origin}/api/v1/cast/stream/{token}"),
            guess_mime_from_filename(&primary_file.filename).to_string(),
        ),
    };

    cast_repo::insert_cast_link(
        pool,
        link_id,
        &token_hash,
        auth.user.id,
        Some(auth.session_id),
        profile_id,
        item.id,
        primary_file.id,
        receiver_str(req.receiver),
        direct,
        expires_at,
    )
    .await?;

    let poster_url = item
        .poster_artifact_id
        .map(|_| format!("{origin}/api/v1/cast/poster/{token}"));
    let subtitle = item_subtitle(&state, &item).await;
    let subtitles = files
        .iter()
        // The receiver reads WebVTT; SRT is converted, ASS isn't offered.
        .filter(|f| {
            let name = f.filename.to_ascii_lowercase();
            f.role == "subtitle" && (name.ends_with(".srt") || name.ends_with(".vtt"))
        })
        .map(|sub| SubtitleTrackDto {
            id: sub.id,
            label: crate::sidecar_subs::track_label(
                sub.language.as_deref(),
                sub.is_forced,
                sub.is_sdh,
                &sub.filename,
            ),
            language: sub.language.clone(),
            format: "vtt".into(),
            url: format!("{origin}/api/v1/cast/subtitles/{token}/{}", sub.id),
            is_default: sub.is_default,
            is_forced: sub.is_forced,
        })
        .collect();

    Ok((
        StatusCode::CREATED,
        Json(CastLinkResponse {
            id: link_id,
            url,
            content_type,
            expires_at,
            title: item.title,
            subtitle,
            poster_url,
            duration_ms: item.duration_ms,
            start_ms,
            direct,
            subtitles,
        }),
    ))
}

/// `GET /api/v1/cast/direct/{token}`: a presigned S3 URL (and the key, when encrypted) for a
/// `direct` link's file, so Prism's Cast receiver plays it with no worker media bytes. The URL
/// expires with the link (or in two hours, whichever comes first).
pub async fn direct(
    State(state): State<WorkerState>,
    Path(token): Path<String>,
) -> AppResult<Json<CastDirectResponse>> {
    let (link, _item) = resolve_valid_link(&state, &token).await?;
    if !link.direct {
        return Err(PrismError::NotFound(
            "this cast link has no direct S3 delivery; play its stream URL".into(),
        )
        .into());
    }
    let pool = state.db.pool();
    let file = catalog_repo::get_media_file_joined(pool, link.media_file_id)
        .await?
        .filter(|f| f.item_id == link.item_id)
        .ok_or_else(|| PrismError::NotFound("media file not found".into()))?;
    let source = storage_repo::get_source(pool, file.source_id)
        .await?
        .ok_or_else(|| PrismError::NotFound("source not found".into()))?;
    let ResolvedDriver::S3(s3) = state.resolve_source_driver(&source).await? else {
        return Err(PrismError::NotFound("the cast file is no longer on S3".into()).into());
    };
    let left = (link.expires_at - Utc::now()).num_seconds().clamp(60, 7200) as u64;
    let ttl = Duration::from_secs(left);
    let expires_at = Utc::now() + ChronoDuration::seconds(left as i64);
    let rel_key = RelPath::parse(&file.storage_key)?;
    let content_type = guess_mime_from_filename(&file.filename).to_string();
    if file.is_encrypted_s3 {
        let fk = load_file_key(&state, file.source_object_id).await?;
        let ct_size = file.ciphertext_size_bytes.unwrap_or(file.size_bytes) as u64;
        let p = EncryptedS3Driver::new(s3)
            .presign_direct_encrypted(file.source_object_id, &rel_key, &fk, ct_size, ttl)
            .await?;
        return Ok(Json(CastDirectResponse {
            url: p.url.to_string(),
            content_type,
            decryption: Some(S3DecryptionParamsDto {
                source_object_id: p.source_object_id,
                cipher_suite: p.cipher_suite,
                chunk_size_bytes: p.chunk_size_bytes,
                plaintext_size_bytes: p.plaintext_size_bytes,
                ciphertext_size_bytes: p.ciphertext_size_bytes,
                file_salt_b64: p.file_salt_b64,
                file_key_b64: p.file_key_b64,
            }),
            expires_at,
        }));
    }
    let url = s3
        .presign_get(
            &rel_key,
            ttl,
            PresignHeaders {
                content_type: Some(content_type.clone()),
                content_disposition: None,
            },
        )
        .await?
        .ok_or_else(|| PrismError::Storage("failed to presign S3 GET".into()))?;
    Ok(Json(CastDirectResponse {
        url: url.to_string(),
        content_type,
        decryption: None,
        expires_at,
    }))
}

// ---- Receiver configuration --------------------------------------------------------------------

/// Normalizes a Cast app ID (8 hex digits, as the Cast console issues them). Empty means none.
fn normalize_app_id(raw: Option<&str>) -> Result<Option<String>, PrismError> {
    let Some(id) = raw.map(str::trim).filter(|s| !s.is_empty()) else {
        return Ok(None);
    };
    if id.len() != 8 || !id.chars().all(|c| c.is_ascii_hexdigit()) {
        return Err(PrismError::BadRequest(
            "A Cast app ID is 8 hexadecimal characters, like 1A2B3C4D.".into(),
        ));
    }
    Ok(Some(id.to_ascii_uppercase()))
}

/// The Admin → Server setting wins, then `PRISM_CAST_APP_ID`, then Google's Default Media
/// Receiver. A malformed env value is ignored.
fn effective_app_id(stored: Option<String>, env: Option<&str>) -> (Option<String>, &'static str) {
    let env = env.and_then(|v| normalize_app_id(Some(v)).ok().flatten());
    match (stored, env) {
        (Some(id), _) => (Some(id), "setting"),
        (None, Some(id)) => (Some(id), "env"),
        (None, None) => (None, "default"),
    }
}

async fn cast_config(state: &WorkerState) -> AppResult<CastConfigResponse> {
    let stored: Option<String> =
        sqlx::query_scalar("SELECT cast_receiver_app_id FROM worker_config LIMIT 1")
            .fetch_optional(state.db.pool())
            .await
            .map_err(|e| PrismError::Database(format!("read cast settings failed: {e}")))?
            .flatten();
    let (receiver_app_id, source) =
        effective_app_id(stored, state.config.cast_receiver_app_id.as_deref());
    Ok(CastConfigResponse {
        receiver_app_id,
        source: source.into(),
        receiver_path: RECEIVER_PATH.into(),
    })
}

/// `GET /api/v1/cast/config`: the receiver app senders launch.
pub async fn get_config(
    State(state): State<WorkerState>,
    _auth: AuthUser,
) -> AppResult<Json<CastConfigResponse>> {
    Ok(Json(cast_config(&state).await?))
}

/// `PUT /api/v1/admin/settings/cast`: sets or clears the receiver app ID.
pub async fn update_settings(
    State(state): State<WorkerState>,
    _admin: AdminUser,
    Json(req): Json<UpdateCastSettingsRequest>,
) -> AppResult<Json<CastConfigResponse>> {
    let id = normalize_app_id(req.receiver_app_id.as_deref())?;
    sqlx::query("UPDATE worker_config SET cast_receiver_app_id = $1")
        .bind(id)
        .execute(state.db.pool())
        .await
        .map_err(|e| PrismError::Database(format!("save cast settings failed: {e}")))?;
    Ok(Json(cast_config(&state).await?))
}

/// `DELETE /api/v1/cast/links/{link_id}`: revokes a cast link and stops any HLS transcode for it.
pub async fn revoke_link(
    State(state): State<WorkerState>,
    auth: AuthUser,
    Path(link_id): Path<Uuid>,
) -> AppResult<StatusCode> {
    if !cast_repo::revoke_cast_link(state.db.pool(), auth.user.id, link_id).await? {
        return Err(PrismError::NotFound("cast link not found".into()).into());
    }
    state.transcoder.stop_session(link_id).await;
    Ok(StatusCode::NO_CONTENT)
}

async fn resolve_valid_link(
    state: &WorkerState,
    token: &str,
) -> Result<(cast_repo::CastLinkRow, catalog_repo::MediaItemRow), PrismError> {
    let pool = state.db.pool();
    let hash = prism_crypto::hash_token(token);
    let link = cast_repo::lookup_active_cast_link(pool, &hash)
        .await?
        .ok_or_else(|| {
            PrismError::Unauthorized("cast link is invalid, expired or revoked".into())
        })?;

    let user = users_repo::get_user_by_id(pool, link.user_id)
        .await?
        .ok_or_else(|| PrismError::Unauthorized("cast user not found".into()))?;
    let item = catalog_repo::get_media_item(pool, link.item_id)
        .await?
        .ok_or_else(|| PrismError::NotFound("media item not found".into()))?;
    if !users_repo::check_library_access(pool, &user, item.library_id, false).await? {
        return Err(PrismError::Unauthorized(
            "library access was revoked for this cast link".into(),
        ));
    }
    let restrictions =
        profiles_repo::resolve_restrictions(pool, link.user_id, link.profile_id).await?;
    if !profiles_repo::item_allowed(pool, item.id, &restrictions).await? {
        return Err(PrismError::Unauthorized(
            "profile limits block this cast item".into(),
        ));
    }
    Ok((link, item))
}

/// `GET` / `HEAD /api/v1/cast/stream/{token}`: ranged byte stream for the link's single file.
pub async fn stream(
    State(state): State<WorkerState>,
    method: Method,
    Path(token): Path<String>,
    headers: HeaderMap,
) -> AppResult<Response> {
    let (link, item) = resolve_valid_link(&state, &token).await?;
    let pool = state.db.pool();
    let file = catalog_repo::get_media_file_joined(pool, link.media_file_id)
        .await?
        .filter(|f| f.item_id == link.item_id)
        .ok_or_else(|| PrismError::NotFound("media file not found".into()))?;
    let source = storage_repo::get_source(pool, file.source_id)
        .await?
        .ok_or_else(|| PrismError::NotFound("source not found".into()))?;
    let total_size = file.size_bytes as u64;
    let (start, end, is_partial) = parse_range_header(&headers, total_size)?;
    let content_type = guess_mime_from_filename(&file.filename);
    let slice_len = end.saturating_sub(start);

    let mut builder = Response::builder()
        .status(if is_partial {
            StatusCode::PARTIAL_CONTENT
        } else {
            StatusCode::OK
        })
        .header(header::CONTENT_TYPE, content_type)
        .header(header::ACCEPT_RANGES, "bytes")
        .header(header::CACHE_CONTROL, "no-store")
        .header(
            header::ACCESS_CONTROL_EXPOSE_HEADERS,
            "Content-Length, Content-Range, Accept-Ranges",
        )
        .header(header::CONTENT_LENGTH, slice_len.to_string());

    if is_partial {
        builder = builder.header(
            header::CONTENT_RANGE,
            format!("bytes {start}-{}/{total_size}", end.saturating_sub(1)),
        );
    }

    if method == Method::HEAD {
        return builder
            .body(Body::empty())
            .map_err(|e| PrismError::Internal(format!("cast HEAD build failed: {e}")).into());
    }

    let driver = state.resolve_source_driver(&source).await?;
    let data = crate::analysis::read_file_range(&state, &file, &driver, start..end).await?;

    let mut res = builder
        .body(Body::from(data))
        .map_err(|e| PrismError::Internal(format!("cast response build failed: {e}")))?;
    res.extensions_mut().insert(crate::dashboard::TrafficTag {
        user_id: Some(link.user_id),
        library_id: Some(item.library_id),
        kind: "stream",
    });
    Ok(res)
}

/// `GET /api/v1/cast/hls/{token}/{filename}`: token-scoped HLS playlist and segments.
pub async fn hls_asset(
    State(state): State<WorkerState>,
    Path((token, filename)): Path<(String, String)>,
) -> AppResult<Response> {
    let (link, item) = resolve_valid_link(&state, &token).await?;
    let path = state
        .transcoder
        .resolve_segment_path(link.id, &filename)
        .await?;
    let bytes = tokio::fs::read(&path)
        .await
        .map_err(|e| PrismError::NotFound(format!("failed to read cast HLS asset: {e}")))?;
    let content_type = if filename.ends_with(".m3u8") {
        "application/vnd.apple.mpegurl"
    } else if filename.ends_with(".m4s") {
        "video/iso.segment"
    } else {
        "video/mp4"
    };
    let mut res = Response::builder()
        .status(StatusCode::OK)
        .header(header::CONTENT_TYPE, content_type)
        .header(header::CACHE_CONTROL, "no-store")
        .body(Body::from(bytes))
        .map_err(|e| PrismError::Internal(format!("build cast HLS response failed: {e}")))?;
    res.extensions_mut().insert(crate::dashboard::TrafficTag {
        user_id: Some(link.user_id),
        library_id: Some(item.library_id),
        kind: "transcode",
    });
    Ok(res)
}

/// `GET /api/v1/cast/subtitles/{token}/{file_id}`: one of the link's item's sidecar subtitles as
/// WebVTT (SRT is converted), for the receiver's text tracks.
pub async fn subtitle(
    State(state): State<WorkerState>,
    Path((token, file_id)): Path<(String, Uuid)>,
) -> AppResult<Response> {
    let (link, _item) = resolve_valid_link(&state, &token).await?;
    let pool = state.db.pool();
    let file = catalog_repo::get_media_file_joined(pool, file_id)
        .await?
        .filter(|f| f.item_id == link.item_id && f.role == "subtitle")
        .ok_or_else(|| PrismError::NotFound("subtitle not found".into()))?;
    let source = storage_repo::get_source(pool, file.source_id)
        .await?
        .ok_or_else(|| PrismError::NotFound("source not found".into()))?;
    let driver = state.resolve_source_driver(&source).await?;
    let raw =
        crate::analysis::read_file_range(&state, &file, &driver, 0..file.size_bytes as u64).await?;
    let text = String::from_utf8_lossy(&raw);
    let vtt = if file.filename.to_ascii_lowercase().ends_with(".srt") {
        srt_to_vtt(&text)
    } else {
        text.into_owned()
    };
    Response::builder()
        .status(StatusCode::OK)
        .header(header::CONTENT_TYPE, "text/vtt; charset=utf-8")
        .header(header::CACHE_CONTROL, "no-store")
        .body(Body::from(vtt))
        .map_err(|e| PrismError::Internal(format!("subtitle response failed: {e}")).into())
}

/// `GET /api/v1/cast/poster/{token}`: token-scoped poster artwork for the cast receiver UI.
pub async fn poster(
    State(state): State<WorkerState>,
    Path(token): Path<String>,
) -> AppResult<Response> {
    let (_link, item) = resolve_valid_link(&state, &token).await?;
    let artifact_id = item
        .poster_artifact_id
        .ok_or_else(|| PrismError::NotFound("item has no poster".into()))?;
    let row = catalog_repo::get_content_artifact(state.db.pool(), artifact_id)
        .await?
        .ok_or_else(|| PrismError::NotFound("poster artifact not found".into()))?;
    let bytes = tokio::fs::read(&row.cache_path)
        .await
        .map_err(|e| PrismError::NotFound(format!("poster file missing: {e}")))?;
    let mut res = Response::builder()
        .status(StatusCode::OK)
        .header(header::CONTENT_TYPE, row.mime_type)
        .header(header::CACHE_CONTROL, "private, max-age=3600")
        .body(Body::from(bytes))
        .map_err(|e| PrismError::Internal(format!("poster response failed: {e}")))?;
    res.extensions_mut().insert(crate::dashboard::TrafficTag {
        user_id: None,
        library_id: None,
        kind: "artwork",
    });
    Ok(res)
}

#[cfg(test)]
mod tests {
    use super::{effective_app_id, normalize_app_id};

    #[test]
    fn app_ids_are_eight_hex_digits() {
        assert_eq!(normalize_app_id(None).unwrap(), None);
        assert_eq!(normalize_app_id(Some("  ")).unwrap(), None);
        assert_eq!(
            normalize_app_id(Some(" 1a2b3c4d ")).unwrap().as_deref(),
            Some("1A2B3C4D")
        );
        assert!(normalize_app_id(Some("1A2B3C4")).is_err());
        assert!(normalize_app_id(Some("1A2B3C4G")).is_err());
    }

    #[test]
    fn the_setting_beats_the_env_var() {
        assert_eq!(effective_app_id(None, None), (None, "default"));
        assert_eq!(
            effective_app_id(None, Some("abcdef12")),
            (Some("ABCDEF12".into()), "env")
        );
        assert_eq!(effective_app_id(None, Some("nope")), (None, "default"));
        assert_eq!(
            effective_app_id(Some("11112222".into()), Some("ABCDEF12")),
            (Some("11112222".into()), "setting")
        );
    }
}
