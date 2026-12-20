//! Phase 3 Cycle 7: kids / parental profiles enforced server-side on every path, Collections /
//! Box Sets (TMDB auto-grouping + manual), and multi-version movies, over real HTTP against a
//! live worker with a mock TMDB.

use std::path::Path;
use std::time::Duration;

use axum::extract::{Path as AxPath, Query};
use axum::routing::get;
use axum::{Json, Router};
use prism_core::WorkerRuntimeConfig;
use prism_protocol::{
    AuthResponse, CollectionDetailResponse, CollectionDto, EffectiveRestrictionsDto,
    MediaItemDetailDto, MediaItemSummaryDto, PlaybackSessionResponse, ProfileDto,
    ProfileListResponse, WatchHomeResponse,
};
use prism_worker_lib::PrismWorkerHandle;
use reqwest::Method;
use serde_json::{json, Value};
use uuid::Uuid;

const PASSWORD: &str = "alice-password";

struct Api {
    http: reqwest::Client,
    base: String,
}

impl Api {
    async fn call(
        &self,
        method: Method,
        token: &str,
        path: &str,
        body: Option<Value>,
    ) -> reqwest::Response {
        let mut req = self
            .http
            .request(method, format!("{}{path}", self.base))
            .bearer_auth(token);
        if let Some(b) = body {
            req = req.json(&b);
        }
        req.send().await.unwrap()
    }
    async fn ok<T: serde::de::DeserializeOwned>(
        &self,
        method: Method,
        token: &str,
        path: &str,
        body: Option<Value>,
    ) -> T {
        let res = self.call(method, token, path, body).await;
        let status = res.status();
        let text = res.text().await.unwrap();
        assert!(status.is_success(), "{path}: {status} {text}");
        serde_json::from_str(&text).unwrap_or_else(|e| panic!("{path}: {e}: {text}"))
    }
    async fn status(&self, method: Method, token: &str, path: &str, body: Option<Value>) -> u16 {
        self.call(method, token, path, body).await.status().as_u16()
    }
}

async fn wait_for<T, F, Fut>(what: &str, secs: u64, mut f: F) -> T
where
    F: FnMut() -> Fut,
    Fut: std::future::Future<Output = Option<T>>,
{
    let deadline = tokio::time::Instant::now() + Duration::from_secs(secs);
    loop {
        if let Some(v) = f().await {
            return v;
        }
        assert!(
            tokio::time::Instant::now() < deadline,
            "timed out waiting for {what}"
        );
        tokio::time::sleep(Duration::from_millis(250)).await;
    }
}

fn movie_json(id: i64) -> Option<Value> {
    let (title, date, cert, collection) = match id {
        9001 => ("Sunny Hills", "2020-05-01", "G", true),
        9002 => ("Sunny Hills 2", "2022-05-01", "G", true),
        9003 => ("Night Terror", "2021-10-31", "R", false),
        _ => return None,
    };
    Some(json!({
        "id": id, "title": title, "original_title": title, "overview": format!("{title} fixture"),
        "release_date": date, "runtime": 1, "vote_average": 7.0, "genres": [],
        "release_dates": {"results": [
            {"iso_3166_1": "GB", "release_dates": [{"certification": "18"}]},
            {"iso_3166_1": "US", "release_dates": [{"certification": ""}, {"certification": cert}]}
        ]},
        "belongs_to_collection": if collection {
            json!({"id": 9900, "name": "Sunny Hills Collection", "poster_path": null, "backdrop_path": null})
        } else { Value::Null }
    }))
}

