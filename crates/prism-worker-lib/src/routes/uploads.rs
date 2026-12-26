use std::time::Duration;

use axum::body::Bytes;
use axum::extract::{Path, State};
use axum::http::{HeaderMap, StatusCode};
use axum::response::Response;
use axum::Json;
use base64::engine::general_purpose::STANDARD;
use base64::Engine;
use chrono::{Duration as ChronoDuration, Utc};
use prism_core::{CipherSuite, PrismError, RelPath, UploadState};
use prism_crypto::{
    ciphertext_size_for_plaintext, PrismCryptFileKey, PRISM_CRYPT_DEFAULT_CHUNK_SIZE,
};
use prism_db::repos::{catalog as catalog_repo, storage as storage_repo};
use prism_protocol::{
    CompleteUploadRequest, CreateUploadRequest, PresignUploadPartResponse, S3DecryptionParamsDto,
    ServerEvent, UploadSessionResponse, UploadTargetDto,
};
use prism_storage::{StorageDriver, UploadHandle};
use uuid::Uuid;

use crate::auth::AuthUser;
use crate::error::AppResult;
use crate::state::{ResolvedDriver, WorkerState};

mod cleanup;
mod completion;
mod multipart;
pub(crate) use cleanup::cleanup_expired;
use multipart::Multipart;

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
    Complete,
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
    let replay = action == UploadAction::Complete && session.state == "completed";
    if !open && !already_cancelled && !replay {
        return Err(PrismError::Conflict("upload is no longer open".into()).into());
    }
    Ok(session)
}

async fn writable_upload(
    state: &WorkerState,
    auth: &AuthUser,
    upload_id: Uuid,
    action: UploadAction,
) -> AppResult<(catalog_repo::UploadSessionRow, storage_repo::UploadTarget)> {
    let session = owned_session(state, auth, upload_id, action).await?;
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
    // A client that disconnects must not leave a stage that no session knows about.
    run_upload_change(reserve_upload(state, auth, req)).await
}

/// The session an earlier request with the same id reserved, if its reply got lost.
async fn reserved_upload(
    state: &WorkerState,
    auth: &AuthUser,
    req: &CreateUploadRequest,
) -> AppResult<Option<catalog_repo::UploadSessionRow>> {
    let Some(id) = req.upload_id else {
        return Ok(None);
    };
    if catalog_repo::get_upload_session(state.db.pool(), id)
        .await?
        .is_none()
    {
        return Ok(None);
    }
    let (session, _) = writable_upload(state, auth, id, UploadAction::Resume).await?;
    if session.target_source_id != req.target_source_id
        || u64::try_from(session.plaintext_size_bytes) != Ok(req.plaintext_size_bytes)
    {
        return Err(PrismError::Conflict("this id belongs to another upload".into()).into());
    }
    Ok(Some(session))
}

fn encryption_params(
    state: &WorkerState,
    session: &catalog_repo::UploadSessionRow,
) -> prism_core::Result<Option<S3DecryptionParamsDto>> {
    let (Some(wrapped), Some(salt), Some(chunk_size), Some(size)) = (
        &session.wrapped_file_key,
        &session.file_salt,
        session.encryption_chunk_size,
        session.ciphertext_size_bytes,
    ) else {
        return Ok(None);
    };
    Ok(Some(S3DecryptionParamsDto {
        source_object_id: session.id, // Upload session placeholder until completed
        cipher_suite: CipherSuite::Aes256GcmV1,
        chunk_size_bytes: chunk_size as u32,
        plaintext_size_bytes: session.plaintext_size_bytes as u64,
        ciphertext_size_bytes: size as u64,
        file_salt_b64: STANDARD.encode(salt),
        file_key_b64: STANDARD.encode(state.kek.unwrap(wrapped)?),
    }))
}

async fn reserve_upload(
    state: WorkerState,
    auth: AuthUser,
    req: CreateUploadRequest,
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

    let (wrapped_key_opt, salt_opt, enc_chunk_size_opt, ct_size_opt) =
        if source.driver_kind == "s3" && source.encrypt_s3 {
            let fk = PrismCryptFileKey::generate(PRISM_CRYPT_DEFAULT_CHUNK_SIZE)?;
            let wrapped = state.kek.wrap(&fk.key)?;
            let ct_size = i64::try_from(ciphertext_size_for_plaintext(
                req.plaintext_size_bytes,
                fk.chunk_size,
            ))
            .map_err(|_| PrismError::BadRequest("encrypted upload is too large".into()))?;
            (
                Some(wrapped),
                Some(fk.salt.to_vec()),
                Some(fk.chunk_size as i32),
                Some(ct_size),
            )
        } else {
            (None, None, None, None)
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

    let id = req.upload_id.unwrap_or_else(prism_core::new_id);
    let mut number = 0;
    let session = loop {
        if let Some(session) = reserved_upload(&state, &auth, &req).await? {
            break session;
        }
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
            id,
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
        )
        .await;
        if let Ok(Some(session)) = reservation {
            break session;
        }
        driver.as_driver().abort_upload(&handle).await?;
        reservation?;
    };

    let encryption = encryption_params(&state, &session)?;
    Ok((
        StatusCode::CREATED,
        Json(UploadSessionResponse {
            upload_id: session.id,
            state: if session.state == "pending" {
                UploadState::Pending
            } else {
                UploadState::Uploading
            },
            target_source_id: session.target_source_id,
            relative_path: session.relative_path,
            received_bytes: session.received_bytes as u64,
            chunk_size_bytes: session.chunk_size_bytes as u32,
            direct_s3_multipart,
            encryption,
            expires_at: session.expires_at,
        }),
    ))
}

pub async fn head_upload(
    State(state): State<WorkerState>,
    auth: AuthUser,
    Path(upload_id): Path<Uuid>,
) -> AppResult<Response> {
    let (session, _) = writable_upload(&state, &auth, upload_id, UploadAction::Resume).await?;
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
    let (session, target) = writable_upload(&state, &auth, upload_id, UploadAction::Resume).await?;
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
    let (session, target) = writable_upload(&state, &auth, upload_id, UploadAction::Resume).await?;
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
    let permit = state
        .upload_finishes
        .enter("complete_upload", Some(upload_id))
        .await;
    let (session, target) =
        writable_upload(&state, &auth, upload_id, UploadAction::Complete).await?;
    run_upload_change(async move {
        let _permit = permit;
        completion::finalize(state, session, target, req).await
    })
    .await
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
