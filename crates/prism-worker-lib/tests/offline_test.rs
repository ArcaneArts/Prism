//! Offline auto-sync plans: every rule kind, rule order, de-duplication, the storage budget,
//! kids-profile limits from both the device and the asking session, sub-profile isolation,
//! validation and device reports. The catalog is seeded directly so the rule SQL runs against
//! known shows, books and podcasts.

mod common;

use common::Harness;
use prism_protocol::{
    AuthResponse, OfflineDeviceDto, OfflineDeviceListResponse, OfflinePlanResponse, ProfileDto,
};
use reqwest::Method;
use serde_json::{json, Value};
use sqlx::PgPool;
use uuid::Uuid;

struct Seed<'a> {
    pool: &'a PgPool,
    library: Uuid,
    source: Uuid,
}

impl Seed<'_> {
    async fn item(
        &self,
        kind: &str,
        title: &str,
        parent: Option<Uuid>,
        rating: Option<&str>,
    ) -> Uuid {
        let id = Uuid::now_v7();
        let tab = match kind {
            "series" | "season" | "episode" | "movie" => "watch",
            "ebook" => "read",
            _ => "listen",
        };
        sqlx::query(
            "INSERT INTO media_items (id, library_id, parent_id, item_kind, client_tab, identification_state, title, sort_title, content_rating)
             VALUES ($1, $2, $3, $4, $5, 'identified', $6, lower($6), $7)",
        )
        .bind(id)
        .bind(self.library)
        .bind(parent)
        .bind(kind)
        .bind(tab)
        .bind(title)
        .bind(rating)
        .execute(self.pool)
        .await
        .unwrap();
        id
    }

    async fn file(&self, item: Uuid, bytes: i64, role: &str, part: Option<i32>) -> Uuid {
        let obj = Uuid::now_v7();
        let path = format!("seed/{obj}.bin");
        sqlx::query(
            "INSERT INTO source_objects (id, source_id, relative_path, storage_key, filename, size_bytes, processing_state)
             VALUES ($1, $2, $3, $3, $3, $4, 'ready')",
        )
        .bind(obj)
        .bind(self.source)
        .bind(&path)
        .bind(bytes)
        .execute(self.pool)
        .await
        .unwrap();
        let id = Uuid::now_v7();
        sqlx::query("INSERT INTO media_files (id, item_id, source_object_id, role, part_index, container) VALUES ($1, $2, $3, $4, $5, 'mp4')")
            .bind(id)
            .bind(item)
            .bind(obj)
            .bind(role)
            .bind(part)
            .execute(self.pool)
            .await
            .unwrap();
        id
    }

    /// A show with one season and `n` episodes of `bytes` each; returns (show, episodes, files).
    async fn show(
        &self,
        title: &str,
        rating: &str,
        n: i32,
        bytes: i64,
    ) -> (Uuid, Vec<Uuid>, Vec<Uuid>) {
        let show = self.item("series", title, None, Some(rating)).await;
        let season = self
            .item("season", &format!("{title} Season 1"), Some(show), None)
            .await;
        let (mut eps, mut files) = (Vec::new(), Vec::new());
        for e in 1..=n {
            let ep = self
                .item("episode", &format!("{title} {e}"), Some(season), None)
                .await;
            sqlx::query("INSERT INTO episode_details (item_id, season_number, episode_number) VALUES ($1, 1, $2)")
                .bind(ep)
                .bind(e)
                .execute(self.pool)
                .await
                .unwrap();
            files.push(self.file(ep, bytes, "primary", None).await);
            eps.push(ep);
        }
        (show, eps, files)
    }

    async fn progress(&self, user: Uuid, item: Uuid, completed: bool, minutes_ago: i64) {
        self.profile_progress(user, None, item, completed, minutes_ago).await;
    }

    /// Progress on one of the user's profiles (`None` = the main profile).
    async fn profile_progress(&self, user: Uuid, profile: Option<Uuid>, item: Uuid, completed: bool, minutes_ago: i64) {
        sqlx::query(
            "INSERT INTO playback_progress (user_id, profile_id, item_id, position_ms, percent_complete, completed, last_played_at)
             VALUES ($1, $2, $3, 60000, 0.3, $4, NOW() - make_interval(mins => $5::int))",
        )
        .bind(user)
        .bind(profile)
        .bind(item)
        .bind(completed)
        .bind(minutes_ago as i32)
        .execute(self.pool)
        .await
        .unwrap();
    }
}

