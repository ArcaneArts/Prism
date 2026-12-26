//! The event socket sends each event only to those allowed to see it (Phase 6 Cycle 1): progress
//! and annotations to the same user on the same profile, library events to users with access
//! (with kids limits applied), playlist changes to members, admin events to admins on their main
//! profile. A socket follows its session: a profile switch changes what it gets within seconds,
//! and an ended session closes it.

mod common;

use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use common::{write_mp3, Harness};
use futures::StreamExt;
use prism_protocol::{AuthResponse, MediaItemSummaryDto, ServerEvent};
use serde_json::{json, Value};
use tokio_tungstenite::tungstenite::Message;
use uuid::Uuid;

/// Everything one socket received, and whether it was closed (with which code).
#[derive(Clone)]
struct Socket {
    name: &'static str,
    events: Arc<Mutex<Vec<Value>>>,
    closed: Arc<Mutex<Option<u16>>>,
}

impl Socket {
    async fn open(name: &'static str, base: &str, token: &str) -> Self {
        let url = format!("{}/api/v1/ws?token={token}", base.replace("http://", "ws://"));
        let (ws, _) = tokio_tungstenite::connect_async(url).await.expect("ws connect");
        let (_sink, mut stream) = ws.split();
        let me = Self {
            name,
            events: Arc::default(),
            closed: Arc::default(),
        };
        let (events, closed) = (me.events.clone(), me.closed.clone());
        tokio::spawn(async move {
            let _sink = _sink;
            while let Some(msg) = stream.next().await {
                match msg {
                    Ok(Message::Text(t)) => events
                        .lock()
                        .unwrap()
                        .push(serde_json::from_str(&t).unwrap()),
                    Ok(Message::Close(frame)) => {
                        *closed.lock().unwrap() = Some(frame.map_or(1005, |f| f.code.into()));
                        return;
                    }
                    Err(_) => {
                        closed.lock().unwrap().get_or_insert(1006);
                        return;
                    }
                    _ => {}
                }
            }
            closed.lock().unwrap().get_or_insert(1006);
        });
        me
    }

    fn count(&self, pred: &dyn Fn(&Value) -> bool) -> usize {
        self.events.lock().unwrap().iter().filter(|e| pred(e)).count()
    }

