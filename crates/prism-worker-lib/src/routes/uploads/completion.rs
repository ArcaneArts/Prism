use axum::http::StatusCode;
use axum::Json;
use prism_core::{DetectedKind, JobType, PrismError, UploadState};
use prism_db::repos::catalog::{
    ItemLinkState, SourceObjectRow, UploadCompletion, UploadSessionRow,
};
use prism_db::repos::{catalog, jobs, storage};
use prism_protocol::{
    CompleteUploadPartDto, CompleteUploadRequest, IdentifyItemRequest, ServerEvent,
};
use prism_storage::StorageDriver;
use uuid::Uuid;

use super::multipart::{Completion, Multipart};
use super::{local_digest, upload_handle};
use crate::error::AppResult;
use crate::identifier::apply_identification_to_item;
use crate::state::{ResolvedDriver, WorkerState};

fn request_digest(
    expected_hash: Option<blake3::Hash>,
    parts: &mut [CompleteUploadPartDto],
) -> blake3::Hash {
    parts.sort_unstable_by_key(|part| part.part_number);
    let mut hasher = blake3::Hasher::new();
    hasher.update(&[u8::from(expected_hash.is_some())]);
    if let Some(hash) = expected_hash {
        hasher.update(hash.as_bytes());
    }
    for part in parts {
        let etag = part.etag.trim_matches('"').as_bytes();
        hasher.update(&part.part_number.to_le_bytes());
        hasher.update(&(etag.len() as u64).to_le_bytes());
        hasher.update(etag);
    }
    hasher.finalize()
}

pub(super) async fn finalize(
    state: WorkerState,
    session: UploadSessionRow,
    target: storage::UploadTarget,
    req: CompleteUploadRequest,
) -> AppResult<(StatusCode, Json<serde_json::Value>)> {
    let source = &target.source;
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

    if source.encrypt_s3 != session.ciphertext_size_bytes.is_some() {
        return Err(
            PrismError::Conflict("source encryption changed; restart upload".into()).into(),
        );
    }
    let mut parts = req.parts.unwrap_or_default();
    let digest = request_digest(expected_hash, &mut parts);
    let completion = if session.state == "completed" {
        UploadCompletion::load(state.db.pool(), &session, digest.as_bytes()).await?
    } else {
        let driver = state.resolve_source_driver(source).await?;
        let object = publish(&state, &session, driver, expected_hash, parts, digest).await?;
        UploadCompletion {
            object,
            item_ids: None,
        }
    };
    let object = completion.object;
    let item_ids = match completion.item_ids {
        Some(ids) => ids,
        None => {
            let ids = file_upload(&state, &session, target.library_id, &object).await?;
            UploadCompletion::finish(state.db.pool(), session.id, &ids).await?;
            state.emit_to(
                ServerEvent::UploadProgress {
                    upload_id: session.id,
                    received_bytes: session.stored_size_bytes() as u64,
                    total_bytes: session.stored_size_bytes() as u64,
                    state: UploadState::Completed,
                },
                crate::events::Audience::AdminsAnd(vec![session.user_id]),
            );
            ids
        }
    };
    Ok((
        StatusCode::CREATED,
        Json(serde_json::json!({
            "upload_id": session.id,
            "source_object_id": object.id,
            "item_ids": item_ids,
        })),
    ))
}

async fn publish(
    state: &WorkerState,
    session: &UploadSessionRow,
    driver: ResolvedDriver,
    expected_hash: Option<blake3::Hash>,
    parts: Vec<CompleteUploadPartDto>,
    digest: blake3::Hash,
) -> AppResult<SourceObjectRow> {
    let handle = upload_handle(session)?;
    let reserve = || catalog::UploadPublication::begin(state.db.pool(), session);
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
                catalog::record_local_upload_digest(
                    state.db.pool(),
                    session,
                    staged.digest().as_bytes(),
                )
                .await?;
                (reserve().await?, staged.publish().await?)
            }
        }
        ResolvedDriver::S3(s3) => {
            let completion = Multipart::for_session(session)?
                .prepare(&s3, &handle, parts, session.received_bytes as u64)
                .await?;
            let publication = reserve().await?;
            let meta = match completion {
                Completion::Verified(parts) => s3.complete_upload(&handle, parts).await?,
                Completion::Published(meta) => meta,
            };
            (publication, meta)
        }
    };
    Ok(publication
        .commit(meta.etag_or_mtime, digest.as_bytes())
        .await?)
}

async fn file_upload(
    state: &WorkerState,
    session: &UploadSessionRow,
    library_id: Uuid,
    object: &SourceObjectRow,
) -> AppResult<Vec<Uuid>> {
    let filename = session.filename();
    let detected_kind = DetectedKind::from_file_name(filename);
    if detected_kind == DetectedKind::Subtitle && crate::sidecar_subs::is_sidecar_subtitle(filename)
    {
        return Ok(crate::sidecar_subs::attach_uploaded(state, object, library_id).await?);
    }
    let pre_id_req: Option<IdentifyItemRequest> = session
        .pre_identified_metadata
        .as_ref()
        .and_then(|v| serde_json::from_value(v.clone()).ok());

    let mut created_item_ids = Vec::new();
    let libraries = storage::list_libraries_for_source(state.db.pool(), object.source_id).await?;
    let mut needs_probe = detected_kind == DetectedKind::Video;
    for library in libraries {
        let (item_id, _, link) =
            catalog::ensure_pending_item_for_object(state.db.pool(), library.id, object).await?;
        if library.id != library_id {
            needs_probe = true;
            continue;
        }
        let identified = match &pre_id_req {
            _ if link == ItemLinkState::Filed => Some(item_id),
            Some(request) => {
                match apply_identification_to_item(state, item_id, request, true).await {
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
        jobs::enqueue_job_unless_pending(
            state.db.pool(),
            JobType::ProbeObject,
            serde_json::json!({ "source_object_id": object.id }),
            "source_object_id",
        )
        .await?;
    }
    Ok(created_item_ids)
}
