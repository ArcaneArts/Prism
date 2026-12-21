//! Admin → Dashboard: what's playing now, traffic, usage and recent plays. Every route takes
//! [`AdminUser`], so the server refuses anyone else (403).

use std::collections::{HashMap, HashSet};

use axum::extract::{Path, Query, State};
use axum::http::StatusCode;
use axum::Json;
use chrono::{DateTime, Duration, Utc};
use prism_core::PrismError;
use prism_db::repos::catalog as catalog_repo;
use prism_protocol::{
    DashboardPlayDto, DashboardSummaryDto, MediaItemSummaryDto, NowPlayingDto, PlaysPointDto,
    TopTitleDto, TrafficPointDto, UsageShareDto, UserBriefDto,
};
use serde::Deserialize;
use sqlx::PgPool;
use uuid::Uuid;

use crate::auth::AdminUser;
use crate::error::AppResult;
use crate::routes::catalog::{item_row_to_summary, progress_to_dto};
use crate::state::WorkerState;

/// A heartbeat or segment fetch this recent means the stream is live.
const LIVE_SECS: i64 = 120;
/// Quiet this long, a live stream counts as paused.
const PAUSED_AFTER_SECS: i64 = 20;
/// Rows in each top list, and plays in the feed.
const TOP: i64 = 5;
const RECENT: i64 = 30;

fn db(what: &'static str) -> impl Fn(sqlx::Error) -> PrismError {
    move |e| PrismError::Database(format!("{what}: {e}"))
}

#[derive(sqlx::FromRow)]
struct UserBriefRow {
    id: Uuid,
    username: String,
    display_name: String,
    avatar_artifact_id: Option<Uuid>,
    color: Option<String>,
}

impl From<UserBriefRow> for UserBriefDto {
    fn from(u: UserBriefRow) -> Self {
        Self {
            id: u.id,
            username: u.username,
            display_name: u.display_name,
            avatar_artifact_id: u.avatar_artifact_id,
            color: u.color,
        }
    }
}

async fn users_by_id(pool: &PgPool, ids: &[Uuid]) -> AppResult<HashMap<Uuid, UserBriefDto>> {
    let rows: Vec<UserBriefRow> = sqlx::query_as(
        "SELECT id, username, display_name, avatar_artifact_id, color FROM users WHERE id = ANY($1)",
    )
    .bind(ids)
    .fetch_all(pool)
    .await
    .map_err(db("dashboard users"))?;
    Ok(rows.into_iter().map(|u| (u.id, u.into())).collect())
}

async fn items_by_id(
    pool: &PgPool,
    ids: &[Uuid],
) -> AppResult<HashMap<Uuid, catalog_repo::MediaItemRow>> {
    let rows = sqlx::query_as::<_, catalog_repo::MediaItemRow>(
        "SELECT id, library_id, parent_id, item_kind, client_tab, identification_state,
                title, sort_title, original_title, overview, release_date, year, duration_ms,
                rating_community, content_rating, external_ids, poster_artifact_id,
                backdrop_artifact_id, trickplay_vtt_artifact_id, trickplay_sprite_artifact_id,
                metadata_locked, added_at, updated_at
         FROM media_items WHERE id = ANY($1)",
    )
    .bind(ids)
    .fetch_all(pool)
    .await
    .map_err(db("dashboard items"))?;
    Ok(rows.into_iter().map(|r| (r.id, r)).collect())
}

fn brief_item(row: &catalog_repo::MediaItemRow) -> MediaItemSummaryDto {
    item_row_to_summary(row, None, None, None)
}

// ---- Now playing -------------------------------------------------------------------------------

struct Live {
    user_id: Uuid,
    item_id: Uuid,
    last: DateTime<Utc>,
    opened: Option<crate::dashboard::OpenedPlayback>,
    transcoding: bool,
}

