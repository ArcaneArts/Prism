//! Applying an identification to a catalog item, organizing Movies or `Series -> Season -> Episode`.

use prism_core::{ArtifactKind, ClientTab, IdentificationState, ItemKind, PrismError, Result};
use prism_db::repos::catalog as catalog_repo;
use prism_protocol::{IdentifyItemRequest, ServerEvent};
use uuid::Uuid;

use super::cache_remote_artwork;
use super::sources::VideoSource;
use crate::job_gate::CreateLock;
use crate::state::WorkerState;

/// Applies TMDB (or manual) identification to an existing `media_item`, organizing Movies or
/// `Series -> Season -> Episode` purely in PostgreSQL without ever touching the underlying file.
pub async fn apply_identification_to_item(
    state: &WorkerState,
    item_id: Uuid,
    req: &IdentifyItemRequest,
    is_manual: bool,
) -> Result<Uuid> {
    let item = catalog_repo::get_media_item(state.db.pool(), item_id)
        .await?
        .ok_or_else(|| PrismError::NotFound(format!("media item {item_id} not found")))?;

    let source = VideoSource::for_provider(state, &req.provider).await;
    let id_state = if is_manual {
        IdentificationState::Manual
    } else {
        IdentificationState::Matched
    };

    match req.item_kind {
        ItemKind::Movie => {
            let details = match &source {
                Some(src) => src.movie_details(&req.external_id).await,
                None => None,
            };

            let title = details
                .as_ref()
                .map(|d| d.title.clone())
                .or_else(|| req.title.clone())
                .unwrap_or_else(|| item.title.clone());
            let year = details.as_ref().and_then(|d| d.year).or(req.year);
            let overview = details.as_ref().and_then(|d| d.overview.clone());
            let original_title = details.as_ref().and_then(|d| d.original_title.clone());
            let release_date = details.as_ref().and_then(|d| d.release_date.clone());
            let rating = details.as_ref().and_then(|d| d.rating);
            let runtime_ms = details.as_ref().and_then(|d| d.runtime_ms);
            let tagline = details.as_ref().and_then(|d| d.tagline.clone());

            let poster_id =
                if let Some(ref url) = details.as_ref().and_then(|d| d.poster_url.clone()) {
                    cache_remote_artwork(
                        state,
                        &format!("{}:movie:{}", req.provider, req.external_id),
                        ArtifactKind::Poster,
                        url,
                    )
                    .await
                    .ok()
                } else {
                    None
                };
            let backdrop_id =
                if let Some(ref url) = details.as_ref().and_then(|d| d.backdrop_url.clone()) {
                    cache_remote_artwork(
                        state,
                        &format!("{}:movie:{}", req.provider, req.external_id),
                        ArtifactKind::Backdrop,
                        url,
                    )
                    .await
                    .ok()
                } else {
                    None
                };

            // Resolve artwork before taking the lock. Two files can finish in either order,
            // but only a committed movie can become the destination for another version.
            let mut lock = CreateLock::take(
                state,
                &format!(
                    "movie:{}:{}:{}",
                    item.library_id, req.provider, req.external_id
                ),
            )
            .await?;
            let conn = lock.connection();
            // Lock playable links before their parent, in the same order as subtitle
            // attachment. A scan in progress finishes attaching its tracks before the
            // move, or reads the new item ID once the move commits.
            if !is_manual {
                sqlx::query(
                    "SELECT id FROM media_files WHERE item_id = $1 AND role IN ('primary', 'version')
                     ORDER BY id FOR NO KEY UPDATE",
                )
                .bind(item_id)
                .execute(&mut *conn)
                .await
                .map_err(|e| PrismError::Database(format!("lock movie files failed: {e}")))?;
            }
            let curated: bool = sqlx::query_scalar(
                "SELECT metadata_locked OR identification_state = 'manual'
                 FROM media_items WHERE id = $1 FOR UPDATE",
            )
            .bind(item_id)
            .fetch_optional(&mut *conn)
            .await
            .map_err(|e| PrismError::Database(format!("lock movie failed: {e}")))?
            .ok_or_else(|| PrismError::NotFound(format!("media item {item_id} not found")))?;
            if curated && !is_manual {
                return Ok(item_id);
            }

            let ext_ids = serde_json::json!({ &req.provider: &req.external_id });
            sqlx::query(
                r#"
                UPDATE media_items
                SET item_kind = 'movie',
                    client_tab = $2,
                    identification_state = $3,
                    title = $4,
                    sort_title = $5,
                    original_title = COALESCE($6, original_title),
                    overview = COALESCE($7, overview),
                    release_date = COALESCE($8, release_date),
                    year = COALESCE($9, year),
                    duration_ms = COALESCE(duration_ms, $10),
                    rating_community = COALESCE($11, rating_community),
                    external_ids = $12,
                    poster_artifact_id = COALESCE($13, poster_artifact_id),
                    backdrop_artifact_id = COALESCE($14, backdrop_artifact_id),
                    metadata_locked = $15,
                    content_rating = COALESCE($16, content_rating),
                    updated_at = NOW()
                WHERE id = $1
                "#,
            )
            .bind(item_id)
            .bind(ClientTab::Watch.as_str())
            .bind(id_state.as_str())
            .bind(&title)
            .bind(title.to_ascii_lowercase())
            .bind(&original_title)
            .bind(&overview)
            .bind(&release_date)
            .bind(year)
            .bind(runtime_ms)
            .bind(rating)
            .bind(&ext_ids)
            .bind(poster_id)
            .bind(backdrop_id)
            .bind(is_manual)
            .bind(
                details
                    .as_ref()
                    .and_then(|d| d.content_rating.as_deref())
                    .map(str::trim),
            )
            .execute(&mut *conn)
            .await
            .map_err(|e| PrismError::Database(format!("update movie item failed: {e}")))?;

            sqlx::query(
                r#"
                INSERT INTO movie_details (item_id, tagline, runtime_ms)
                VALUES ($1, $2, $3)
                ON CONFLICT (item_id) DO UPDATE SET tagline = EXCLUDED.tagline, runtime_ms = COALESCE(EXCLUDED.runtime_ms, movie_details.runtime_ms)
                "#,
            )
            .bind(item_id)
            .bind(&tagline)
            .bind(runtime_ms)
            .execute(&mut *conn)
            .await
            .map_err(|e| PrismError::Database(format!("upsert movie_details failed: {e}")))?;

            // A second automatically identified file of an automatically identified movie becomes a
            // version of that item. Manual identifications (and uploads pre-identified by the user)
            // stay exactly as curated.
            let item_id = if is_manual {
                item_id
            } else {
                crate::collections::merge_movie_versions(
                    conn,
                    item.library_id,
                    item_id,
                    &req.provider,
                    &req.external_id,
                )
                .await?
            };

            lock.release().await?;

            if let Some(ref d) = details {
                attach_genres(state, item_id, &d.genres).await?;
            }
            if let (Some(d), Some(_)) = (&details, source.as_ref().and_then(VideoSource::tmdb)) {
                crate::series::record_tmdb_collection(state, item_id, d.collection.as_ref())
                    .await?;
                if let Some(ref c) = d.collection {
                    if let Err(e) =
                        crate::collections::group_into_tmdb_collection(state, item_id, c).await
                    {
                        tracing::warn!(%item_id, error = %e, "TMDB collection grouping failed");
                    }
                }
            }

            // Numbered sequels and box sets TMDB didn't answer for, once a scan settles.
            if let Err(e) = crate::series::queue_grouping(state, 20).await {
                tracing::warn!(error = %e, "failed to queue series grouping");
            }
            mark_linked_objects_ready(state, item_id).await?;
            if let Err(e) = crate::markers::enqueue_for_item(state, item_id).await {
                tracing::warn!(%item_id, error = %e, "failed to queue intro/credits detection");
            }
            state.emit(ServerEvent::ItemIdentified {
                item_id,
                library_id: item.library_id,
                title,
            });
            Ok(item_id)
        }
        ItemKind::Episode | ItemKind::Series => {
            let tv_details = match &source {
                Some(src) => src.tv_details(&req.external_id).await,
                None => None,
            };

            let show_title = tv_details
                .as_ref()
                .map(|d| d.title.clone())
                .or_else(|| req.title.clone())
                .unwrap_or_else(|| item.title.clone());
            let show_year = tv_details.as_ref().and_then(|d| d.year).or(req.year);
            let show_overview = tv_details.as_ref().and_then(|d| d.overview.clone());
            let show_rating = tv_details.as_ref().and_then(|d| d.rating);

            let poster_id =
                if let Some(ref url) = tv_details.as_ref().and_then(|d| d.poster_url.clone()) {
                    cache_remote_artwork(
                        state,
                        &format!("{}:tv:{}", req.provider, req.external_id),
                        ArtifactKind::Poster,
                        url,
                    )
                    .await
                    .ok()
                } else {
                    None
                };
            let backdrop_id =
                if let Some(ref url) = tv_details.as_ref().and_then(|d| d.backdrop_url.clone()) {
                    cache_remote_artwork(
                        state,
                        &format!("{}:tv:{}", req.provider, req.external_id),
                        ArtifactKind::Backdrop,
                        url,
                    )
                    .await
                    .ok()
                } else {
                    None
                };

            // Find or create Series in this library (merging episodes across multiple sources!)
            let series_id = ensure_series_item(
                state,
                item.library_id,
                &req.provider,
                &req.external_id,
                &show_title,
                show_year,
                show_overview.as_deref(),
                show_rating,
                poster_id,
                backdrop_id,
            )
            .await?;

            if let Some(ref d) = tv_details {
                attach_genres(state, series_id, &d.genres).await?;
                if let Some(ref cert) = d.content_rating {
                    set_content_rating(state, series_id, cert).await?;
                }
            }

            let season_num = req.season_number.unwrap_or(1);
            let episode_num = req.episode_number.unwrap_or(1);
            let season_id =
                ensure_season_item(state, item.library_id, series_id, season_num, poster_id)
                    .await?;
            // The season's full episode list, for the episodes the library is missing.
            if let Some(src) = &source {
                if let Err(e) = super::episodes::refresh_season_list(
                    state,
                    src,
                    &req.provider,
                    &req.external_id,
                    season_num,
                )
                .await
                {
                    tracing::warn!(error = %e, "couldn't store the season's episode list");
                }
            }

            let ep_details = match &source {
                Some(src) => {
                    src.episode_details(&req.external_id, season_num, episode_num)
                        .await
                }
                None => None,
            };

            let ep_title = ep_details
                .as_ref()
                .map(|e| e.title.clone())
                .unwrap_or_else(|| format!("Episode {episode_num}"));
            let ep_overview = ep_details.as_ref().and_then(|e| e.overview.clone());
            let ep_air_date = ep_details.as_ref().and_then(|e| e.air_date.clone());
            let ep_runtime = ep_details.as_ref().and_then(|e| e.runtime_ms);
            let ep_still =
                if let Some(ref url) = ep_details.as_ref().and_then(|e| e.still_url.clone()) {
                    cache_remote_artwork(
                        state,
                        &format!(
                            "{}:tv:{}:s{}e{}",
                            req.provider, req.external_id, season_num, episode_num
                        ),
                        ArtifactKind::Thumb,
                        url,
                    )
                    .await
                    .ok()
                } else {
                    poster_id
                };

            let ext_ids = serde_json::json!({
                &req.provider: &req.external_id,
                "season": season_num,
                "episode": episode_num,
            });

            sqlx::query(
                r#"
                UPDATE media_items
                SET parent_id = $2,
                    item_kind = 'episode',
                    client_tab = $3,
                    identification_state = $4,
                    title = $5,
                    sort_title = $6,
                    overview = COALESCE($7, overview),
                    release_date = COALESCE($8, release_date),
                    year = COALESCE($9, year),
                    duration_ms = COALESCE(duration_ms, $10),
                    external_ids = $11,
                    poster_artifact_id = COALESCE($12, poster_artifact_id),
                    backdrop_artifact_id = COALESCE($13, backdrop_artifact_id),
                    metadata_locked = $14,
                    updated_at = NOW()
                WHERE id = $1
                "#,
            )
            .bind(item_id)
            .bind(season_id)
            .bind(ClientTab::Watch.as_str())
            .bind(id_state.as_str())
            .bind(&ep_title)
            .bind(format!("s{season_num:02}e{episode_num:03}"))
            .bind(&ep_overview)
            .bind(&ep_air_date)
            .bind(show_year)
            .bind(ep_runtime)
            .bind(&ext_ids)
            .bind(ep_still)
            .bind(backdrop_id)
            .bind(is_manual)
            .execute(state.db.pool())
            .await
            .map_err(|e| PrismError::Database(format!("update episode item failed: {e}")))?;

            sqlx::query(
                r#"
                INSERT INTO episode_details (item_id, season_number, episode_number)
                VALUES ($1, $2, $3)
                ON CONFLICT (item_id) DO UPDATE SET season_number = EXCLUDED.season_number, episode_number = EXCLUDED.episode_number
                "#,
            )
            .bind(item_id)
            .bind(season_num)
            .bind(episode_num)
            .execute(state.db.pool())
            .await
            .map_err(|e| PrismError::Database(format!("upsert episode_details failed: {e}")))?;

            mark_linked_objects_ready(state, item_id).await?;
            if let Err(e) = crate::markers::enqueue_for_item(state, item_id).await {
                tracing::warn!(%item_id, error = %e, "failed to queue intro/credits detection");
            }
            state.emit(ServerEvent::ItemIdentified {
                item_id,
                library_id: item.library_id,
                title: format!("{show_title} S{season_num:02}E{episode_num:02} - {ep_title}"),
            });
            Ok(item_id)
        }
        ItemKind::Track
        | ItemKind::Album
        | ItemKind::Artist
        | ItemKind::Audiobook
        | ItemKind::PodcastShow
        | ItemKind::PodcastEpisode
        | ItemKind::Ebook => {
            crate::ingest::apply_owned_media_identification(state, &item, req, is_manual).await
        }
        other => Err(PrismError::BadRequest(format!(
            "unsupported identification kind '{}'",
            other.as_str()
        ))),
    }
}

