//! Missing episodes: each season's episode list as the provider gives it, kept in
//! `provider_season_episodes` and compared with the episodes a library holds.

use std::collections::{BTreeMap, HashSet};

use prism_core::{PrismError, Result};
use prism_protocol::MissingEpisodeDto;
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use super::sources::VideoSource;
use crate::state::WorkerState;

/// One episode of a provider's season list, as stored.
#[derive(Debug, Clone, Serialize, Deserialize)]
struct ListedEpisode {
    episode_number: i32,
    #[serde(default)]
    title: Option<String>,
    #[serde(default)]
    air_date: Option<String>,
}

/// Fetches the season's episode list from the provider when the stored copy is missing or more
/// than a week old. Episodes of one season are identified in parallel: the first to claim the
/// row fetches, the rest go on. TVmaze answers with every season at once, so all are stored.
pub(super) async fn refresh_season_list(
    state: &WorkerState,
    source: &VideoSource,
    provider: &str,
    show_id: &str,
    season: i32,
) -> Result<()> {
    if season < 1 {
        return Ok(());
    }
    let pool = state.db.pool();
    let claimed: Option<i32> = sqlx::query_scalar(
        "INSERT INTO provider_season_episodes (provider, show_id, season_number)
         VALUES ($1, $2, $3)
         ON CONFLICT (provider, show_id, season_number) DO UPDATE SET fetched_at = NOW()
         WHERE provider_season_episodes.fetched_at < NOW() - INTERVAL '7 days'
         RETURNING season_number",
    )
    .bind(provider)
    .bind(show_id)
    .bind(season)
    .fetch_optional(pool)
    .await
    .map_err(|e| PrismError::Database(format!("claim season list failed: {e}")))?;
    if claimed.is_none() {
        return Ok(());
    }
    let Some(lists) = source.season_lists(show_id, season).await else {
        // Try again at the next episode of the season.
        sqlx::query(
            "UPDATE provider_season_episodes SET fetched_at = NOW() - INTERVAL '8 days'
             WHERE provider = $1 AND show_id = $2 AND season_number = $3",
        )
        .bind(provider)
        .bind(show_id)
        .bind(season)
        .execute(pool)
        .await
        .map_err(|e| PrismError::Database(format!("release season list failed: {e}")))?;
        return Ok(());
    };
    for (number, episodes) in lists {
        let listed: Vec<ListedEpisode> = episodes
            .into_iter()
            .map(|e| ListedEpisode {
                episode_number: e.episode_number,
                title: Some(e.title).filter(|t| !t.trim().is_empty()),
                air_date: e.air_date.filter(|d| !d.is_empty()),
            })
            .collect();
        sqlx::query(
            "INSERT INTO provider_season_episodes (provider, show_id, season_number, episodes, fetched_at)
             VALUES ($1, $2, $3, $4, NOW())
             ON CONFLICT (provider, show_id, season_number)
             DO UPDATE SET episodes = EXCLUDED.episodes, fetched_at = NOW()",
        )
        .bind(provider)
        .bind(show_id)
        .bind(number)
        .bind(serde_json::to_value(&listed).unwrap_or_default())
        .execute(pool)
        .await
        .map_err(|e| PrismError::Database(format!("store season list failed: {e}")))?;
    }
    Ok(())
}

/// The aired episodes a show (or one of its seasons) is missing, in order. Only seasons the
/// library holds at least one episode of count; an episode with no air date, or one airing
/// after today, isn't missing yet.
pub async fn missing_episodes(
    state: &WorkerState,
    item_id: Uuid,
) -> Result<Vec<MissingEpisodeDto>> {
    let pool = state.db.pool();
    let row: Option<(String, Option<Uuid>, Option<i32>)> = sqlx::query_as(
        "SELECT mi.item_kind, mi.parent_id, sd.season_number
         FROM media_items mi LEFT JOIN season_details sd ON sd.item_id = mi.id
         WHERE mi.id = $1",
    )
    .bind(item_id)
    .fetch_optional(pool)
    .await
    .map_err(|e| PrismError::Database(format!("load item failed: {e}")))?;
    let Some((kind, parent, season_number)) = row else {
        return Ok(Vec::new());
    };
    let (series_id, only_season) = match (kind.as_str(), parent) {
        ("series", _) => (item_id, None),
        ("season", Some(p)) => (p, season_number),
        _ => return Ok(Vec::new()),
    };
    let ids: Option<serde_json::Value> =
        sqlx::query_scalar("SELECT external_ids FROM media_items WHERE id = $1")
            .bind(series_id)
            .fetch_optional(pool)
            .await
            .map_err(|e| PrismError::Database(format!("load series ids failed: {e}")))?;
    let Some((provider, show_id)) = ids.as_ref().and_then(provider_show_id) else {
        return Ok(Vec::new());
    };

    // Every episode the show holds, wherever it hangs (in a season or straight under the show).
    let present: Vec<(i32, i32)> = sqlx::query_as(
        "SELECT ed.season_number, ed.episode_number
         FROM media_items e
         JOIN episode_details ed ON ed.item_id = e.id
         WHERE e.item_kind = 'episode'
           AND (e.parent_id = $1
                OR e.parent_id IN (SELECT id FROM media_items WHERE parent_id = $1 AND item_kind = 'season'))",
    )
    .bind(series_id)
    .fetch_all(pool)
    .await
    .map_err(|e| PrismError::Database(format!("load episodes failed: {e}")))?;
    let have: HashSet<(i32, i32)> = present.iter().copied().collect();
    let mut seasons: Vec<i32> = present
        .iter()
        .map(|(s, _)| *s)
        .filter(|s| *s > 0 && only_season.is_none_or(|o| o == *s))
        .collect();
    seasons.sort_unstable();
    seasons.dedup();
    if seasons.is_empty() {
        return Ok(Vec::new());
    }

    let lists: Vec<(i32, serde_json::Value)> = sqlx::query_as(
        "SELECT season_number, episodes FROM provider_season_episodes
         WHERE provider = $1 AND show_id = $2 AND season_number = ANY($3)",
    )
    .bind(&provider)
    .bind(&show_id)
    .bind(&seasons)
    .fetch_all(pool)
    .await
    .map_err(|e| PrismError::Database(format!("load season lists failed: {e}")))?;
    let today = chrono::Utc::now().format("%Y-%m-%d").to_string();
    let by_season: BTreeMap<i32, Vec<ListedEpisode>> = lists
        .into_iter()
        .map(|(s, v)| (s, serde_json::from_value(v).unwrap_or_default()))
        .collect();
    let mut out = Vec::new();
    for (season, mut listed) in by_season {
        listed.sort_by_key(|e| e.episode_number);
        listed.dedup_by_key(|e| e.episode_number);
        for e in listed {
            let aired = e.air_date.as_deref().is_some_and(|d| d <= today.as_str());
            if aired && !have.contains(&(season, e.episode_number)) {
                out.push(MissingEpisodeDto {
                    season_number: season,
                    episode_number: e.episode_number,
                    title: e.title,
                    air_date: e.air_date,
                });
            }
        }
    }
    Ok(out)
}

/// The provider and show id a series was matched with: TMDB, else TVmaze.
fn provider_show_id(ids: &serde_json::Value) -> Option<(String, String)> {
    ["tmdb", "tvmaze"].iter().find_map(|p| {
        let v = ids.get(*p)?;
        let id = v
            .as_str()
            .map(str::to_owned)
            .or_else(|| v.as_i64().map(|n| n.to_string()))?;
        Some((p.to_string(), id))
    })
}