async fn start_mock_tmdb() -> String {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    #[derive(serde::Deserialize)]
    struct Q {
        query: Option<String>,
    }
    let app = Router::new()
        .route(
            "/search/movie",
            get(|Query(q): Query<Q>| async move {
                let term = q.query.unwrap_or_default().to_ascii_lowercase();
                let results: Vec<Value> = [9002, 9001, 9003]
                    .into_iter()
                    .filter_map(movie_json)
                    .filter(|m| {
                        let t = m["title"].as_str().unwrap().to_ascii_lowercase();
                        // Exact title match only, so "Sunny Hills" never resolves to "Sunny Hills 2".
                        t == term.trim()
                    })
                    .map(|m| json!({"id": m["id"], "title": m["title"], "release_date": m["release_date"], "overview": m["overview"], "popularity": 5.0}))
                    .collect();
                Json(json!({"results": results}))
            }),
        )
        .route(
            "/movie/{id}",
            get(|AxPath(id): AxPath<i64>| async move {
                movie_json(id).map(Json).ok_or(axum::http::StatusCode::NOT_FOUND)
            }),
        )
        .route(
            "/tv/{id}",
            get(|AxPath(id): AxPath<i64>| async move {
                Json(json!({"id": id, "name": "Dark Show", "first_air_date": "2019-01-01", "genres": [],
                            "content_ratings": {"results": [{"iso_3166_1": "US", "rating": "TV-MA"}]}}))
            }),
        )
        .route(
            "/tv/{id}/season/{s}/episode/{e}",
            get(|AxPath((_id, s, e)): AxPath<(i64, i32, i32)>| async move {
                Json(json!({"id": 1, "name": format!("Dark {s}x{e}"), "season_number": s, "episode_number": e}))
            }),
        );
    tokio::spawn(async move {
        let _ = axum::serve(listener, app).await;
    });
    base
}

fn make_video(path: &Path, size: &str, bitrate: &str) {
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    let out = std::process::Command::new("ffmpeg")
        .args([
            "-hide_banner",
            "-loglevel",
            "error",
            "-nostdin",
            "-y",
            "-f",
            "lavfi",
            "-i",
        ])
        .arg(format!(
            "testsrc2=size={size}:rate=25:duration=3,noise=alls=60:allf=t"
        ))
        .args(["-f", "lavfi", "-i", "sine=frequency=440:duration=3"])
        .args([
            "-c:v",
            "libvpx-vp9",
            "-deadline",
            "realtime",
            "-cpu-used",
            "8",
        ])
        .args(["-b:v", bitrate, "-minrate", bitrate, "-maxrate", bitrate])
        .args(["-c:a", "libopus", "-b:a", "48k", "-shortest"])
        .arg(path)
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "ffmpeg: {}",
        String::from_utf8_lossy(&out.stderr)
    );
}

fn web_caps() -> Value {
    json!({"containers": ["webm", "mp4"], "video_codecs": ["vp9", "h264"], "audio_codecs": ["opus", "aac"],
           "supports_s3_direct_decrypt": true, "max_bitrate_bps": null})
}

fn session_req(item: Uuid, file: Option<Uuid>) -> Value {
    json!({"item_id": item, "media_file_id": file, "start_position_ms": null, "audio_stream_index": null,
           "subtitle_stream_index": null, "capabilities": web_caps()})
}

async fn check_capped_video(api: &Api, token: &str, play: &PlaybackSessionResponse, limit: usize) {
    let playlist = api
        .call(Method::GET, token, &play.stream_url, None)
        .await
        .error_for_status()
        .unwrap()
        .text()
        .await
        .unwrap();
    assert!(playlist.contains("#EXT-X-ENDLIST"), "{playlist}");
    let mut bits = 0;
    for name in playlist.lines().filter(|line| line.ends_with(".m4s")) {
        let path = format!("/api/v1/transcode/{}/{name}", play.session_id);
        bits += api
            .call(Method::GET, token, &path, None)
            .await
            .error_for_status()
            .unwrap()
            .bytes()
            .await
            .unwrap()
            .len()
            * 8;
    }
    eprintln!("3 s worker stream, {limit} bps cap: {} bps", bits / 3);
    assert!(bits > 0 && bits <= limit * 3);
    let path = format!("/api/v1/transcode/{}", play.session_id);
    assert_eq!(api.status(Method::DELETE, token, &path, None).await, 204);
}

