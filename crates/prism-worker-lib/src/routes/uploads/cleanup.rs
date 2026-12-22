use prism_core::{PrismError, Result};
use prism_db::repos::catalog::{self, UploadCancellation, UploadCleanup, UploadSessionRow};
use prism_db::repos::storage;
use uuid::Uuid;

use crate::state::{ResolvedDriver, WorkerState};

pub(crate) async fn cleanup_expired(state: &WorkerState, upload_id: Uuid) -> Result<()> {
    let Some(session) = catalog::get_upload_session(state.db.pool(), upload_id).await? else {
        return Ok(());
    };
    if !matches!(session.state.as_str(), "pending" | "uploading") {
        return Ok(());
    }
    cancel(state, &session, UploadCancellation::Expired).await
}

pub(super) async fn cancel(
    state: &WorkerState,
    session: &UploadSessionRow,
    reason: UploadCancellation,
) -> Result<()> {
    if session.state == "aborted" {
        return Ok(());
    }
    let pool = state.db.pool();
    let source = storage::get_source(pool, session.target_source_id)
        .await?
        .ok_or_else(|| PrismError::NotFound("upload source not found".into()))?;
    let handle = super::upload_handle(session)?;
    let driver = state.resolve_source_driver(&source).await?;
    let Some(cleanup) = UploadCleanup::begin(pool, session, reason).await? else {
        if reason == UploadCancellation::Expired
            || catalog::get_upload_session(pool, session.id)
                .await?
                .is_some_and(|current| current.state == "aborted")
        {
            return Ok(());
        }
        return Err(PrismError::Conflict("upload is no longer open".into()));
    };
    driver.as_driver().abort_upload(&handle).await?;
    if let ResolvedDriver::S3(s3) = driver {
        if let Some(object) = s3
            .published_upload(&handle, session.stored_size_bytes() as u64)
            .await?
        {
            return match reason {
                UploadCancellation::Requested => Err(PrismError::Conflict(
                    "upload already published; retry completion".into(),
                )),
                UploadCancellation::Expired => cleanup.recover(object.etag_or_mtime).await,
            };
        }
    }
    cleanup.abort().await
}
