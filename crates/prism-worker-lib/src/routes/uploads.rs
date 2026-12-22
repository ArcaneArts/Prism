use std::time::Duration;

use axum::body::Bytes;
use axum::extract::{Path, State};
use axum::http::{HeaderMap, StatusCode};
use axum::response::Response;
use axum::Json;
use base64::engine::general_purpose::STANDARD;
use base64::Engine;
use chrono::{Duration as ChronoDuration, Utc};
use prism_core::{CipherSuite, DetectedKind, JobType, PrismError, RelPath, UploadState};
use prism_crypto::{
    ciphertext_size_for_plaintext, PrismCryptFileKey, PRISM_CRYPT_DEFAULT_CHUNK_SIZE,
};
use prism_db::repos::{catalog as catalog_repo, jobs as jobs_repo, storage as storage_repo};
use prism_protocol::{
    CompleteUploadRequest, CreateUploadRequest, IdentifyItemRequest, PresignUploadPartResponse,
    S3DecryptionParamsDto, ServerEvent, UploadSessionResponse, UploadTargetDto,
};
use prism_storage::{StorageDriver, UploadHandle};
use uuid::Uuid;

use crate::auth::AuthUser;
use crate::error::AppResult;
use crate::identifier::apply_identification_to_item;
use crate::state::{ResolvedDriver, WorkerState};

mod cleanup;
mod multipart;
pub(crate) use cleanup::cleanup_expired;
use multipart::{Completion, Multipart};

const DEFAULT_UPLOAD_CHUNK_BYTES: u32 = 5 * 1024 * 1024; // 5 MiB (S3 multipart minimum)
pub(crate) const MAX_UPLOAD_CHUNK_BYTES: u32 = 16 * 1024 * 1024;

async fn run_upload_change<Output: Send + 'static>(
    change: impl std::future::Future<Output = AppResult<Output>> + Send + 'static,
) -> AppResult<Output> {
    tokio::spawn(change)
        .await
        .map_err(|err| PrismError::Internal(format!("upload task failed: {err}")))?
}

fn upload_handle(session: &catalog_repo::UploadSessionRow) -> prism_core::Result<UploadHandle> {
    Ok(UploadHandle {
        upload_id: session.id.to_string(),
        relative_path: RelPath::parse(&session.storage_key)?,
        backend_handle: session.staging_handle.clone().ok_or_else(|| {
            PrismError::Conflict("upload has no staging handle; restart upload".into())
        })?,
    })
}

fn local_digest(bytes: &[u8]) -> prism_core::Result<blake3::Hash> {
    blake3::Hash::from_slice(bytes)
        .map_err(|_| PrismError::Database("invalid local upload digest".into()))
}

async fn require_main_profile(state: &WorkerState, auth: &AuthUser) -> AppResult<()> {
    if auth.active_profile_id(state).await?.is_some() {
        return Err(PrismError::Forbidden("switch to the main profile to upload".into()).into());
    }
    Ok(())
}

#[derive(PartialEq)]
enum UploadAction {
    Resume,
    Cancel,
}

async fn owned_session(
    state: &WorkerState,
    auth: &AuthUser,
    upload_id: Uuid,
    action: UploadAction,
) -> AppResult<catalog_repo::UploadSessionRow> {
    require_main_profile(state, auth).await?;
    let session = catalog_repo::get_upload_session(state.db.pool(), upload_id)
        .await?
        .ok_or_else(|| PrismError::NotFound("upload session not found".into()))?;
    let admin_cancel = action == UploadAction::Cancel && (auth.user.is_admin || auth.user.is_owner);
    if session.user_id != auth.user.id && !admin_cancel {
        return Err(PrismError::Forbidden("not owner of upload session".into()).into());
    }
    let open = matches!(session.state.as_str(), "pending" | "uploading");
    let already_cancelled = action == UploadAction::Cancel && session.state == "aborted";
    if !open && !already_cancelled {
        return Err(PrismError::Conflict("upload is no longer open".into()).into());
    }
    Ok(session)
}

