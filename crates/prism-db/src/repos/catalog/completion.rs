use prism_core::{PrismError, Result};
use sqlx::{FromRow, PgPool};
use uuid::Uuid;

use super::{SourceObjectRow, UploadPublication, UploadSessionRow};
use crate::repos::db_err;

#[derive(FromRow)]
pub struct UploadCompletion {
    #[sqlx(flatten)]
    pub object: SourceObjectRow,
    pub item_ids: Option<Vec<Uuid>>,
}

impl UploadPublication {
    pub async fn commit(
        mut self,
        version: Option<String>,
        request_digest: &[u8; 32],
    ) -> Result<SourceObjectRow> {
        sqlx::query(
            "INSERT INTO upload_completions (upload_id, source_object_id, request_digest, published_version)
             VALUES ($1, $2, $3, $4)",
        )
        .bind(self.upload_id)
        .bind(self.object.id)
        .bind(request_digest.as_slice())
        .bind(&version)
        .execute(&mut *self.change.tx)
        .await
        .map_err(db_err("record upload publication"))?;
        self.commit_object(version).await
    }
}

impl UploadCompletion {
    pub async fn load(
        pool: &PgPool,
        session: &UploadSessionRow,
        request_digest: &[u8; 32],
    ) -> Result<Self> {
        sqlx::query_as(
            "SELECT so.*, receipt.item_ids FROM upload_completions receipt
             JOIN source_objects so ON so.id = receipt.source_object_id
             WHERE receipt.upload_id = $1 AND receipt.request_digest = $2
               AND so.source_id = $3 AND NOT so.is_missing
               AND so.etag_or_mtime IS NOT DISTINCT FROM receipt.published_version
               AND NOT EXISTS (
                   SELECT unnest(receipt.item_ids)
                   EXCEPT SELECT item_id FROM attached_media_files
                          WHERE source_object_id = so.id AND library_id = $4
               )",
        )
        .bind(session.id)
        .bind(request_digest.as_slice())
        .bind(session.target_source_id)
        .bind(session.target_library_id)
        .fetch_optional(pool)
        .await
        .map_err(db_err("read upload completion"))?
        .ok_or_else(|| PrismError::Conflict("no matching upload completion".into()))
    }

    pub async fn finish(pool: &PgPool, upload_id: Uuid, item_ids: &[Uuid]) -> Result<()> {
        let updated = sqlx::query(
            "UPDATE upload_completions SET item_ids = $2 WHERE upload_id = $1 AND item_ids IS NULL",
        )
        .bind(upload_id)
        .bind(item_ids)
        .execute(pool)
        .await
        .map_err(db_err("save upload completion"))?;
        if updated.rows_affected() == 0 {
            return Err(PrismError::Conflict("upload completion changed".into()));
        }
        Ok(())
    }
}
