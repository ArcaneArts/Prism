use axum::Json;
use axum::body::Body;
use axum::extract::{Path, Query, State};
use axum::http::{HeaderMap, StatusCode, header};
use axum::response::{IntoResponse, Response};
use chrono::{DateTime, Duration, SubsecRound, Utc};
use prism_core::{DeliveryMode, DriverKind, PrismError, RelPath};
use prism_crypto::PrismCryptFileKey;
use prism_db::repos::{
    catalog as catalog_repo,
    playback::{FileLink, PlaybackGrant, PlaybackPurpose, find_file_link, lock_playback},
    profiles::ProfileScope,
    storage as storage_repo, users as users_repo,
};
use prism_protocol::{
    ApiErrorResponse, CreatePlaybackSessionRequest, PlaybackSessionResponse, RenewedPlaybackDto,
    S3DecryptionParamsDto, SeriesTracksDto, SubtitleTrackDto,
};
use prism_storage::{EncryptedS3Driver, PresignHeaders, S3Driver, StorageDriver};
use prism_transcode::{
    BitrateLimit, MediaStreamProfile, PendingOpen, PlaybackAudio, PlaybackDecision, TranscodeMode,
    decision::{VideoRetry, decide_playback_with_retry},
    detect_hwaccel_backends,
    session::FailureKind,
};
use serde::Deserialize;
use uuid::Uuid;

use crate::auth::{AdminUser, AuthUser};
use crate::dashboard::{ConversionReceipt, OpenedPlayback};
use crate::embedded_subs;
use crate::error::AppResult;
use crate::routes::catalog::guess_mime_from_filename;
use crate::state::{ResolvedDriver, WorkerState};

/// How long a signed S3 playback link lasts: 2 hours, or `PRISM_PLAYBACK_LINK_TTL_SECS` (at
/// least 10 s; tests use a short one to watch a link renew mid-playback).
fn playback_link_expiry(cast_deadline: Option<DateTime<Utc>>) -> AppResult<DateTime<Utc>> {
    let now = Utc::now();
    if let Some(deadline) = cast_deadline {
        if deadline - now < Duration::seconds(1) {
            return Err(PrismError::Unauthorized("cast link expired".into()).into());
        }
        return Ok(deadline.min(now + Duration::hours(2)).trunc_subsecs(0));
    }
    let secs = std::env::var("PRISM_PLAYBACK_LINK_TTL_SECS")
        .ok()
        .and_then(|value| value.trim().parse::<i64>().ok())
        .filter(|seconds| *seconds >= 10)
        .unwrap_or(7200);
    Duration::try_seconds(secs)
        .and_then(|ttl| now.trunc_subsecs(0).checked_add_signed(ttl))
        .ok_or_else(|| PrismError::Storage("invalid playback link lifetime".into()).into())
}

/// A signed S3 link to one file, with what decrypts it when the file is encrypted.
pub(crate) struct SignedLink {
    pub url: String,
    pub expires_at: DateTime<Utc>,
    pub decryption: Option<S3DecryptionParamsDto>,
}

pub(crate) async fn sign_s3_link(
    state: &WorkerState,
    s3: S3Driver,
    file: &catalog_repo::MediaFileJoinedRow,
    cast_deadline: Option<DateTime<Utc>>,
) -> AppResult<SignedLink> {
    let rel_key = RelPath::parse(&file.storage_key)?;
    let file_key = if file.is_encrypted_s3 {
        Some(load_file_key(state, file.source_object_id).await?)
    } else {
        None
    };
    let expires_at = playback_link_expiry(cast_deadline)?;
    if let Some(file_key) = file_key {
        let enc = EncryptedS3Driver::new(s3);
        let ct_size = file.ciphertext_size_bytes.unwrap_or(file.size_bytes) as u64;
        let presigned = enc
            .presign_direct_encrypted(
                file.source_object_id,
                &rel_key,
                &file_key,
                ct_size,
                expires_at,
            )
            .await?;
        return Ok(SignedLink {
            url: presigned.url.to_string(),
            expires_at,
            decryption: Some(S3DecryptionParamsDto {
                source_object_id: presigned.source_object_id,
                cipher_suite: presigned.cipher_suite,
                chunk_size_bytes: presigned.chunk_size_bytes,
                plaintext_size_bytes: presigned.plaintext_size_bytes,
                ciphertext_size_bytes: presigned.ciphertext_size_bytes,
                file_salt_b64: presigned.file_salt_b64,
                file_key_b64: presigned.file_key_b64,
            }),
        });
    }
    let url = s3
        .presign_get(
            &rel_key,
            expires_at,
            PresignHeaders {
                content_type: Some(guess_mime_from_filename(&file.filename).into()),
                content_disposition: None,
            },
        )
        .await?
        .ok_or_else(|| PrismError::Storage("failed to presign S3 GET".into()))?;
    Ok(SignedLink {
        url: url.to_string(),
        expires_at,
        decryption: None,
    })
}