async fn open_upload(
    state: &WorkerState,
    auth: &AuthUser,
    upload_id: Uuid,
) -> AppResult<(catalog_repo::UploadSessionRow, storage_repo::UploadTarget)> {
    let session = owned_session(state, auth, upload_id, UploadAction::Resume).await?;
    if session.expires_at <= Utc::now() {
        return Err(PrismError::Conflict("upload expired; start a new upload".into()).into());
    }
    let library = session.target_library_id.ok_or_else(|| {
        PrismError::Forbidden("upload has no destination library; start a new upload".into())
    })?;
    let target = storage_repo::upload_target(
        state.db.pool(),
        auth.user.id,
        Some(library),
        session.target_source_id,
    )
    .await?;
    Ok((session, target))
}

pub async fn list_targets(
    State(state): State<WorkerState>,
    auth: AuthUser,
) -> AppResult<Json<Vec<UploadTargetDto>>> {
    require_main_profile(&state, &auth).await?;
    let targets = storage_repo::list_upload_targets(state.db.pool(), auth.user.id).await?;
    Ok(Json(
        targets
            .into_iter()
            .map(|target| UploadTargetDto {
                library_id: target.library_id,
                source_id: target.source.id,
                name: target.source.name,
                driver_kind: super::admin::parse_driver_kind(&target.source.driver_kind),
                encrypt_s3: target.source.encrypt_s3,
            })
            .collect(),
    ))
}

fn copy_path(original: &RelPath, number: usize) -> prism_core::Result<RelPath> {
    if number == 1 {
        return Ok(original.clone());
    }
    let name = original.file_name().unwrap_or_default();
    let extension = name
        .rfind('.')
        .filter(|index| *index > 0 && *index + 1 < name.len());
    let split = original.as_str().len() - name.len() + extension.unwrap_or(name.len());
    let (stem, suffix) = original.as_str().split_at(split);
    RelPath::parse(format!("{stem} ({number}){suffix}"))
}

pub async fn create_upload(
    State(state): State<WorkerState>,
    auth: AuthUser,
    Json(req): Json<CreateUploadRequest>,
) -> AppResult<(StatusCode, Json<UploadSessionResponse>)> {
    require_main_profile(&state, &auth).await?;
    let target = storage_repo::upload_target(
        state.db.pool(),
        auth.user.id,
        req.target_library_id,
        req.target_source_id,
    )
    .await?;
    let source = target.source;

    let rel_path = RelPath::parse(&req.relative_path)?;
    if rel_path.is_root() {
        return Err(
            PrismError::InvalidPath("upload relative_path must include a filename".into()).into(),
        );
    }

    let conflict_policy = req.conflict_policy.as_deref().unwrap_or("rename");
    if conflict_policy != "rename" {
        return Err(PrismError::BadRequest("only rename is supported for conflicts".into()).into());
    }
    let opaque =
        source.driver_kind == "s3" && source.encrypt_s3 && source.s3_filename_mode == "object_id";
    let plaintext_size = i64::try_from(req.plaintext_size_bytes)
        .map_err(|_| PrismError::BadRequest("upload is too large".into()))?;

    let (file_key_opt, wrapped_key_opt, salt_opt, enc_chunk_size_opt, ct_size_opt) =
        if source.driver_kind == "s3" && source.encrypt_s3 {
            let fk = PrismCryptFileKey::generate(PRISM_CRYPT_DEFAULT_CHUNK_SIZE)?;
            let wrapped = state.kek.wrap(&fk.key)?;
            let ct_size = i64::try_from(ciphertext_size_for_plaintext(
                req.plaintext_size_bytes,
                fk.chunk_size,
            ))
            .map_err(|_| PrismError::BadRequest("encrypted upload is too large".into()))?;
            (
                Some(fk.clone()),
                Some(wrapped),
                Some(fk.salt.to_vec()),
                Some(fk.chunk_size as i32),
                Some(ct_size),
            )
        } else {
            (None, None, None, None, None)
        };

    let driver = state.resolve_source_driver(&source).await?;
    let direct_s3_multipart = matches!(driver, ResolvedDriver::S3(_));
    let chunk_size = if direct_s3_multipart {
        Multipart::new(
            ct_size_opt.unwrap_or(plaintext_size) as u64,
            req.chunk_size_bytes,
        )?
        .chunk_bytes
    } else {
        let size = req.chunk_size_bytes.unwrap_or(DEFAULT_UPLOAD_CHUNK_BYTES);
        if !(1..=MAX_UPLOAD_CHUNK_BYTES).contains(&size) {
            return Err(PrismError::BadRequest("invalid upload chunk size".into()).into());
        }
        size
    };
    let pre_id_json = req
        .pre_identified
        .as_ref()
        .map(serde_json::to_value)
        .transpose()
        .map_err(|e| PrismError::BadRequest(format!("invalid pre_identified payload: {e}")))?;
    let expires_at = Utc::now() + ChronoDuration::hours(24);

    let mut number = 0;
    let session = loop {
        number += 1;
        let candidate = copy_path(&rel_path, number)?;
        if catalog_repo::upload_name_taken(state.db.pool(), source.id, candidate.as_str()).await? {
            continue;
        }
        let storage_key = if opaque {
            RelPath::parse(format!("{}.prismenc", prism_core::new_id()))?
        } else {
            let occupied = match &driver {
                ResolvedDriver::Local(local) => local.destination_exists(&candidate).await?,
                ResolvedDriver::S3(s3) => s3.stat(&candidate).await.is_ok(),
            };
            if occupied {
                continue;
            }
            candidate.clone()
        };
        let handle = driver.as_driver().begin_upload(&storage_key).await?;
        let reservation = catalog_repo::try_create_upload_session(
            state.db.pool(),
            auth.user.id,
            target.library_id,
            source.id,
            candidate.as_str(),
            storage_key.as_str(),
            plaintext_size,
            ct_size_opt,
            chunk_size as i32,
            conflict_policy,
            Some(&handle.backend_handle),
            pre_id_json.as_ref(),
            wrapped_key_opt.as_deref(),
            salt_opt.as_deref(),
            enc_chunk_size_opt,
            expires_at,
        )
        .await;
        if let Ok(Some(session)) = reservation {
            break session;
        }
        driver.as_driver().abort_upload(&handle).await?;
        reservation?;
    };

    let encryption_dto = file_key_opt.map(|fk| S3DecryptionParamsDto {
        source_object_id: session.id, // Upload session placeholder until completed
        cipher_suite: CipherSuite::Aes256GcmV1,
        chunk_size_bytes: fk.chunk_size,
        plaintext_size_bytes: req.plaintext_size_bytes,
        ciphertext_size_bytes: ct_size_opt.unwrap_or(0) as u64,
        file_salt_b64: STANDARD.encode(fk.salt),
        file_key_b64: STANDARD.encode(fk.key),
    });

    Ok((
        StatusCode::CREATED,
        Json(UploadSessionResponse {
            upload_id: session.id,
            state: UploadState::Pending,
            target_source_id: session.target_source_id,
            relative_path: session.relative_path,
            received_bytes: 0,
            chunk_size_bytes: session.chunk_size_bytes as u32,
            direct_s3_multipart,
            encryption: encryption_dto,
            expires_at: session.expires_at,
        }),
    ))
}

