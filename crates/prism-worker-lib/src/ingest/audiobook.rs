use std::path::Path;

use prism_core::{MediaFileRole, PrismError, Result};
use prism_db::repos::phase2 as phase2_repo;
use prism_media::{parse_audiobook_path, parse_audiobook_sidecar, ParsedAudiobookName};
use prism_protocol::ServerEvent;
use uuid::Uuid;

use super::audio::AudioCtx;
use crate::job_gate::CreateLock;

/// Files an audiobook file: a folder of parts becomes one book with a chapter per part; a
/// standalone file (e.g. `.m4b`) is a book on its own.
pub(super) async fn ingest_audiobook_file(
    ctx: &AudioCtx<'_>,
    item_id: Uuid,
    library_id: Uuid,
) -> Result<()> {
    let AudioCtx {
        state,
        obj,
        local_path,
        scan,
        poster_id,
        fallback_title,
        from_contents,
    } = *ctx;
    let parent_dir = local_path.parent().filter(|_| from_contents);
    let sidecar = parent_dir.and_then(parse_audiobook_sidecar);
    let rel_parent = Path::new(&obj.relative_path)
        .parent()
        .and_then(|p| p.to_str())
        .unwrap_or("");
    let is_folder_book = sidecar.is_some()
        || (!rel_parent.is_empty()
            && !rel_parent.eq_ignore_ascii_case("audiobooks")
            && !obj.filename.to_ascii_lowercase().ends_with(".m4b"));

    // What the book's path says, for whatever its sidecar and tags leave out.
    let named = parse_audiobook_path(&obj.relative_path, is_folder_book);
    let named_title = Some(named.title.clone()).filter(|t| !t.trim().is_empty());
    let title_from_files = sidecar
        .as_ref()
        .and_then(|s| s.title.clone())
        .or_else(|| scan.album.clone());
    let book_title = title_from_files
        .clone()
        .or(named_title)
        .unwrap_or_else(|| fallback_title.clone());
    let author = sidecar
        .as_ref()
        .and_then(|s| s.author.clone())
        .or_else(|| scan.artist.clone())
        .or_else(|| scan.album_artist.clone());
    // An `X - Y` name whose order was a guess: the online lookup may turn it around.
    let order_guessed = named.order_guessed && author.is_none() && title_from_files.is_none();
    let narrator = sidecar.as_ref().and_then(|s| s.narrator.clone());
    let overview = sidecar
        .as_ref()
        .and_then(|s| s.description.clone())
        .or_else(|| scan.comment.clone());
    let year = sidecar
        .as_ref()
        .and_then(|s| s.year)
        .or(scan.year)
        .or(named.year);

    if is_folder_book {
        // Merge multi-file folder audiobook into a single virtual Audiobook item without touching files!
        let folder_key = format!("{}:{rel_parent}", obj.source_id);
        // Parts of one book are ingested in parallel: one at a time finds or creates the book and
        // rebuilds its chapters, so none is missed.
        let lock = CreateLock::take(state, &format!("audiobook:{library_id}:{folder_key}")).await?;
        let existing_book_id: Option<Uuid> = sqlx::query_scalar(
            r#"
            SELECT id FROM media_items
            WHERE library_id = $1 AND item_kind = 'audiobook'
              AND external_ids ->> 'prism_audiobook_folder' = $2
            LIMIT 1
            "#,
        )
        .bind(library_id)
        .bind(&folder_key)
        .fetch_optional(state.db.pool())
        .await
        .map_err(|e| PrismError::Database(format!("lookup folder audiobook failed: {e}")))?;

        let book_id = if let Some(existing_id) = existing_book_id {
            if existing_id != item_id {
                // Re-link this part's media_file onto the unified Audiobook item and delete the temporary stub item!
                sqlx::query(
                    r#"
                    UPDATE media_files
                    SET item_id = $2, role = $3, part_index = COALESCE($4, part_index)
                    WHERE source_object_id = $1 AND item_id = $5
                    "#,
                )
                .bind(obj.id)
                .bind(existing_id)
                .bind(MediaFileRole::AudiobookPart.as_str())
                .bind(scan.track_number)
                .bind(item_id)
                .execute(state.db.pool())
                .await
                .map_err(|e| PrismError::Database(format!("relink audiobook part failed: {e}")))?;
                let _ = sqlx::query("DELETE FROM media_items WHERE id = $1")
                    .bind(item_id)
                    .execute(state.db.pool())
                    .await;
            }
            existing_id
        } else {
            let ext_ids = if order_guessed {
                serde_json::json!({ "prism_audiobook_folder": folder_key, "prism_order_guess": true })
            } else {
                serde_json::json!({ "prism_audiobook_folder": folder_key })
            };
            sqlx::query(
                r#"
                UPDATE media_items
                SET item_kind = 'audiobook',
                    client_tab = 'listen',
                    identification_state = 'matched',
                    title = $2,
                    sort_title = $3,
                    overview = COALESCE($4, overview),
                    year = COALESCE($5, year),
                    external_ids = $6,
                    poster_artifact_id = COALESCE($7, poster_artifact_id),
                    updated_at = NOW()
                WHERE id = $1
                "#,
            )
            .bind(item_id)
            .bind(&book_title)
            .bind(book_title.to_ascii_lowercase())
            .bind(&overview)
            .bind(year)
            .bind(&ext_ids)
            .bind(poster_id)
            .execute(state.db.pool())
            .await
            .map_err(|e| PrismError::Database(format!("promote folder audiobook failed: {e}")))?;
            sqlx::query(
                "UPDATE media_files SET role = $2, part_index = COALESCE($3, 1) WHERE source_object_id = $1 AND item_id = $4",
            )
            .bind(obj.id)
            .bind(MediaFileRole::AudiobookPart.as_str())
            .bind(scan.track_number)
            .bind(item_id)
            .execute(state.db.pool())
            .await
            .map_err(|e| PrismError::Database(format!("set audiobook part role failed: {e}")))?;
            item_id
        };

        // Rebuild unified virtual chapter timeline across all files currently attached to this audiobook
        let attached_files: Vec<(Uuid, String, Option<i32>, i64)> = sqlx::query_as(
            r#"
            SELECT mf.id, so.filename, mf.part_index,
                   COALESCE((mf.probe_data ->> 'duration_ms')::bigint, 0)
            FROM media_files mf
            JOIN source_objects so ON so.id = mf.source_object_id
            WHERE mf.item_id = $1
            ORDER BY COALESCE(mf.part_index, 999999) ASC, so.filename ASC
            "#,
        )
        .bind(book_id)
        .fetch_all(state.db.pool())
        .await
        .map_err(|e| PrismError::Database(format!("list audiobook parts failed: {e}")))?;

        // Store this file's duration inside probe_data so multi-file rebuild sees accurate durations
        if let Some(dur) = scan.duration_ms {
            let _ = sqlx::query(
                r#"
                UPDATE media_files
                SET probe_data = COALESCE(probe_data, '{}'::jsonb) || jsonb_build_object('duration_ms', $2, 'chapter_title', $3)
                WHERE source_object_id = $1 AND item_id = $4
                "#,
            )
            .bind(obj.id)
            .bind(dur)
            .bind(scan.title.as_deref().unwrap_or(fallback_title))
            .bind(book_id)
            .execute(state.db.pool())
            .await;
        }

        let refreshed: Vec<(Uuid, String, Option<String>, i64)> = sqlx::query_as(
            r#"
            SELECT mf.id, so.filename,
                   mf.probe_data ->> 'chapter_title',
                   COALESCE((mf.probe_data ->> 'duration_ms')::bigint, 0)
            FROM media_files mf
            JOIN source_objects so ON so.id = mf.source_object_id
            WHERE mf.item_id = $1
            ORDER BY COALESCE(mf.part_index, 999999) ASC, so.filename ASC
            "#,
        )
        .bind(book_id)
        .fetch_all(state.db.pool())
        .await
        .map_err(|e| PrismError::Database(format!("list refreshed audiobook parts failed: {e}")))?;

        let mut cursor = 0i64;
        let mut chapters = Vec::with_capacity(refreshed.len().max(attached_files.len()));
        for (idx, (mf_id, fname, ch_title, dur)) in refreshed.into_iter().enumerate() {
            let d = dur.max(0);
            let title = ch_title.unwrap_or_else(|| {
                Path::new(&fname)
                    .file_stem()
                    .and_then(|s| s.to_str())
                    .unwrap_or(&fname)
                    .to_string()
            });
            chapters.push(phase2_repo::ChapterInput {
                media_file_id: Some(mf_id),
                chapter_index: idx as i32,
                title,
                start_ms: cursor,
                end_ms: cursor + d,
                file_offset_ms: 0,
            });
            cursor += d;
        }
        let total_ch = chapters.len() as i32;
        phase2_repo::replace_media_chapters(state.db.pool(), book_id, &chapters).await?;
        sqlx::query("UPDATE media_items SET duration_ms = $2, updated_at = NOW() WHERE id = $1")
            .bind(book_id)
            .bind(cursor)
            .execute(state.db.pool())
            .await
            .map_err(|e| PrismError::Database(format!("update audiobook duration failed: {e}")))?;
        phase2_repo::upsert_audiobook_details(
            state.db.pool(),
            book_id,
            author.as_deref(),
            narrator.as_deref(),
            sidecar.as_ref().and_then(|s| s.series_name.as_deref()),
            sidecar.as_ref().and_then(|s| s.series_index),
            sidecar.as_ref().and_then(|s| s.publisher.as_deref()),
            sidecar.as_ref().and_then(|s| s.isbn.as_deref()),
            sidecar.as_ref().and_then(|s| s.asin.as_deref()),
            false,
            total_ch,
            1.0,
        )
        .await?;
        fill_from_name(state, book_id, &named).await?;
        lock.release().await?;
        state.emit(ServerEvent::ItemIdentified {
            item_id: book_id,
            library_id,
            title: book_title,
        });
        crate::online_match::enqueue(state, &[book_id]).await?;
    } else {
        // Single-file audiobook (.m4b / standalone audio book)
        sqlx::query(
            r#"
            UPDATE media_items
            SET item_kind = 'audiobook',
                client_tab = 'listen',
                identification_state = 'matched',
                title = $2,
                sort_title = $3,
                overview = COALESCE($4, overview),
                year = COALESCE($5, year),
                duration_ms = COALESCE($6, duration_ms),
                poster_artifact_id = COALESCE($7, poster_artifact_id),
                external_ids = CASE WHEN $8 THEN external_ids || '{"prism_order_guess": true}'
                                    ELSE external_ids - 'prism_order_guess' END,
                updated_at = NOW()
            WHERE id = $1
            "#,
        )
        .bind(item_id)
        .bind(&book_title)
        .bind(book_title.to_ascii_lowercase())
        .bind(&overview)
        .bind(year)
        .bind(scan.duration_ms)
        .bind(poster_id)
        .bind(order_guessed)
        .execute(state.db.pool())
        .await
        .map_err(|e| PrismError::Database(format!("update single-file audiobook failed: {e}")))?;

        let dur = scan.duration_ms.unwrap_or(0);
        let chapters = vec![phase2_repo::ChapterInput {
            media_file_id: None,
            chapter_index: 0,
            title: book_title.clone(),
            start_ms: 0,
            end_ms: dur,
            file_offset_ms: 0,
        }];
        phase2_repo::replace_media_chapters(state.db.pool(), item_id, &chapters).await?;
        phase2_repo::upsert_audiobook_details(
            state.db.pool(),
            item_id,
            author.as_deref(),
            narrator.as_deref(),
            None,
            None,
            None,
            None,
            None,
            false,
            1,
            1.0,
        )
        .await?;
        fill_from_name(state, item_id, &named).await?;
        state.emit(ServerEvent::ItemIdentified {
            item_id,
            library_id,
            title: book_title,
        });
        crate::online_match::enqueue(state, &[item_id]).await?;
    }
    Ok(())
}

/// Fills what the book's tags and sidecar left empty from its path: a name never replaces them.
async fn fill_from_name(
    state: &crate::state::WorkerState,
    item_id: Uuid,
    named: &ParsedAudiobookName,
) -> Result<()> {
    sqlx::query(
        "UPDATE audiobook_details
         SET author = COALESCE(NULLIF(author, ''), $2),
             narrator = COALESCE(NULLIF(narrator, ''), $3),
             series_name = COALESCE(NULLIF(series_name, ''), $4),
             series_index = CASE WHEN COALESCE(series_name, '') = '' OR series_name = $4
                                 THEN COALESCE(series_index, $5) ELSE series_index END,
             asin = COALESCE(NULLIF(asin, ''), $6)
         WHERE item_id = $1",
    )
    .bind(item_id)
    .bind(&named.author)
    .bind(&named.narrator)
    .bind(&named.series)
    .bind(named.series_index)
    .bind(&named.asin)
    .execute(state.db.pool())
    .await
    .map_err(|e| PrismError::Database(format!("fill audiobook from its name: {e}")))?;
    Ok(())
}