/// `GET /api/v1/admin/dashboard/now-playing`.
pub async fn now_playing(
    State(state): State<WorkerState>,
    _admin: AdminUser,
) -> AppResult<Json<Vec<NowPlayingDto>>> {
    let pool = state.db.pool();
    let now = Utc::now();
    let beats: Vec<(Uuid, Uuid, DateTime<Utc>)> = sqlx::query_as(
        // One row per user and item, whichever of the account's profiles played it last.
        "SELECT user_id, item_id, last_played_at FROM (
             SELECT DISTINCT ON (user_id, item_id) user_id, item_id, last_played_at FROM playback_progress
             WHERE last_played_at > NOW() - make_interval(secs => $1) AND NOT completed
             ORDER BY user_id, item_id, last_played_at DESC
         ) live ORDER BY last_played_at DESC",
    )
    .bind(LIVE_SECS as f64)
    .fetch_all(pool)
    .await
    .map_err(db("now playing"))?;

    // Transcodes a player fetched from lately, even before (or without) a heartbeat.
    let alive: HashMap<Uuid, std::time::Duration> = state
        .transcoder
        .active_sessions()
        .await
        .into_iter()
        .collect();
    let mut live: Vec<Live> = Vec::new();
    let mut seen: HashSet<_> = beats.iter().map(|&(user, item, _)| (user, item)).collect();
    let mut latest = state.live.latest_by_title(|session| {
        seen.contains(&(session.user_id, session.item_id)) || session.failure().is_some()
    });
    for (user_id, item_id, at) in beats {
        let key = (user_id, item_id);
        if latest
            .get(&key)
            .and_then(|session| session.failure())
            .is_some()
        {
            seen.remove(&key);
            continue;
        }
        let opened = latest.remove(&key);
        let transcoding = opened
            .as_ref()
            .is_some_and(|o| alive.contains_key(&o.session_id));
        live.push(Live {
            user_id,
            item_id,
            last: at,
            opened,
            transcoding,
        });
    }
    let mut active: Vec<_> = alive
        .into_iter()
        .filter(|(_, idle)| idle.as_secs() <= LIVE_SECS as u64)
        .filter_map(|(id, idle)| Some((state.live.live_session(id)?, idle)))
        .collect();
    active.sort_by_key(|(session, _)| std::cmp::Reverse(session.opened_at));
    for (session, idle) in active {
        if session.failure().is_some() || !seen.insert((session.user_id, session.item_id)) {
            continue;
        }
        live.push(Live {
            user_id: session.user_id,
            item_id: session.item_id,
            last: now - Duration::from_std(idle).unwrap_or_default(),
            transcoding: true,
            opened: Some(session),
        });
    }
    for ((user_id, item_id), session) in latest {
        let Some((_, elapsed)) = session.failure() else {
            continue;
        };
        if elapsed.as_secs() > LIVE_SECS as u64 || seen.contains(&(user_id, item_id)) {
            continue;
        }
        live.push(Live {
            user_id,
            item_id,
            last: now - Duration::from_std(elapsed).unwrap_or_default(),
            transcoding: false,
            opened: Some(session),
        });
    }

    let user_ids: Vec<Uuid> = live.iter().map(|l| l.user_id).collect();
    let item_ids: Vec<Uuid> = live.iter().map(|l| l.item_id).collect();
    let users = users_by_id(pool, &user_ids).await?;
    let items = items_by_id(pool, &item_ids).await?;
    let mut out = Vec::with_capacity(live.len());
    for l in live {
        let (Some(user), Some(row)) = (users.get(&l.user_id), items.get(&l.item_id)) else {
            continue;
        };
        let progress = catalog_repo::latest_progress_any_profile(pool, l.user_id, l.item_id).await?;
        let beat = state
            .live
            .last_heartbeat(l.user_id, l.item_id)
            .filter(|beat| {
                l.opened
                    .as_ref()
                    .is_none_or(|session| session.auth_session_id == beat.auth_session_id)
            });
        let auth_session = beat
            .map(|b| b.auth_session_id)
            .or(l.opened.as_ref().map(|o| o.auth_session_id));
        let device: Option<(String, String)> = match auth_session {
            Some(sid) => sqlx::query_as("SELECT device_name, platform FROM sessions WHERE id = $1")
                .bind(sid)
                .fetch_optional(pool)
                .await
                .map_err(db("now playing device"))?,
            None => None,
        };
        let profile_name: Option<String> = match l.opened.as_ref().and_then(|o| o.profile_id) {
            Some(pid) => sqlx::query_scalar("SELECT name FROM user_profiles WHERE id = $1")
                .bind(pid)
                .fetch_optional(pool)
                .await
                .map_err(db("now playing profile"))?,
            None => None,
        };
        let o = l.opened.as_ref();
        let failure = o.and_then(|opened| opened.failure());
        out.push(NowPlayingDto {
            id: o
                .map(|o| o.session_id.to_string())
                .unwrap_or_else(|| format!("{}:{}", l.user_id, l.item_id)),
            user: user.clone(),
            profile_name,
            item: item_row_to_summary(row, progress.as_ref().map(progress_to_dto), None, None),
            device_name: device.as_ref().map(|d| d.0.clone()),
            platform: device.map(|d| d.1),
            position_ms: progress.as_ref().map_or(0, |p| p.position_ms),
            duration_ms: row.duration_ms,
            percent_complete: progress.as_ref().map_or(0.0, |p| p.percent_complete),
            state: if failure.is_some() {
                "failed".into()
            } else if (now - l.last).num_seconds() > PAUSED_AFTER_SECS {
                "paused".into()
            } else {
                "playing".into()
            },
            delivery: o.map_or("unknown", |o| o.delivery).to_string(),
            decision_reason: o.map(|opened| opened.decision_reason.clone()),
            transcode_failure: failure.map(|(message, _)| message.to_owned()),
            transcode_mode: o.and_then(|o| o.transcode_mode).map(str::to_string),
            bitrate_bps: o.and_then(|o| o.bitrate_bps),
            via_relay: beat
                .map(|b| b.via_relay)
                .or(o.map(|o| o.via_relay))
                .unwrap_or(false),
            started_at: o.map_or(l.last, |o| o.opened_at),
            last_heartbeat_at: beat.map(|b| b.at),
            transcode_session_id: if l.transcoding && failure.is_none() {
                o.map(|o| o.session_id)
            } else {
                None
            },
        });
    }
    Ok(Json(out))
}