pub async fn head_upload(
    State(state): State<WorkerState>,
    auth: AuthUser,
    Path(upload_id): Path<Uuid>,
) -> AppResult<Response> {
    let (session, _) = open_upload(&state, &auth, upload_id).await?;
    Response::builder()
        .status(StatusCode::NO_CONTENT)
        .header("Upload-Offset", session.received_bytes.to_string())
        .body(axum::body::Body::empty())
        .map_err(|e| PrismError::Internal(format!("head_upload build failed: {e}")).into())
}

pub async fn presign_upload_part(
    State(state): State<WorkerState>,
    auth: AuthUser,
    Path((upload_id, part_number)): Path<(Uuid, u32)>,
) -> AppResult<Json<PresignUploadPartResponse>> {
    let (session, target) = open_upload(&state, &auth, upload_id).await?;
    let driver = state.resolve_source_driver(&target.source).await?;
    let ResolvedDriver::S3(s3) = driver else {
        return Err(PrismError::BadRequest(
            "presigned upload parts are only for S3 sources".into(),
        )
        .into());
    };
    Multipart::for_session(&session)?.part_size(part_number)?;
    let handle = upload_handle(&session)?;
    let now = Utc::now();
    let seconds = (session.expires_at - now).num_seconds().min(3600);
    if seconds < 1 {
        return Err(PrismError::Conflict("upload expired; start a new upload".into()).into());
    }
    let ttl = Duration::from_secs(seconds as u64);
    let url = s3
        .presign_put_part(&handle, part_number, ttl)
        .await?
        .ok_or_else(|| PrismError::Storage("failed to presign upload part".into()))?;
    catalog_repo::UploadMutation::reserve_direct(state.db.pool(), &session).await?;

    Ok(Json(PresignUploadPartResponse {
        part_number,
        url: url.to_string(),
        expires_at: now + ChronoDuration::seconds(seconds),
    }))
}

