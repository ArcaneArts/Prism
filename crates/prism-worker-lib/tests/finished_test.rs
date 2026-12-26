//! When a title counts as finished, and what happens to it then. The worker decides, so every
//! player and every offline replay follows the same rule.

mod common;

use common::Harness;
use prism_protocol::{
    ListenHomeResponse, MediaItemDetailDto, OfflinePlanResponse, ProgressDto, WatchHomeResponse,
};
use serde_json::{json, Value};
use uuid::Uuid;

const MINUTE: i64 = 60_000;
const HOUR: i64 = 60 * MINUTE;

/// A playable item with one file per part.
async fn item(h: &Harness, kind: &str, title: &str, duration_ms: Option<i64>, parts: i32) -> Uuid {
    let pool = h.worker.state.db.pool();
    let tab = match kind {
        "movie" | "episode" => "watch",
        _ => "listen",
    };
    let id: Uuid = sqlx::query_scalar(
        "INSERT INTO media_items (id, library_id, item_kind, client_tab, identification_state, title, sort_title, duration_ms)
         VALUES (gen_random_uuid(), $1, $2, $3, 'matched', $4, lower($4), $5) RETURNING id",
    )
    .bind(h.library.id)
    .bind(kind)
    .bind(tab)
    .bind(title)
    .bind(duration_ms)
    .fetch_one(pool)
    .await
    .unwrap();
    for part in 1..=parts {
        sqlx::query(
            "WITH object AS (
                 INSERT INTO source_objects (id, source_id, relative_path, storage_key, filename, size_bytes, processing_state)
                 SELECT gen_random_uuid(), $1, name, name, name, 1000, 'ready' FROM (SELECT $2 || $3::text AS name) n
                 RETURNING id
             )
             INSERT INTO media_files (id, item_id, source_object_id, role, part_index, container)
             SELECT gen_random_uuid(), $4, id, CASE WHEN $5 THEN 'audiobook_part' ELSE 'primary' END, $3, 'mp3' FROM object",
        )
        .bind(h.source.id)
        .bind(format!("{title} "))
        .bind(part)
        .bind(id)
        .bind(parts > 1)
        .execute(pool)
        .await
        .unwrap();
    }
    id
}

async fn report(h: &Harness, item: Uuid, body: Value) -> ProgressDto {
    let kept = h.put(&format!("/api/v1/progress/{item}"), body).await;
    serde_json::from_value(kept).unwrap()
}

/// What a player reports: its position in the whole title, and whether it thinks it is done.
fn spot(position_ms: i64, duration_ms: i64, claims: Option<bool>) -> Value {
    json!({
        "position_ms": position_ms,
        "percent_complete": position_ms as f64 / duration_ms as f64,
        "completed": claims,
    })
}

async fn continue_listening(h: &Harness) -> Vec<Uuid> {
    let home: ListenHomeResponse = h.get("/api/v1/listen/home").await;
    home.continue_listening.iter().map(|i| i.id).collect()
}

async fn planned(h: &Harness) -> usize {
    let plan: OfflinePlanResponse = h.get("/api/v1/offline/plan?device_id=phone").await;
    plan.files.len()
}

#[tokio::test]
async fn a_long_book_is_finished_at_its_end_and_can_be_heard_again() {
    let media = tempfile::tempdir().unwrap();
    let h = Harness::start(media.path(), None).await;
    let length = 20 * HOUR;
    let book = item(&h, "audiobook", "The Long Road", Some(length), 2).await;
    h.put(
        "/api/v1/offline/devices/phone",
        json!({"device_name": "Phone", "platform": "android"}),
    )
    .await;
    h.post(
        "/api/v1/offline/devices/phone/rules",
        json!({"kind": "audiobook_in_progress", "item_count": 3}),
    )
    .await;

    // The last hour, reported by a player that still calls 95 % finished.
    let kept = report(&h, book, spot(19 * HOUR + MINUTE, length, Some(true))).await;
    assert!(!kept.completed);
    assert_eq!(continue_listening(&h).await, [book]);
    assert_eq!(planned(&h).await, 2, "both parts stay downloaded");

    // The end of the first part, from a player that knows only that part.
    let part = json!({"position_ms": 10 * HOUR, "percent_complete": 1.0, "completed": true});
    let kept = report(&h, book, part).await;
    assert_eq!((kept.completed, kept.percent_complete), (false, 0.5));
    assert_eq!(continue_listening(&h).await, [book]);

    let kept = report(&h, book, spot(length - MINUTE - 1, length, None)).await;
    assert_eq!((kept.completed, kept.play_count), (false, 0));
    let kept = report(&h, book, spot(length - MINUTE, length, Some(false))).await;
    assert_eq!((kept.completed, kept.play_count), (true, 1));
    assert!(continue_listening(&h).await.is_empty());
    assert_eq!(planned(&h).await, 0);

    // A phone that was offline replays an older spot: the book stays finished.
    let mut late = spot(3 * HOUR, length, Some(false));
    late["client_updated_at"] = json!("2020-01-01T00:00:00Z");
    let kept = report(&h, book, late).await;
    assert!(kept.stale && kept.completed);

    // Heard again and stopped partway, it can be resumed there.
    let kept = report(&h, book, spot(2 * HOUR, length, None)).await;
    assert_eq!((kept.completed, kept.play_count), (false, 1));
    assert_eq!(continue_listening(&h).await, [book]);
    let detail: MediaItemDetailDto = h.get(&format!("/api/v1/items/{book}")).await;
    assert_eq!(detail.summary.progress.unwrap().position_ms, 2 * HOUR);
    assert_eq!(planned(&h).await, 2);
    let kept = report(&h, book, spot(length, length, None)).await;
    assert_eq!((kept.completed, kept.play_count), (true, 2));
    h.worker.shutdown().await;
}

