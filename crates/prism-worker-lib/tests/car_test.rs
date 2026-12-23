//! The car browse tree (`GET /api/v1/car/browse?node=`): root order, every branch, ordering inside
//! albums and audiobooks, downloads by device, unknown nodes, a Kids profile seeing only what
//! it may play, and the car's own companion session.

mod common;

use common::Harness;
use prism_protocol::{AuthResponse, CarBrowseResponse, CarNodeDto, ProfileDto};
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
    async fn item(&self, kind: &str, title: &str, parent: Option<Uuid>, rating: &str) -> Uuid {
        let id = Uuid::now_v7();
        sqlx::query(
            "INSERT INTO media_items (id, library_id, parent_id, item_kind, client_tab, identification_state, title, sort_title, content_rating, duration_ms)
             VALUES ($1, $2, $3, $4, 'listen', 'identified', $5, lower($5), $6, 180000)",
        )
        .bind(id)
        .bind(self.library)
        .bind(parent)
        .bind(kind)
        .bind(title)
        .bind(rating)
        .execute(self.pool)
        .await
        .unwrap();
        id
    }

    async fn file(&self, item: Uuid) -> Uuid {
        let obj = Uuid::now_v7();
        let path = format!("seed/{obj}.mp3");
        sqlx::query(
            "INSERT INTO source_objects (id, source_id, relative_path, storage_key, filename, size_bytes, processing_state)
             VALUES ($1, $2, $3, $3, $3, 1000, 'ready')",
        )
        .bind(obj)
        .bind(self.source)
        .bind(&path)
        .execute(self.pool)
        .await
        .unwrap();
        let id = Uuid::now_v7();
        sqlx::query("INSERT INTO media_files (id, item_id, source_object_id, role, container) VALUES ($1, $2, $3, 'primary', 'mp3')")
            .bind(id)
            .bind(item)
            .bind(obj)
            .execute(self.pool)
            .await
            .unwrap();
        id
    }

    async fn track(&self, album: Uuid, title: &str, number: i32, rating: &str) -> (Uuid, Uuid) {
        let t = self.item("track", title, Some(album), rating).await;
        sqlx::query("INSERT INTO music_track_details (item_id, artist_name, track_number, disc_number) VALUES ($1, 'Solar Winds', $2, 1)")
            .bind(t)
            .bind(number)
            .execute(self.pool)
            .await
            .unwrap();
        let f = self.file(t).await;
        (t, f)
    }

    async fn progress(&self, user: Uuid, item: Uuid, minutes_ago: i32) {
        sqlx::query(
            "INSERT INTO playback_progress (user_id, item_id, position_ms, percent_complete, completed, last_played_at)
             VALUES ($1, $2, 60000, 0.3, FALSE, NOW() - make_interval(mins => $3))",
        )
        .bind(user)
        .bind(item)
        .bind(minutes_ago)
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

async fn browse(h: &Harness, token: &str, node: &str) -> CarBrowseResponse {
    let path = format!("/api/v1/car/browse?node={}", urlencode(node));
    ok(h, Method::GET, token, &path, None).await
}

fn urlencode(s: &str) -> String {
    s.bytes()
        .map(|b| match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                (b as char).to_string()
            }
            _ => format!("%{b:02X}"),
        })
        .collect()
}

fn titles(r: &CarBrowseResponse) -> Vec<&str> {
    r.children.iter().map(|c| c.title.as_str()).collect()
}

