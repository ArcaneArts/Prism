//! Finishing an episode keeps the profile's place in the show: Up Next on the Watch home, and the
//! episode the show's page opens on.

mod common;

use common::Harness;
use serde_json::{json, Value};
use sqlx::PgPool;
use uuid::Uuid;

async fn item(
    h: &Harness,
    parent: Option<Uuid>,
    kind: &str,
    title: &str,
    rating: Option<&str>,
) -> Uuid {
    let id = Uuid::new_v4();
    sqlx::query(
        "INSERT INTO media_items (id, library_id, parent_id, item_kind, client_tab, identification_state, title, sort_title, duration_ms, content_rating)
         VALUES ($1, $2, $3, $4, 'watch', 'matched', $5, $5, 60000, $6)",
    )
    .bind(id)
    .bind(h.library.id)
    .bind(parent)
    .bind(kind)
    .bind(title)
    .bind(rating)
    .execute(h.worker.state.db.pool())
    .await
    .unwrap();
    id
}

/// An episode with one file on the library's source.
async fn episode(h: &Harness, parent: Uuid, season: i32, number: i32) -> Uuid {
    let pool = h.worker.state.db.pool();
    let id = item(
        h,
        Some(parent),
        "episode",
        &format!("S{season}E{number}"),
        None,
    )
    .await;
    sqlx::query(
        "INSERT INTO episode_details (item_id, season_number, episode_number) VALUES ($1, $2, $3)",
    )
    .bind(id)
    .bind(season)
    .bind(number)
    .execute(pool)
    .await
    .unwrap();
    sqlx::query(
        "WITH object AS (
             INSERT INTO source_objects (id, source_id, relative_path, storage_key, filename, size_bytes, processing_state)
             VALUES (gen_random_uuid(), $2, $1::text, $1::text, $1::text, 1000, 'ready') RETURNING id
         )
         INSERT INTO media_files (id, item_id, source_object_id, role, container)
         SELECT gen_random_uuid(), $1, id, 'primary', 'mp4' FROM object",
    )
    .bind(id)
    .bind(h.source.id)
    .execute(pool)
    .await
    .unwrap();
    id
}

/// A show with `seasons` of `(season number, episodes)`; returns it and its episodes in that order.
async fn show(h: &Harness, title: &str, rating: &str, seasons: &[(i32, i32)]) -> (Uuid, Vec<Uuid>) {
    let show = item(h, None, "series", title, Some(rating)).await;
    let mut episodes = Vec::new();
    for (number, count) in seasons {
        let season = item(h, Some(show), "season", &format!("Season {number}"), None).await;
        sqlx::query("INSERT INTO season_details (item_id, season_number) VALUES ($1, $2)")
            .bind(season)
            .bind(number)
            .execute(h.worker.state.db.pool())
            .await
            .unwrap();
        for n in 1..=*count {
            episodes.push(episode(h, season, *number, n).await);
        }
    }
    (show, episodes)
}

async fn watch(h: &Harness, id: Uuid, percent: f32) {
    h.put(
        &format!("/api/v1/progress/{id}"),
        json!({"position_ms": (60000.0 * percent) as i64, "percent_complete": percent, "playback_rate": null,
               "completed": percent >= 1.0, "selected_audio_stream": null, "selected_subtitle_stream": null}),
    )
    .await;
}

async fn set_missing(pool: &PgPool, id: Uuid, missing: bool) {
    sqlx::query(
        "UPDATE source_objects SET is_missing = $2
         WHERE id IN (SELECT source_object_id FROM media_files WHERE item_id = $1)",
    )
    .bind(id)
    .bind(missing)
    .execute(pool)
    .await
    .unwrap();
}

fn ids(list: &Value) -> Vec<Uuid> {
    list.as_array()
        .unwrap()
        .iter()
        .map(|v| Uuid::parse_str(v["id"].as_str().unwrap()).unwrap())
        .collect()
}