/// `POST /api/v1/admin/dashboard/streams/{session_id}/stop`: ends a live transcode; the player
/// stops getting video.
pub async fn stop_stream(
    State(state): State<WorkerState>,
    _admin: AdminUser,
    Path(session_id): Path<Uuid>,
) -> AppResult<StatusCode> {
    let alive = state
        .transcoder
        .active_sessions()
        .await
        .into_iter()
        .any(|(id, _)| id == session_id);
    if !alive {
        return Err(PrismError::NotFound("no live transcode with that id".into()).into());
    }
    state.transcoder.stop_session(session_id).await;
    Ok(StatusCode::NO_CONTENT)
}

// ---- Summary ----------------------------------------------------------------------------------

#[derive(Debug, Deserialize)]
pub struct SummaryQuery {
    /// `24h`, `7d` (default) or `30d`.
    pub range: Option<String>,
}

/// Where a range starts and how its charts are bucketed.
fn range_of(range: &str, now: DateTime<Utc>) -> AppResult<(DateTime<Utc>, &'static str)> {
    Ok(match range {
        "24h" => (now - Duration::hours(24), "hour"),
        "7d" => (now - Duration::days(7), "day"),
        "30d" => (now - Duration::days(30), "day"),
        other => return Err(PrismError::BadRequest(format!("unknown range `{other}`")).into()),
    })
}

/// Title keys for the top lists: the show of an episode, the album of a track.
const SHOW_KEY: &str = "CASE WHEN p.item_kind = 'season' THEN p.parent_id ELSE mi.parent_id END";

async fn top(
    pool: &PgPool,
    since: DateTime<Utc>,
    kinds: &[&str],
    key: &str,
) -> AppResult<Vec<(Uuid, i64, i64)>> {
    let kinds: Vec<String> = kinds.iter().map(|k| k.to_string()).collect();
    sqlx::query_as(&format!(
        "SELECT key, COUNT(*)::BIGINT, COALESCE(SUM(played_ms), 0)::BIGINT FROM (
             SELECT {key} AS key, ph.played_ms
             FROM play_history ph JOIN media_items mi ON mi.id = ph.item_id
             LEFT JOIN media_items p ON p.id = mi.parent_id
             WHERE ph.started_at >= $1 AND mi.item_kind = ANY($2)) x
         WHERE key IS NOT NULL GROUP BY key ORDER BY 2 DESC, 3 DESC LIMIT $3"
    ))
    .bind(since)
    .bind(&kinds)
    .bind(TOP)
    .fetch_all(pool)
    .await
    .map_err(|e| PrismError::Database(format!("top titles: {e}")).into())
}

fn share(id: Option<Uuid>, label: String, bytes: i64, plays: i64, played_ms: i64) -> UsageShareDto {
    UsageShareDto {
        id,
        label,
        bytes,
        plays,
        played_ms,
    }
}