/// Stores a certification (`PG-13`, `TV-MA`, ...) used by parental restrictions.
pub(super) async fn set_content_rating(
    state: &WorkerState,
    item_id: Uuid,
    rating: &str,
) -> Result<()> {
    sqlx::query("UPDATE media_items SET content_rating = $2, updated_at = NOW() WHERE id = $1")
        .bind(item_id)
        .bind(rating.trim())
        .execute(state.db.pool())
        .await
        .map_err(|e| PrismError::Database(format!("set content_rating failed: {e}")))?;
    Ok(())
}

#[allow(clippy::too_many_arguments)]
async fn ensure_series_item(
    state: &WorkerState,
    library_id: Uuid,
    provider: &str,
    external_id: &str,
    title: &str,
    year: Option<i32>,
    overview: Option<&str>,
    rating: Option<f32>,
    poster_id: Option<Uuid>,
    backdrop_id: Option<Uuid>,
) -> Result<Uuid> {
    // Episodes of one show are identified in parallel; only the first creates the series.
    let lock = CreateLock::take(
        state,
        &format!("series:{library_id}:{provider}:{external_id}"),
    )
    .await?;
    let existing: Option<Uuid> = sqlx::query_scalar(
        r#"
        SELECT id FROM media_items
        WHERE library_id = $1 AND item_kind = 'series' AND external_ids ->> $2 = $3
        LIMIT 1
        "#,
    )
    .bind(library_id)
    .bind(provider)
    .bind(external_id)
    .fetch_optional(state.db.pool())
    .await
    .map_err(|e| PrismError::Database(format!("lookup series failed: {e}")))?;

    if let Some(id) = existing {
        lock.release().await?;
        return Ok(id);
    }

    let id = prism_core::new_id();
    let ext_ids = serde_json::json!({ provider: external_id });
    sqlx::query(
        r#"
        INSERT INTO media_items (id, library_id, item_kind, client_tab, identification_state, title, sort_title, overview, year, rating_community, external_ids, poster_artifact_id, backdrop_artifact_id)
        VALUES ($1, $2, 'series', 'watch', 'matched', $3, $4, $5, $6, $7, $8, $9, $10)
        "#,
    )
    .bind(id)
    .bind(library_id)
    .bind(title)
    .bind(title.to_ascii_lowercase())
    .bind(overview)
    .bind(year)
    .bind(rating)
    .bind(&ext_ids)
    .bind(poster_id)
    .bind(backdrop_id)
    .execute(state.db.pool())
    .await
    .map_err(|e| PrismError::Database(format!("insert series failed: {e}")))?;

    sqlx::query("INSERT INTO series_details (item_id) VALUES ($1) ON CONFLICT DO NOTHING")
        .bind(id)
        .execute(state.db.pool())
        .await
        .map_err(|e| PrismError::Database(format!("insert series_details failed: {e}")))?;

    lock.release().await?;
    Ok(id)
}