pub(crate) fn stream_profile(
    file: &catalog_repo::MediaFileJoinedRow,
    driver_kind: DriverKind,
    audio_stream_index: Option<i32>,
) -> prism_core::Result<MediaStreamProfile> {
    Ok(MediaStreamProfile {
        driver_kind,
        is_encrypted_s3: file.is_encrypted_s3,
        container: file.container.clone(),
        video_codec: file.video_codec.clone(),
        hdr: prism_media::probe::hdr_source(&file.probe_data),
        video_long_edge: file
            .width
            .zip(file.height)
            .map(|(width, height)| width.max(height)),
        audio: PlaybackAudio::select(
            prism_media::probe::audio_streams(&file.probe_data),
            audio_stream_index,
            file.audio_codec.clone(),
            file.channels,
        )?,
        bitrate_bps: file.bitrate_bps,
        filename: file.filename.clone(),
    })
}

async fn episode_tracks(
    state: &WorkerState,
    scope: ProfileScope,
    item: &catalog_repo::MediaItemRow,
    file: &catalog_repo::MediaFileJoinedRow,
    restrictions: &prism_db::repos::profiles::ContentRestrictions,
    requested: Option<i32>,
) -> prism_core::Result<Option<SeriesTracksDto>> {
    if item.item_kind != "episode" {
        return Ok(None);
    }
    let Some(series) = users_repo::series_languages(state.db.pool(), scope, item.id).await? else {
        return Ok(None);
    };
    if !prism_db::repos::profiles::item_allowed(state.db.pool(), series.series_id, restrictions)
        .await?
    {
        return Ok(None);
    }
    let audio_stream_index = requested.or_else(|| {
        let wanted = series.audio_language?;
        prism_media::probe::audio_streams(&file.probe_data)
            .into_iter()
            .filter(|track| {
                track
                    .language
                    .as_deref()
                    .and_then(crate::sidecar_subs::track_language)
                    .as_deref()
                    == Some(wanted.as_str())
            })
            .min_by_key(|track| !track.is_default)
            .map(|track| track.index)
    });
    Ok(Some(SeriesTracksDto {
        series_id: series.series_id,
        profile_key: scope.key(),
        audio_stream_index,
        subtitle_language: series.subtitle_language,
    }))
}

