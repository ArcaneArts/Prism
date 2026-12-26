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

fn skipped(plan: &OfflinePlanResponse) -> Vec<(Option<String>, String)> {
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

async fn member(worker: &Harness) -> (String, String) {
    let account = worker
        .post(
            "/api/v1/admin/users",
            json!({"username":"listener", "display_name":"Listener", "password":"listener-password", "is_admin":false}),
        )
        .await;
    let session = worker
        .post(
            "/api/v1/auth/login",
            json!({"username":"listener", "password":"listener-password", "device_id":"phone", "device_name":"Phone", "platform":"android"}),
        )
        .await;
    (
        session["access_token"].as_str().unwrap().to_owned(),
        format!(
            "/api/v1/admin/users/{}/permissions",
            account["id"].as_str().unwrap()
        ),
    )
}

async fn subscribe(
    worker: &Harness,
    token: &str,
    device: &str,
    playlist: &Value,
) -> OfflineDeviceDto {
    let path = format!("/api/v1/offline/devices/{device}");
    let _: OfflineDeviceDto = ok(
        worker,
        Method::PUT,
        token,
        &path,
        Some(json!({"device_name":device, "platform":"android"})),
    )
    .await;
    ok(
        worker,
        Method::POST,
        token,
        &format!("{path}/rules"),
        Some(json!({"kind":"playlist", "target_id":playlist, "item_count":2})),
    )
    .await
}

async fn planned(worker: &Harness, token: &str, device: &str) -> Vec<Uuid> {
    let plan: OfflinePlanResponse = ok(
        worker,
        Method::GET,
        token,
        &format!("/api/v1/offline/plan?device_id={device}"),
        None,
    )
    .await;
    assert!(plan.skipped.is_empty(), "{:?}", plan.skipped);
    plan.files
        .into_iter()
        .map(|file| file.media_file_id)
        .collect()
}

async fn car_downloads(worker: &Harness, token: &str) -> Vec<Uuid> {
    let car: prism_protocol::CarBrowseResponse = ok(
        worker,
        Method::GET,
        token,
        "/api/v1/car/browse?node=downloads&device_id=phone",
        None,
    )
    .await;
    car.children
        .into_iter()
        .map(|node| node.item_id.unwrap())
        .collect()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn saved_rules_lose_and_regain_access_with_the_playlist() {
    let media = tempfile::tempdir().unwrap();
    let worker = Harness::start(media.path(), None).await;
    let seed = Seed {
        pool: worker.worker.state.db.pool(),
        library: worker.library.id,
        source: worker.source.id,
    };
    let track = seed.item("track", "Crossing", None, None).await;
    let file = seed.file(track, 100, "primary", None).await;
    let (token, permissions) = member(&worker).await;
    worker.put(&permissions, json!({"permissions":[{
        "library_id":worker.library.id, "access_level":"read", "can_download":true, "can_delete":false
    }]})).await;
    let listener: Value = ok(&worker, Method::GET, &token, "/api/v1/auth/me", None).await;
    let mut saved = Vec::new();
    for (device, body) in [
        (
            "phone",
            json!({"name":"Road", "kind":"manual", "visibility":"public", "item_ids":[track]}),
        ),
        (
            "tablet",
            json!({"name":"Rail", "kind":"smart", "visibility":"public",
            "smart_rules":{"match_mode":"all","rules":[{"field":"title","operator":"contains","value":"Crossing"}]}}),
        ),
    ] {
        let created = worker.post("/api/v1/playlists", body).await;
        let playlist = &created["playlist"]["id"];
        let path = format!("/api/v1/playlists/{}", playlist.as_str().unwrap());
        let registered = subscribe(&worker, &token, device, playlist).await;
        assert_eq!(planned(&worker, &token, device).await, [file]);
        let _: Value = ok(
            &worker,
            Method::PATCH,
            &worker.token,
            &path,
            Some(json!({"name":"Private mix", "visibility":"private"})),
        )
        .await;
        let rules = format!("/api/v1/offline/devices/{device}/rules");
        assert_eq!(
            call(
                &worker,
                Method::POST,
                &token,
                &rules,
                Some(json!({"kind":"playlist", "target_id":playlist})),
            )
            .await
            .0,
            404
        );
        saved.push((device, path, rules, registered.rules[0].clone()));
    }
    let list: OfflineDeviceListResponse = ok(
        &worker,
        Method::GET,
        &token,
        "/api/v1/offline/devices",
        None,
    )
    .await;
    assert_eq!(list.devices.len(), 2);
    let mut exposed = Vec::new();
    for device in list.devices {
        let rule = &device.rules[0];
        assert!(rule.enabled);
        assert!(rule.target_unavailable);
        let files = planned(&worker, &token, &device.device_id).await;
        exposed.push((files, rule.target_name.clone(), rule.target_id));
    }
    assert_eq!(exposed, vec![(Vec::new(), None, None); 2]);
    for (device, path, rules, original) in saved {
        let collaborators = format!("{path}/collaborators");
        worker
            .put(
                &collaborators,
                json!({"username":"listener", "can_edit":false}),
            )
            .await;
        assert_eq!(planned(&worker, &token, device).await, [file]);
        let report = format!("/api/v1/offline/devices/{device}/report");
        let restored: OfflineDeviceDto = ok(
            &worker,
            Method::POST,
            &token,
            &report,
            Some(json!({"files":[]})),
        )
        .await;
        assert_eq!(restored.rules[0].id, original.id);
        assert!(!restored.rules[0].target_unavailable);
        assert_eq!(restored.rules[0].target_id, original.target_id);
        assert_eq!(
            restored.rules[0].target_name.as_deref(),
            Some("Private mix")
        );
        let _: Value = ok(
            &worker,
            Method::DELETE,
            &worker.token,
            &format!("{collaborators}/{}", listener["id"].as_str().unwrap()),
            None,
        )
        .await;
        assert!(planned(&worker, &token, device).await.is_empty());
        let removed: OfflineDeviceDto = ok(
            &worker,
            Method::DELETE,
            &token,
            &format!("{rules}/{}", original.id),
            None,
        )
        .await;
        assert!(removed.rules.is_empty());
    }
    worker.worker.shutdown().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn unavailable_show_never_turns_into_every_show_on_a_kids_device() {
    let media = tempfile::tempdir().unwrap();
    let worker = Harness::start(media.path(), None).await;
    let seed = Seed {
        pool: worker.worker.state.db.pool(),
        library: worker.library.id,
        source: worker.source.id,
    };
    let (show, _, files) = seed.show("Matinee", "TV-G", 1, 100).await;
    let (_, other, _) = seed.show("Morning", "TV-G", 1, 100).await;
    let me: Value = ok(&worker, Method::GET, &worker.token, "/api/v1/auth/me", None).await;
    let user = serde_json::from_value(me["id"].clone()).unwrap();
    let kid: ProfileDto = ok(
        &worker,
        Method::POST,
        &worker.token,
        "/api/v1/me/profiles",
        Some(json!({"name":"Kids", "is_kids":true, "max_content_rating":"TV-G"})),
    )
    .await;
    seed.profile_progress(user, Some(kid.id), other[0], false, 1)
        .await;
    let token = login(&worker, "tablet").await;
    let _: Value = ok(
        &worker,
        Method::POST,
        &token,
        "/api/v1/me/profiles/select",
        Some(json!({"profile_id":kid.id, "pin":null})),
    )
    .await;
    let path = "/api/v1/offline/devices/tablet";
    let registration = json!({"device_name":"Tablet", "platform":"android"});
    let _: OfflineDeviceDto = ok(
        &worker,
        Method::PUT,
        &token,
        path,
        Some(registration.clone()),
    )
    .await;
    let rules = format!("{path}/rules");
    let rule = json!({"kind":"next_episodes", "target_id":show});
    let saved: OfflineDeviceDto =
        ok(&worker, Method::POST, &token, &rules, Some(rule.clone())).await;
    assert_eq!(planned(&worker, &token, "tablet").await, files);
    let _: OfflineDeviceDto = ok(
        &worker,
        Method::POST,
        &token,
        &rules,
        Some(json!({"kind":"next_episodes", "target_id":show, "enabled":false})),
    )
    .await;
    sqlx::query("UPDATE media_items SET content_rating = 'TV-MA' WHERE id = $1")
        .bind(show)
        .execute(seed.pool)
        .await
        .unwrap();
    for requester in [&token, &worker.token] {
        let preview: OfflinePlanResponse = ok(
            &worker,
            Method::GET,
            requester,
            "/api/v1/offline/plan?device_id=tablet&preview=true",
            None,
        )
        .await;
        assert!(preview.files.is_empty() && preview.skipped.is_empty());
        let hidden: OfflineDeviceDto = ok(
            &worker,
            Method::PUT,
            requester,
            path,
            Some(registration.clone()),
        )
        .await;
        assert_eq!(hidden.rules.len(), 2);
        assert!(hidden.rules.iter().all(|target| target.target_unavailable
            && target.target_id.is_none()
            && target.target_name.is_none()));
        assert_eq!(
            call(&worker, Method::POST, requester, &rules, Some(rule.clone()))
                .await
                .0,
            404
        );
    }
    let update = format!("{rules}/{}", saved.rules[0].id);
    assert_eq!(
        call(
            &worker,
            Method::PUT,
            &token,
            &update,
            Some(json!({"kind":"next_episodes", "target_id":null, "enabled":true}))
        )
        .await
        .0,
        404
    );
    sqlx::query("UPDATE media_items SET content_rating = 'TV-G' WHERE id = $1")
        .bind(show)
        .execute(seed.pool)
        .await
        .unwrap();
    assert_eq!(planned(&worker, &token, "tablet").await, files);
    worker.worker.shutdown().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn download_grants_follow_the_library_not_the_shared_file_or_write_access() {
    let media = tempfile::tempdir().unwrap();
    let worker = Harness::start(media.path(), None).await;
    let other = worker
        .post(
            "/api/v1/admin/libraries",
            json!({
                "name":"Other", "content_type":"mixed", "sources":worker.library.sources
            }),
        )
        .await;
    let path = media.path().join("Transit.mp3");
    common::write_mp3(
        &path,
        &[
            ("artist", "City Sounds"),
            ("title", "Transit"),
            ("album", "Roads"),
        ],
    );
    let original = std::fs::read(path).unwrap();
    worker.scan().await;
    let tracks: Vec<(Uuid, Uuid)> = tokio::time::timeout(std::time::Duration::from_secs(30), async {
        loop {
            let rows = sqlx::query_as(
                "SELECT mf.item_id, mf.id FROM attached_media_files mf JOIN media_items mi ON mi.id = mf.item_id
                 WHERE mi.item_kind = 'track' AND mi.title = 'Transit' AND mf.audio_codec = 'mp3'
                 ORDER BY (mi.library_id = $1) DESC",
            ).bind(worker.library.id).fetch_all(worker.worker.state.db.pool()).await.unwrap();
            if rows.len() == 2 {
                break rows;
            }
            tokio::time::sleep(std::time::Duration::from_millis(50)).await;
        }
    }).await.unwrap();
    let (first, file) = tracks[0];
    let (second, sibling) = tracks[1];
    let (token, permissions) = member(&worker).await;
    let grant = |level: &str, download: bool| {
        json!({
            "library_id":worker.library.id, "access_level":level, "can_download":download, "can_delete":false
        })
    };
    let keep = json!({"library_id":other["id"], "access_level":"read", "can_download":true, "can_delete":false});
    let both = json!({"permissions":[grant("read", true), keep]});
    worker.put(&permissions, both.clone()).await;
    let manual = worker
        .post(
            "/api/v1/playlists",
            json!({"name":"Route", "kind":"manual", "visibility":"public"}),
        )
        .await;
    let playlist = &manual["playlist"]["id"];
    worker
        .post(
            &format!("/api/v1/playlists/{}/items", playlist.as_str().unwrap()),
            json!({"item_ids":[first,second]}),
        )
        .await;
    let smart = worker.post("/api/v1/playlists", json!({
        "name":"City", "kind":"smart", "visibility":"public",
        "smart_rules":{"match_mode":"all","rules":[{"field":"title","operator":"contains","value":"Transit"}]}
    })).await;
    let phone = subscribe(&worker, &token, "phone", playlist).await;
    subscribe(&worker, &token, "tablet", &smart["playlist"]["id"]).await;
    assert_eq!(planned(&worker, &token, "phone").await, [file, sibling]);
    assert_eq!(planned(&worker, &token, "tablet").await.len(), 2);
    let inventory = json!({"files":[{"media_file_id":file,"size_bytes":100},{"media_file_id":sibling,"size_bytes":90}]});
    let report = "/api/v1/offline/devices/phone/report";
    let _: OfflineDeviceDto = ok(
        &worker,
        Method::POST,
        &token,
        report,
        Some(inventory.clone()),
    )
    .await;
    assert_eq!(car_downloads(&worker, &token).await.len(), 2);
    for level in ["read", "read_write"] {
        worker
            .put(
                &permissions,
                json!({"permissions":[grant(level, false), keep]}),
            )
            .await;
        let playback: prism_protocol::PlaybackSessionResponse = ok(
            &worker, Method::POST, &token, "/api/v1/playback/session",
            Some(json!({"item_id":first, "capabilities":{"video_codecs":[], "audio_codecs":["mp3"], "containers":["mp3"], "supports_s3_direct_decrypt":false}})),
        ).await;
        let range = worker
            .http
            .get(format!("{}{}", worker.base, playback.stream_url))
            .bearer_auth(&token)
            .header("Range", "bytes=0-255")
            .send()
            .await
            .unwrap();
        assert_eq!(range.status(), reqwest::StatusCode::PARTIAL_CONTENT);
        assert_eq!(range.bytes().await.unwrap().as_ref(), &original[..256]);
        assert_eq!(
            (
                planned(&worker, &token, "phone").await,
                planned(&worker, &token, "tablet").await,
                car_downloads(&worker, &token).await
            ),
            (vec![sibling], vec![sibling], vec![second]),
            "{level} without Download"
        );
    }
    worker
        .put(&permissions, json!({"permissions":[keep]}))
        .await;
    let _: OfflineDeviceDto = ok(
        &worker,
        Method::PUT,
        &token,
        &format!("/api/v1/offline/devices/phone/rules/{}", phone.rules[0].id),
        Some(json!({"kind":"playlist", "target_id":playlist, "item_count":1})),
    )
    .await;
    assert_eq!(planned(&worker, &token, "phone").await, [sibling]);
    let held: OfflineDeviceDto = ok(&worker, Method::POST, &token, report, Some(inventory)).await;
    assert_eq!((held.held_files, held.held_bytes), (1, 90));
    worker.put(&permissions, json!({"permissions":[]})).await;
    assert!(planned(&worker, &token, "phone").await.is_empty());
    assert!(planned(&worker, &token, "tablet").await.is_empty());
    assert!(car_downloads(&worker, &token).await.is_empty());
    worker.put(&permissions, both).await;
    assert_eq!(planned(&worker, &token, "phone").await, [file]);
    assert_eq!(planned(&worker, &token, "tablet").await.len(), 2);
    assert_eq!(car_downloads(&worker, &token).await, [second]);
    worker.worker.shutdown().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn next_episodes_go_on_where_the_show_was_left() {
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
    // A special, a first season nobody watched and a second one.
    let (_, eps, files) = seed.show("Harbor", "TV-G", 7, 1_000).await;
    for (ep, (season, number)) in
        eps.iter()
            .zip([(0, 1), (1, 1), (1, 2), (2, 1), (2, 2), (2, 3), (2, 4)])
    {
        sqlx::query(
            "UPDATE episode_details SET season_number = $2, episode_number = $3 WHERE item_id = $1",
        )
        .bind(ep)
        .bind(season)
        .bind(number)
        .execute(&pool)
        .await
        .unwrap();
    }
    seed.progress(user, eps[3], true, 30).await;
    seed.progress(user, eps[0], false, 5).await;
    sqlx::query("UPDATE source_objects SET is_missing = TRUE WHERE id = (SELECT source_object_id FROM media_files WHERE id = $1)")
        .bind(files[4])
        .execute(&pool)
        .await
        .unwrap();

    let dev = "/api/v1/offline/devices/laptop";
    let _: OfflineDeviceDto = ok(
        &h,
        Method::PUT,
        &h.token,
        dev,
        Some(json!({"device_name": "Laptop", "platform": "desktop", "budget_bytes": null})),
    )
    .await;
    let _: OfflineDeviceDto = ok(
        &h,
        Method::POST,
        &h.token,
        &format!("{dev}/rules"),
        Some(json!({"kind": "next_episodes", "item_count": 2})),
    )
    .await;
    let plan = || {
        ok::<OfflinePlanResponse>(
            &h,
            Method::GET,
            &h.token,
            "/api/v1/offline/plan?device_id=laptop",
            None,
        )
    };
    let subtitles = |plan: &OfflinePlanResponse| -> Vec<String> {
        plan.files
            .iter()
            .filter_map(|f| f.subtitle.clone())
            .collect()
    };
    // Not the special, the first season or the episode whose file is gone.
    assert_eq!(subtitles(&plan().await), ["Harbor · S2E3", "Harbor · S2E4"]);
    // An episode that was only started stays.
    seed.progress(user, eps[5], false, 2).await;
    assert_eq!(subtitles(&plan().await), ["Harbor · S2E3", "Harbor · S2E4"]);
    seed.progress(user, eps[6], true, 1).await;
    assert!(plan().await.files.is_empty());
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
        [(Some("Sunny Show 4".to_string()), "budget".to_string())]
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
        [(None, "restricted".to_string()), (None, "restricted".to_string())]
    );
    assert!(kid_plan.skipped.iter().all(|s| s.item_id.is_none()));
    let body = serde_json::to_string(&kid_plan).unwrap();
    assert!(!body.contains("Dark Show"));
    for episode in &dark_eps {
        assert!(!body.contains(&episode.to_string()));
    }
    // A parent can preview a child's device but cannot use that response as
    // a sync plan or overwrite the device's report. Preview never works in reverse.
    let report_url = format!("{tab}/report");
    let report =
        json!({"files":[{"media_file_id":kid_plan.files[0].media_file_id,"size_bytes":1000}]});
    let held: OfflineDeviceDto = ok(&h, Method::POST, &kid_token, &report_url, Some(report)).await;
    assert_eq!(held.held_files, 1);
    assert_eq!(
        call(
            &h,
            Method::POST,
            &h.token,
            &report_url,
            Some(json!({"files":[]}))
        )
        .await
        .0,
        404
    );
    assert_eq!(
        call(
            &h,
            Method::GET,
            &h.token,
            "/api/v1/offline/plan?device_id=tablet",
            None
        )
        .await
        .0,
        404
    );
    assert_eq!(
        call(
            &h,
            Method::GET,
            &kid_token,
            "/api/v1/offline/plan?device_id=laptop&preview=true",
            None
        )
        .await
        .0,
        404
    );
    let parent_view: OfflinePlanResponse = ok(
        &h,
        Method::GET,
        &h.token,
        "/api/v1/offline/plan?device_id=tablet&preview=true",
        None,
    )
    .await;
    assert_eq!(titles(&parent_view), titles(&kid_plan));
    assert_eq!(skipped(&parent_view), skipped(&kid_plan));
    assert!(parent_view.skipped.iter().all(|s| s.item_id.is_none()));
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
    assert_eq!(kid_list.devices[0].held_files, 1);
    // Only the shelf's profile can attach it to its own device. Managing the
    // device from main must not expose another profile's shelf or reading list.
    let rules = format!("{tab}/rules");
    let main_rule = json!({"kind":"bookshelf", "target_id":shelf_id});
    for token in [&kid_token, &h.token] {
        assert_eq!(
            call(&h, Method::POST, token, &rules, Some(main_rule.clone()))
                .await
                .0,
            404
        );
    }
    let private: Value = ok(
        &h,
        Method::POST,
        &kid_token,
        "/api/v1/bookshelves",
        Some(json!({"name":"Quiet time"})),
    )
    .await;
    let id = private["id"].as_str().unwrap();
    let _: Value = ok(
        &h,
        Method::POST,
        &kid_token,
        &format!("/api/v1/bookshelves/{id}/items"),
        Some(json!({"item_id":book})),
    )
    .await;
    let want = json!({"kind":"bookshelf","target_id":id});
    let device: OfflineDeviceDto =
        ok(&h, Method::POST, &kid_token, &rules, Some(want.clone())).await;
    let rule = device.rules.last().unwrap();
    assert_eq!(rule.target_name.as_deref(), Some("Quiet time"));
    let current: OfflinePlanResponse = ok(
        &h,
        Method::GET,
        &kid_token,
        "/api/v1/offline/plan?device_id=tablet",
        None,
    )
    .await;
    assert_eq!(
        titles(&current),
        ["Sunny Show 2", "Sunny Show 3", "The Long Listen"]
    );
    let parent: OfflineDeviceListResponse =
        ok(&h, Method::GET, &h.token, "/api/v1/offline/devices", None).await;
    let unavailable = parent
        .devices
        .iter()
        .find(|d| d.device_id == "tablet")
        .unwrap()
        .rules
        .iter()
        .find(|r| r.id == rule.id)
        .unwrap();
    assert!(
        unavailable.target_unavailable
            && unavailable.target_id.is_none()
            && unavailable.target_name.is_none()
    );
    let preview: OfflinePlanResponse = ok(
        &h,
        Method::GET,
        &h.token,
        "/api/v1/offline/plan?device_id=tablet&preview=true",
        None,
    )
    .await;
    assert_eq!(titles(&preview), titles(&parent_view));
    assert!(!preview.skipped.iter().any(|s| s.rule_id == rule.id));
    assert_eq!(
        call(
            &h,
            Method::PUT,
            &h.token,
            &format!("{rules}/{}", rule.id),
            Some(want)
        )
        .await
        .0,
        404
    );
    assert_eq!(
        call(
            &h,
            Method::DELETE,
            &kid_token,
            &format!("/api/v1/bookshelves/{id}"),
            None
        )
        .await
        .0,
        204
    );
    let after: OfflinePlanResponse = ok(
        &h,
        Method::GET,
        &kid_token,
        "/api/v1/offline/plan?device_id=tablet",
        None,
    )
    .await;
    assert_eq!(titles(&after), titles(&kid_plan));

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