async fn ensure_season_item(
    state: &WorkerState,
    library_id: Uuid,
    series_id: Uuid,
    season_number: i32,
    poster_id: Option<Uuid>,
) -> Result<Uuid> {
    let lock = CreateLock::take(state, &format!("season:{series_id}:{season_number}")).await?;
    let existing: Option<Uuid> = sqlx::query_scalar(
        r#"
        SELECT mi.id
        FROM media_items mi
        JOIN season_details sd ON sd.item_id = mi.id
        WHERE mi.parent_id = $1 AND sd.season_number = $2
        LIMIT 1
        "#,
    )
    .bind(series_id)
    .bind(season_number)
    .fetch_optional(state.db.pool())
    .await
    .map_err(|e| PrismError::Database(format!("lookup season failed: {e}")))?;

    if let Some(id) = existing {
        lock.release().await?;
        return Ok(id);
    }

    let id = prism_core::new_id();
    let title = if season_number == 0 {
        "Specials".to_string()
    } else {
        format!("Season {season_number}")
    };
    sqlx::query(
        r#"
        INSERT INTO media_items (id, library_id, parent_id, item_kind, client_tab, identification_state, title, sort_title, poster_artifact_id)
        VALUES ($1, $2, $3, 'season', 'watch', 'matched', $4, $5, $6)
        "#,
    )
    .bind(id)
    .bind(library_id)
    .bind(series_id)
    .bind(&title)
    .bind(format!("season-{season_number:03}"))
    .bind(poster_id)
    .execute(state.db.pool())
    .await
    .map_err(|e| PrismError::Database(format!("insert season failed: {e}")))?;

    sqlx::query("INSERT INTO season_details (item_id, season_number) VALUES ($1, $2)")
        .bind(id)
        .bind(season_number)
        .execute(state.db.pool())
        .await
        .map_err(|e| PrismError::Database(format!("insert season_details failed: {e}")))?;

    lock.release().await?;
    Ok(id)
}