pub async fn create_playback_session(
    State(state): State<WorkerState>,
    auth: AuthUser,
    headers: HeaderMap,
    Json(req): Json<CreatePlaybackSessionRequest>,
) -> AppResult<Json<PlaybackSessionResponse>> {
    let item = catalog_repo::get_media_item(state.db.pool(), req.item_id)
        .await?
        .ok_or_else(|| PrismError::NotFound("media item not found".into()))?;
    if !users_repo::check_library_access(state.db.pool(), &auth.user, item.library_id, false)
        .await?
    {
        return Err(PrismError::Forbidden("no access to library".into()).into());
    }
    // Rating ceiling + bitrate cap of the account and its active (kids) profile.
    let restrictions = crate::routes::catalog::ensure_item_allowed(&state, &auth, item.id).await?;

    let files = catalog_repo::list_media_files_for_item(state.db.pool(), item.id).await?;
    let primary_file = pick_playable_file(&files, req.media_file_id)
        .ok_or_else(|| PrismError::NotFound("no playable media file attached to item".into()))?;

    let source = storage_repo::get_source(state.db.pool(), primary_file.source_id)
        .await?
        .ok_or_else(|| PrismError::NotFound("source not found".into()))?;

    let driver_kind = if source.driver_kind == "s3" {
        DriverKind::S3
    } else {
        DriverKind::LocalFs
    };

    // Enforce the account / profile bitrate cap (transcode ceiling when the file exceeds it).
    let mut effective_caps = req.capabilities.clone();
    if let Some(user_cap) = restrictions.max_bitrate_bps {
        effective_caps.max_bitrate_bps = Some(match effective_caps.max_bitrate_bps {
            Some(client_cap) => client_cap.min(user_cap),
            None => user_cap,
        });
    }

    let scope = ProfileScope::new(auth.user.id, restrictions.profile_id);
    let series_tracks = episode_tracks(
        &state,
        scope,
        &item,
        primary_file,
        &restrictions,
        req.audio_stream_index,
    )
    .await?;
    let audio = series_tracks
        .as_ref()
        .map_or(req.audio_stream_index, |tracks| tracks.audio_stream_index);
    let profile = stream_profile(primary_file, driver_kind, audio)?;
    let retry = if req.retry_video_decode {
        Some(VideoRetry::Decode)
    } else {
        req.retry_capped_video.then_some(VideoRetry::CappedCopy)
    };
    let decision = decide_playback_with_retry(&profile, &effective_caps, retry)?;
    let mut attempt = match (&decision, headers.get("X-Prism-Playback-Request")) {
        (PlaybackDecision::WorkerHls { .. }, Some(value)) => {
            let request = value
                .to_str()
                .ok()
                .and_then(|text| Uuid::parse_str(text).ok())
                .ok_or_else(|| PrismError::BadRequest("Invalid playback request ID.".into()))?;
            Some(
                state
                    .live
                    .conversion_attempt(auth.session_id, request)
                    .await,
            )
        }
        _ => None,
    };
    let previous = attempt.as_deref().copied().flatten();
    let session_id = previous.map_or_else(prism_core::new_id, |receipt| receipt.session_id);

    // Collect external sidecar subtitle tracks attached to this item
    let markers = crate::markers::marker_dtos(&state, item.id).await?;
    let mut subtitles: Vec<SubtitleTrackDto> = files
        .iter()
        .filter(|f| f.role == "subtitle")
        .map(|sub| {
            let ext = sub
                .filename
                .rsplit_once('.')
                .map(|(_, e)| e.to_ascii_lowercase())
                .unwrap_or_else(|| "vtt".into());
            SubtitleTrackDto {
                id: sub.id,
                label: crate::sidecar_subs::track_label(
                    sub.language.as_deref(),
                    sub.is_forced,
                    sub.is_sdh,
                    &sub.filename,
                ),
                language: sub.language.clone(),
                format: ext.clone(),
                url: if ext == "srt" {
                    format!("/api/v1/subtitles/{}?format=vtt", sub.id)
                } else {
                    format!("/api/v1/subtitles/{}", sub.id)
                },
                is_default: sub.is_default,
                is_forced: sub.is_forced,
                stream_index: None,
            }
        })
        .collect();
    embedded_subs::list(&mut subtitles, primary_file, |track| {
        format!(
            "/api/v1/subtitles/{}/{}",
            primary_file.id, track.stream_index
        )
    });

    let driver = state.resolve_source_driver(&source).await?;
    let file_duration_ms = prism_media::probe::format_duration_ms(&primary_file.probe_data)
        .or_else(|| primary_file.probe_data["duration_ms"].as_i64())
        .filter(|duration| *duration > 0 && *duration < i64::MAX);
    let duration_ms = file_duration_ms.or(item.duration_ms);

    let mut pending = None;
    let mut native_link_hash = None;
    let mut file_link_hash = None;
    let mut response = match &decision {
        PlaybackDecision::DirectS3 { reason } => {
            let ResolvedDriver::S3(s3) = driver else {
                return Err(
                    PrismError::Internal("DirectS3 decision on non-S3 driver".into()).into(),
                );
            };
            let link = sign_s3_link(&state, s3, primary_file, None).await?;
            PlaybackSessionResponse {
                session_id,
                media_file_id: primary_file.id,
                series_tracks,
                delivery: DeliveryMode::S3Direct,
                stream_url: link.url,
                content_type: Some(guess_mime_from_filename(&primary_file.filename).into()),
                cloud_download: false,
                native_stream_url: None,
                native_hls_url: None,
                stream_start_ms: None,
                expires_at: Some(link.expires_at),
                decryption: link.decryption,
                subtitles,
                duration_ms,
                decision_reason: reason.clone(),
                markers,
            }
        }
        PlaybackDecision::WorkerDirectStream { reason } => {
            let token = prism_crypto::generate_opaque_token();
            let hash = Some(prism_crypto::hash_token(&token));
            // The relay learns its links from the live list. Direct ones are stored, so a
            // film continues after the worker restarts.
            if auth.via_relay {
                native_link_hash = hash;
            } else {
                file_link_hash = hash;
            }
            let native = format!("/api/v1/stream/{session_id}/native/{token}");
            let cloud_download = match &driver {
                ResolvedDriver::Local(local) => RelPath::parse(&primary_file.storage_key)
                    .and_then(|path| local.resolve_existing(&path))
                    .is_ok_and(|path| crate::cloud_files::is_cloud_only(&path)),
                ResolvedDriver::S3(_) => false,
            };
            PlaybackSessionResponse {
                session_id,
                media_file_id: primary_file.id,
                series_tracks,
                delivery: DeliveryMode::WorkerStream,
                stream_url: if auth.via_relay {
                    native.clone()
                } else {
                    format!("/api/v1/stream/{}", primary_file.id)
                },
                content_type: Some(guess_mime_from_filename(&primary_file.filename).into()),
                cloud_download,
                native_stream_url: Some(native),
                native_hls_url: None,
                stream_start_ms: None,
                expires_at: None,
                decryption: None,
                subtitles,
                duration_ms,
                decision_reason: reason.clone(),
                markers,
            }
        }
        PlaybackDecision::WorkerHls { plan, reason } => {
            let seek_duration_ms =
                if primary_file.video_codec.is_none() && primary_file.role != "audiobook_part" {
                    duration_ms.filter(|duration| *duration > 0)
                } else {
                    file_duration_ms
                };
            let start_position_ms = match (req.start_position_ms, seek_duration_ms) {
                (Some(start), Some(duration)) => Some(start.min((duration - 1000).max(0))),
                (start, _) => start,
            };
            let (stream_start_ms, decision_reason) = if let Some(receipt) = previous {
                if receipt.requested_start_ms != req.start_position_ms {
                    return Err(PrismError::Conflict(
                        "Playback position changed. Reopen playback.".into(),
                    )
                    .into());
                }
                (Some(receipt.stream_start_ms), reason.clone())
            } else {
                let job = crate::transcode_input::start(
                    &state,
                    primary_file,
                    driver,
                    session_id,
                    *plan,
                    start_position_ms,
                )
                .await?;
                let start = job.stream_start_ms;
                let description = match &job.video_encoder {
                    Some(encoder) => format!("{reason} · {encoder}"),
                    None => reason.clone(),
                };
                pending = Some(job);
                (Some(start), description)
            };
            let token = prism_crypto::generate_opaque_token();
            native_link_hash = Some(prism_crypto::hash_token(&token));

            PlaybackSessionResponse {
                session_id,
                media_file_id: primary_file.id,
                series_tracks,
                delivery: DeliveryMode::WorkerHls,
                stream_url: format!("/api/v1/transcode/{session_id}/index.m3u8"),
                content_type: None,
                cloud_download: false,
                native_stream_url: None,
                native_hls_url: Some(format!(
                    "/api/v1/transcode/{session_id}/native/{token}/index.m3u8"
                )),
                stream_start_ms,
                expires_at: None,
                decryption: None,
                subtitles,
                duration_ms,
                decision_reason,
                markers,
            }
        }
    };
    let mut opened = playback_record(
        &auth,
        restrictions.profile_id,
        &response,
        &item,
        primary_file,
        &decision,
    );
    opened.native_link_hash = native_link_hash;
    if auth.via_relay && !response.subtitles.is_empty() {
        let token = prism_crypto::generate_opaque_token();
        opened.subtitle_link_hash = Some(prism_crypto::hash_token(&token));
        for subtitle in &mut response.subtitles {
            subtitle.url = format!(
                "/api/v1/subtitles/{session_id}/native/{token}/{}",
                subtitle.id
            );
        }
    }
    let mut grant = match lock_playback(
        state.db.pool(),
        auth.session_id,
        scope,
        item.library_id,
        primary_file,
        PlaybackPurpose::Stream,
    )
    .await
    .and_then(|grant| {
        if let (Some(_), PlaybackDecision::WorkerHls { plan, .. }) = (previous, &decision) {
            let limit = grant.max_bitrate_bps.map(BitrateLimit::new).transpose()?;
            state.transcoder.check_recovery(session_id, *plan, limit)?;
            Ok(grant)
        } else {
            check_delivery(grant, primary_file, pending.as_ref())
        }
    }) {
        Ok(grant) => grant,
        Err(error) => {
            if let Some(job) = pending {
                job.cancel().await;
            }
            return Err(error.into());
        }
    };
    if previous.is_some() {
        response.decision_reason = state.live.move_conversion_to_relay(opened)?;
        return Ok(Json(response));
    }
    if let Some(hash) = &file_link_hash {
        let lifetime = Duration::hours(crate::dashboard::FORGET_AFTER_HOURS);
        grant
            .save_file_link(session_id, item.library_id, hash, lifetime)
            .await?;
    }
    if let Some(job) = pending {
        opened.transcode_status = Some(job.status.clone());
        let stream_start_ms = job.stream_start_ms;
        job.publish()?;
        if let Some(receipt) = attempt.as_deref_mut() {
            *receipt = Some(ConversionReceipt {
                session_id,
                requested_start_ms: req.start_position_ms,
                stream_start_ms,
            });
        }
    }
    state.live.opened(opened);
    if file_link_hash.is_some() {
        grant.commit().await?;
    }
    Ok(Json(response))
}

