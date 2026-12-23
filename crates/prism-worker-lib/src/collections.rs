//! Collections / Box Sets (TMDB auto-grouping) and multi-version movies.

use prism_core::{ArtifactKind, PrismError, Result};
use prism_db::repos::collections as collections_repo;
use prism_media::tmdb::TmdbCollectionRef;
use uuid::Uuid;

use crate::state::WorkerState;

/// Admin feature flag (default on): group movies into their TMDB collection.
pub async fn tmdb_grouping_enabled(state: &WorkerState) -> Result<bool> {
    Ok(crate::fingerprinting::feature_settings(state)
        .await?
        .tmdb_collection_grouping_enabled)
}

/// Adds a movie to the auto-grouped collection for its TMDB `belongs_to_collection`.
pub async fn group_into_tmdb_collection(
    state: &WorkerState,
    item_id: Uuid,
    collection: &TmdbCollectionRef,
) -> Result<()> {
    if !tmdb_grouping_enabled(state).await? {
        return Ok(());
    }
    let pool = state.db.pool();
    let Some(row) =
        collections_repo::upsert_tmdb_collection(pool, &collection.tmdb_id, &collection.name, None)
            .await?
    else {
        // Someone deleted it; it stays deleted.
        return Ok(());
    };
    collections_repo::add_collection_item(pool, row.id, item_id, None).await?;
    collections_repo::order_by_release(pool, row.id).await?;
    leave_auto_collections(state, item_id).await?;
    if row.poster_artifact_id.is_none() || row.backdrop_artifact_id.is_none() {
        let key = format!("tmdb:collection:{}", collection.tmdb_id);
        let poster = match &collection.poster_url {
            Some(url) if row.poster_artifact_id.is_none() => {
                crate::identifier::cache_remote_artwork(state, &key, ArtifactKind::Poster, url)
                    .await
                    .ok()
            }
            _ => row.poster_artifact_id,
        };
        let backdrop = match &collection.backdrop_url {
            Some(url) if row.backdrop_artifact_id.is_none() => {
                crate::identifier::cache_remote_artwork(state, &key, ArtifactKind::Backdrop, url)
                    .await
                    .ok()
            }
            _ => row.backdrop_artifact_id,
        };
        collections_repo::set_collection_artwork(pool, row.id, poster, backdrop).await?;
    }
    Ok(())
}

/// TMDB's box set wins over a guessed series: the movie leaves automatic collections, and one
/// left with fewer than two movies goes (not dismissed: it was never someone's choice).
async fn leave_auto_collections(state: &WorkerState, item_id: Uuid) -> Result<()> {
    let pool = state.db.pool();
    for c in collections_repo::collections_for_item(pool, item_id).await? {
        if c.kind != "auto" {
            continue;
        }
        collections_repo::remove_collection_item(pool, c.id, item_id).await?;
        if collections_repo::list_collection_item_ids(pool, c.id)
            .await?
            .len()
            < 2
        {
            collections_repo::delete_collection(pool, c.id).await?;
        }
    }
    Ok(())
}

/// Label for a version picker: an explicit ` - Label` suffix in the file name
/// (`Movie (2024) - Director's Cut.mkv`), else the resolution (`2160p` → `4K`).
pub fn version_label(filename: &str, height: Option<i32>) -> Option<String> {
    let stem = filename
        .rsplit_once('.')
        .map(|(s, _)| s)
        .unwrap_or(filename);
    if let Some((_, suffix)) = stem.rsplit_once(" - ") {
        let suffix = suffix.trim();
        if !suffix.is_empty() && !suffix.chars().all(|c| c.is_ascii_digit()) {
            return Some(suffix.to_string());
        }
    }
    height.filter(|h| *h > 0).map(|h| {
        if h >= 2000 {
            "4K".to_string()
        } else {
            format!("{h}p")
        }
    })
}

