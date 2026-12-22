//! Extras (trailers, featurettes, deleted scenes, creditless openings…) belong to the movie or
//! show whose folder they sit in: `Movies/Heat (1995)/Featurettes/Making of Heat.mkv` is an extra
//! of the film filed from `Movies/Heat (1995)/`, `TV/Breaking Bad/Season 01/Extras/…` one of the
//! show filed from `TV/Breaking Bad/`. An extra filed before its movie or show waits in Pending
//! and is attached when the movie or show is identified.

use prism_core::{PrismError, ProcessingState, Result};
use prism_db::repos::catalog as catalog_repo;
use prism_media::{describe_extra, parse_video_filename};
use prism_protocol::ServerEvent;
use uuid::Uuid;

use crate::state::WorkerState;

pub(super) fn is_release_sample(obj: &catalog_repo::SourceObjectRow) -> bool {
    describe_extra(&obj.filename, &obj.relative_path).label == "Sample"
}

/// Files the object's items as extras of the one movie or show identified in their title folder,
/// per library. Returns whether any was filed; with no identified movie or show there yet (or
/// more than one), the extra waits.
pub(super) async fn attach_extra(
    state: &WorkerState,
    obj: &catalog_repo::SourceObjectRow,
    pending_items: &[(Uuid, Uuid)],
) -> Result<bool> {
    let extra = describe_extra(&obj.filename, &obj.relative_path);
    // A release's sample clip is a cut of the film itself, not bonus material: it stays out.
    if extra.label == "Sample" {
        return Ok(false);
    }
    let mut attached = false;
    for (item_id, library_id) in pending_items {
        let Some(parent) = title_in_folder(state, obj, *library_id, &extra.title_folder).await?
        else {
            continue;
        };
        let updated = sqlx::query(
            "UPDATE media_items
             SET item_kind = 'extra', parent_id = $2, client_tab = 'watch',
                 identification_state = 'matched', title = $3, sort_title = LOWER($3),
                 external_ids = jsonb_build_object('extra_label', $4::text),
                 original_title = NULL, overview = NULL, release_date = NULL, year = NULL,
                 rating_community = NULL, updated_at = NOW()
             WHERE id = $1 AND metadata_locked = FALSE",
        )
        .bind(item_id)
        .bind(parent)
        .bind(&extra.title)
        .bind(&extra.label)
        .execute(state.db.pool())
        .await
        .map_err(|e| PrismError::Database(format!("file extra failed: {e}")))?;
        if updated.rows_affected() > 0 {
            // A film's details from an older run don't belong to its trailer.
            sqlx::query("DELETE FROM movie_details WHERE item_id = $1")
                .bind(item_id)
                .execute(state.db.pool())
                .await
                .map_err(|e| PrismError::Database(format!("clear extra details failed: {e}")))?;
            attached = true;
            state.emit(ServerEvent::ItemIdentified {
                item_id: *item_id,
                library_id: *library_id,
                title: extra.title.clone(),
            });
        }
    }
    Ok(attached)
}

/// Removes only the automatic pending catalog links for a release sample. The source object and
/// its underlying file remain so a later scan still sees the original media untouched.
pub(super) async fn exclude_release_sample(
    state: &WorkerState,
    obj: &catalog_repo::SourceObjectRow,
    pending_items: &[(Uuid, Uuid)],
) -> Result<()> {
    let item_ids: Vec<Uuid> = pending_items.iter().map(|(item_id, _)| *item_id).collect();
    let mut tx = state
        .db
        .pool()
        .begin()
        .await
        .map_err(|e| PrismError::Database(format!("begin sample exclusion failed: {e}")))?;

    let current = sqlx::query(
        "UPDATE source_objects SET processing_state = 'ready', processing_error = NULL, updated_at = NOW()
         WHERE id = $1 AND size_bytes = $2 AND etag_or_mtime IS NOT DISTINCT FROM $3",
    )
    .bind(obj.id)
    .bind(obj.size_bytes)
    .bind(&obj.etag_or_mtime)
    .execute(&mut *tx)
    .await
    .map_err(|e| PrismError::Database(format!("mark release sample ready failed: {e}")))?;
    if current.rows_affected() == 0 {
        return Ok(());
    }

    sqlx::query(
        "WITH eligible AS (
             SELECT id, library_id FROM media_items
             WHERE id = ANY($2) AND item_kind = 'unclassified_video' AND client_tab = 'pending'
               AND identification_state IN ('pending', 'uncategorized') AND NOT metadata_locked
             FOR UPDATE
         ), removed AS (
             DELETE FROM media_files mf USING eligible
             WHERE mf.source_object_id = $1 AND mf.item_id = eligible.id
             RETURNING eligible.library_id
         )
         INSERT INTO release_sample_exclusions (source_object_id, library_id, size_bytes, etag_or_mtime)
         SELECT DISTINCT $1::uuid, library_id, $3::bigint, $4::text FROM removed
         ON CONFLICT (source_object_id, library_id) DO UPDATE
         SET size_bytes = EXCLUDED.size_bytes, etag_or_mtime = EXCLUDED.etag_or_mtime",
    )
    .bind(obj.id)
    .bind(&item_ids)
    .bind(obj.size_bytes)
    .bind(&obj.etag_or_mtime)
    .execute(&mut *tx)
    .await
    .map_err(|e| PrismError::Database(format!("remove sample media files failed: {e}")))?;

    sqlx::query(
        "DELETE FROM media_items mi
         WHERE mi.id = ANY($1)
           AND mi.item_kind = 'unclassified_video'
           AND mi.client_tab = 'pending'
           AND mi.identification_state IN ('pending', 'uncategorized')
           AND mi.metadata_locked = FALSE
           AND NOT EXISTS (SELECT 1 FROM media_files mf WHERE mf.item_id = mi.id)",
    )
    .bind(&item_ids)
    .execute(&mut *tx)
    .await
    .map_err(|e| PrismError::Database(format!("remove sample media items failed: {e}")))?;

    tx.commit()
        .await
        .map_err(|e| PrismError::Database(format!("commit sample exclusion failed: {e}")))?;
    state.emit(ServerEvent::ItemProcessingUpdated {
        source_object_id: obj.id,
        item_id: None,
        state: ProcessingState::Ready,
    });
    Ok(())
}