/// Notes how this playback is delivered, for the dashboard's "now playing".
fn playback_record(
    auth: &AuthUser,
    profile_id: Option<Uuid>,
    response: &PlaybackSessionResponse,
    item: &catalog_repo::MediaItemRow,
    file: &catalog_repo::MediaFileJoinedRow,
    decision: &PlaybackDecision,
) -> OpenedPlayback {
    let file_bitrate = file.bitrate_bps;
    let (delivery, transcode_mode, bitrate_bps) = match decision {
        PlaybackDecision::DirectS3 { .. } => ("s3_direct", None, file_bitrate),
        PlaybackDecision::WorkerDirectStream { .. } => ("direct", None, file_bitrate),
        PlaybackDecision::WorkerHls { plan, .. } => {
            let mode = match plan.mode() {
                TranscodeMode::Remux => "remux",
                TranscodeMode::AudioOnly { .. } => "audio",
                TranscodeMode::FullVideo { .. } => "video",
            };
            ("transcode", Some(mode), plan.target_bps(file_bitrate))
        }
    };
    OpenedPlayback {
        session_id: response.session_id,
        decision_reason: response.decision_reason.clone(),
        user_id: auth.user.id,
        profile_id,
        auth_session_id: auth.session_id,
        player: Some(Default::default()),
        native_link_hash: None,
        subtitle_link_hash: None,
        item_id: item.id,
        library_id: item.library_id,
        media_file_id: file.id,
        delivery,
        transcode_mode,
        transcode_status: None,
        bitrate_bps,
        via_relay: auth.via_relay,
        opened_at: Utc::now(),
        renewed_at: None,
    }
}

async fn owned_playback(
    state: &WorkerState,
    auth: &AuthUser,
    session_id: Uuid,
) -> AppResult<OpenedPlayback> {
    let opened = state
        .live
        .live_session(session_id)
        .filter(|o| o.user_id == auth.user.id)
        .ok_or_else(|| {
            PrismError::NotFound("playback session not found or expired; start a new one".into())
        })?;
    if auth.active_profile_id(state).await? != opened.profile_id {
        return Err(
            PrismError::Forbidden("this playback was opened by another profile".into()).into(),
        );
    }
    Ok(opened)
}