/// Continue watching and Up Next.
async fn shelves(h: &Harness) -> (Vec<Uuid>, Vec<Uuid>) {
    let home: Value = h.get("/api/v1/watch/home").await;
    (ids(&home["continue_watching"]), ids(&home["up_next"]))
}

/// The episode a show's page opens on.
async fn page(h: &Harness, show: Uuid) -> Option<Uuid> {
    let detail: Value = h.get(&format!("/api/v1/items/{show}")).await;
    detail["next_episode"]["id"]
        .as_str()
        .map(|id| Uuid::parse_str(id).unwrap())
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn up_next_follows_a_show_across_seasons() {
    let media = tempfile::tempdir().unwrap();
    let h = Harness::start(media.path(), None).await;
    let pool = h.worker.state.db.pool().clone();
    // Specials sort before the first season, and season 2 is numbered from 1 again.
    let (harbor, eps) = show(&h, "Harbor", "PG", &[(0, 2), (1, 2), (2, 3)]).await;
    let [special, _, s1e1, s1e2, s2e1, s2e2, s2e3] = eps[..] else {
        unreachable!()
    };

    assert_eq!(shelves(&h).await, (vec![], vec![]), "nothing watched yet");
    assert_eq!(page(&h, harbor).await, Some(s1e1), "not the specials");

    // Partly watched belongs to Continue watching, finished to Up Next, never both.
    watch(&h, s1e1, 0.5).await;
    assert_eq!(shelves(&h).await, (vec![s1e1], vec![]));
    assert_eq!(page(&h, harbor).await, Some(s1e1));
    watch(&h, s1e1, 1.0).await;
    assert_eq!(shelves(&h).await, (vec![], vec![s1e2]));
    assert_eq!(page(&h, harbor).await, Some(s1e2));
    let home: Value = h.get("/api/v1/watch/home").await;
    let card = &home["up_next"][0];
    assert_eq!(
        (
            &card["season_number"],
            &card["episode_number"],
            &card["subtitle"]
        ),
        (&json!(1), &json!(2), &json!("Harbor")),
        "the card says which show it is"
    );
    watch(&h, s1e2, 0.3).await;
    assert_eq!(shelves(&h).await, (vec![s1e2], vec![]));

    // The season's end leads into the next season, past an episode whose file is gone.
    watch(&h, s1e2, 1.0).await;
    assert_eq!(shelves(&h).await, (vec![], vec![s2e1]));
    set_missing(&pool, s2e1, true).await;
    assert_eq!(shelves(&h).await, (vec![], vec![s2e2]));
    assert_eq!(page(&h, harbor).await, Some(s2e2));

    // A special in between doesn't move the place, nor does deleting what was watched.
    watch(&h, special, 1.0).await;
    set_missing(&pool, s1e2, true).await;
    assert_eq!(shelves(&h).await, (vec![], vec![s2e2]));
    assert_eq!(page(&h, harbor).await, Some(s2e2));

    // A show watched more recently comes first.
    let (_, other) = show(&h, "Lantern", "PG", &[(1, 2)]).await;
    watch(&h, other[0], 1.0).await;
    assert_eq!(shelves(&h).await, (vec![], vec![other[1], s2e2]));

    // Dipping into an earlier episode keeps the place on the home; its page resumes the episode.
    watch(&h, s2e2, 1.0).await;
    watch(&h, s1e1, 0.2).await;
    assert_eq!(shelves(&h).await, (vec![s1e1], vec![s2e3, other[1]]));
    assert_eq!(page(&h, harbor).await, Some(s1e1));
    watch(&h, s1e1, 1.0).await;

    // Finishing the last episode finishes the show, whatever specials are left.
    watch(&h, s2e3, 1.0).await;
    assert_eq!(shelves(&h).await, (vec![], vec![other[1]]));
    // Its page offers what was skipped, then starting over.
    set_missing(&pool, s2e1, false).await;
    assert_eq!(page(&h, harbor).await, Some(s2e1));
    watch(&h, s2e1, 1.0).await;
    watch(&h, s2e3, 1.0).await;
    assert_eq!(page(&h, harbor).await, Some(s1e1));
    h.worker.shutdown().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn up_next_keeps_to_the_profile_and_its_limits() {
    let media = tempfile::tempdir().unwrap();
    let h = Harness::start(media.path(), None).await;
    let pool = h.worker.state.db.pool().clone();
    let me: Value = h.get("/api/v1/auth/me").await;
    let user = Uuid::parse_str(me["id"].as_str().unwrap()).unwrap();
    let (family, eps) = show(&h, "Family", "PG", &[(1, 2), (2, 2)]).await;
    let (grim, grim_eps) = show(&h, "Grim", "R", &[(1, 2)]).await;
    // One episode of the family show is not for children; one of the grim show is.
    for (id, rating) in [(eps[1], "R"), (grim_eps[1], "PG")] {
        sqlx::query("UPDATE media_items SET content_rating = $2 WHERE id = $1")
            .bind(id)
            .bind(rating)
            .execute(&pool)
            .await
            .unwrap();
    }
    watch(&h, eps[0], 1.0).await;
    assert_eq!(shelves(&h).await, (vec![], vec![eps[1]]));

    let kid = h
        .post(
            "/api/v1/me/profiles",
            json!({"name": "Child", "is_kids": true, "max_content_rating": "PG", "allow_unrated": false}),
        )
        .await;
    let profile = Uuid::parse_str(kid["id"].as_str().unwrap()).unwrap();
    h.post("/api/v1/me/profiles/select", json!({"profile_id": profile}))
        .await;
    assert_eq!(
        shelves(&h).await,
        (vec![], vec![]),
        "another profile's place"
    );
    watch(&h, eps[0], 1.0).await;
    // Watched before the limit was set: the show is hidden now, and so is its next episode.
    sqlx::query(
        "INSERT INTO playback_progress (user_id, profile_id, item_id, position_ms, percent_complete, completed)
         VALUES ($1, $2, $3, 60000, 1, TRUE)",
    )
    .bind(user)
    .bind(profile)
    .bind(grim_eps[0])
    .execute(&pool)
    .await
    .unwrap();
    assert_eq!(
        shelves(&h).await,
        (vec![], vec![eps[2]]),
        "the next one allowed"
    );
    assert_eq!(page(&h, family).await, Some(eps[2]));
    let hidden = h
        .http
        .get(format!("{}/api/v1/items/{grim}", h.base))
        .bearer_auth(&h.token)
        .send()
        .await
        .unwrap();
    assert_eq!(hidden.status().as_u16(), 404);
    h.post(
        "/api/v1/me/profiles/select",
        json!({"profile_id": null, "password": "admin-password"}),
    )
    .await;
    assert_eq!(shelves(&h).await, (vec![], vec![eps[1]]));

    // Withdrawing the library takes its shows with it.
    let sam = h
        .post(
            "/api/v1/admin/users",
            json!({"username": "sam", "display_name": "Sam", "password": "sam-password", "is_admin": false}),
        )
        .await;
    let sam = Uuid::parse_str(sam["id"].as_str().unwrap()).unwrap();
    let login: prism_protocol::AuthResponse = h
        .http
        .post(format!("{}/api/v1/auth/login", h.base))
        .json(&json!({"username": "sam", "password": "sam-password", "device_id": "sam", "device_name": "t", "platform": "web"}))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    sqlx::query(
        "INSERT INTO playback_progress (user_id, item_id, position_ms, percent_complete, completed)
         VALUES ($1, $2, 60000, 1, TRUE)",
    )
    .bind(sam)
    .bind(eps[0])
    .execute(&pool)
    .await
    .unwrap();
    let home: Value = common::get(
        &h.http,
        format!("{}/api/v1/watch/home", h.base),
        &login.access_token,
    )
    .await;
    assert_eq!(home["up_next"], json!([]));
    h.worker.shutdown().await;
}