/// The movie or show identified from files under `folder` in this library, when there is exactly
/// one. A show is found through its episodes. The extra's own file and other extras don't count
/// (an older run may have filed one as a film).
async fn title_in_folder(
    state: &WorkerState,
    obj: &catalog_repo::SourceObjectRow,
    library_id: Uuid,
    folder: &str,
) -> Result<Option<Uuid>> {
    // The source root holds every title: never guess there.
    if folder.is_empty() {
        return Ok(None);
    }
    let rows: Vec<(Uuid, String, String)> = sqlx::query_as(
        r#"
        SELECT DISTINCT CASE WHEN mi.item_kind = 'movie' THEN mi.id
                             WHEN p.item_kind = 'season' THEN p.parent_id
                             ELSE p.id END,
               so.filename, so.relative_path
        FROM source_objects so
        JOIN media_files mf ON mf.source_object_id = so.id
        JOIN media_items mi ON mi.id = mf.item_id
        LEFT JOIN media_items p ON p.id = mi.parent_id
        WHERE so.source_id = $1
          AND starts_with(so.relative_path, $2)
          AND so.id <> $4
          AND NOT so.is_missing
          AND mi.library_id = $3
          AND mi.item_kind IN ('movie', 'episode')
          AND mi.identification_state IN ('matched', 'manual')
        LIMIT 200
        "#,
    )
    .bind(obj.source_id)
    .bind(format!("{folder}/"))
    .bind(library_id)
    .bind(obj.id)
    .fetch_all(state.db.pool())
    .await
    .map_err(|e| PrismError::Database(format!("find the extra's title failed: {e}")))?;
    let mut parents: Vec<Uuid> = rows
        .into_iter()
        .filter(|(_, name, rel)| !parse_video_filename(name, Some(rel)).looks_like_extra)
        .map(|(id, _, _)| id)
        .collect();
    parents.sort_unstable();
    parents.dedup();
    Ok(match parents.as_slice() {
        [one] => Some(*one),
        _ => None,
    })
}

/// After `obj` was identified as a movie or episode: the extras waiting in its title folder are
/// attached to it.
pub(crate) async fn adopt_waiting_extras(
    state: &WorkerState,
    obj: &catalog_repo::SourceObjectRow,
) -> Result<()> {
    let folder = describe_extra(&obj.filename, &obj.relative_path).title_folder;
    if folder.is_empty() {
        return Ok(());
    }
    let waiting: Vec<(Uuid, Uuid, Uuid)> = sqlx::query_as(
        r#"
        SELECT so.id, mi.id, mi.library_id
        FROM source_objects so
        JOIN media_files mf ON mf.source_object_id = so.id
        JOIN media_items mi ON mi.id = mf.item_id
        WHERE so.source_id = $1
          AND starts_with(so.relative_path, $2)
          AND so.id <> $3
          AND so.detected_kind = 'video'
          AND NOT so.is_missing
          AND mi.metadata_locked = FALSE
          AND mi.identification_state IN ('pending', 'uncategorized')
        LIMIT 200
        "#,
    )
    .bind(obj.source_id)
    .bind(format!("{folder}/"))
    .bind(obj.id)
    .fetch_all(state.db.pool())
    .await
    .map_err(|e| PrismError::Database(format!("find waiting extras failed: {e}")))?;

    let mut objects: Vec<Uuid> = waiting.iter().map(|(o, _, _)| *o).collect();
    objects.sort_unstable();
    objects.dedup();
    for object_id in objects {
        let Some(extra_obj) = catalog_repo::get_source_object(state.db.pool(), object_id).await?
        else {
            continue;
        };
        let parsed = parse_video_filename(&extra_obj.filename, Some(&extra_obj.relative_path));
        if !parsed.looks_like_extra
            || describe_extra(&extra_obj.filename, &extra_obj.relative_path).title_folder != folder
        {
            continue;
        }
        let items: Vec<(Uuid, Uuid)> = waiting
            .iter()
            .filter(|(o, _, _)| *o == object_id)
            .map(|(_, i, l)| (*i, *l))
            .collect();
        if attach_extra(state, &extra_obj, &items).await? {
            catalog_repo::update_source_object_processing(
                state.db.pool(),
                object_id,
                ProcessingState::Ready,
                None,
                None,
                None,
            )
            .await?;
            state.emit(ServerEvent::ItemProcessingUpdated {
                source_object_id: object_id,
                item_id: items.first().map(|(id, _)| *id),
                state: ProcessingState::Ready,
            });
        }
    }
    Ok(())
}