pub async fn patch_upload_chunk(
    State(state): State<WorkerState>,
    auth: AuthUser,
    Path(upload_id): Path<Uuid>,
    headers: HeaderMap,
    body: Bytes,
) -> AppResult<Response> {
    let (session, target) = open_upload(&state, &auth, upload_id).await?;
    let mut offsets = headers.get_all("Upload-Offset").iter();
    let offset = offsets
        .next()
        .filter(|_| offsets.next().is_none())
        .and_then(|value| value.to_str().ok())
        .filter(|value| value.bytes().all(|byte| byte.is_ascii_digit()))
        .and_then(|value| value.parse::<u64>().ok())
        .ok_or_else(|| PrismError::BadRequest("expected one numeric Upload-Offset".into()))?;
    if u64::try_from(session.received_bytes) != Ok(offset) {
        return Err(PrismError::Conflict("wrong upload offset; resume with HEAD".into()).into());
    }
    let total = session.stored_size_bytes();
    let size = body.len() as i64;
    if size == 0
        || size > i64::from(session.chunk_size_bytes)
        || size > total.saturating_sub(session.received_bytes)
    {
        return Err(
            PrismError::BadRequest("chunk is empty or exceeds upload limits".into()).into(),
        );
    }
    let received = session.received_bytes + size;
    let handle = upload_handle(&session)?;
    let driver = state.resolve_source_driver(&target.source).await?;
    let part_number = if matches!(driver, ResolvedDriver::S3(_)) {
        Multipart::for_session(&session)?.proxy_part(offset, size as u64)?
    } else {
        1
    };
    let change = catalog_repo::UploadMutation::append(state.db.pool(), &session, received).await?;
    let receipt = run_upload_change(async move {
        let receipt = driver
            .as_driver()
            .write_upload_part(&handle, part_number, offset, body)
            .await?;
        change.commit().await?;
        Ok(receipt)
    })
    .await?;

    state.emit_to(
        ServerEvent::UploadProgress {
            upload_id: session.id,
            received_bytes: received as u64,
            total_bytes: total as u64,
            state: UploadState::Uploading,
        },
        crate::events::Audience::AdminsAnd(vec![session.user_id]),
    );

    Response::builder()
        .status(StatusCode::NO_CONTENT)
        .header("Upload-Offset", received.to_string())
        .header("ETag", receipt.etag)
        .body(axum::body::Body::empty())
        .map_err(|e| PrismError::Internal(format!("patch response build failed: {e}")).into())
}

pub async fn complete_upload(
    State(state): State<WorkerState>,
    auth: AuthUser,
    Path(upload_id): Path<Uuid>,
    Json(req): Json<CompleteUploadRequest>,
) -> AppResult<(StatusCode, Json<serde_json::Value>)> {
    let (session, target) = open_upload(&state, &auth, upload_id).await?;
    run_upload_change(finalize_upload(state, session, target, req)).await
}