fn child<'a>(r: &'a CarBrowseResponse, title: &str) -> &'a CarNodeDto {
    r.children
        .iter()
        .find(|c| c.title == title)
        .unwrap_or_else(|| panic!("{title} missing from {:?}", titles(r)))
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn album_queue_uses_disc_then_track_on_both_clients() {
    let media = tempfile::tempdir().unwrap();
    let harness = Harness::start(media.path(), None).await;
    let pool = harness.worker.state.db.pool().clone();
    let seed = Seed {
        pool: &pool,
        library: harness.library.id,
        source: harness.source.id,
    };
    let album = seed.item("album", "Low Tide", None, "G").await;
    for (title, disc, number) in [
        ("Afterglow", Some(2), Some(1)),
        ("Current", None, Some(2)),
        ("Undertow", Some(1), Some(1)),
        ("Breakers", Some(1), None),
        ("Beach", None, None),
    ] {
        let track = seed.item("track", title, Some(album), "G").await;
        seed.file(track).await;
        sqlx::query("INSERT INTO music_track_details (item_id, disc_number, track_number) VALUES ($1, $2, $3)")
            .bind(track)
            .bind(disc)
            .bind(number)
            .execute(&pool)
            .await
            .unwrap();
    }
    let expected = ["Undertow", "Current", "Beach", "Breakers", "Afterglow"];
    let tracks: Vec<Value> = harness
        .get(&format!("/api/v1/items/{album}/children"))
        .await;
    let queue: Vec<_> = tracks
        .iter()
        .map(|track| track["title"].as_str().unwrap())
        .collect();
    assert_eq!(queue, expected);
    let car = browse(&harness, &harness.token, &format!("album:{album}")).await;
    assert_eq!(titles(&car), expected);
    harness.worker.shutdown().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn car_tree_branches_order_downloads_and_profiles() {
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

    // Two albums: one for everyone, one rated R. Track numbers run against insert order.
    let apogee = seed.item("album", "Apogee", None, "G").await;
    let (orbit_b, _) = seed.track(apogee, "Orbit B", 2, "G").await;
    let (orbit_a, orbit_a_file) = seed.track(apogee, "Orbit A", 1, "G").await;
    let night = seed.item("album", "Night Drive", None, "R").await;
    let (midnight, midnight_file) = seed.track(night, "Midnight", 1, "R").await;

    // Audiobooks: the one in progress comes first.
    let quiet = seed.item("audiobook", "A Quiet Book", None, "G").await;
    seed.file(quiet).await;
    let long_road = seed.item("audiobook", "Long Road", None, "G").await;
    seed.file(long_road).await;

    // A podcast whose episodes are grouped by show name, newest first.
    for (title, date) in [("Daily 1", "2026-01-01"), ("Daily 2", "2026-02-01")] {
        let ep = seed.item("podcast_episode", title, None, "G").await;
        sqlx::query("INSERT INTO podcast_episode_details (item_id, show_name, published_at) VALUES ($1, 'Daily Prism: Live', $2)")
            .bind(ep)
            .bind(date)
            .execute(&pool)
            .await
            .unwrap();
        seed.file(ep).await;
    }

    seed.progress(user, orbit_b, 5).await;
    seed.progress(user, long_road, 30).await;

    let playlist: Value = ok(
        &h,
        Method::POST,
        &h.token,
        "/api/v1/playlists",
        Some(json!({"name": "Road Trip", "kind": "manual"})),
    )
    .await;
    let playlist_id = Uuid::parse_str(playlist["playlist"]["id"].as_str().unwrap()).unwrap();
    let _: Value = ok(
        &h,
        Method::POST,
        &h.token,
        &format!("/api/v1/playlists/{playlist_id}/items"),
        Some(json!({"item_ids": [orbit_a, midnight]})),
    )
    .await;

    // Root: the six branches, in order, all folders.
    let root = browse(&h, &h.token, "").await;
    assert_eq!(root.node, "root");
    let ids: Vec<&str> = root.children.iter().map(|c| c.id.as_str()).collect();
    assert_eq!(
        ids,
        [
            "recent",
            "playlists",
            "albums",
            "audiobooks",
            "podcasts",
            "downloads"
        ]
    );
    assert!(root.children.iter().all(|c| c.browsable && !c.playable));

    // Recent: most recently played first, with resume positions.
    let recent = browse(&h, &h.token, "recent").await;
    assert_eq!(titles(&recent), ["Orbit B", "Long Road"]);
    let orbit = child(&recent, "Orbit B");
    assert!(orbit.playable && !orbit.browsable);
    assert_eq!(
        (orbit.item_id, orbit.item_kind, orbit.progress_ms, orbit.duration_ms),
        (
            Some(orbit_b),
            Some(prism_core::ItemKind::Track),
            Some(60_000),
            Some(180_000)
        )
    );

    // Albums → tracks in disc and track order.
    let albums = browse(&h, &h.token, "albums").await;
    assert_eq!(titles(&albums), ["Apogee", "Night Drive"]);
    assert_eq!(child(&albums, "Apogee").id, format!("album:{apogee}"));
    let album = browse(&h, &h.token, &format!("album:{apogee}")).await;
    assert_eq!(
        (album.title.as_str(), titles(&album)),
        ("Apogee", vec!["Orbit A", "Orbit B"])
    );
    assert_eq!(album.children[0].subtitle.as_deref(), Some("Solar Winds"));

    let books = browse(&h, &h.token, "audiobooks").await;
    assert_eq!(titles(&books), ["Long Road", "A Quiet Book"]);

    // Podcasts → episodes. The show name has a colon, which the node id keeps.
    let pods = browse(&h, &h.token, "podcasts").await;
    assert_eq!(titles(&pods), ["Daily Prism: Live"]);
    let show = child(&pods, "Daily Prism: Live");
    assert_eq!(
        (show.id.as_str(), show.subtitle.as_deref()),
        ("podcast:Daily Prism: Live", Some("2 episodes"))
    );
    let eps = browse(&h, &h.token, &show.id).await;
    assert_eq!(titles(&eps), ["Daily 2", "Daily 1"]);

    let lists = browse(&h, &h.token, "playlists").await;
    assert_eq!(
        child(&lists, "Road Trip").id,
        format!("playlist:{playlist_id}")
    );
    let road = browse(&h, &h.token, &format!("playlist:{playlist_id}")).await;
    assert_eq!(titles(&road), ["Orbit A", "Midnight"]);

    // Downloads: empty without a device, then what that device reported holding.
    assert!(browse(&h, &h.token, "downloads").await.children.is_empty());
    let _: Value = ok(
        &h,
        Method::PUT,
        &h.token,
        "/api/v1/offline/devices/car-phone",
        Some(json!({"device_name": "Phone", "platform": "android", "budget_bytes": null})),
    )
    .await;
    let _: Value = ok(
        &h,
        Method::POST,
        &h.token,
        "/api/v1/offline/devices/car-phone/report",
        Some(json!({"files": [{"media_file_id": orbit_a_file, "size_bytes": 1000}]})),
    )
    .await;
    let dl: CarBrowseResponse = ok(
        &h,
        Method::GET,
        &h.token,
        "/api/v1/car/browse?node=downloads&device_id=car-phone",
        None,
    )
    .await;
    assert_eq!(titles(&dl), ["Orbit A"]);
    let sources = format!("/api/v1/admin/libraries/{}/sources", h.library.id);
    let downloads = "/api/v1/car/browse?node=downloads&device_id=car-phone";
    h.put(&sources, json!({"sources":[]})).await;
    let detached: CarBrowseResponse = h.get(downloads).await;
    assert!(detached.children.is_empty());
    h.put(&sources, json!({"sources":h.library.sources})).await;
    let restored: CarBrowseResponse = h.get(downloads).await;
    assert_eq!(titles(&restored), ["Orbit A"]);
    let other: CarBrowseResponse = ok(
        &h,
        Method::GET,
        &h.token,
        "/api/v1/car/browse?node=downloads&device_id=someone-else",
        None,
    )
    .await;
    assert!(other.children.is_empty());

    // Unknown or malformed nodes, a missing album and no token.
    for bad in [
        "movies",
        "album:nope",
        &format!("album:{}", Uuid::now_v7()),
        &format!("playlist:{}", Uuid::now_v7()),
    ] {
        let (status, _) = call(
            &h,
            Method::GET,
            &h.token,
            &format!("/api/v1/car/browse?node={}", urlencode(bad)),
            None,
        )
        .await;
        assert_eq!(status, 404, "{bad}");
    }
    let anon = h
        .http
        .get(format!("{}/api/v1/car/browse", h.base))
        .send()
        .await
        .unwrap();
    assert_eq!(anon.status().as_u16(), 401);

    // A Kids profile (TV-G) in the car: no R album, no R track in the shared playlist.
    let kid: ProfileDto = ok(
        &h,
        Method::POST,
        &h.token,
        "/api/v1/me/profiles",
        Some(json!({"name": "Kid", "is_kids": true, "max_content_rating": "TV-G"})),
    )
    .await;
    let login: AuthResponse = h
        .http
        .post(format!("{}/api/v1/auth/login", h.base))
        .json(&json!({"username": "admin", "password": "admin-password", "device_id": "car", "device_name": "Car", "platform": "android"}))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let kid_token = login.access_token;
    let _: Value = ok(
        &h,
        Method::POST,
        &kid_token,
        "/api/v1/me/profiles/select",
        Some(json!({"profile_id": kid.id, "pin": null})),
    )
    .await;
    assert_eq!(titles(&browse(&h, &kid_token, "albums").await), ["Apogee"]);
    let parent_downloads: CarBrowseResponse =
        ok(&h, Method::GET, &kid_token, downloads, None).await;
    assert!(parent_downloads.children.is_empty());
    let _: Value = ok(
        &h,
        Method::PUT,
        &kid_token,
        "/api/v1/offline/devices/kids-phone",
        Some(json!({"device_name":"Kids", "platform":"android"})),
    )
    .await;
    let report = "/api/v1/offline/devices/kids-phone/report";
    let held: Value = ok(
        &h,
        Method::POST,
        &kid_token,
        report,
        Some(json!({"files":[
            {"media_file_id":orbit_a_file, "size_bytes":1000},
            {"media_file_id":midnight_file, "size_bytes":1000}
        ]})),
    )
    .await;
    assert_eq!(held["held_files"], 1);

    // A late report from the parent session must not clear the Kids inventory.
    let (status, _) = call(
        &h,
        Method::POST,
        &h.token,
        report,
        Some(json!({"files":[]})),
    )
    .await;
    assert_eq!(status, 404);
    let kids_downloads = "/api/v1/car/browse?node=downloads&device_id=kids-phone";
    let kids: CarBrowseResponse = ok(&h, Method::GET, &kid_token, kids_downloads, None).await;
    assert_eq!(titles(&kids), ["Orbit A"]);
    let parent: CarBrowseResponse = h.get(kids_downloads).await;
    assert!(parent.children.is_empty());
    assert_eq!(
        titles(&browse(&h, &kid_token, &format!("playlist:{playlist_id}")).await),
        ["Orbit A"]
    );
    let (status, _) = call(
        &h,
        Method::GET,
        &kid_token,
        &format!("/api/v1/car/browse?node=album:{night}"),
        None,
    )
    .await;
    assert_eq!(status, 404, "a Kids profile can't open the R album");
    assert_eq!(
        titles(&browse(&h, &kid_token, "podcasts").await),
        ["Daily Prism: Live"]
    );

    // The car's own session (playback with the app closed): same user, same Kids profile, its
    // own refresh token, and signing it out leaves the app signed in.
    let car: AuthResponse = ok(
        &h,
        Method::POST,
        &kid_token,
        "/api/v1/auth/companion",
        Some(json!({"device_id": "car-native", "device_name": "Prism in the car", "platform": "android"})),
    )
    .await;
    assert_ne!(car.refresh_token, login.refresh_token);
    assert_eq!(
        titles(&browse(&h, &car.access_token, "albums").await),
        ["Apogee"]
    );
    let refresh = |token: String| {
        let http = h.http.clone();
        let url = format!("{}/api/v1/auth/refresh", h.base);
        async move {
            http.post(url)
                .json(&json!({"refresh_token": token}))
                .send()
                .await
                .unwrap()
        }
    };
    let car2: AuthResponse = refresh(car.refresh_token.clone())
        .await
        .json()
        .await
        .unwrap();
    assert_eq!(
        titles(&browse(&h, &car2.access_token, "albums").await),
        ["Apogee"]
    );
    let app2 = refresh(login.refresh_token.clone()).await;
    assert_eq!(app2.status().as_u16(), 200, "the app's token still rotates");
    let app2: AuthResponse = app2.json().await.unwrap();
    let (status, _) = call(
        &h,
        Method::POST,
        &car2.access_token,
        "/api/v1/auth/logout",
        None,
    )
    .await;
    assert_eq!(status, 204);
    let (status, _) = call(
        &h,
        Method::GET,
        &car2.access_token,
        "/api/v1/car/browse?node=albums",
        None,
    )
    .await;
    assert_eq!(status, 401, "a signed-out car session stops working");
    assert_eq!(
        titles(&browse(&h, &app2.access_token, "albums").await),
        ["Apogee"]
    );
    let (status, _) = call(
        &h,
        Method::POST,
        &app2.access_token,
        "/api/v1/auth/companion",
        Some(json!({"device_id": " ", "device_name": "Car", "platform": "ios"})),
    )
    .await;
    assert_eq!(status, 400);
    let anon = h
        .http
        .post(format!("{}/api/v1/auth/companion", h.base))
        .json(&json!({"device_id": "x", "device_name": "Car", "platform": "ios"}))
        .send()
        .await
        .unwrap();
    assert_eq!(anon.status().as_u16(), 401);
    h.worker.shutdown().await;
}