pub(crate) fn check_original_bitrate(
    file: &catalog_repo::MediaFileJoinedRow,
    limit: Option<BitrateLimit>,
) -> prism_core::Result<()> {
    check_original_rate(file, file.bitrate_bps, limit)
}

fn check_original_rate(
    file: &catalog_repo::MediaFileJoinedRow,
    bitrate_bps: Option<i64>,
    limit: Option<BitrateLimit>,
) -> prism_core::Result<()> {
    if limit.is_some_and(|cap| !cap.allows(bitrate_bps))
        && is_playable_role(&file.role)
        && !prism_transcode::decision::is_reader_file(file.container.as_deref(), &file.filename)
    {
        return Err(PrismError::Forbidden(
            "Original unavailable at this bitrate limit. Open a new playback session.".into(),
        ));
    }
    Ok(())
}

pub(crate) fn check_delivery(
    grant: PlaybackGrant,
    file: &catalog_repo::MediaFileJoinedRow,
    pending: Option<&PendingOpen>,
) -> prism_core::Result<PlaybackGrant> {
    let limit = grant.max_bitrate_bps.map(BitrateLimit::new).transpose()?;
    match pending {
        Some(job) => job.check_limit(limit)?,
        None => check_original_rate(file, grant.file_bitrate_bps, limit)?,
    }
    Ok(grant)
}

async fn ensure_session_access(
    state: &WorkerState,
    auth: &AuthUser,
    opened: &OpenedPlayback,
) -> AppResult<Option<BitrateLimit>> {
    let pool = state.db.pool();
    if !users_repo::check_library_access(pool, &auth.user, opened.library_id, false).await? {
        return Err(PrismError::Forbidden("no access to library".into()).into());
    }
    let limits = crate::routes::catalog::ensure_item_allowed(state, auth, opened.item_id).await?;
    if limits.profile_id != opened.profile_id {
        return Err(PrismError::Forbidden("playback profile changed".into()).into());
    }
    if !catalog_repo::playback_file_attached(
        pool,
        opened.library_id,
        opened.item_id,
        opened.media_file_id,
    )
    .await?
    {
        return Err(PrismError::NotFound("the session's file is gone".into()).into());
    }
    Ok(limits.max_bitrate_bps.map(BitrateLimit::new).transpose()?)
}

pub async fn renew_playback_session(
    State(state): State<WorkerState>,
    auth: AuthUser,
    Path(session_id): Path<Uuid>,
) -> AppResult<Json<RenewedPlaybackDto>> {
    let opened = owned_playback(&state, &auth, session_id).await?;
    if opened.delivery != "s3_direct" {
        return Err(PrismError::BadRequest(
            "only direct S3 playback has a link that expires".into(),
        )
        .into());
    }
    let limit = ensure_session_access(&state, &auth, &opened).await?;
    let file = catalog_repo::get_media_file_joined(state.db.pool(), opened.media_file_id)
        .await?
        .filter(|file| file.item_id == opened.item_id)
        .ok_or_else(|| PrismError::NotFound("the session's file is gone".into()))?;
    check_original_bitrate(&file, limit)?;
    let source = storage_repo::get_source(state.db.pool(), file.source_id)
        .await?
        .ok_or_else(|| PrismError::NotFound("source not found".into()))?;
    let ResolvedDriver::S3(s3) = state.resolve_source_driver(&source).await? else {
        return Err(PrismError::BadRequest("the session's file is no longer on S3".into()).into());
    };
    let link = sign_s3_link(&state, s3, &file, None).await?;
    let scope = ProfileScope::new(auth.user.id, opened.profile_id);
    let grant = lock_playback(
        state.db.pool(),
        auth.session_id,
        scope,
        opened.library_id,
        &file,
        PlaybackPurpose::Stream,
    )
    .await?;
    let _grant = check_delivery(grant, &file, None)?;
    state.live.renewed(session_id);
    Ok(Json(RenewedPlaybackDto {
        session_id,
        stream_url: link.url,
        expires_at: link.expires_at,
        decryption: link.decryption,
    }))
}

async fn owned_transcode(
    state: &WorkerState,
    auth: &AuthUser,
    session_id: Uuid,
) -> AppResult<OpenedPlayback> {
    let opened = owned_playback(state, auth, session_id).await?;
    if opened.delivery != "transcode" {
        return Err(PrismError::NotFound("transcode session not found".into()).into());
    }
    Ok(opened)
}

pub async fn serve_transcode_asset(
    State(state): State<WorkerState>,
    auth: AuthUser,
    Path((session_id, filename)): Path<(Uuid, String)>,
) -> AppResult<Response> {
    let opened = owned_transcode(&state, &auth, session_id).await?;
    transcode_asset(&state, &auth, &opened, &filename, None).await
}

pub(crate) async fn serve_native_file(
    State(state): State<WorkerState>,
    Path((session_id, token)): Path<(Uuid, String)>,
    request: axum::extract::Request,
) -> Response {
    // WebKit can treat even a 401 body as more file bytes, then keep asking
    // for the next range. A native player needs just the failure status.
    let response = native_file(&state, session_id, &token, request)
        .await
        .unwrap_or_else(|error| error.status().into_response());
    ([(header::CACHE_CONTROL, "private, no-store")], response).into_response()
}