async fn finalize_upload(
    state: WorkerState,
    session: catalog_repo::UploadSessionRow,
    target: storage_repo::UploadTarget,
    req: CompleteUploadRequest,
) -> AppResult<(StatusCode, Json<serde_json::Value>)> {
    let source = target.source;
    let handle = upload_handle(&session)?;
    let expected_hash = req
        .expected_blake3
        .as_deref()
        .map(blake3::Hash::from_hex)
        .transpose()
        .map_err(|_| {
            PrismError::BadRequest("expected_blake3 must be a hexadecimal BLAKE3 digest".into())
        })?;
    if source.driver_kind != "s3" && session.received_bytes != session.plaintext_size_bytes {
        return Err(PrismError::Conflict("upload incomplete; resume with HEAD".into()).into());
    }
    if source.driver_kind == "s3" && expected_hash.is_some() {
        return Err(PrismError::BadRequest(
            "expected_blake3 is only supported for local storage".into(),
        )
        .into());
    }

    let filename = session.filename();
    let detected_kind = DetectedKind::from_file_name(filename);

    if source.encrypt_s3 != session.ciphertext_size_bytes.is_some() {
        return Err(
            PrismError::Conflict("source encryption changed; restart upload".into()).into(),
        );
    }
    let driver = state.resolve_source_driver(&source).await?;
    let reserve = || catalog_repo::UploadPublication::begin(state.db.pool(), &session);
    let (publication, meta) = match driver {
        ResolvedDriver::Local(local) => {
            let size = session.plaintext_size_bytes as u64;
            if let Some(bytes) = &session.local_publication_digest {
                let recorded = local_digest(bytes)?;
                if expected_hash.is_some_and(|expected| expected != recorded) {
                    return Err(PrismError::Conflict("upload checksum mismatch".into()).into());
                }
                let publication = reserve().await?;
                let meta = match local.published_upload(&handle, size, recorded).await? {
                    Some(meta) => meta,
                    None => {
                        local
                            .verify_staged(&handle, size, Some(recorded))
                            .await?
                            .publish()
                            .await?
                    }
                };
                (publication, meta)
            } else {
                let staged = local.verify_staged(&handle, size, expected_hash).await?;
                catalog_repo::record_local_upload_digest(
                    state.db.pool(),
                    &session,
                    staged.digest().as_bytes(),
                )
                .await?;
                (reserve().await?, staged.publish().await?)
            }
        }
        ResolvedDriver::S3(s3) => {
            let completion = Multipart::for_session(&session)?
                .prepare(
                    &s3,
                    &handle,
                    req.parts.unwrap_or_default(),
                    session.received_bytes as u64,
                )
                .await?;
            let publication = reserve().await?;
            let meta = match completion {
                Completion::Verified(parts) => s3.complete_upload(&handle, parts).await?,
                Completion::Published(meta) => meta,
            };
            (publication, meta)
        }
    };
    let so_row = publication.commit(meta.etag_or_mtime).await?;

    let pre_id_req: Option<IdentifyItemRequest> = session
        .pre_identified_metadata
        .as_ref()
        .and_then(|v| serde_json::from_value(v.clone()).ok());

    // A sidecar subtitle joins the video it belongs to instead of becoming an item of its own.
    let sidecar = detected_kind == DetectedKind::Subtitle
        && crate::sidecar_subs::is_sidecar_subtitle(filename);
    let mut created_item_ids = Vec::new();
    if sidecar {
        created_item_ids =
            crate::sidecar_subs::attach_uploaded(&state, &so_row, target.library_id).await?;
    } else {
        let libraries = storage_repo::list_libraries_for_source(state.db.pool(), source.id).await?;
        let mut needs_probe = detected_kind == DetectedKind::Video;
        for library in libraries {
            let (item_id, _, _) =
                catalog_repo::ensure_pending_item_for_object(state.db.pool(), library.id, &so_row)
                    .await?;
            if library.id != target.library_id {
                needs_probe = true;
                continue;
            }
            let identified = match &pre_id_req {
                Some(request) => {
                    match apply_identification_to_item(&state, item_id, request, true).await {
                        Ok(id) => Some(id),
                        Err(_) => {
                            tracing::warn!(%item_id, "upload match failed; queued for identification");
                            None
                        }
                    }
                }
                None => None,
            };
            needs_probe |= identified.is_none();
            created_item_ids.push(identified.unwrap_or(item_id));
        }
        if needs_probe {
            jobs_repo::enqueue_job_unless_pending(
                state.db.pool(),
                JobType::ProbeObject,
                serde_json::json!({ "source_object_id": so_row.id }),
                "source_object_id",
            )
            .await?;
        }
    }

    state.emit_to(
        ServerEvent::UploadProgress {
            upload_id: session.id,
            received_bytes: meta.size_bytes,
            total_bytes: meta.size_bytes,
            state: UploadState::Completed,
        },
        crate::events::Audience::AdminsAnd(vec![session.user_id]),
    );

    Ok((
        StatusCode::CREATED,
        Json(serde_json::json!({
            "upload_id": session.id,
            "source_object_id": so_row.id,
            "item_ids": created_item_ids,
        })),
    ))
}

pub async fn abort_upload(
    State(state): State<WorkerState>,
    auth: AuthUser,
    Path(upload_id): Path<Uuid>,
) -> AppResult<StatusCode> {
    let session = owned_session(&state, &auth, upload_id, UploadAction::Cancel).await?;
    run_upload_change(async move {
        cleanup::cancel(
            &state,
            &session,
            catalog_repo::UploadCancellation::Requested,
        )
        .await?;
        Ok(StatusCode::NO_CONTENT)
    })
    .await
}
