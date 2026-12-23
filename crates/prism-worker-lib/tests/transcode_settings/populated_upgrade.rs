//! Put a populated Phase 5 database through two normal worker starts.
//! Only the worker may migrate it beyond 0012.
use std::borrow::Cow;
use std::path::Path;

use prism_core::{Platform, WorkerRuntimeConfig};
use prism_crypto::{hash_password, KeyWrapper, WorkerIdentity};
use prism_db::embedded::EmbeddedPostgres;
use prism_db::repos::{profiles::ProfileScope, sessions};
use prism_protocol::AuthResponse;
use prism_worker_lib::PrismWorkerHandle;
use reqwest::{Client, StatusCode};
use serde_json::{json, Value};
use sqlx::{migrate::Migrator, PgPool};
use uuid::Uuid;

use super::{common, verify_hls, write_movie, SETTINGS};

static ALL: Migrator = sqlx::migrate!("../prism-db/migrations");

#[derive(sqlx::FromRow)]
struct Catalog {
    worker_id: String,
    reader: Uuid,
    kids: Uuid,
    movie: Uuid,
    file: Uuid,
    shelf: Uuid,
    book: Uuid,
    private_book: Uuid,
}

async fn seed(url: &str, data: &Path, media: &Path, size: i64) -> (Catalog, String) {
    let pool = PgPool::connect(url).await.unwrap();
    Migrator {
        migrations: Cow::Owned(ALL.iter().filter(|m| m.version <= 12).cloned().collect()),
        ..Migrator::DEFAULT
    }
    .run(&pool)
    .await
    .unwrap();

    let keys = KeyWrapper::load_or_create(data, None).unwrap();
    let identity = WorkerIdentity::generate();
    prism_db::repos::worker::init_worker_config(
        &pool,
        identity.worker_id(),
        "Phase Five",
        &identity.public_key_bytes(),
        &keys.wrap(&identity.secret_key_bytes()).unwrap(),
    )
    .await
    .unwrap();
    sqlx::query(
        "INSERT INTO users (id, username, display_name, password_hash, is_owner, is_admin)
                 VALUES (gen_random_uuid(), 'owner', 'Owner', $1, TRUE, TRUE),
                        (gen_random_uuid(), 'reader', 'Reader', $1, FALSE, FALSE)",
    )
    .bind(hash_password("test-passphrase").unwrap())
    .execute(&pool)
    .await
    .unwrap();
    sqlx::query("INSERT INTO sources (id, name, driver_kind, root_path_or_prefix, canonical_locator, access_mode, watch_enabled)
                 VALUES (gen_random_uuid(), 'Movies', 'local_fs', $1, $1, 'read_only', FALSE)")
        .bind(media.to_str().unwrap()).execute(&pool).await.unwrap();
    sqlx::query("INSERT INTO source_objects (id, source_id, relative_path, storage_key, filename, size_bytes, detected_kind, processing_state)
                 SELECT gen_random_uuid(), id, 'film.mp4', 'film.mp4', 'film.mp4', $1, 'video', 'ready' FROM sources")
        .bind(size).execute(&pool).await.unwrap();
    sqlx::raw_sql(include_str!("phase5.sql"))
        .execute(&pool)
        .await
        .unwrap();
    let ids: Catalog = sqlx::query_as(
        "SELECT worker_id, p.user_id AS reader, p.id AS kids, f.item_id AS movie, f.id AS file,
                i.bookshelf_id AS shelf, i.item_id AS book, m.id AS private_book
         FROM worker_config, user_profiles p, media_files f, bookshelf_items i, media_items m
         WHERE m.title = 'Private'",
    )
    .fetch_one(&pool)
    .await
    .unwrap();
    let tablet = sessions::create_session(
        &pool,
        ProfileScope::new(ids.reader, Some(ids.kids)),
        "tablet",
        "Tablet",
        Platform::Web,
        None,
        30,
    )
    .await
    .unwrap();
    pool.close().await;
    (ids, tablet.refresh_token)
}

async fn login(http: &Client, base: &str, username: &str, device: &str) -> AuthResponse {
    http.post(format!("{base}/api/v1/auth/login"))
        .json(
            &json!({"username":username, "password":"test-passphrase", "device_id":device,
                      "device_name":device, "platform":"web"}),
        )
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json()
        .await
        .unwrap()
}

async fn upgrade(database_url: Option<String>) {
    let data = tempfile::tempdir().unwrap();
    let media = tempfile::tempdir().unwrap();
    let path = media.path().join("film.mp4");
    write_movie(&path);
    let original = std::fs::read(&path).unwrap();
    let (pg, url) = match &database_url {
        Some(url) => (None, url.clone()),
        None => {
            let (pg, url) = EmbeddedPostgres::start(data.path()).await.unwrap();
            (Some(pg), url)
        }
    };
    let (ids, tablet_refresh) = seed(&url, data.path(), media.path(), original.len() as i64).await;
    drop(pg);
    let config = WorkerRuntimeConfig {
        data_dir: data.path().into(),
        database_url,
        bind_addr: "127.0.0.1:0".parse().unwrap(),
        ..common::Harness::provider_config(None)
    };
    let http = Client::new();
    let running = PrismWorkerHandle::start(config.clone(), None)
        .await
        .unwrap();
    let base = format!("http://{}", running.local_addr);
    let owner = login(&http, &base, "owner", "desktop").await;
    assert!(owner.user.is_owner && owner.user.is_admin);
    let reader = login(&http, &base, "reader", "phone").await;
    assert_eq!(reader.user.id, ids.reader);
    assert!(!reader.user.is_owner && !reader.user.is_admin);
    // An already signed-in tablet must never return to the unrestricted profile.
    let child: AuthResponse = http
        .post(format!("{base}/api/v1/auth/refresh"))
        .json(&json!({"refresh_token":tablet_refresh}))
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(child.user.id, ids.reader);
    let clients = Clients {
        http,
        owner,
        reader,
        child,
    };
    clients.verify(&running, &ids, &original, 3000).await;
    let base = format!("{base}/api/v1");
    let progress = |ms, time| {
        clients
            .http
            .put(format!("{base}/progress/{}", ids.movie))
            .bearer_auth(&clients.reader.access_token)
            .json(&json!({"position_ms":ms, "percent_complete":0.5,
                          "expected_profile_key":ids.reader, "client_updated_at":time}))
    };
    let stale: Value = progress(0, Some("2025-01-01T00:00:00Z"))
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(stale["stale"], true);
    assert_eq!(stale["position_ms"], 3000);
    progress(6000, None)
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap();
    running.shutdown().await;

    // Keep all three access tokens and read the new progress through the restarted worker.
    let restarted = PrismWorkerHandle::start(config, None).await.unwrap();
    clients.verify(&restarted, &ids, &original, 6000).await;
    restarted.shutdown().await;
    assert_eq!(std::fs::read(path).unwrap(), original);
}

struct Clients {
    http: Client,
    owner: AuthResponse,
    reader: AuthResponse,
    child: AuthResponse,
}

impl Clients {
    async fn verify(
        &self,
        running: &PrismWorkerHandle,
        ids: &Catalog,
        original: &[u8],
        position: i64,
    ) {
        let Self {
            http,
            owner,
            reader,
            child,
        } = self;
        let movie = format!("items/{}", ids.movie);
        let stream = format!("stream/{}", ids.file);
        let private = format!("items/{}", ids.private_book);
        let notes = format!("items/{}/annotations", ids.book);
        let shelf = format!("bookshelves/{}", ids.shelf);
        assert_eq!(running.state.identity.worker_id(), ids.worker_id);
        let root = format!("http://{}", running.local_addr);
        let base = format!("{root}/api/v1");
        let get = async |user: &AuthResponse, path: &str| {
            common::get::<Value>(http, format!("{base}/{path}"), &user.access_token).await
        };
        let info = get(owner, "info").await;
        assert_eq!(info["worker_id"], ids.worker_id);
        assert_eq!(info["display_name"], "Phase Five");
        assert_eq!(info["initialized"], true);
        let item = get(reader, &movie).await;
        assert_eq!(item["summary"]["title"], "My cut");
        assert_eq!(item["metadata_locked"], true);
        assert_eq!(item["files"][0]["id"], json!(ids.file));
        assert_eq!(item["summary"]["progress"]["position_ms"], position);
        let rating = get(reader, &format!("{movie}/rating")).await;
        assert_eq!(rating["rating"], 4);
        assert_eq!(rating["favorite"], true);
        let prefs = get(reader, &format!("{movie}/prefs")).await;
        assert_eq!(prefs["playback_rate"], 1.5);
        assert_eq!(prefs["skip_silence"], true);
        assert_eq!(get(reader, &shelf).await["items"][0]["id"], json!(ids.book));
        assert_eq!(get(child, "bookshelves").await, json!([]));
        for (user, text) in [(reader, "Main note"), (child, "Kids note")] {
            let list = get(user, &notes).await;
            let annotations = list["annotations"].as_array().unwrap();
            assert_eq!(annotations.len(), 1);
            assert_eq!(annotations[0]["note_markdown"], text);
        }
        assert_eq!(
            get(owner, &private).await["summary"]["id"],
            json!(ids.private_book)
        );
        for (user, path, status) in [
            (reader, &private, StatusCode::FORBIDDEN),
            (child, &shelf, StatusCode::NOT_FOUND),
            (child, &movie, StatusCode::NOT_FOUND),
            (child, &stream, StatusCode::NOT_FOUND),
        ] {
            let response = http
                .get(format!("{base}/{path}"))
                .bearer_auth(&user.access_token)
                .send()
                .await
                .unwrap();
            assert_eq!(response.status(), status, "{path}");
        }
        let range = http
            .get(format!("{base}/{stream}"))
            .bearer_auth(&reader.access_token)
            .header("Range", "bytes=101-4196")
            .send()
            .await
            .unwrap();
        assert_eq!(range.status(), StatusCode::PARTIAL_CONTENT);
        assert_eq!(range.bytes().await.unwrap(), &original[101..4197]);

        let settings =
            common::get::<Value>(http, format!("{root}{SETTINGS}"), &owner.access_token).await;
        assert_eq!(settings["max_concurrent_transcodes"], 1);
        assert_eq!(settings["temp_cache_max_mb"], 256);
        assert_eq!(settings["idle_timeout_minutes"], 15);
        let play = http.post(format!("{base}/playback/session")).bearer_auth(&reader.access_token)
            .json(&json!({"item_id":ids.movie, "capabilities":{"containers":["mp4"],
                "video_codecs":["h264"],"audio_codecs":["aac"],"supports_s3_direct_decrypt":false}}));
        let result = verify_hls(http, &root, &reader.access_token, play, 3).await;
        assert!(result["decision_reason"]
            .as_str()
            .unwrap()
            .contains("software (libx264)"));
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn managed() {
    upgrade(None).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "requires a dedicated, empty Docker database from Phase 7"]
async fn external() {
    upgrade(Some(
        std::env::var("PRISM_TEST_UPGRADE_DATABASE_URL").unwrap(),
    ))
    .await;
}