    async fn expect(&self, what: &str, pred: impl Fn(&Value) -> bool) {
        let started = Instant::now();
        while self.count(&pred) == 0 {
            assert!(
                started.elapsed() < Duration::from_secs(60),
                "{} never got {what}; got {:?}",
                self.name,
                self.events.lock().unwrap()
            );
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    }

    fn expect_none(&self, what: &str, pred: impl Fn(&Value) -> bool) {
        assert_eq!(
            self.count(&pred),
            0,
            "{} must not get {what}; got {:?}",
            self.name,
            self.events.lock().unwrap()
        );
    }

    async fn expect_closed(&self, code: u16) {
        let started = Instant::now();
        loop {
            if let Some(c) = *self.closed.lock().unwrap() {
                assert_eq!(c, code, "{} closed with {c}", self.name);
                return;
            }
            assert!(
                started.elapsed() < Duration::from_secs(60),
                "{} was never closed",
                self.name
            );
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
    }

    async fn expect_ready(&self, filename: &str) -> Uuid {
        let found = |e: &Value| e["type"] == "source_file_discovered" && e["filename"] == filename;
        self.expect(filename, found).await;
        let id = {
            let events = self.events.lock().unwrap();
            let event = events.iter().find(|e| found(e)).unwrap();
            event["source_object_id"].as_str().unwrap().parse().unwrap()
        };
        let processing = is_about("item_processing_updated", "source_object_id", id);
        self.expect("the file to finish processing", |e| processing(e) && e["state"] == "ready").await;
        id
    }

    fn clear(&self) {
        self.events.lock().unwrap().clear();
    }
}

fn is(kind: &'static str) -> impl Fn(&Value) -> bool {
    move |e| e["type"] == kind
}

fn is_about(kind: &'static str, key: &'static str, id: Uuid) -> impl Fn(&Value) -> bool {
    let id = id.to_string();
    move |e| e["type"] == kind && e[key] == id.as_str()
}

/// Lets anything still on its way arrive before checking who did not get it.
async fn settle() {
    tokio::time::sleep(Duration::from_millis(1500)).await;
}

async fn login(h: &Harness, username: &str, password: &str, device: &str) -> String {
    let res: AuthResponse = h
        .http
        .post(format!("{}/api/v1/auth/login", h.base))
        .json(&json!({"username": username, "password": password, "device_id": device,
                      "device_name": device, "platform": "web"}))
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json()
        .await
        .unwrap();
    res.access_token
}

async fn call(h: &Harness, method: reqwest::Method, token: &str, path: &str, body: Value) -> Value {
    let res = h
        .http
        .request(method.clone(), format!("{}{path}", h.base))
        .bearer_auth(token)
        .json(&body)
        .send()
        .await
        .unwrap();
    let status = res.status();
    let text = res.text().await.unwrap();
    assert!(status.is_success(), "{method} {path}: {status} {text}");
    serde_json::from_str(&text).unwrap_or(Value::Null)
}

async fn wait_for_item(h: &Harness, library_id: Uuid) -> MediaItemSummaryDto {
    let started = Instant::now();
    loop {
        let items: Vec<MediaItemSummaryDto> = h
            .get(&format!("/api/v1/libraries/{library_id}/items?kind=track"))
            .await;
        if let Some(i) = items.into_iter().next() {
            return i;
        }
        assert!(started.elapsed() < Duration::from_secs(60), "no track filed");
        tokio::time::sleep(Duration::from_millis(250)).await;
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn each_socket_gets_only_its_events() {
    let shared = tempfile::tempdir().unwrap();
    write_mp3(
        &shared.path().join("Song.mp3"),
        &[("artist", "Lofi Fox"), ("title", "Night Drive"), ("album", "Drives")],
    );
    let private = tempfile::tempdir().unwrap();
    write_mp3(
        &private.path().join("Secret.mp3"),
        &[("artist", "Hidden"), ("title", "Secret Song"), ("album", "Vault")],
    );
    let h = Harness::start(shared.path(), None).await;
    let state = h.worker.state.clone();
    let pool = state.db.pool().clone();

    // Bob reads the shared library only.
    let bob_user = h
        .post(
            "/api/v1/admin/users",
            json!({"username": "bob", "display_name": "Bob", "password": "bob-password", "is_admin": false}),
        )
        .await;
    let bob_id: Uuid = bob_user["id"].as_str().unwrap().parse().unwrap();
    h.put(
        &format!("/api/v1/admin/users/{bob_id}/permissions"),
        json!({"permissions": [{"library_id": h.library.id, "access_level": "read",
                                "can_delete": false, "can_download": false}]}),
    )
    .await;
    let bob = login(&h, "bob", "bob-password", "bob-phone").await;

    // A second admin session on a kids profile (up to PG, nothing unrated).
    let kids_profile = h
        .post(
            "/api/v1/me/profiles",
            json!({"name": "Kids", "avatar": null, "is_kids": true, "max_content_rating": "PG",
                   "allow_unrated": false, "max_bitrate_bps": null, "pin": null}),
        )
        .await;
    let kids_profile_id: Uuid = kids_profile["id"].as_str().unwrap().parse().unwrap();
    let kids = login(&h, "admin", "admin-password", "tablet").await;
    call(
        &h,
        reqwest::Method::POST,
        &kids,
        "/api/v1/me/profiles/select",
        json!({"profile_id": kids_profile_id, "pin": null}),
    )
    .await;

    let admin_ws = Socket::open("admin", &h.base, &h.token).await;
    let kids_ws = Socket::open("kids", &h.base, &kids).await;
    let bob_ws = Socket::open("bob", &h.base, &bob).await;
    let all = [&admin_ws, &kids_ws, &bob_ws];

    // Files found in the shared library: the admin and Bob hear about them; file names never
    // reach a limited profile.
    let song = wait_for_item(&h, h.library.id).await;
    write_mp3(
        &shared.path().join("Another.mp3"),
        &[("artist", "Lofi Fox"), ("title", "Day Drive"), ("album", "Drives")],
    );
    h.scan().await;
    let shared_source = h.source.id;
    admin_ws
        .expect("the shared scan", is_about("source_file_discovered", "source_id", shared_source))
        .await;
    bob_ws
        .expect("the shared scan", is_about("source_file_discovered", "source_id", shared_source))
        .await;

    let shared_object = admin_ws.expect_ready("Another.mp3").await;
    assert_eq!(bob_ws.expect_ready("Another.mp3").await, shared_object);

    // Files found in the private library (creating it scans it): only the admin.
    let other_source = h
        .post(
            "/api/v1/admin/sources",
            json!({"name": "Private", "driver_kind": "local_fs", "storage_connection_id": null,
                   "encrypt_s3": false, "s3_filename_mode": "plaintext",
                   "root_path_or_prefix": private.path().to_str().unwrap(),
                   "access_mode": "read_only", "watch_enabled": false}),
        )
        .await;
    let other_source_id: Uuid = other_source["id"].as_str().unwrap().parse().unwrap();
    let other_lib = h
        .post(
            "/api/v1/admin/libraries",
            json!({"name": "Private", "content_type": "mixed", "description": null,
                   "default_upload_source_id": null, "default_upload_subpath": null,
                   "sources": [{"source_id": other_source_id, "priority": 0, "include_globs": [],
                                "exclude_globs": [], "allow_uploads": false}]}),
        )
        .await;
    let other_lib_id: Uuid = other_lib["id"].as_str().unwrap().parse().unwrap();

    admin_ws
        .expect("the private scan", is_about("source_file_discovered", "source_id", other_source_id))
        .await;
    admin_ws
        .expect("the private scan's end", is_about("scan_progress", "source_id", other_source_id))
        .await;
    let secret = wait_for_item(&h, other_lib_id).await;
    let private_object = admin_ws.expect_ready("Secret.mp3").await;
    settle().await;
    bob_ws.expect_none("the private scan", is_about("source_file_discovered", "source_id", other_source_id));
    bob_ws.expect_none("the private scan", is_about("scan_progress", "source_id", other_source_id));
    bob_ws.expect_none("the private item", is_about("item_identified", "item_id", secret.id));
    bob_ws.expect_none("private processing", is_about("item_processing_updated", "source_object_id", private_object));
    kids_ws.expect_none("file processing", is("item_processing_updated"));
    kids_ws.expect_none("file names", is("source_file_discovered"));
    kids_ws.expect_none("scan progress", is("scan_progress"));
    for s in all {
        s.clear();
    }

    // Kids limits: an R-rated item's events skip the kids profile; a G-rated one reaches it.
    sqlx::query("UPDATE media_items SET content_rating = 'R' WHERE id = $1")
        .bind(song.id)
        .execute(&pool)
        .await
        .unwrap();
    state.emit(ServerEvent::MarkersUpdated { item_id: song.id });
    admin_ws.expect("markers on R", is_about("markers_updated", "item_id", song.id)).await;
    bob_ws.expect("markers on R", is_about("markers_updated", "item_id", song.id)).await;
    settle().await;
    kids_ws.expect_none("an R item", is_about("markers_updated", "item_id", song.id));
    sqlx::query("UPDATE media_items SET content_rating = 'G' WHERE id = $1")
        .bind(song.id)
        .execute(&pool)
        .await
        .unwrap();
    state.emit(ServerEvent::ItemIdentified {
        item_id: song.id,
        library_id: h.library.id,
        title: song.title.clone(),
    });
    kids_ws.expect("a G item", is_about("item_identified", "item_id", song.id)).await;
    bob_ws.expect("a G item", is_about("item_identified", "item_id", song.id)).await;
    for s in all {
        s.clear();
    }

    // Progress: only the same user on the same profile.
    call(
        &h,
        reqwest::Method::PUT,
        &h.token,
        &format!("/api/v1/progress/{}", song.id),
        json!({"position_ms": 1000, "percent_complete": 0.2, "playback_rate": null, "completed": null,
               "selected_audio_stream": null, "selected_subtitle_stream": null}),
    )
    .await;
    admin_ws.expect("its own progress", is_about("progress_synced", "item_id", song.id)).await;
    call(
        &h,
        reqwest::Method::PUT,
        &kids,
        &format!("/api/v1/progress/{}", song.id),
        json!({"position_ms": 500, "percent_complete": 0.1, "playback_rate": null, "completed": null,
               "selected_audio_stream": null, "selected_subtitle_stream": null}),
    )
    .await;
    kids_ws
        .expect("its own progress", |e| e["type"] == "progress_synced" && e["position_ms"] == 500)
        .await;
    settle().await;
    admin_ws.expect_none("the kids profile's progress", |e| {
        e["type"] == "progress_synced" && e["position_ms"] == 500
    });
    kids_ws.expect_none("the main profile's progress", |e| {
        e["type"] == "progress_synced" && e["position_ms"] == 1000
    });
    bob_ws.expect_none("someone else's progress", is("progress_synced"));

    // Annotations: the same user on the same profile.
    call(
        &h,
        reqwest::Method::POST,
        &kids,
        &format!("/api/v1/items/{}/annotations", song.id),
        json!({"kind": "bookmark", "locator": {"type": "audio_time", "position_ms": 500, "end_position_ms": null},
               "chapter_title": null, "selected_text": null, "note_markdown": null, "color": null}),
    )
    .await;
    kids_ws.expect("its bookmark", is_about("annotations_changed", "item_id", song.id)).await;
    settle().await;
    admin_ws.expect_none("the kids profile's bookmark", is("annotations_changed"));
    bob_ws.expect_none("someone else's bookmark", is("annotations_changed"));

    // Jobs and other admin events: admins on their main profile.
    state.activity.touch();
    admin_ws.expect("jobs", is("jobs_changed")).await;
    settle().await;
    kids_ws.expect_none("admin events", is("jobs_changed"));
    bob_ws.expect_none("admin events", is("jobs_changed"));
    for s in all {
        s.clear();
    }

    // Playlists: the owner and collaborators; everyone when public.
    let mix = call(
        &h,
        reqwest::Method::POST,
        &bob,
        "/api/v1/playlists",
        json!({"name": "Bob's mix", "description": null, "kind": "manual", "visibility": "private",
               "smart_rules": null, "smart_sort": null, "smart_limit": null, "item_ids": []}),
    )
    .await;
    let mix_id: Uuid = mix["playlist"]["id"].as_str().unwrap().parse().unwrap();
    call(
        &h,
        reqwest::Method::POST,
        &bob,
        &format!("/api/v1/playlists/{mix_id}/items"),
        json!({"item_ids": [song.id]}),
    )
    .await;
    bob_ws.expect("its playlist", is_about("playlist_changed", "playlist_id", mix_id)).await;
    settle().await;
    admin_ws.expect_none("Bob's private playlist", is_about("playlist_changed", "playlist_id", mix_id));
    call(
        &h,
        reqwest::Method::PUT,
        &bob,
        &format!("/api/v1/playlists/{mix_id}/collaborators"),
        json!({"username": "admin", "can_edit": true}),
    )
    .await;
    call(
        &h,
        reqwest::Method::DELETE,
        &bob,
        &format!("/api/v1/playlists/{mix_id}"),
        json!({}),
    )
    .await;
    admin_ws
        .expect("a playlist it collaborates on", is_about("playlist_changed", "playlist_id", mix_id))
        .await;
    let public = h
        .post(
            "/api/v1/playlists",
            json!({"name": "For everyone", "description": null, "kind": "manual", "visibility": "public",
                   "smart_rules": null, "smart_sort": null, "smart_limit": null, "item_ids": []}),
        )
        .await;
    let public_id: Uuid = public["playlist"]["id"].as_str().unwrap().parse().unwrap();
    call(
        &h,
        reqwest::Method::POST,
        &h.token,
        &format!("/api/v1/playlists/{public_id}/items"),
        json!({"item_ids": [song.id]}),
    )
    .await;
    bob_ws
        .expect("a public playlist", is_about("playlist_changed", "playlist_id", public_id))
        .await;

    // A socket follows its session: back on the main profile, the tablet gets admin events.
    call(
        &h,
        reqwest::Method::POST,
        &kids,
        "/api/v1/me/profiles/select",
        json!({"profile_id": null, "pin": null, "password": "admin-password"}),
    )
    .await;
    let switched = Instant::now();
    while kids_ws.count(&is("jobs_changed")) == 0 {
        assert!(
            switched.elapsed() < Duration::from_secs(60),
            "no admin events after leaving the kids profile"
        );
        state.activity.touch();
        tokio::time::sleep(Duration::from_secs(1)).await;
    }

    // An ended session closes its socket.
    call(&h, reqwest::Method::POST, &bob, "/api/v1/auth/logout", json!({})).await;
    bob_ws.expect_closed(4401).await;
    assert!(admin_ws.closed.lock().unwrap().is_none());

    h.worker.shutdown().await;
}
