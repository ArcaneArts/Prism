//! Fix match for a whole show: every episode is filed under the chosen show with the season and
//! episode it had, the show's extras follow, and the old show is removed once empty.

use prism_core::{ItemKind, PrismError, Result};
use prism_protocol::IdentifyItemRequest;
use uuid::Uuid;

use super::apply_identification_to_item;
use crate::state::WorkerState;

fn db(what: &'static str) -> impl Fn(sqlx::Error) -> PrismError {
    move |e| PrismError::Database(format!("{what}: {e}"))
}

/// Re-files the episodes of `series_id` under the show `req` names and returns that show's id.
pub async fn refile_series(
    state: &WorkerState,
    series_id: Uuid,
    req: &IdentifyItemRequest,
) -> Result<Uuid> {
    let pool = state.db.pool();
    let episodes: Vec<(Uuid, Option<i32>, Option<i32>)> = sqlx::query_as(
        "SELECT e.id, ed.season_number, ed.episode_number
         FROM media_items e
         LEFT JOIN episode_details ed ON ed.item_id = e.id
         WHERE e.item_kind = 'episode'
           AND (e.parent_id = $1
                OR e.parent_id IN (SELECT id FROM media_items WHERE parent_id = $1 AND item_kind = 'season'))
         ORDER BY ed.season_number NULLS LAST, ed.episode_number NULLS LAST",
    )
    .bind(series_id)
    .fetch_all(pool)
    .await
    .map_err(db("show episodes"))?;
    if episodes.is_empty() {
        return Err(PrismError::BadRequest(
            "this show has no episodes to file under another show".into(),
        ));
    }

    let mut new_series = None;
    for (episode_id, season, episode) in episodes {
        let one = IdentifyItemRequest {
            item_kind: ItemKind::Episode,
            season_number: Some(season.unwrap_or(1)),
            episode_number: Some(episode.unwrap_or(1)),
            ..req.clone()
        };
        apply_identification_to_item(state, episode_id, &one, true).await?;
        if new_series.is_none() {
            new_series = sqlx::query_scalar(
                "SELECT s.parent_id FROM media_items e JOIN media_items s ON s.id = e.parent_id
                 WHERE e.id = $1",
            )
            .bind(episode_id)
            .fetch_optional(pool)
            .await
            .map_err(db("new show"))?
            .flatten();
        }
    }
    let new_series: Uuid = new_series
        .ok_or_else(|| PrismError::Internal("the episodes were filed without a show".into()))?;
    if new_series == series_id {
        return Ok(series_id);
    }

    let mut tx = pool.begin().await.map_err(db("begin re-file"))?;
    // The show's extras follow it.
    sqlx::query(
        "UPDATE media_items SET parent_id = $2, updated_at = NOW()
         WHERE parent_id = $1 AND item_kind = 'extra'",
    )
    .bind(series_id)
    .bind(new_series)
    .execute(&mut *tx)
    .await
    .map_err(db("move extras"))?;
    // Matched by hand, so rescans leave the show alone.
    sqlx::query("UPDATE media_items SET metadata_locked = TRUE WHERE id = $1")
        .bind(new_series)
        .execute(&mut *tx)
        .await
        .map_err(db("lock show"))?;
    // The old seasons, then the old show, once nothing is left in them.
    for kind in ["season", "series"] {
        sqlx::query(
            "DELETE FROM media_items i
             WHERE (i.id = $1 OR (i.parent_id = $1 AND i.item_kind = 'season')) AND i.item_kind = $2
               AND NOT EXISTS (SELECT 1 FROM media_items c WHERE c.parent_id = i.id)
               AND NOT EXISTS (SELECT 1 FROM media_files mf WHERE mf.item_id = i.id)",
        )
        .bind(series_id)
        .bind(kind)
        .execute(&mut *tx)
        .await
        .map_err(db("remove old show"))?;
    }
    tx.commit().await.map_err(db("commit re-file"))?;
    Ok(new_series)
}