/// `GET /api/v1/admin/dashboard?range=24h|7d|30d`.
pub async fn summary(
    State(state): State<WorkerState>,
    _admin: AdminUser,
    Query(q): Query<SummaryQuery>,
) -> AppResult<Json<DashboardSummaryDto>> {
    let pool = state.db.pool();
    let range = q.range.unwrap_or_else(|| "7d".into());
    let (since, granularity) = range_of(&range, Utc::now())?;
    // What's been counted since the last flush belongs in the numbers too.
    state.traffic.flush(pool).await?;

    let traffic: Vec<(DateTime<Utc>, i64, i64)> = sqlx::query_as(
        "WITH s AS (SELECT generate_series(date_trunc($2, $1::timestamptz), date_trunc($2, NOW()),
                                           ('1 ' || $2)::interval) AS at)
         SELECT s.at, COALESCE(SUM(t.bytes), 0)::BIGINT,
                COALESCE(SUM(t.bytes) FILTER (WHERE t.via_relay), 0)::BIGINT
         FROM s LEFT JOIN traffic_hourly t ON date_trunc($2, t.bucket) = s.at AND t.bucket >= date_trunc('hour', $1::timestamptz)
         GROUP BY s.at ORDER BY s.at",
    )
    .bind(since)
    .bind(granularity)
    .fetch_all(pool)
    .await
    .map_err(db("traffic series"))?;
    let plays: Vec<(DateTime<Utc>, i64, i64)> = sqlx::query_as(
        "WITH s AS (SELECT generate_series(date_trunc($2, $1::timestamptz), date_trunc($2, NOW()),
                                           ('1 ' || $2)::interval) AS at)
         SELECT s.at, COUNT(ph.id)::BIGINT, COALESCE(SUM(ph.played_ms), 0)::BIGINT
         FROM s LEFT JOIN play_history ph ON date_trunc($2, ph.started_at) = s.at AND ph.started_at >= $1
         GROUP BY s.at ORDER BY s.at",
    )
    .bind(since)
    .bind(granularity)
    .fetch_all(pool)
    .await
    .map_err(db("plays series"))?;

    let nil = Uuid::nil();
    let traffic_by_user: Vec<(Uuid, Option<String>, i64)> = sqlx::query_as(
        "SELECT t.user_id, u.display_name, SUM(t.bytes)::BIGINT FROM traffic_hourly t
         LEFT JOIN users u ON u.id = t.user_id
         WHERE t.bucket >= date_trunc('hour', $1::timestamptz)
         GROUP BY 1, 2 HAVING SUM(t.bytes) > 0 ORDER BY 3 DESC LIMIT 10",
    )
    .bind(since)
    .fetch_all(pool)
    .await
    .map_err(db("traffic by user"))?;
    let traffic_by_library: Vec<(Uuid, Option<String>, i64)> = sqlx::query_as(
        "SELECT t.library_id, l.name, SUM(t.bytes)::BIGINT FROM traffic_hourly t
         LEFT JOIN libraries l ON l.id = t.library_id
         WHERE t.bucket >= date_trunc('hour', $1::timestamptz)
         GROUP BY 1, 2 HAVING SUM(t.bytes) > 0 ORDER BY 3 DESC LIMIT 10",
    )
    .bind(since)
    .fetch_all(pool)
    .await
    .map_err(db("traffic by library"))?;
    let unnamed = |id: Uuid, name: Option<String>, gone: &str| {
        if id == nil {
            (None, "Artwork and exports".to_string())
        } else {
            (Some(id), name.unwrap_or_else(|| gone.to_string()))
        }
    };

    let usage_by_library: Vec<(Uuid, String, i64, i64)> = sqlx::query_as(
        "SELECT l.id, l.name, COUNT(*)::BIGINT, COALESCE(SUM(ph.played_ms), 0)::BIGINT
         FROM play_history ph JOIN media_items mi ON mi.id = ph.item_id JOIN libraries l ON l.id = mi.library_id
         WHERE ph.started_at >= $1 GROUP BY 1, 2 ORDER BY 4 DESC, 3 DESC",
    )
    .bind(since)
    .fetch_all(pool)
    .await
    .map_err(db("usage by library"))?;
    let usage_by_user: Vec<(Uuid, String, i64, i64)> = sqlx::query_as(
        "SELECT u.id, u.display_name, COUNT(*)::BIGINT, COALESCE(SUM(ph.played_ms), 0)::BIGINT
         FROM play_history ph JOIN users u ON u.id = ph.user_id
         WHERE ph.started_at >= $1 GROUP BY 1, 2 ORDER BY 4 DESC, 3 DESC LIMIT 10",
    )
    .bind(since)
    .fetch_all(pool)
    .await
    .map_err(db("usage by user"))?;

    let top_movies = top(pool, since, &["movie"], "mi.id").await?;
    let top_shows = top(pool, since, &["episode"], SHOW_KEY).await?;
    let top_albums = top(pool, since, &["track"], "mi.parent_id").await?;
    let top_books = top(pool, since, &["ebook", "audiobook"], "mi.id").await?;

    #[derive(sqlx::FromRow)]
    struct RecentRow {
        id: Uuid,
        user_id: Uuid,
        item_id: Uuid,
        profile_name: Option<String>,
        started_at: DateTime<Utc>,
        ended_at: DateTime<Utc>,
        played_ms: i64,
        pages_read: i32,
        completed: bool,
    }
    let recent: Vec<RecentRow> = sqlx::query_as(
        "SELECT ph.id, ph.user_id, ph.item_id, up.name AS profile_name, ph.started_at, ph.ended_at,
                ph.played_ms, ph.pages_read, ph.completed
         FROM play_history ph LEFT JOIN user_profiles up ON up.id = ph.profile_id
         ORDER BY ph.started_at DESC LIMIT $1",
    )
    .bind(RECENT)
    .fetch_all(pool)
    .await
    .map_err(db("recent plays"))?;

    let mut item_ids: Vec<Uuid> = recent.iter().map(|r| r.item_id).collect();
    for list in [&top_movies, &top_shows, &top_albums, &top_books] {
        item_ids.extend(list.iter().map(|t| t.0));
    }
    let items = items_by_id(pool, &item_ids).await?;
    let users = users_by_id(pool, &recent.iter().map(|r| r.user_id).collect::<Vec<_>>()).await?;
    let titles = |list: Vec<(Uuid, i64, i64)>| -> Vec<TopTitleDto> {
        list.into_iter()
            .filter_map(|(id, plays, played_ms)| {
                items.get(&id).map(|row| TopTitleDto {
                    item: brief_item(row),
                    plays,
                    played_ms,
                })
            })
            .collect()
    };

    Ok(Json(DashboardSummaryDto {
        since,
        granularity: granularity.to_string(),
        traffic_bytes: traffic.iter().map(|t| t.1).sum(),
        relay_bytes: traffic.iter().map(|t| t.2).sum(),
        traffic: traffic
            .into_iter()
            .map(|(at, bytes, relay_bytes)| TrafficPointDto {
                at,
                bytes,
                relay_bytes,
            })
            .collect(),
        traffic_by_user: traffic_by_user
            .into_iter()
            .map(|(id, name, bytes)| {
                let (id, label) = unnamed(id, name, "Deleted user");
                share(id, label, bytes, 0, 0)
            })
            .collect(),
        traffic_by_library: traffic_by_library
            .into_iter()
            .map(|(id, name, bytes)| {
                let (id, label) = unnamed(id, name, "Deleted library");
                share(id, label, bytes, 0, 0)
            })
            .collect(),
        total_plays: plays.iter().map(|p| p.1).sum(),
        total_played_ms: plays.iter().map(|p| p.2).sum(),
        plays: plays
            .into_iter()
            .map(|(at, plays, played_ms)| PlaysPointDto {
                at,
                plays,
                played_ms,
            })
            .collect(),
        usage_by_library: usage_by_library
            .into_iter()
            .map(|(id, name, plays, ms)| share(Some(id), name, 0, plays, ms))
            .collect(),
        usage_by_user: usage_by_user
            .into_iter()
            .map(|(id, name, plays, ms)| share(Some(id), name, 0, plays, ms))
            .collect(),
        top_movies: titles(top_movies),
        top_shows: titles(top_shows),
        top_albums: titles(top_albums),
        top_books: titles(top_books),
        recent: recent
            .into_iter()
            .filter_map(|r| {
                Some(DashboardPlayDto {
                    id: r.id,
                    user: users.get(&r.user_id)?.clone(),
                    profile_name: r.profile_name,
                    item: brief_item(items.get(&r.item_id)?),
                    started_at: r.started_at,
                    ended_at: r.ended_at,
                    played_ms: r.played_ms,
                    pages_read: r.pages_read,
                    completed: r.completed,
                })
            })
            .collect(),
        range,
    }))
}

#[cfg(test)]
mod tests {
    use super::range_of;
    use chrono::Utc;

    #[test]
    fn ranges_pick_their_buckets() {
        let now = Utc::now();
        assert_eq!(range_of("24h", now).unwrap().1, "hour");
        assert_eq!(range_of("7d", now).unwrap().1, "day");
        assert_eq!((now - range_of("30d", now).unwrap().0).num_days(), 30);
        assert!(range_of("1y", now).is_err());
    }
}