fn titles(items: &[MediaItemSummaryDto]) -> Vec<String> {
    let mut t: Vec<String> = items.iter().map(|i| i.title.clone()).collect();
    t.sort();
    t
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn kids_profiles_are_enforced_everywhere_and_collections_and_versions_work() {
    let media = tempfile::tempdir().unwrap();
    let movies = media.path().join("Movies");
    make_video(
        &movies.join("Sunny Hills (2020)/Sunny Hills (2020) - 1080p.webm"),
        "640x360",
        "2M",
    );
    make_video(
        &movies.join("Sunny Hills (2020)/Sunny Hills (2020) - 480p.webm"),
        "160x90",
        "60k",
    );
    make_video(
        &movies.join("Sunny Hills 2 (2022)/Sunny Hills 2 (2022).webm"),
        "160x90",
        "60k",
    );
    make_video(
        &movies.join("Night Terror (2021)/Night Terror (2021).webm"),
        "160x90",
        "60k",
    );
    let show = media.path().join("TV/Dark Show/Season 01");
    make_video(&show.join("Dark Show - S01E01.webm"), "160x90", "60k");
    std::fs::write(
        show.join("Dark Show - S01E01.nfo"),
        "<episodedetails><title>Pilot</title><season>1</season><episode>1</episode><tmdbid>9500</tmdbid></episodedetails>",
    )
    .unwrap();

    let tmdb = start_mock_tmdb().await;
    let data_dir = tempfile::tempdir().unwrap();
    let handle = PrismWorkerHandle::start(
        WorkerRuntimeConfig {
            bind_addr: "127.0.0.1:0".parse().unwrap(),
            data_dir: data_dir.path().to_path_buf(),
            database_url: None,
            display_name: "Profiles Test".into(),
            tmdb_api_base_url: Some(tmdb),
            // Metadata providers point nowhere: tests never call the real services.
            musicbrainz_api_base_url: Some("http://127.0.0.1:9".into()),
            coverart_api_base_url: Some("http://127.0.0.1:9".into()),
            openlibrary_api_base_url: Some("http://127.0.0.1:9".into()),
            audnexus_api_base_url: Some("http://127.0.0.1:9".into()),
            audible_api_base_url: Some("http://127.0.0.1:9".into()),
            lrclib_api_base_url: Some("http://127.0.0.1:9".into()),
            deezer_api_base_url: Some("http://127.0.0.1:9".into()),
            itunes_api_base_url: Some("http://127.0.0.1:9".into()),
            tvmaze_api_base_url: Some("http://127.0.0.1:9".into()),
            ..Default::default()
        },
        None,
    )
    .await
    .unwrap();
    let api = Api {
        http: reqwest::Client::new(),
        base: format!("http://{}", handle.local_addr),
    };
    let alice: AuthResponse = api
        .http
        .post(format!("{}/api/v1/auth/bootstrap", api.base))
        .json(&json!({"setup_token": null, "username": "alice", "display_name": "Alice", "password": PASSWORD, "worker_display_name": null}))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let a = alice.access_token.clone();
    api.ok::<Value>(
        Method::PUT,
        &a,
        "/api/v1/admin/settings/providers",
        Some(json!({"tmdb_configured": true, "tmdb_api_key": "mock"})),
    )
    .await;
    let bob_user: Value = api
        .ok(Method::POST, &a, "/api/v1/admin/users", Some(json!({"username": "bob", "display_name": "Bob", "password": "bob-password", "is_admin": false})))
        .await;
    let src: Value = api
        .ok(Method::POST, &a, "/api/v1/admin/sources", Some(json!({
            "name": "Media", "driver_kind": "local_fs", "storage_connection_id": null, "encrypt_s3": false,
            "s3_filename_mode": "plaintext", "root_path_or_prefix": media.path().to_str().unwrap(),
            "access_mode": "read_only", "watch_enabled": false
        })))
        .await;
    let lib: Value = api
        .ok(Method::POST, &a, "/api/v1/admin/libraries", Some(json!({
            "name": "Everything", "content_type": "mixed", "description": null, "default_upload_source_id": null,
            "default_upload_subpath": null,
            "sources": [{"source_id": src["id"], "priority": 0, "include_globs": [], "exclude_globs": [], "allow_uploads": false}]
        })))
        .await;
    let lib_id = lib["id"].as_str().unwrap().to_string();
    let st = api
        .status(Method::PUT, &a, &format!("/api/v1/admin/users/{}/permissions", bob_user["id"].as_str().unwrap()), Some(json!({"permissions": [
            {"library_id": lib_id, "access_level": "read", "can_delete": false, "can_download": false}
        ]})))
        .await;
    assert!((200..300).contains(&st));
    let bob: AuthResponse = api
        .http
        .post(format!("{}/api/v1/auth/login", api.base))
        .json(&json!({"username": "bob", "password": "bob-password", "device_id": "dev-bob", "device_name": "t", "platform": "web"}))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let b = bob.access_token.clone();

    // Ingestion: the two Sunny Hills files merge into one two-version movie; the TMDB
    // collection groups both Sunny Hills films; certifications come from TMDB (US preferred).
    let movies_list: Vec<MediaItemSummaryDto> =
        wait_for("3 movies + merged versions", 90, || async {
            let m: Vec<MediaItemSummaryDto> = api
                .ok(
                    Method::GET,
                    &a,
                    &format!("/api/v1/libraries/{lib_id}/items?kind=movie"),
                    None,
                )
                .await;
            (titles(&m) == ["Night Terror", "Sunny Hills", "Sunny Hills 2"]).then_some(m)
        })
        .await;
    let by = |t: &str| movies_list.iter().find(|m| m.title == t).unwrap().id;
    let (sunny, sunny2, night) = (by("Sunny Hills"), by("Sunny Hills 2"), by("Night Terror"));
    let detail: MediaItemDetailDto = wait_for("two versions on Sunny Hills", 30, || async {
        let d: MediaItemDetailDto = api
            .ok(Method::GET, &a, &format!("/api/v1/items/{sunny}"), None)
            .await;
        (d.files.len() == 2 && d.files.iter().all(|f| f.version_label.is_some())).then_some(d)
    })
    .await;
    let mut labels: Vec<String> = detail
        .files
        .iter()
        .map(|f| f.version_label.clone().unwrap())
        .collect();
    labels.sort();
    assert_eq!(labels, ["1080p", "480p"]);
    let hi = detail
        .files
        .iter()
        .find(|f| f.version_label.as_deref() == Some("1080p"))
        .unwrap()
        .id;
    let lo = detail
        .files
        .iter()
        .find(|f| f.version_label.as_deref() == Some("480p"))
        .unwrap()
        .id;
    let night_detail: MediaItemDetailDto = api
        .ok(Method::GET, &a, &format!("/api/v1/items/{night}"), None)
        .await;
    let night_file = night_detail.files[0].id;
    let series: MediaItemSummaryDto = wait_for("Dark Show series", 60, || async {
        let s: Vec<MediaItemSummaryDto> = api
            .ok(
                Method::GET,
                &a,
                &format!("/api/v1/libraries/{lib_id}/items?kind=series"),
                None,
            )
            .await;
        s.into_iter().next()
    })
    .await;
    let episode: MediaItemSummaryDto = wait_for("Dark Show episode", 60, || async {
        let e: Vec<MediaItemSummaryDto> = api
            .ok(
                Method::GET,
                &a,
                &format!("/api/v1/libraries/{lib_id}/items?kind=episode"),
                None,
            )
            .await;
        e.into_iter().next()
    })
    .await;
    let collection: CollectionDto = wait_for("TMDB collection", 30, || async {
        let home: WatchHomeResponse = api.ok(Method::GET, &a, "/api/v1/watch/home", None).await;
        home.collections
            .into_iter()
            .find(|c| c.kind == "tmdb" && c.item_count == 2)
    })
    .await;
    assert_eq!(collection.name, "Sunny Hills Collection");
    assert_eq!(collection.tmdb_collection_id.as_deref(), Some("9900"));
    let coll: CollectionDetailResponse = api
        .ok(
            Method::GET,
            &a,
            &format!("/api/v1/collections/{}", collection.id),
            None,
        )
        .await;
    assert_eq!(titles(&coll.items), ["Sunny Hills", "Sunny Hills 2"]);

    // Manual collections are shared with everyone; only the owner (or an admin) changes one.
    let picks: CollectionDetailResponse = api
        .ok(
            Method::POST,
            &a,
            "/api/v1/collections",
            Some(json!({"name": "Alice Picks", "overview": null, "item_ids": [night, sunny]})),
        )
        .await;
    let bob_private: CollectionDetailResponse = api
        .ok(
            Method::POST,
            &b,
            "/api/v1/collections",
            Some(json!({"name": "Bob Private", "overview": null, "item_ids": [sunny2]})),
        )
        .await;
    let bob_sees: Vec<CollectionDto> = api.ok(Method::GET, &b, "/api/v1/collections", None).await;
    let mut names: Vec<&str> = bob_sees.iter().map(|c| c.name.as_str()).collect();
    names.sort();
    assert_eq!(
        names,
        ["Alice Picks", "Bob Private", "Sunny Hills Collection"]
    );
    let alice_sees: Vec<CollectionDto> = api.ok(Method::GET, &a, "/api/v1/collections", None).await;
    let bobs = alice_sees
        .iter()
        .find(|c| c.name == "Bob Private")
        .expect("everyone sees everyone's collections");
    assert_eq!(bobs.owner_name.as_deref(), Some("Bob"));
    assert!(bobs.can_edit, "an admin can change anyone's collection");
    assert!(
        !bob_sees
            .iter()
            .find(|c| c.name == "Alice Picks")
            .unwrap()
            .can_edit,
        "but Bob can't change Alice's"
    );
    assert_eq!(
        api.status(
            Method::GET,
            &a,
            &format!("/api/v1/collections/{}", bob_private.collection.id),
            None
        )
        .await,
        200
    );
    assert_eq!(
        api.status(
            Method::PUT,
            &b,
            &format!("/api/v1/collections/{}", picks.collection.id),
            Some(json!({"name": "Mine", "overview": null, "item_ids": []}))
        )
        .await,
        403
    );
    assert_eq!(
        api.status(
            Method::DELETE,
            &b,
            &format!("/api/v1/collections/{}", collection.id),
            None
        )
        .await,
        403
    );
    assert_eq!(
        api.status(
            Method::POST,
            &b,
            "/api/v1/collections",
            Some(json!({"name": "  ", "overview": null, "item_ids": []}))
        )
        .await,
        400
    );
    let renamed: CollectionDetailResponse = api
        .ok(
            Method::PUT,
            &b,
            &format!("/api/v1/collections/{}", bob_private.collection.id),
            Some(json!({"name": "Bob Faves", "overview": "mine", "item_ids": [sunny]})),
        )
        .await;
    assert_eq!(
        (renamed.collection.name.as_str(), renamed.items.len()),
        ("Bob Faves", 2)
    );
    assert_eq!(
        api.status(
            Method::DELETE,
            &b,
            &format!(
                "/api/v1/collections/{}/items/{sunny}",
                bob_private.collection.id
            ),
            None
        )
        .await,
        204
    );
    assert_eq!(
        api.status(
            Method::DELETE,
            &b,
            &format!("/api/v1/collections/{}", bob_private.collection.id),
            None
        )
        .await,
        204
    );

    // Version switcher: each version can be requested explicitly.
    for (file, expect_hls) in [(lo, false), (hi, false)] {
        let s: PlaybackSessionResponse = api
            .ok(
                Method::POST,
                &a,
                "/api/v1/playback/session",
                Some(session_req(sunny, Some(file))),
            )
            .await;
        assert_eq!(s.media_file_id, file);
        assert_eq!(
            format!("{:?}", s.delivery) == "WorkerHls",
            expect_hls,
            "{s:?}"
        );
    }

    // A watch party Alice hosts on the R-rated film, joinable by invite code.
    let room: Value = api
        .ok(Method::POST, &a, "/api/v1/watch-party", Some(json!({"item_id": night, "media_file_id": null, "name": null, "control_mode": "open", "start_position_ms": 0})))
        .await;
    let invite = room["invite_code"].as_str().unwrap().to_string();

    // ---- Profiles -----------------------------------------------------------------------------
    assert_eq!(
        api.status(Method::POST, &a, "/api/v1/me/profiles", Some(json!({"name": "Kiddo", "avatar": null, "is_kids": true, "max_content_rating": null, "allow_unrated": null, "max_bitrate_bps": null, "pin": null}))).await,
        400,
        "a kids profile needs a rating ceiling"
    );
    assert_eq!(
        api.status(Method::POST, &a, "/api/v1/me/profiles", Some(json!({"name": "Kiddo", "avatar": null, "is_kids": true, "max_content_rating": "PG", "allow_unrated": null, "max_bitrate_bps": null, "pin": "12"}))).await,
        400,
        "PIN must be 4-8 digits"
    );
    let kiddo: ProfileDto = api
        .ok(Method::POST, &a, "/api/v1/me/profiles", Some(json!({"name": "Kiddo", "avatar": "fox", "is_kids": true, "max_content_rating": "PG", "allow_unrated": null, "max_bitrate_bps": 500000, "pin": null})))
        .await;
    assert!(kiddo.is_kids && !kiddo.allow_unrated && !kiddo.has_pin);
    assert_eq!(
        api.status(Method::POST, &a, "/api/v1/me/profiles", Some(json!({"name": "kiddo", "avatar": null, "is_kids": false, "max_content_rating": null, "allow_unrated": null, "max_bitrate_bps": null, "pin": null}))).await,
        409
    );
    let teen: ProfileDto = api
        .ok(Method::POST, &a, "/api/v1/me/profiles", Some(json!({"name": "Teen", "avatar": null, "is_kids": false, "max_content_rating": "PG-13", "allow_unrated": true, "max_bitrate_bps": null, "pin": "4321"})))
        .await;
    assert!(teen.has_pin);
    // Other users cannot see or select Alice's profiles.
    let bob_profiles: ProfileListResponse =
        api.ok(Method::GET, &b, "/api/v1/me/profiles", None).await;
    assert!(bob_profiles.profiles.is_empty());
    assert_eq!(
        api.status(
            Method::POST,
            &b,
            "/api/v1/me/profiles/select",
            Some(json!({"profile_id": kiddo.id, "pin": null}))
        )
        .await,
        404
    );

    // Switch this session to the kids profile (no PIN on it).
    let sel: ProfileListResponse = api
        .ok(
            Method::POST,
            &a,
            "/api/v1/me/profiles/select",
            Some(json!({"profile_id": kiddo.id, "pin": null})),
        )
        .await;
    assert_eq!(sel.active_profile_id, Some(kiddo.id));
    let r: EffectiveRestrictionsDto = api
        .ok(Method::GET, &a, "/api/v1/me/restrictions", None)
        .await;
    assert_eq!(
        (
            r.max_content_rating.as_deref(),
            r.allow_unrated,
            r.max_bitrate_bps
        ),
        (Some("PG"), false, Some(500_000))
    );

    // Listing / search / home rows / children / collections only show allowed titles.
    let kid_movies: Vec<MediaItemSummaryDto> = api
        .ok(
            Method::GET,
            &a,
            &format!("/api/v1/libraries/{lib_id}/items?kind=movie"),
            None,
        )
        .await;
    assert_eq!(titles(&kid_movies), ["Sunny Hills", "Sunny Hills 2"]);
    let kid_all: Vec<MediaItemSummaryDto> = api
        .ok(
            Method::GET,
            &a,
            &format!("/api/v1/libraries/{lib_id}/items"),
            None,
        )
        .await;
    assert!(
        kid_all
            .iter()
            .all(|i| i.id != night && i.id != series.id && i.id != episode.id),
        "{:?}",
        titles(&kid_all)
    );
    let found: Vec<MediaItemSummaryDto> = api
        .ok(Method::GET, &a, "/api/v1/search?q=night", None)
        .await;
    assert!(found.is_empty(), "search leaked {:?}", titles(&found));
    let found: Vec<MediaItemSummaryDto> =
        api.ok(Method::GET, &a, "/api/v1/search?q=dark", None).await;
    assert!(found.is_empty(), "search leaked {:?}", titles(&found));
    let found: Vec<MediaItemSummaryDto> = api
        .ok(Method::GET, &a, "/api/v1/search?q=sunny", None)
        .await;
    assert_eq!(titles(&found), ["Sunny Hills", "Sunny Hills 2"]);
    let home: WatchHomeResponse = api.ok(Method::GET, &a, "/api/v1/watch/home", None).await;
    assert_eq!(
        titles(&home.recent_movies),
        ["Sunny Hills", "Sunny Hills 2"]
    );
    assert!(home.recent_series.is_empty() && home.pending_count == 0);
    let kid_collections: Vec<(String, i64)> = home
        .collections
        .iter()
        .map(|c| (c.name.clone(), c.item_count))
        .collect();
    assert!(
        kid_collections.contains(&("Alice Picks".to_string(), 1)),
        "{kid_collections:?}"
    );
    let picks_kid: CollectionDetailResponse = api
        .ok(
            Method::GET,
            &a,
            &format!("/api/v1/collections/{}", picks.collection.id),
            None,
        )
        .await;
    assert_eq!(titles(&picks_kid.items), ["Sunny Hills"]);
    let pending: Vec<Value> = api.ok(Method::GET, &a, "/api/v1/pending", None).await;
    assert!(pending.is_empty());

    // Direct access to restricted titles fails on every endpoint.
    for (method, path, body) in [
        (Method::GET, format!("/api/v1/items/{night}"), None),
        (Method::GET, format!("/api/v1/items/{}", series.id), None),
        (Method::GET, format!("/api/v1/items/{}", episode.id), None),
        (
            Method::GET,
            format!("/api/v1/items/{}/children", series.id),
            None,
        ),
        (Method::GET, format!("/api/v1/stream/{night_file}"), None),
        (
            Method::POST,
            "/api/v1/playback/session".to_string(),
            Some(session_req(night, None)),
        ),
        (
            Method::POST,
            "/api/v1/playback/session".to_string(),
            Some(session_req(episode.id, None)),
        ),
        (
            Method::PUT,
            format!("/api/v1/progress/{night}"),
            Some(json!({"position_ms": 1000, "percent_complete": 0.1})),
        ),
        (Method::GET, format!("/api/v1/items/{night}/markers"), None),
        (
            Method::GET,
            format!("/api/v1/items/{night}/annotations"),
            None,
        ),
    ] {
        let st = api.status(method.clone(), &a, &path, body).await;
        assert_eq!(
            st, 404,
            "{method} {path} must be hidden from the kids profile"
        );
    }
    for (method, path, body) in [
        (
            Method::POST,
            "/api/v1/watch-party".to_string(),
            Some(
                json!({"item_id": night, "media_file_id": null, "name": null, "control_mode": "open", "start_position_ms": 0}),
            ),
        ),
        (
            Method::POST,
            "/api/v1/watch-party/join".to_string(),
            Some(json!({"invite_code": invite})),
        ),
    ] {
        let st = api.status(method.clone(), &a, &path, body).await;
        assert_eq!(
            st, 403,
            "{method} {path} must be refused for the kids profile"
        );
    }

    // Allowed titles play, with the profile's bitrate cap forcing a transcode of the 2 Mbps version.
    let lo_session: PlaybackSessionResponse = api
        .ok(
            Method::POST,
            &a,
            "/api/v1/playback/session",
            Some(session_req(sunny, Some(lo))),
        )
        .await;
    assert_eq!(
        format!("{:?}", lo_session.delivery),
        "WorkerStream",
        "{lo_session:?}"
    );
    for (file, expected) in [(lo, 206), (hi, 403)] {
        let response = api
            .http
            .get(format!("{}/api/v1/stream/{file}", api.base))
            .bearer_auth(&a)
            .header("Range", "bytes=0-31")
            .send()
            .await
            .unwrap();
        assert_eq!(response.status().as_u16(), expected);
        if file == lo {
            assert_eq!(response.bytes().await.unwrap().len(), 32);
        }
    }
    assert_eq!(
        api.status(Method::GET, &a, &format!("/api/v1/stream/{hi}"), None)
            .await,
        403
    );
    assert_eq!(
        api.status(Method::GET, &a, &format!("/api/v1/subtitles/{hi}"), None)
            .await,
        404
    );
    let hi_session: PlaybackSessionResponse = api
        .ok(
            Method::POST,
            &a,
            "/api/v1/playback/session",
            Some(session_req(sunny, Some(hi))),
        )
        .await;
    assert_eq!(
        format!("{:?}", hi_session.delivery),
        "WorkerHls",
        "{hi_session:?}"
    );
    assert!(
        hi_session.decision_reason.contains("500 kbps bitrate cap"),
        "{}",
        hi_session.decision_reason
    );
    check_capped_video(&api, &a, &hi_session, 500_000).await;
    for (client, effective) in [(300_000, 300_000), (800_000, 500_000)] {
        let mut request = session_req(sunny, Some(hi));
        request["capabilities"]["max_bitrate_bps"] = json!(client);
        let play: PlaybackSessionResponse = api
            .ok(Method::POST, &a, "/api/v1/playback/session", Some(request))
            .await;
        assert!(play
            .decision_reason
            .contains(&format!("{} kbps bitrate cap", effective / 1000)));
        check_capped_video(&api, &a, &play, effective).await;
    }

    for invalid_limit in [0, -1, 63_999] {
        let mut request = session_req(sunny, Some(hi));
        request["capabilities"]["max_bitrate_bps"] = json!(invalid_limit);
        let response = api
            .call(Method::POST, &a, "/api/v1/playback/session", Some(request))
            .await;
        assert_eq!(
            response.status(),
            400,
            "client cap {invalid_limit}: {}",
            response.text().await.unwrap()
        );
    }

    // Sub-profiles cannot administer the worker, manage profiles, or edit collections.
    assert_eq!(
        api.status(Method::GET, &a, "/api/v1/admin/users", None)
            .await,
        403
    );
    assert_eq!(api.status(Method::POST, &a, "/api/v1/me/profiles", Some(json!({"name": "Sneaky", "avatar": null, "is_kids": false, "max_content_rating": null, "allow_unrated": null, "max_bitrate_bps": null, "pin": null}))).await, 403);
    assert_eq!(api.status(Method::PUT, &a, &format!("/api/v1/me/profiles/{}", kiddo.id), Some(json!({"name": "Kiddo", "avatar": null, "is_kids": false, "max_content_rating": null, "allow_unrated": true, "max_bitrate_bps": null, "pin": null}))).await, 403);
    assert_eq!(
        api.status(
            Method::DELETE,
            &a,
            &format!("/api/v1/collections/{}", picks.collection.id),
            None
        )
        .await,
        403
    );

    // The profile survives token refresh.
    let refreshed: AuthResponse = api
        .http
        .post(format!("{}/api/v1/auth/refresh", api.base))
        .json(&json!({"refresh_token": alice.refresh_token}))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let a = refreshed.access_token.clone();
    let r: EffectiveRestrictionsDto = api
        .ok(Method::GET, &a, "/api/v1/me/restrictions", None)
        .await;
    assert_eq!(r.profile_id, Some(kiddo.id));

    // Leaving the kids profile needs the target's PIN or the account password.
    assert_eq!(
        api.status(
            Method::POST,
            &a,
            "/api/v1/me/profiles/select",
            Some(json!({"profile_id": null, "pin": null}))
        )
        .await,
        403
    );
    assert_eq!(
        api.status(
            Method::POST,
            &a,
            "/api/v1/me/profiles/select",
            Some(json!({"profile_id": null, "pin": null, "password": "wrong"}))
        )
        .await,
        403
    );
    assert_eq!(
        api.status(
            Method::POST,
            &a,
            "/api/v1/me/profiles/select",
            Some(json!({"profile_id": teen.id, "pin": "0000"}))
        )
        .await,
        403
    );
    let sel: ProfileListResponse = api
        .ok(
            Method::POST,
            &a,
            "/api/v1/me/profiles/select",
            Some(json!({"profile_id": teen.id, "pin": "4321"})),
        )
        .await;
    assert_eq!(sel.active_profile_id, Some(teen.id));
    let teen_movies: Vec<MediaItemSummaryDto> = api
        .ok(
            Method::GET,
            &a,
            &format!("/api/v1/libraries/{lib_id}/items?kind=movie"),
            None,
        )
        .await;
    assert_eq!(
        titles(&teen_movies),
        ["Sunny Hills", "Sunny Hills 2"],
        "PG-13 ceiling still hides R"
    );
    let sel: ProfileListResponse = api
        .ok(
            Method::POST,
            &a,
            "/api/v1/me/profiles/select",
            Some(json!({"profile_id": null, "pin": null, "password": PASSWORD})),
        )
        .await;
    assert_eq!(sel.active_profile_id, None);
    let all_movies: Vec<MediaItemSummaryDto> = api
        .ok(
            Method::GET,
            &a,
            &format!("/api/v1/libraries/{lib_id}/items?kind=movie"),
            None,
        )
        .await;
    assert_eq!(
        titles(&all_movies),
        ["Night Terror", "Sunny Hills", "Sunny Hills 2"]
    );
    let ep: MediaItemDetailDto = api
        .ok(
            Method::GET,
            &a,
            &format!("/api/v1/items/{}", episode.id),
            None,
        )
        .await;
    assert_eq!(ep.summary.title, "Pilot");

    // Main profile: switching into a PIN-protected profile without its PIN fails; profiles can be deleted.
    assert_eq!(
        api.status(
            Method::POST,
            &a,
            "/api/v1/me/profiles/select",
            Some(json!({"profile_id": teen.id, "pin": null}))
        )
        .await,
        403
    );
    assert_eq!(
        api.status(
            Method::DELETE,
            &a,
            &format!("/api/v1/me/profiles/{}", teen.id),
            None
        )
        .await,
        204
    );
    let listed: ProfileListResponse = api.ok(Method::GET, &a, "/api/v1/me/profiles", None).await;
    assert_eq!(
        listed
            .profiles
            .iter()
            .map(|p| p.name.as_str())
            .collect::<Vec<_>>(),
        ["Kiddo"]
    );

    handle.shutdown().await;
}