async fn native_file(
    state: &WorkerState,
    session_id: Uuid,
    token: &str,
    request: axum::extract::Request,
) -> AppResult<Response> {
    let via_relay = request
        .extensions()
        .get::<crate::dashboard::ViaRelay>()
        .is_some();
    let link = if via_relay {
        state
            .live
            .native_session(session_id, token)
            .filter(|playback| playback.via_relay && playback.delivery == "direct")
            .map(|playback| FileLink {
                auth_session_id: playback.auth_session_id,
                user_id: playback.user_id,
                profile_id: playback.profile_id,
                library_id: playback.library_id,
                item_id: playback.item_id,
                media_file_id: playback.media_file_id,
            })
    } else {
        let hash = prism_crypto::hash_token(token);
        find_file_link(state.db.pool(), session_id, &hash).await?
    }
    .ok_or_else(|| PrismError::Unauthorized("invalid or expired playback link".into()))?;
    let file = catalog_repo::get_media_file_joined(state.db.pool(), link.media_file_id)
        .await?
        .filter(|file| file.item_id == link.item_id)
        .ok_or_else(|| PrismError::NotFound("playback file unavailable".into()))?;
    let grant = lock_playback(
        state.db.pool(),
        link.auth_session_id,
        ProfileScope::new(link.user_id, link.profile_id),
        link.library_id,
        &file,
        PlaybackPurpose::Stream,
    )
    .await?;
    drop(check_delivery(grant, &file, None)?);
    super::catalog::file_response(state, &file, link.user_id, link.library_id, request).await
}

/// The web player accepts this when hls.js plays a conversion. Its playlists then let it ask for the
/// next segment ahead of time. WebKit's own player would not start at 1.25x with such a playlist.
const WAITING_PLAYLIST: &str = "application/vnd.apple.mpegurl;reload=wait";

#[derive(Debug, Deserialize)]
pub struct ReloadQuery {
    /// The segment a player asks to wait for, named by the HLS standard.
    #[serde(rename = "_HLS_msn")]
    segment: Option<u64>,
}

struct NativePlaylist {
    can_wait: bool,
    awaited: Option<u64>,
}

pub async fn serve_native_hls_asset(
    State(state): State<WorkerState>,
    Path((session_id, token, filename)): Path<(Uuid, String, String)>,
    Query(reload): Query<ReloadQuery>,
    headers: HeaderMap,
) -> AppResult<Response> {
    let opened = state
        .live
        .native_session(session_id, &token)
        .filter(|playback| playback.delivery == "transcode")
        .ok_or_else(|| PrismError::Unauthorized("invalid or expired playback link".into()))?;
    let auth = AuthUser::from_session(
        &state,
        opened.user_id,
        opened.auth_session_id,
        opened.via_relay,
    )
    .await?;
    // The relay tunnel answers one request at a time, so nothing may wait in it.
    let can_wait = !opened.via_relay
        && headers
            .get(header::ACCEPT)
            .and_then(|accept| accept.to_str().ok())
            .is_some_and(|accept| accept.contains(WAITING_PLAYLIST));
    let playlist = NativePlaylist {
        can_wait,
        awaited: reload.segment.filter(|_| can_wait),
    };
    transcode_asset(&state, &auth, &opened, &filename, Some(playlist)).await
}

// An EVENT playlist is a conversion of a file. Native players otherwise
// start several fragments from the live edge, even on a paused replacement.
// Put the hint on each media playlist, never on the master as well.
//
// Playback starts on the first fragment, so its buffer is empty about when a
// player would look for the second one. CAN-BLOCK-RELOAD lets it ask ahead.
fn anchor_native_playlist(bytes: &mut Vec<u8>, can_wait: bool) {
    let mut lines = bytes.split(|&byte| byte == b'\n');
    let Some(header) = lines.next() else { return };
    if lines.clone().any(|line| line.starts_with(b"#EXTINF:"))
        && !lines.any(|line| line.starts_with(b"#EXT-X-START:"))
    {
        let start = header.len() + 1;
        let mut tags = b"#EXT-X-START:TIME-OFFSET=0.000,PRECISE=YES\n".to_vec();
        if can_wait {
            tags.extend_from_slice(b"#EXT-X-SERVER-CONTROL:CAN-BLOCK-RELOAD=YES\n");
        }
        bytes.splice(start..start, tags);
    }
}