/// When another movie item in the same library already carries this provider id, moves
/// `item_id`'s files onto it as additional versions and removes the duplicate item.
/// Called inside the movie identification transaction with the source item locked.
/// Returns the item that now holds the files.
pub(crate) async fn merge_movie_versions(
    conn: &mut sqlx::PgConnection,
    library_id: Uuid,
    item_id: Uuid,
    provider: &str,
    external_id: &str,
) -> Result<Uuid> {
    // Keep the destination editable only after commit, while allowing new
    // subtitle links to reference it during the merge.
    let target: Option<Uuid> = sqlx::query_scalar(
        "SELECT id FROM media_items
         WHERE library_id = $1 AND item_kind = 'movie' AND external_ids ->> $2 = $3 AND id <> $4
           AND metadata_locked = FALSE AND identification_state = 'matched'
         ORDER BY added_at, id LIMIT 1 FOR NO KEY UPDATE",
    )
    .bind(library_id)
    .bind(provider)
    .bind(external_id)
    .bind(item_id)
    .fetch_optional(&mut *conn)
    .await
    .map_err(|e| PrismError::Database(format!("version lookup failed: {e}")))?;
    let Some(target) = target else {
        return Ok(item_id);
    };

    sqlx::query(
        "UPDATE media_files SET item_id = $2, role = CASE WHEN role = 'primary' THEN 'version' ELSE role END
         WHERE item_id = $1",
    )
    .bind(item_id)
    .bind(target)
    .execute(&mut *conn)
    .await
    .map_err(|e| PrismError::Database(format!("move version files: {e}")))?;
    sqlx::query(
        "INSERT INTO collection_items (collection_id, item_id, position)
         SELECT collection_id, $2, position FROM collection_items WHERE item_id = $1
         ON CONFLICT DO NOTHING",
    )
    .bind(item_id)
    .bind(target)
    .execute(&mut *conn)
    .await
    .map_err(|e| PrismError::Database(format!("move collection membership: {e}")))?;
    // A reidentified movie can already have bonus clips or locally cached artwork.
    // Move its children before the cascading delete and keep the existing cover.
    sqlx::query("UPDATE media_items SET parent_id = $2 WHERE parent_id = $1")
        .bind(item_id)
        .bind(target)
        .execute(&mut *conn)
        .await
        .map_err(|e| PrismError::Database(format!("move movie extras: {e}")))?;
    sqlx::query(
        "UPDATE media_items dest
         SET poster_artifact_id = COALESCE(dest.poster_artifact_id, src.poster_artifact_id),
             backdrop_artifact_id = COALESCE(dest.backdrop_artifact_id, src.backdrop_artifact_id)
         FROM media_items src WHERE src.id = $1 AND dest.id = $2",
    )
    .bind(item_id)
    .bind(target)
    .execute(&mut *conn)
    .await
    .map_err(|e| PrismError::Database(format!("retain movie artwork: {e}")))?;
    sqlx::query("DELETE FROM media_items WHERE id = $1")
        .bind(item_id)
        .execute(&mut *conn)
        .await
        .map_err(|e| PrismError::Database(format!("delete duplicate movie: {e}")))?;

    // Every playable file of a multi-version item gets a label for the picker.
    let files: Vec<(Uuid, String, Option<i32>)> = sqlx::query_as(
        "SELECT id, filename, height FROM attached_media_files
         WHERE item_id = $1 AND version_label IS NULL AND role IN ('primary', 'version')",
    )
    .bind(target)
    .fetch_all(&mut *conn)
    .await
    .map_err(|e| PrismError::Database(format!("list movie versions: {e}")))?;
    for (id, filename, height) in files {
        if let Some(label) = version_label(&filename, height) {
            sqlx::query("UPDATE media_files SET version_label = $2 WHERE id = $1")
                .bind(id)
                .bind(label)
                .execute(&mut *conn)
                .await
                .map_err(|e| PrismError::Database(format!("set version label: {e}")))?;
        }
    }
    Ok(target)
}

#[cfg(test)]
mod tests {
    use super::version_label;

    #[test]
    fn labels_from_suffix_or_resolution() {
        assert_eq!(
            version_label("Movie (2024) - Director's Cut.mkv", Some(1080)).as_deref(),
            Some("Director's Cut")
        );
        assert_eq!(
            version_label("Movie (2024).mkv", Some(2160)).as_deref(),
            Some("4K")
        );
        assert_eq!(
            version_label("Movie (2024).mkv", Some(720)).as_deref(),
            Some("720p")
        );
        assert_eq!(version_label("Movie - 2024.mkv", None), None);
    }
}
