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
use prism_db::repos::{
    catalog as catalog_repo, jobs as jobs_repo, storage as storage_repo, users as users_repo,
};
use prism_protocol::{
    CompleteUploadRequest, CreateUploadRequest, IdentifyItemRequest, PresignUploadPartResponse,
    S3DecryptionParamsDto, ServerEvent, UploadSessionResponse,
};
use prism_storage::{PartReceipt, StorageDriver, UploadHandle};
use uuid::Uuid;

use crate::auth::AuthUser;
use crate::error::AppResult;
use crate::identifier::apply_identification_to_item;
use crate::state::{ResolvedDriver, WorkerState};

const DEFAULT_UPLOAD_CHUNK_BYTES: u32 = 5 * 1024 * 1024; // 5 MiB (S3 multipart minimum)

pub async fn create_upload(
    State(state): State<WorkerState>,
    auth: AuthUser,
    Json(req): Json<CreateUploadRequest>,
) -> AppResult<(StatusCode, Json<UploadSessionResponse>)> {
    // Enforce write permissions!
    let source = storage_repo::get_source(state.db.pool(), req.target_source_id)
        .await?
        .ok_or_else(|| PrismError::NotFound("target source not found".into()))?;
    if source.access_mode != "read_write" {
        return Err(PrismError::Forbidden("target source is read-only".into()).into());
    }

    if let Some(lib_id) = req.target_library_id {
        if !users_repo::check_library_access(state.db.pool(), &auth.user, lib_id, true).await? {
            return Err(
                PrismError::Forbidden("no write permission on target library".into()).into(),
            );
        }
    } else if !auth.user.is_admin && !auth.user.is_owner {
        // Check if member has read_write on at least one library attached to this source
        let libs = storage_repo::list_libraries_for_source(state.db.pool(), source.id).await?;
        let mut allowed = false;
        for l in libs {
            if users_repo::check_library_access(state.db.pool(), &auth.user, l.id, true).await? {
                allowed = true;
                break;
            }
        }
        if !allowed {
            return Err(
                PrismError::Forbidden("no write permission on target source".into()).into(),
            );
        }
    }

    let rel_path = RelPath::parse(&req.relative_path)?;
    if rel_path.is_root() {
        return Err(
            PrismError::InvalidPath("upload relative_path must include a filename".into()).into(),
        );
    }

    // For encrypted S3 with object_id mode, store under `<uuid>.prismenc` so S3 never sees media titles!
    let storage_key_rel = if source.driver_kind == "s3"
        && source.encrypt_s3
        && source.s3_filename_mode == "object_id"
    {
        RelPath::parse(format!("{}.prismenc", prism_core::new_id()))?
    } else {
        rel_path.clone()
    };

    let (file_key_opt, wrapped_key_opt, salt_opt, enc_chunk_size_opt, ct_size_opt) =
        if source.driver_kind == "s3" && source.encrypt_s3 {
            let fk = PrismCryptFileKey::generate(PRISM_CRYPT_DEFAULT_CHUNK_SIZE)?;
            let wrapped = state.kek.wrap(&fk.key)?;
            let ct_size =
                ciphertext_size_for_plaintext(req.plaintext_size_bytes, fk.chunk_size) as i64;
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
    let (staging_handle, direct_s3_multipart) = match driver {
        ResolvedDriver::Local(d) => {
            let handle = d.begin_upload(&storage_key_rel).await?;
            (handle.backend_handle, false)
        }
        ResolvedDriver::S3(d) => {
            let handle = d.begin_upload(&storage_key_rel).await?;
            (handle.backend_handle, true)
        }
    };

    let chunk_size = req.chunk_size_bytes.unwrap_or(DEFAULT_UPLOAD_CHUNK_BYTES);
    let conflict_policy = req.conflict_policy.as_deref().unwrap_or("rename");
    let pre_id_json = req
        .pre_identified
        .as_ref()
        .map(serde_json::to_value)
        .transpose()
        .map_err(|e| PrismError::BadRequest(format!("invalid pre_identified payload: {e}")))?;
    let expires_at = Utc::now() + ChronoDuration::hours(24);

    let session = catalog_repo::create_upload_session(
        state.db.pool(),
        auth.user.id,
        req.target_library_id,
        source.id,
        rel_path.as_str(),
        storage_key_rel.as_str(),
        req.plaintext_size_bytes as i64,
        ct_size_opt,
        chunk_size as i32,
        conflict_policy,
        Some(&staging_handle),
        pre_id_json.as_ref(),
        wrapped_key_opt.as_deref(),
        salt_opt.as_deref(),
        enc_chunk_size_opt,
        expires_at,
    )
    .await?;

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
    let session = catalog_repo::get_upload_session(state.db.pool(), upload_id)
        .await?
        .ok_or_else(|| PrismError::NotFound("upload session not found".into()))?;
    if session.user_id != auth.user.id && !auth.user.is_admin {
        return Err(PrismError::Forbidden("not owner of upload session".into()).into());
    }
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
    let session = catalog_repo::get_upload_session(state.db.pool(), upload_id)
        .await?
        .ok_or_else(|| PrismError::NotFound("upload session not found".into()))?;
    if session.user_id != auth.user.id && !auth.user.is_admin {
        return Err(PrismError::Forbidden("not owner of upload session".into()).into());
    }
    let source = storage_repo::get_source(state.db.pool(), session.target_source_id)
        .await?
        .ok_or_else(|| PrismError::NotFound("source not found".into()))?;
    let driver = state.resolve_source_driver(&source).await?;
    let ResolvedDriver::S3(s3) = driver else {
        return Err(PrismError::BadRequest(
            "presigned upload parts are only for S3 sources".into(),
        )
        .into());
    };
    let backend_handle = session
        .staging_handle
        .ok_or_else(|| PrismError::Internal("upload session missing S3 upload_id".into()))?;
    let handle = UploadHandle {
        upload_id: session.id.to_string(),
        relative_path: RelPath::parse(&session.storage_key)?,
        backend_handle,
    };
    let ttl = Duration::from_secs(3600);
    let url = s3
        .presign_put_part(&handle, part_number, ttl)
        .await?
        .ok_or_else(|| PrismError::Storage("failed to presign upload part".into()))?;

    Ok(Json(PresignUploadPartResponse {
        part_number,
        url: url.to_string(),
        expires_at: Utc::now() + ChronoDuration::hours(1),
    }))
}

pub async fn patch_upload_chunk(
    State(state): State<WorkerState>,
    auth: AuthUser,
    Path(upload_id): Path<Uuid>,
    headers: HeaderMap,
    body: Bytes,
) -> AppResult<Response> {
    let session = catalog_repo::get_upload_session(state.db.pool(), upload_id)
        .await?
        .ok_or_else(|| PrismError::NotFound("upload session not found".into()))?;
    if session.user_id != auth.user.id && !auth.user.is_admin {
        return Err(PrismError::Forbidden("not owner of upload session".into()).into());
    }
    let offset: u64 = headers
        .get("Upload-Offset")
        .and_then(|v| v.to_str().ok())
        .and_then(|s| s.parse().ok())
        .unwrap_or(session.received_bytes as u64);

    let source = storage_repo::get_source(state.db.pool(), session.target_source_id)
        .await?
        .ok_or_else(|| PrismError::NotFound("source not found".into()))?;
    let backend_handle = session
        .staging_handle
        .ok_or_else(|| PrismError::Internal("upload session missing staging handle".into()))?;
    let handle = UploadHandle {
        upload_id: session.id.to_string(),
        relative_path: RelPath::parse(&session.storage_key)?,
        backend_handle,
    };

    let part_number = ((offset / session.chunk_size_bytes.max(1) as u64) + 1) as u32;
    let driver = state.resolve_source_driver(&source).await?;
    let receipt = match driver {
        ResolvedDriver::Local(d) => {
            d.write_upload_part(&handle, part_number, offset, body)
                .await?
        }
        ResolvedDriver::S3(d) => {
            d.write_upload_part(&handle, part_number, offset, body)
                .await?
        }
    };

    let new_received = offset + receipt.size_bytes;
    catalog_repo::update_upload_session_progress(
        state.db.pool(),
        session.id,
        new_received as i64,
        UploadState::Uploading,
        None,
    )
    .await?;

    state.emit_to(
        ServerEvent::UploadProgress {
            upload_id: session.id,
            received_bytes: new_received,
            total_bytes: session
                .ciphertext_size_bytes
                .unwrap_or(session.plaintext_size_bytes) as u64,
            state: UploadState::Uploading,
        },
        crate::events::Audience::AdminsAnd(vec![session.user_id]),
    );

    Response::builder()
        .status(StatusCode::NO_CONTENT)
        .header("Upload-Offset", new_received.to_string())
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
    let session = catalog_repo::get_upload_session(state.db.pool(), upload_id)
        .await?
        .ok_or_else(|| PrismError::NotFound("upload session not found".into()))?;
    if session.user_id != auth.user.id && !auth.user.is_admin {
        return Err(PrismError::Forbidden("not owner of upload session".into()).into());
    }
    let source = storage_repo::get_source(state.db.pool(), session.target_source_id)
        .await?
        .ok_or_else(|| PrismError::NotFound("source not found".into()))?;
    let backend_handle = session
        .staging_handle
        .clone()
        .ok_or_else(|| PrismError::Internal("upload session missing staging handle".into()))?;
    let handle = UploadHandle {
        upload_id: session.id.to_string(),
        relative_path: RelPath::parse(&session.storage_key)?,
        backend_handle,
    };

    let parts: Vec<PartReceipt> = req
        .parts
        .unwrap_or_default()
        .into_iter()
        .map(|p| PartReceipt {
            part_number: p.part_number,
            etag: p.etag,
            size_bytes: 0,
        })
        .collect();

    let driver = state.resolve_source_driver(&source).await?;
    let meta = match driver {
        ResolvedDriver::Local(d) => d.complete_upload(&handle, parts).await?,
        ResolvedDriver::S3(d) => d.complete_upload(&handle, parts).await?,
    };

    let rel = RelPath::parse(&session.relative_path)?;
    let filename = rel
        .file_name()
        .unwrap_or(&session.relative_path)
        .to_string();
    let detected_kind = rel
        .extension()
        .map(DetectedKind::from_extension)
        .unwrap_or(DetectedKind::Unknown);

    let (so_row, _) = catalog_repo::upsert_discovered_object(
        state.db.pool(),
        source.id,
        &session.relative_path,
        &session.storage_key,
        &filename,
        session.plaintext_size_bytes,
        if source.encrypt_s3 {
            Some(meta.size_bytes as i64)
        } else {
            None
        },
        meta.etag_or_mtime.as_deref(),
        detected_kind,
    )
    .await?;

    // Persist the per-file AES-256-GCM encryption key for encrypted S3 objects!
    if source.encrypt_s3 {
        if let (Some(wrapped), Some(salt)) = (
            session.wrapped_file_key.as_deref(),
            session.file_salt.as_deref(),
        ) {
            catalog_repo::upsert_file_encryption_key(
                state.db.pool(),
                so_row.id,
                CipherSuite::Aes256GcmV1,
                session
                    .encryption_chunk_size
                    .unwrap_or(PRISM_CRYPT_DEFAULT_CHUNK_SIZE as i32),
                salt,
                wrapped,
            )
            .await?;
        }
    }

    // Link media_item in target library (and all other libraries attached to this source!)
    let mut libs = storage_repo::list_libraries_for_source(state.db.pool(), source.id).await?;
    if let Some(target_lib_id) = session.target_library_id {
        if !libs.iter().any(|l| l.id == target_lib_id) {
            if let Some(lib_row) = storage_repo::list_all_libraries(state.db.pool())
                .await?
                .into_iter()
                .find(|l| l.id == target_lib_id)
            {
                libs.push(lib_row);
            }
        }
    }

    let pre_id_req: Option<IdentifyItemRequest> = session
        .pre_identified_metadata
        .as_ref()
        .and_then(|v| serde_json::from_value(v.clone()).ok());

    // A sidecar subtitle joins the video it belongs to instead of becoming an item of its own.
    let sidecar = detected_kind == DetectedKind::Subtitle
        && crate::sidecar_subs::is_sidecar_subtitle(&filename);
    let mut created_item_ids = Vec::new();
    if sidecar {
        created_item_ids = crate::sidecar_subs::attach_uploaded(&state, &so_row).await?;
        libs.clear();
    }
    for lib in libs {
        let (item_id, _) =
            catalog_repo::ensure_pending_item_for_object(state.db.pool(), lib.id, &so_row).await?;
        let mut final_id = item_id;
        if let Some(ref id_req) = pre_id_req {
            // Identification may fold the item into an existing one; report the survivor.
            if let Ok(id) = apply_identification_to_item(&state, item_id, id_req, true).await {
                final_id = id;
            }
        }
        created_item_ids.push(final_id);
    }

    if pre_id_req.is_none() && !sidecar {
        let _ = jobs_repo::enqueue_job(
            state.db.pool(),
            JobType::ProbeObject,
            serde_json::json!({ "source_object_id": so_row.id }),
        )
        .await;
    }

    catalog_repo::update_upload_session_progress(
        state.db.pool(),
        session.id,
        meta.size_bytes as i64,
        UploadState::Completed,
        None,
    )
    .await?;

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
    let session = catalog_repo::get_upload_session(state.db.pool(), upload_id)
        .await?
        .ok_or_else(|| PrismError::NotFound("upload session not found".into()))?;
    if session.user_id != auth.user.id && !auth.user.is_admin {
        return Err(PrismError::Forbidden("not owner of upload session".into()).into());
    }
    if let (Ok(Some(source)), Some(backend_handle)) = (
        storage_repo::get_source(state.db.pool(), session.target_source_id).await,
        session.staging_handle,
    ) {
        if let (Ok(driver), Ok(rel)) = (
            state.resolve_source_driver(&source).await,
            RelPath::parse(&session.storage_key),
        ) {
            let handle = UploadHandle {
                upload_id: session.id.to_string(),
                relative_path: rel,
                backend_handle,
            };
            match driver {
                ResolvedDriver::Local(d) => {
                    let _ = d.abort_upload(&handle).await;
                }
                ResolvedDriver::S3(d) => {
                    let _ = d.abort_upload(&handle).await;
                }
            }
        }
    }
    catalog_repo::update_upload_session_progress(
        state.db.pool(),
        session.id,
        session.received_bytes,
        UploadState::Aborted,
        None,
    )
    .await?;
    Ok(StatusCode::NO_CONTENT)
}