/// Tags the item with these genres (created on first sight, matched case-insensitively).
pub(crate) async fn attach_genres(
    state: &WorkerState,
    item_id: Uuid,
    genres: &[String],
) -> Result<()> {
    for name in genres {
        let trimmed = name.trim();
        if trimmed.is_empty() {
            continue;
        }
        let existing: Option<Uuid> =
            sqlx::query_scalar("SELECT id FROM genres WHERE LOWER(name) = LOWER($1)")
                .bind(trimmed)
                .fetch_optional(state.db.pool())
                .await
                .map_err(|e| PrismError::Database(format!("lookup genre failed: {e}")))?;
        let gid = match existing {
            Some(id) => id,
            None => {
                let id = prism_core::new_id();
                sqlx::query("INSERT INTO genres (id, name) VALUES ($1, $2) ON CONFLICT DO NOTHING")
                    .bind(id)
                    .bind(trimmed)
                    .execute(state.db.pool())
                    .await
                    .map_err(|e| PrismError::Database(format!("insert genre failed: {e}")))?;
                sqlx::query_scalar("SELECT id FROM genres WHERE LOWER(name) = LOWER($1)")
                    .bind(trimmed)
                    .fetch_one(state.db.pool())
                    .await
                    .map_err(|e| PrismError::Database(format!("re-fetch genre failed: {e}")))?
            }
        };
        sqlx::query(
            "INSERT INTO media_tags (item_id, genre_id) VALUES ($1, $2) ON CONFLICT DO NOTHING",
        )
        .bind(item_id)
        .bind(gid)
        .execute(state.db.pool())
        .await
        .map_err(|e| PrismError::Database(format!("attach genre failed: {e}")))?;
    }
    Ok(())
}

async fn mark_linked_objects_ready(state: &WorkerState, item_id: Uuid) -> Result<()> {
    sqlx::query(
        r#"
        UPDATE source_objects
        SET processing_state = 'ready', updated_at = NOW()
        WHERE id IN (SELECT source_object_id FROM media_files WHERE item_id = $1)
        "#,
    )
    .bind(item_id)
    .execute(state.db.pool())
    .await
    .map_err(|e| PrismError::Database(format!("mark objects ready failed: {e}")))?;
    Ok(())
}