async fn call(
    h: &Harness,
    method: Method,
    token: &str,
    path: &str,
    body: Option<Value>,
) -> (u16, Value) {
    let mut req = h
        .http
        .request(method, format!("{}{path}", h.base))
        .bearer_auth(token);
    if let Some(b) = body {
        req = req.json(&b);
    }
    let res = req.send().await.unwrap();
    let status = res.status().as_u16();
    let text = res.text().await.unwrap();
    (status, serde_json::from_str(&text).unwrap_or(Value::Null))
}

async fn ok<T: serde::de::DeserializeOwned>(
    h: &Harness,
    method: Method,
    token: &str,
    path: &str,
    body: Option<Value>,
) -> T {
    let (status, v) = call(h, method, token, path, body).await;
    assert!((200..300).contains(&status), "{path}: {status} {v}");
    serde_json::from_value(v).unwrap()
}

fn titles(plan: &OfflinePlanResponse) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for f in &plan.files {
        if out.last() != Some(&f.title) {
            out.push(f.title.clone());
        }
    }
    out
}

fn skipped(plan: &OfflinePlanResponse) -> Vec<(String, String)> {
    plan.skipped
        .iter()
        .map(|s| (s.title.clone(), s.reason.clone()))
        .collect()
}

async fn login(h: &Harness, device: &str) -> String {
    let r: AuthResponse = h
        .http
        .post(format!("{}/api/v1/auth/login", h.base))
        .json(&json!({"username": "admin", "password": "admin-password", "device_id": device, "device_name": device, "platform": "web"}))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    r.access_token
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn offline_plans_follow_rules_budget_and_profiles() {
    let media = tempfile::tempdir().unwrap();
    let h = Harness::start(media.path(), None).await;
    let pool = h.worker.state.db.pool().clone();
    let me: Value = ok(&h, Method::GET, &h.token, "/api/v1/auth/me", None).await;
    let user = Uuid::parse_str(me["id"].as_str().unwrap()).unwrap();
    let seed = Seed {
        pool: &pool,
        library: h.library.id,
        source: h.source.id,
    };

    // Two shows in progress: Dark Show (TV-MA) watched most recently, then Sunny Show (TV-G).
    let (sunny, sunny_eps, _) = seed.show("Sunny Show", "TV-G", 4, 1_000).await;
    let (_dark, dark_eps, dark_files) = seed.show("Dark Show", "TV-MA", 3, 1_000).await;
    seed.file(dark_eps[0], 5, "subtitle", None).await;
    sqlx::query("UPDATE media_files SET role = 'version', version_label = 'HD' WHERE id = $1")
        .bind(dark_files[0])
        .execute(&pool)
        .await
        .unwrap();
    seed.progress(user, sunny_eps[0], true, 30).await;
    seed.progress(user, dark_eps[0], false, 5).await;
    // An audiobook in two parts, half heard.
    let book = seed
        .item("audiobook", "The Long Listen", None, Some("G"))
        .await;
    seed.file(book, 500, "audiobook_part", Some(2)).await;
    seed.file(book, 500, "audiobook_part", Some(1)).await;
    seed.progress(user, book, false, 60).await;
    // A podcast with four dated episodes, one played.
    let pod = seed
        .item("podcast_show", "Daily Prism", None, Some("G"))
        .await;
    let mut pod_eps = Vec::new();
    for (n, date) in [
        (1, "2026-01-01"),
        (2, "2026-02-01"),
        (3, "2026-03-01"),
        (4, "2026-04-01"),
    ] {
        let ep = seed
            .item("podcast_episode", &format!("Daily {n}"), Some(pod), None)
            .await;
        sqlx::query("INSERT INTO podcast_episode_details (item_id, published_at) VALUES ($1, $2)")
            .bind(ep)
            .bind(date)
            .execute(&pool)
            .await
            .unwrap();
        seed.file(ep, 100, "primary", None).await;
        pod_eps.push(ep);
    }
    seed.progress(user, pod_eps[0], true, 90).await;
    // A playlist of tracks and a bookshelf.
    let playlist: Value = ok(
        &h,
        Method::POST,
        &h.token,
        "/api/v1/playlists",
        Some(json!({"name": "Road Trip", "kind": "manual"})),
    )
    .await;
    let playlist_id = Uuid::parse_str(playlist["playlist"]["id"].as_str().unwrap()).unwrap();
    let mut tracks = Vec::new();
    for n in 1..=3 {
        let t = seed.item("track", &format!("Song {n}"), None, None).await;
        seed.file(t, 50, "primary", None).await;
        tracks.push(t);
    }
    let _: Value = ok(
        &h,
        Method::POST,
        &h.token,
        &format!("/api/v1/playlists/{playlist_id}/items"),
        Some(json!({"item_ids": tracks})),
    )
    .await;
    let shelf: Value = ok(
        &h,
        Method::POST,
        &h.token,
        "/api/v1/bookshelves",
        Some(json!({"name": "Holiday"})),
    )
    .await;
    let shelf_id = shelf["id"].as_str().unwrap().to_string();
    let novel = seed.item("ebook", "A Quiet Novel", None, None).await;
    seed.file(novel, 20, "primary", None).await;
    let _: Value = ok(
        &h,
        Method::POST,
        &h.token,
        &format!("/api/v1/bookshelves/{shelf_id}/items"),
        Some(json!({"item_id": novel})),
    )
    .await;

    // Register this device and add one rule of each kind.
    let dev = "/api/v1/offline/devices/laptop";
    let _: OfflineDeviceDto = ok(
        &h,
        Method::PUT,
        &h.token,
        dev,
        Some(json!({"device_name": "Laptop", "platform": "desktop", "budget_bytes": null})),
    )
    .await;
    for rule in [
        json!({"kind": "next_episodes", "item_count": 2}),
        json!({"kind": "audiobook_in_progress", "item_count": 1}),
        json!({"kind": "podcast_latest", "item_count": 2}),
        json!({"kind": "playlist", "target_id": playlist_id, "item_count": 10}),
        json!({"kind": "bookshelf", "target_id": shelf_id, "item_count": 5}),
    ] {
        let _: OfflineDeviceDto = ok(
            &h,
            Method::POST,
            &h.token,
            &format!("{dev}/rules"),
            Some(rule),
        )
        .await;
    }
    let plan: OfflinePlanResponse = ok(
        &h,
        Method::GET,
        &h.token,
        "/api/v1/offline/plan?device_id=laptop",
        None,
    )
    .await;
    assert_eq!(
        titles(&plan),
        [
            "Dark Show 1",
            "Dark Show 2",
            "Sunny Show 2",
            "Sunny Show 3",
            "The Long Listen",
            "Daily 4",
            "Daily 3",
            "Song 1",
            "Song 2",
            "Song 3",
            "A Quiet Novel"
        ],
        "{plan:#?}"
    );
    assert_eq!(plan.total_bytes, 4 * 1_000 + 1_000 + 2 * 100 + 3 * 50 + 20);
    assert_eq!(plan.keys_policy, "playback_session_per_file");
    let parts: Vec<i64> = plan
        .files
        .iter()
        .filter(|f| f.title == "The Long Listen")
        .map(|f| f.size_bytes)
        .collect();
    assert_eq!(parts.len(), 2, "every audiobook part is planned");
    assert!(plan.files.iter().all(|f| !f.encrypted));
    assert_eq!(plan.files[0].subtitle.as_deref(), Some("Dark Show · S1E1"));
    assert_eq!(plan.files[0].media_file_id, dark_files[0]);
    assert!(plan.skipped.is_empty(), "{:?}", skipped(&plan));

    // A rule pointed at one show; a disabled rule contributes nothing.
    let list: OfflineDeviceListResponse =
        ok(&h, Method::GET, &h.token, "/api/v1/offline/devices", None).await;
    let device = list.devices.into_iter().next().unwrap();
    assert_eq!(device.rules.len(), 5);
    for r in &device.rules[1..] {
        let _: OfflineDeviceDto = ok(
            &h,
            Method::PUT,
            &h.token,
            &format!("{dev}/rules/{}", r.id),
            Some(json!({"kind": r.kind, "target_id": r.target_id, "enabled": false})),
        )
        .await;
    }
    let first = &device.rules[0];
    let _: OfflineDeviceDto = ok(
        &h,
        Method::PUT,
        &h.token,
        &format!("{dev}/rules/{}", first.id),
        Some(json!({"kind": "next_episodes", "target_id": sunny, "item_count": 3})),
    )
    .await;
    let plan: OfflinePlanResponse = ok(
        &h,
        Method::GET,
        &h.token,
        "/api/v1/offline/plan?device_id=laptop",
        None,
    )
    .await;
    assert_eq!(
        titles(&plan),
        ["Sunny Show 2", "Sunny Show 3", "Sunny Show 4"]
    );

    // The budget: 2,500 bytes fits two 1,000-byte episodes; the third is skipped.
    let _: OfflineDeviceDto = ok(
        &h,
        Method::PUT,
        &h.token,
        dev,
        Some(json!({"device_name": "Laptop", "platform": "desktop", "budget_bytes": 2_500})),
    )
    .await;
    let plan: OfflinePlanResponse = ok(
        &h,
        Method::GET,
        &h.token,
        "/api/v1/offline/plan?device_id=laptop",
        None,
    )
    .await;
    assert_eq!(titles(&plan), ["Sunny Show 2", "Sunny Show 3"]);
    assert_eq!((plan.total_bytes, plan.budget_bytes), (2_000, Some(2_500)));
    assert_eq!(
        skipped(&plan),
        [("Sunny Show 4".to_string(), "budget".to_string())]
    );

    // Kids: a G profile registers its own tablet. Dark Show is restricted there, whoever asks.
    let kid: ProfileDto = ok(
        &h,
        Method::POST,
        &h.token,
        "/api/v1/me/profiles",
        Some(json!({"name": "Kid", "is_kids": true, "max_content_rating": "TV-G"})),
    )
    .await;
    let kid_token = login(&h, "kid-tablet").await;
    let _: Value = ok(
        &h,
        Method::POST,
        &kid_token,
        "/api/v1/me/profiles/select",
        Some(json!({"profile_id": kid.id, "pin": null})),
    )
    .await;
    let tab = "/api/v1/offline/devices/tablet";
    let reg: OfflineDeviceDto = ok(
        &h,
        Method::PUT,
        &kid_token,
        tab,
        Some(json!({"device_name": "Tablet", "platform": "android", "budget_bytes": null})),
    )
    .await;
    assert_eq!(reg.profile_id, Some(kid.id));
    let _: OfflineDeviceDto = ok(
        &h,
        Method::POST,
        &kid_token,
        &format!("{tab}/rules"),
        Some(json!({"kind": "next_episodes", "item_count": 2})),
    )
    .await;
    // "Shows in progress" are the tablet's profile's own: the parent's watching doesn't count.
    let kid_plan: OfflinePlanResponse = ok(
        &h,
        Method::GET,
        &kid_token,
        "/api/v1/offline/plan?device_id=tablet",
        None,
    )
    .await;
    assert!(titles(&kid_plan).is_empty(), "{:?}", titles(&kid_plan));
    // The kid started both (Dark Show before the limit was set).
    seed.profile_progress(user, Some(kid.id), sunny_eps[0], true, 30).await;
    seed.profile_progress(user, Some(kid.id), dark_eps[0], false, 5).await;
    let kid_plan: OfflinePlanResponse = ok(
        &h,
        Method::GET,
        &kid_token,
        "/api/v1/offline/plan?device_id=tablet",
        None,
    )
    .await;
    assert_eq!(titles(&kid_plan), ["Sunny Show 2", "Sunny Show 3"]);
    assert_eq!(
        skipped(&kid_plan),
        [
            ("Dark Show 1".to_string(), "restricted".to_string()),
            ("Dark Show 2".to_string(), "restricted".to_string())
        ]
    );
    // The parent's unrestricted session asking for the tablet's plan gets the same answer.
    let parent_view: OfflinePlanResponse = ok(
        &h,
        Method::GET,
        &h.token,
        "/api/v1/offline/plan?device_id=tablet",
        None,
    )
    .await;
    assert_eq!(titles(&parent_view), titles(&kid_plan));
    // The kid's session can't see or use the parent's laptop, and lists only its own device.
    assert_eq!(
        call(
            &h,
            Method::GET,
            &kid_token,
            "/api/v1/offline/plan?device_id=laptop",
            None
        )
        .await
        .0,
        404
    );
    assert_eq!(
        call(
            &h,
            Method::POST,
            &kid_token,
            &format!("{dev}/rules"),
            Some(json!({"kind": "next_episodes"}))
        )
        .await
        .0,
        404
    );
    let kid_list: OfflineDeviceListResponse =
        ok(&h, Method::GET, &kid_token, "/api/v1/offline/devices", None).await;
    assert_eq!(
        kid_list
            .devices
            .iter()
            .map(|d| d.device_id.as_str())
            .collect::<Vec<_>>(),
        ["tablet"]
    );
    // A kid on the laptop's account session can't widen it either: the session's own limit applies.
    let kid_on_laptop_profile = login(&h, "kid-on-laptop").await;
    let _: Value = ok(
        &h,
        Method::POST,
        &kid_on_laptop_profile,
        "/api/v1/me/profiles/select",
        Some(json!({"profile_id": kid.id, "pin": null})),
    )
    .await;
    assert_eq!(
        call(
            &h,
            Method::GET,
            &kid_on_laptop_profile,
            "/api/v1/offline/plan?device_id=laptop",
            None
        )
        .await
        .0,
        404
    );

    // Validation.
    for (body, want) in [
        (json!({"kind": "playlist"}), 400),
        (
            json!({"kind": "bookshelf", "target_id": Uuid::now_v7()}),
            404,
        ),
        (
            json!({"kind": "playlist", "target_id": Uuid::now_v7()}),
            404,
        ),
        (json!({"kind": "next_episodes", "item_count": 0}), 400),
        (json!({"kind": "next_episodes", "item_count": 500}), 400),
    ] {
        assert_eq!(
            call(
                &h,
                Method::POST,
                &h.token,
                &format!("{dev}/rules"),
                Some(body.clone())
            )
            .await
            .0,
            want,
            "{body}"
        );
    }
    assert_eq!(
        call(
            &h,
            Method::GET,
            &h.token,
            "/api/v1/offline/plan?device_id=nope",
            None
        )
        .await
        .0,
        404
    );

    // Reports: what the device holds shows on the device; unknown ids are ignored.
    let held: Vec<Value> = plan
        .files
        .iter()
        .map(|f| json!({"media_file_id": f.media_file_id, "size_bytes": f.size_bytes}))
        .chain([json!({"media_file_id": Uuid::now_v7(), "size_bytes": 99})])
        .collect();
    let after: OfflineDeviceDto = ok(
        &h,
        Method::POST,
        &h.token,
        &format!("{dev}/report"),
        Some(json!({"files": held})),
    )
    .await;
    assert_eq!((after.held_files, after.held_bytes), (2, 2_000));
    assert!(after.reported_at.is_some());

    // Deleting a device removes its rules and reports.
    assert_eq!(call(&h, Method::DELETE, &h.token, dev, None).await.0, 204);
    let rest: OfflineDeviceListResponse =
        ok(&h, Method::GET, &h.token, "/api/v1/offline/devices", None).await;
    assert_eq!(rest.devices.len(), 1);
    let left: i64 =
        sqlx::query_scalar("SELECT COUNT(*) FROM offline_rules WHERE device_id = 'laptop'")
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(left, 0);

    h.worker.shutdown().await;
}