async fn transcode_asset(
    state: &WorkerState,
    auth: &AuthUser,
    opened: &OpenedPlayback,
    filename: &str,
    native: Option<NativePlaylist>,
) -> AppResult<Response> {
    let session_id = opened.session_id;
    let limit = ensure_session_access(state, auth, opened).await?;
    let result = state
        .transcoder
        .reload_asset(
            session_id,
            filename,
            limit,
            native.as_ref().and_then(|playlist| playlist.awaited),
        )
        .await;
    // Shutting down ends every conversion. The player should wait for the worker, not give up.
    if result.is_err() && state.transcoder.shutting_down() {
        return Err(PrismError::ShuttingDown.into());
    }
    if let (Err(error @ (PrismError::NotFound(_) | PrismError::Transcode(_))), Some((message, _))) =
        (&result, opened.failure())
    {
        let status = StatusCode::from_u16(error.http_status_code())
            .unwrap_or(StatusCode::INTERNAL_SERVER_ERROR);
        let code = match opened
            .transcode_status
            .as_ref()
            .and_then(|status| status.failure_kind())
        {
            Some(FailureKind::CopyOverLimit) => "transcode_copy_over_limit",
            Some(FailureKind::EncodeOverLimit) => "transcode_encode_over_limit",
            Some(FailureKind::Conversion) | None => "transcode_error",
        };
        return Ok((
            status,
            [(header::CACHE_CONTROL, "no-store")],
            Json(ApiErrorResponse {
                code: code.into(),
                message: message.to_owned(),
                blocking_upload: None,
            }),
        )
            .into_response());
    }
    // Tell a player that came back after a long pause apart from one whose stream was stopped.
    let expired = opened
        .transcode_status
        .as_ref()
        .is_some_and(|status| status.expired());
    if expired && matches!(&result, Err(PrismError::NotFound(_))) {
        return Ok((
            StatusCode::GONE,
            [(header::CACHE_CONTROL, "no-store")],
            Json(ApiErrorResponse {
                code: "transcode_expired".into(),
                message: "This conversion was cleared while nothing was playing it.".into(),
                blocking_upload: None,
            }),
        )
            .into_response());
    }
    let mut bytes = result?;

    let content_type = if filename.ends_with(".m3u8") {
        if let Some(playlist) = native {
            anchor_native_playlist(&mut bytes, playlist.can_wait);
        }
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
        .map_err(|e| PrismError::Internal(format!("build HLS response failed: {e}")))?;
    res.extensions_mut().insert(crate::dashboard::TrafficTag {
        user_id: Some(auth.user.id),
        library_id: Some(opened.library_id),
        kind: "transcode",
    });
    state.live.renewed(session_id);
    Ok(res)
}

pub async fn stop_transcode_session(
    State(state): State<WorkerState>,
    auth: AuthUser,
    Path(session_id): Path<Uuid>,
) -> AppResult<StatusCode> {
    owned_transcode(&state, &auth, session_id).await?;
    state.transcoder.stop_session(session_id).await;
    Ok(StatusCode::NO_CONTENT)
}

#[derive(Debug, Deserialize)]
pub struct SubtitleQuery {
    pub format: Option<String>,
}

pub async fn serve_subtitle(
    State(state): State<WorkerState>,
    auth: AuthUser,
    Path(file_id): Path<Uuid>,
    Query(q): Query<SubtitleQuery>,
) -> AppResult<Response> {
    let file = catalog_repo::get_media_file_joined(state.db.pool(), file_id)
        .await?
        .filter(|file| file.role == "subtitle")
        .ok_or_else(|| PrismError::NotFound("subtitle file not found".into()))?;
    ensure_file_access(&state, &auth, &file).await?;
    subtitle_response(&state, &file, q.format.as_deref() == Some("vtt")).await
}

async fn ensure_file_access(
    state: &WorkerState,
    auth: &AuthUser,
    file: &catalog_repo::MediaFileJoinedRow,
) -> AppResult<()> {
    let item = catalog_repo::get_media_item(state.db.pool(), file.item_id)
        .await?
        .ok_or_else(|| PrismError::NotFound("item not found".into()))?;
    if !users_repo::check_library_access(state.db.pool(), &auth.user, item.library_id, false)
        .await?
    {
        return Err(PrismError::Forbidden("no access to library".into()).into());
    }
    crate::routes::catalog::ensure_item_allowed(state, auth, item.id).await?;
    Ok(())
}

/// A text track inside a video file, as WebVTT. Answers 202 while the worker is still reading the
/// file: ask again.
pub async fn serve_embedded_subtitle(
    State(state): State<WorkerState>,
    auth: AuthUser,
    Path((file_id, stream_index)): Path<(Uuid, i32)>,
) -> AppResult<Response> {
    let file = catalog_repo::get_media_file_joined(state.db.pool(), file_id)
        .await?
        .filter(|file| is_playable_role(&file.role))
        .ok_or_else(|| PrismError::NotFound("media file not found".into()))?;
    ensure_file_access(&state, &auth, &file).await?;
    let track = embedded_subs::tracks(&file)
        .into_iter()
        .find(|track| track.stream_index == stream_index)
        .ok_or_else(|| PrismError::NotFound("subtitle track not found".into()))?;
    // The relay tunnel carries one request at a time, playback included. Proxies drop a request
    // that stays silent for long.
    let patience = std::time::Duration::from_secs(if auth.via_relay { 0 } else { 15 });
    let vtt = embedded_subs::read(&state, &file, &track, patience).await?;
    Ok(embedded_subs::response(vtt))
}

pub(crate) async fn serve_native_subtitle(
    State(state): State<WorkerState>,
    Path((session_id, token, file_id)): Path<(Uuid, String, Uuid)>,
    request: axum::extract::Request,
) -> AppResult<Response> {
    let via_relay = request
        .extensions()
        .get::<crate::dashboard::ViaRelay>()
        .is_some();
    let opened = state
        .live
        .subtitle_session(session_id, &token)
        .filter(|playback| via_relay && playback.via_relay)
        .ok_or_else(|| PrismError::Unauthorized("invalid or expired subtitle link".into()))?;
    let auth = AuthUser::from_session(&state, opened.user_id, opened.auth_session_id, true).await?;
    ensure_session_access(&state, &auth, &opened).await?;
    if opened.delivery == "transcode"
        && !state
            .transcoder
            .active_sessions()
            .await
            .iter()
            .any(|(active, _)| *active == session_id)
    {
        return Err(PrismError::NotFound("conversion ended".into()).into());
    }
    let sidecar = catalog_repo::get_media_file_joined(state.db.pool(), file_id)
        .await?
        .filter(|file| file.item_id == opened.item_id && file.role == "subtitle");
    if let Some(file) = sidecar {
        return subtitle_response(&state, &file, true).await;
    }
    let film = catalog_repo::get_media_file_joined(state.db.pool(), opened.media_file_id)
        .await?
        .ok_or_else(|| PrismError::NotFound("the session's file is gone".into()))?;
    let track = embedded_subs::find(&film, file_id)?;
    let vtt = embedded_subs::read(&state, &film, &track, std::time::Duration::ZERO).await?;
    Ok(embedded_subs::response(vtt))
}

async fn subtitle_response(
    state: &WorkerState,
    file: &catalog_repo::MediaFileJoinedRow,
    as_vtt: bool,
) -> AppResult<Response> {
    let source = storage_repo::get_source(state.db.pool(), file.source_id)
        .await?
        .ok_or_else(|| PrismError::NotFound("source not found".into()))?;
    let driver = state.resolve_source_driver(&source).await?;
    // Decrypts a sidecar on an encrypted S3 source, like the cast route does.
    let raw =
        crate::analysis::read_file_range(state, file, &driver, 0..file.size_bytes as u64).await?;

    let (mime, body) = if as_vtt && file.filename.to_ascii_lowercase().ends_with(".srt") {
        (
            "text/vtt; charset=utf-8",
            Body::from(srt_to_vtt(&String::from_utf8_lossy(&raw))),
        )
    } else {
        (guess_mime_from_filename(&file.filename), Body::from(raw))
    };
    Response::builder()
        .status(StatusCode::OK)
        .header(header::CONTENT_TYPE, mime)
        .header(header::CACHE_CONTROL, "private, no-store")
        .body(body)
        .map_err(|e| PrismError::Internal(format!("subtitle response failed: {e}")).into())
}

pub async fn get_hwaccel_info(_admin: AdminUser) -> AppResult<Json<serde_json::Value>> {
    let backends = detect_hwaccel_backends().await?;
    Ok(Json(serde_json::json!({ "backends": backends })))
}

pub(crate) async fn load_file_key(
    state: &WorkerState,
    source_object_id: Uuid,
) -> prism_core::Result<PrismCryptFileKey> {
    let key_row = catalog_repo::get_file_encryption_key(state.db.pool(), source_object_id)
        .await?
        .ok_or_else(|| PrismError::Crypto("missing per-file encryption key".into()))?;
    let raw_key = state.kek.unwrap(&key_row.wrapped_file_key)?;
    let key_arr: [u8; 32] = raw_key
        .try_into()
        .map_err(|_| PrismError::Crypto("invalid file key length".into()))?;
    let salt_arr: [u8; 32] = key_row
        .file_salt
        .try_into()
        .map_err(|_| PrismError::Crypto("invalid file salt length".into()))?;
    PrismCryptFileKey::from_parts(key_arr, salt_arr, key_row.chunk_size_bytes as u32)
}

pub(crate) fn srt_to_vtt(srt: &str) -> String {
    let mut out = String::from("WEBVTT\n\n");
    for line in srt.lines() {
        let trimmed = line.trim_end_matches('\r');
        if trimmed.contains("-->") {
            out.push_str(&trimmed.replace(',', "."));
        } else {
            out.push_str(trimmed);
        }
        out.push('\n');
    }
    out
}

/// Roles of files that hold the item's own media: the main file, alternate versions, and the
/// parts of a multi-file audiobook (each part is played in its own session, chapter by chapter).
pub(crate) fn is_playable_role(role: &str) -> bool {
    matches!(role, "primary" | "version" | "audiobook_part")
}

/// The file a session plays: the requested one when it is playable, else the main file or
/// version, else the first audiobook part.
pub(crate) fn pick_playable_file(
    files: &[catalog_repo::MediaFileJoinedRow],
    requested: Option<Uuid>,
) -> Option<&catalog_repo::MediaFileJoinedRow> {
    if let Some(fid) = requested {
        return files
            .iter()
            .find(|f| f.id == fid && is_playable_role(&f.role));
    }
    files
        .iter()
        .find(|f| f.role == "primary" || f.role == "version")
        .or_else(|| {
            files
                .iter()
                .filter(|f| f.role == "audiobook_part")
                .min_by_key(|f| f.part_index.unwrap_or(i32::MAX))
        })
}