#[tokio::test]
async fn each_kind_of_title_has_its_own_end() {
    let media = tempfile::tempdir().unwrap();
    let h = Harness::start(media.path(), None).await;

    // Of a short episode a whole minute would be too much: 5 % at most.
    let talk = item(&h, "podcast_episode", "Short Talk", Some(5 * MINUTE), 1).await;
    for (left, finished) in [(MINUTE, false), (15_001, false), (15_000, true), (0, true)] {
        let kept = report(&h, talk, spot(5 * MINUTE - left, 5 * MINUTE, None)).await;
        assert_eq!(kept.completed, finished, "{left} ms left");
    }
    // Without a length in the catalog, the player's own counts.
    let unknown = item(&h, "podcast_episode", "Unmeasured", None, 1).await;
    for (left, finished) in [(3 * MINUTE, false), (30_000, true)] {
        let kept = report(&h, unknown, spot(2 * HOUR - left, 2 * HOUR, Some(true))).await;
        assert_eq!(kept.completed, finished, "{left} ms left");
    }
    let kept = report(
        &h,
        unknown,
        json!({"position_ms": 0, "percent_complete": 0.0}),
    )
    .await;
    assert!(!kept.completed);

    // Films, episodes and songs as before.
    let film = item(&h, "movie", "Harbor", Some(2 * HOUR), 1).await;
    let episode = item(&h, "episode", "Low Tide", Some(HOUR), 1).await;
    for id in [film, episode] {
        for (percent, finished) in [(0.91, false), (0.93, true)] {
            for claims in [None, Some(finished)] {
                let body = json!({"position_ms": MINUTE, "percent_complete": percent, "completed": claims});
                assert_eq!(report(&h, id, body).await.completed, finished, "{percent}");
            }
        }
    }
    let song = item(&h, "track", "Overpass", Some(200_000), 1).await;
    for (percent, finished) in [(0.94, false), (0.96, true)] {
        let body = json!({"position_ms": 1000, "percent_complete": percent});
        assert_eq!(
            report(&h, song, body).await.completed,
            finished,
            "{percent}"
        );
    }

    // A finished film that is started again and stopped is back under Continue watching.
    let home: WatchHomeResponse = h.get("/api/v1/watch/home").await;
    assert!(home.continue_watching.is_empty());
    report(&h, film, spot(30 * MINUTE, 2 * HOUR, None)).await;
    let home: WatchHomeResponse = h.get("/api/v1/watch/home").await;
    let resumed = &home.continue_watching[0];
    assert_eq!(resumed.id, film);
    assert_eq!(resumed.progress.as_ref().unwrap().position_ms, 30 * MINUTE);
    h.worker.shutdown().await;
}

#[tokio::test]
async fn a_video_podcast_goes_on_in_watch() {
    let media = tempfile::tempdir().unwrap();
    let h = Harness::start(media.path(), None).await;
    let talk = item(&h, "podcast_episode", "On Camera", Some(HOUR), 1).await;
    sqlx::query("UPDATE media_items SET client_tab = 'watch' WHERE id = $1")
        .bind(talk)
        .execute(h.worker.state.db.pool())
        .await
        .unwrap();
    for (position, shown) in [(10 * MINUTE, vec![talk]), (HOUR, vec![])] {
        report(&h, talk, spot(position, HOUR, None)).await;
        let home: WatchHomeResponse = h.get("/api/v1/watch/home").await;
        let ids: Vec<Uuid> = home.continue_watching.iter().map(|i| i.id).collect();
        assert_eq!(ids, shown);
        assert!(continue_listening(&h).await.is_empty());
    }
    h.worker.shutdown().await;
}
