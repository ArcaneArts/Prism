//! Admin housekeeping: a scan retries files whose processing never finished, a source can be
//! removed with what was filed from it, and a library can be removed with everything in it. Files
//! on disk are never touched.

mod common;

use std::time::Duration;

use common::{write_mp3, write_pdf, Harness};
use prism_core::JobState;
use prism_db::repos::{catalog, fingerprints, storage};
use prism_protocol::{
    JobDto, LibraryDto, MediaItemSummaryDto, ReadHomeResponse, ReidentifyLibraryResponse, SourceDto,
};
use reqwest::{Method, StatusCode};
use serde_json::Value;
use uuid::Uuid;

async fn call(h: &Harness, method: Method, path: &str, token: Option<&str>) -> (StatusCode, Value) {
    let mut req = h.http.request(method, format!("{}{path}", h.base));
    if let Some(t) = token {
        req = req.bearer_auth(t);
    }
    let resp = req.send().await.unwrap();
    let status = resp.status();
    (status, resp.json().await.unwrap_or(Value::Null))
}

async fn wait_until<T, F, Fut>(what: &str, mut check: F) -> T
where
    F: FnMut() -> Fut,
    Fut: std::future::Future<Output = Option<T>>,
{
    let deadline = tokio::time::Instant::now() + Duration::from_secs(60);
    loop {
        if let Some(v) = check().await {
            return v;
        }
        assert!(tokio::time::Instant::now() < deadline, "timed out: {what}");
        tokio::time::sleep(Duration::from_millis(250)).await;
    }
}

async fn items(h: &Harness, kind: &str) -> Vec<MediaItemSummaryDto> {
    h.get(&format!(
        "/api/v1/libraries/{}/items?kind={kind}",
        h.library.id
    ))
    .await
}

fn library_media(root: &std::path::Path) {
    let music = root.join("Music/Downloads");
    let books = root.join("Books");
    std::fs::create_dir_all(&music).unwrap();
    std::fs::create_dir_all(&books).unwrap();
    write_mp3(&music.join("EDRO - Subliminal.mp3"), &[]);
    write_mp3(&music.join("TheFatRat - Fly Away.mp3"), &[]);
    write_pdf(
        &books.join("dune.pdf"),
        &[(20, "Dune")],
        &[("Title", "Dune"), ("Author", "Frank Herbert")],
    );
}

async fn ingest(h: &Harness) {
    h.scan().await;
    wait_until("tracks and book filed", || async {
        let read: ReadHomeResponse = h.get("/api/v1/read/home").await;
        (items(h, "track").await.len() == 2 && read.all_books.len() == 1).then_some(())
    })
    .await;
}

async fn rescan(harness: &Harness) -> JobDto {
    let job: ReidentifyLibraryResponse = serde_json::from_value(
        harness
            .post(
                &format!("/api/v1/admin/libraries/{}/reidentify", harness.library.id),
                serde_json::json!({}),
            )
            .await,
    )
    .unwrap();
    wait_until("rescan result", || async {
        let jobs: Vec<JobDto> = harness.get("/api/v1/admin/jobs").await;
        jobs.into_iter().find(|row| {
            row.id == job.job_id && matches!(row.state, JobState::Succeeded | JobState::Failed)
        })
    })
    .await
}

#[tokio::test]
async fn rescan_preserves_review_and_processing_state_until_the_file_returns() {
    let disk = tempfile::tempdir().unwrap();
    let folder = disk.path().join("mounted");
    let detached = disk.path().join("detached");
    library_media(&folder);
    let harness = Harness::start(&folder, None).await;
    ingest(&harness).await;
    let pool = harness.worker.state.db.pool().clone();
    let object: Uuid = sqlx::query_scalar(
        "SELECT id FROM source_objects WHERE filename = 'EDRO - Subliminal.mp3'",
    )
    .fetch_one(&pool)
    .await
    .unwrap();
    let suggestion = fingerprints::upsert_suggestion(
        &pool,
        object,
        "test",
        "track-1",
        "track",
        "Review me",
        None,
        0.7,
        &serde_json::json!({}),
    )
    .await
    .unwrap();
    let snapshot = || async {
        sqlx::query_as::<_, (String, bool)>(
            "SELECT processing_state, EXISTS (SELECT 1 FROM identify_suggestions WHERE id = $2)
             FROM source_objects WHERE id = $1",
        )
        .bind(object)
        .bind(suggestion.id)
        .fetch_one(&pool)
        .await
        .unwrap()
    };
    let before = snapshot().await;
    std::fs::rename(&folder, &detached).unwrap();
    let offline = rescan(&harness).await;
    let disconnected = snapshot().await;
    std::fs::create_dir(&folder).unwrap();
    let empty = rescan(&harness).await;
    let unmounted = snapshot().await;
    let read = prism_worker_lib::identifier::reidentify_object(&harness.worker.state, object).await;
    let vanished = snapshot().await;
    std::fs::remove_dir(&folder).unwrap();
    std::fs::rename(&detached, &folder).unwrap();
    let reconnected = rescan(&harness).await;
    let restored = snapshot().await;
    harness.worker.shutdown().await;

    assert_eq!(before, ("ready".to_string(), true));
    assert_eq!(disconnected, before, "failed listing changed the catalog");
    assert_eq!(unmounted, before, "empty mount changed the catalog");
    assert!(matches!(read, Err(prism_core::PrismError::Storage(_))));
    assert_eq!(vanished, before, "failed file read changed the catalog");
    assert_eq!(offline.state, JobState::Failed);
    assert_eq!(offline.attempts, 1);
    assert!(offline.error_message.unwrap().contains("0 of 1"));
    assert_eq!(empty.state, JobState::Succeeded);
    assert_eq!(reconnected.state, JobState::Succeeded);
    assert_eq!(restored, ("ready".to_string(), false));
}

#[tokio::test]
async fn rescan_keeps_reviews_and_tags_when_an_encrypted_file_cannot_be_read() {
    let Ok(endpoint) = std::env::var("PRISM_TEST_MINIO_ENDPOINT") else {
        eprintln!("PRISM_TEST_MINIO_ENDPOINT unset: skipping the encrypted read recovery test");
        return;
    };
    let media = tempfile::tempdir().unwrap();
    let track = media.path().join("local.mp3");
    write_mp3(&track, &[("artist", "Solar Winds"), ("title", "Outbound")]);
    let harness = Harness::start(media.path(), None).await;
    let source = common::encrypted_minio_source(&harness, &endpoint, "prism-read", "private").await;
    let fixtures = tempfile::tempdir().unwrap();
    let remote = fixtures.path().join("04.mp3");
    write_mp3(&remote, &[("artist", "Solar Winds"), ("title", "Inbound")]);
    let original = std::fs::read(&remote).unwrap();
    common::upload_encrypted(&harness, &source["id"], "04.mp3", &original).await;
    let state = &harness.worker.state;
    let pool = state.db.pool();
    let ids: Vec<Uuid> = wait_until("two ready songs", || async {
        let ids = sqlx::query_scalar(
            "SELECT id FROM source_objects WHERE processing_state = 'ready' ORDER BY filename",
        )
        .fetch_all(pool)
        .await
        .unwrap();
        (ids.len() == 2).then_some(ids)
    })
    .await;
    for object in &ids {
        fingerprints::upsert_suggestion(
            pool,
            *object,
            "test",
            "track-1",
            "track",
            "Review me",
            None,
            0.7,
            &serde_json::json!({}),
        )
        .await
        .unwrap();
    }
    #[derive(sqlx::FromRow, Debug, PartialEq)]
    struct Snapshot {
        file_id: Uuid,
        item_id: Uuid,
        title: String,
        processing_state: String,
        content_fingerprint: String,
        media_hashes: Value,
        review_id: Option<Uuid>,
    }

    let object = ids[0];
    let snapshot = || async {
        sqlx::query_as::<_, Snapshot>(
            "SELECT mf.id AS file_id, mi.id AS item_id, mi.title, so.processing_state,
                    so.content_fingerprint, so.media_hashes, review.id AS review_id
             FROM source_objects so JOIN media_files mf ON mf.source_object_id = so.id
             JOIN media_items mi ON mi.id = mf.item_id
             LEFT JOIN identify_suggestions review ON review.source_object_id = so.id
               AND review.provider = 'test' WHERE so.id = $1",
        )
        .bind(object)
        .fetch_one(pool)
        .await
        .unwrap()
    };
    let mut before = snapshot().await;
    let key = catalog::get_file_encryption_key(pool, object)
        .await
        .unwrap()
        .unwrap();
    let set_salt = |salt: Vec<u8>| async move {
        sqlx::query("UPDATE file_encryption_keys SET file_salt = $2 WHERE source_object_id = $1")
            .bind(object)
            .bind(salt)
            .execute(pool)
            .await
            .unwrap();
    };
    let mut wrong_salt = key.file_salt.clone();
    wrong_salt[0] ^= 1;
    set_salt(wrong_salt).await;
    let partial = rescan(&harness).await;
    let unavailable = snapshot().await;
    let scratch = state.config.data_dir.join("tmp/analysis");
    let left = std::fs::read_dir(scratch).unwrap().count();
    let healthy_reviews = fingerprints::list_suggestions(pool, ids[1]).await.unwrap();
    set_salt(key.file_salt).await;
    let recovered = rescan(&harness).await;
    let restored = snapshot().await;
    let file = catalog::get_media_file_for_source_object(pool, object)
        .await
        .unwrap()
        .unwrap();
    let source = storage::get_source(pool, file.source_id)
        .await
        .unwrap()
        .unwrap();
    let driver = state.resolve_source_driver(&source).await.unwrap();
    let bytes = prism_worker_lib::analysis::read_file_range(
        state,
        &file,
        &driver,
        0..original.len() as u64,
    )
    .await
    .unwrap();
    harness.worker.shutdown().await;

    assert_eq!(before.title, "Inbound");
    assert_eq!(before.processing_state, "ready");
    assert!(before.review_id.is_some());
    assert_eq!(left, 0, "failed read left a scratch file");
    assert_eq!(unavailable, before, "failed read changed the catalog");
    assert!(healthy_reviews.is_empty());
    assert_eq!(partial.state, JobState::Failed);
    assert_eq!(partial.attempts, 1);
    assert!(partial.error_message.unwrap().contains("1 of 2 files"));
    assert_eq!(recovered.state, JobState::Succeeded);
    before.review_id = None;
    assert_eq!(restored, before);
    assert_eq!(bytes.as_ref(), original);
}

#[tokio::test]
async fn scan_retries_files_that_never_finished_processing() {
    let media = tempfile::tempdir().unwrap();
    library_media(media.path());
    let h = Harness::start(media.path(), None).await;
    ingest(&h).await;
    let pool = h.worker.state.db.pool().clone();

    // A file whose processing failed (or was cut off) stays unfinished until something retries it.
    let failed: uuid::Uuid = sqlx::query_scalar(
        "UPDATE source_objects SET processing_state = 'failed'
         WHERE filename = 'EDRO - Subliminal.mp3' RETURNING id",
    )
    .fetch_one(&pool)
    .await
    .unwrap();

    h.scan().await;
    wait_until("the failed file processed again", || async {
        let state: String =
            sqlx::query_scalar("SELECT processing_state FROM source_objects WHERE id = $1")
                .bind(failed)
                .fetch_one(&pool)
                .await
                .unwrap();
        (state == "ready").then_some(())
    })
    .await;
    h.worker.shutdown().await;
}

#[tokio::test]
async fn removing_a_source_takes_what_was_filed_from_it_and_leaves_the_files() {
    let media = tempfile::tempdir().unwrap();
    library_media(media.path());
    let h = Harness::start(media.path(), None).await;
    ingest(&h).await;
    assert_eq!(items(&h, "album").await.len(), 2, "two singles");

    let path = format!("/api/v1/admin/sources/{}", h.source.id);
    let (status, _) = call(&h, Method::DELETE, &path, None).await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);

    let (status, removed) = call(&h, Method::DELETE, &path, Some(&h.token)).await;
    assert_eq!(status, StatusCode::OK, "{removed}");
    assert_eq!(removed["files"], 3, "{removed}");
    assert_eq!(
        removed["items"], 5,
        "two tracks, their two singles and the book: {removed}"
    );

    for kind in ["track", "album", "ebook"] {
        assert!(items(&h, kind).await.is_empty(), "{kind} left behind");
    }
    let sources: Vec<SourceDto> = h.get("/api/v1/admin/sources").await;
    assert!(sources.is_empty());
    let libraries: Vec<LibraryDto> = h.get("/api/v1/libraries").await;
    assert_eq!(libraries.len(), 1, "the library stays");
    assert!(libraries[0].sources.is_empty());
    assert!(media
        .path()
        .join("Music/Downloads/EDRO - Subliminal.mp3")
        .exists());
    assert!(media.path().join("Books/dune.pdf").exists());

    let (status, _) = call(&h, Method::DELETE, &path, Some(&h.token)).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    h.worker.shutdown().await;
}

#[tokio::test]
async fn removing_a_library_takes_everything_in_it_and_keeps_its_source() {
    let media = tempfile::tempdir().unwrap();
    library_media(media.path());
    let h = Harness::start(media.path(), None).await;
    ingest(&h).await;

    let path = format!("/api/v1/admin/libraries/{}", h.library.id);
    let (status, removed) = call(&h, Method::DELETE, &path, Some(&h.token)).await;
    assert_eq!(status, StatusCode::OK, "{removed}");
    assert_eq!(removed["items"], 5, "{removed}");

    let libraries: Vec<LibraryDto> = h.get("/api/v1/libraries").await;
    assert!(libraries.is_empty());
    let read: ReadHomeResponse = h.get("/api/v1/read/home").await;
    assert!(read.all_books.is_empty());
    let sources: Vec<SourceDto> = h.get("/api/v1/admin/sources").await;
    assert_eq!(sources.len(), 1, "the source stays");
    assert!(media.path().join("Books/dune.pdf").exists());

    let (status, _) = call(&h, Method::DELETE, &path, Some(&h.token)).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    h.worker.shutdown().await;
}

#[tokio::test]
async fn rescan_unfiles_show_extras_an_older_run_filed_as_movies() {
    let media = tempfile::tempdir().unwrap();
    let extras = media.path().join("TV Shows/Trueblood/Featurettes/Season 3");
    std::fs::create_dir_all(&extras).unwrap();
    std::fs::write(extras.join("Fairies.mkv"), vec![7u8; 4096]).unwrap();
    let h = Harness::start(media.path(), None).await;
    h.scan().await;
    let pool = h.worker.state.db.pool().clone();

    // An extra is never matched, and reads as its name without the extension.
    let item: uuid::Uuid = wait_until("the extra processed", || async {
        sqlx::query_scalar(
            "SELECT i.id FROM media_items i JOIN media_files mf ON mf.item_id = i.id
             JOIN source_objects so ON so.id = mf.source_object_id
             WHERE so.processing_state = 'uncategorized' AND i.title = 'Fairies'",
        )
        .fetch_optional(&pool)
        .await
        .unwrap()
    })
    .await;

    // What an older build did to it: an unrelated film.
    sqlx::query(
        "UPDATE media_items SET item_kind = 'movie', client_tab = 'watch',
                identification_state = 'matched', title = 'Bad Fairies', year = 2027,
                external_ids = '{\"tmdb\": \"1138528\"}'::jsonb
         WHERE id = $1",
    )
    .bind(item)
    .execute(&pool)
    .await
    .unwrap();
    sqlx::query("INSERT INTO movie_details (item_id) VALUES ($1)")
        .bind(item)
        .execute(&pool)
        .await
        .unwrap();

    assert_eq!(rescan(&h).await.state, JobState::Succeeded);

    let (kind, state, title, ids, year): (String, String, String, Value, Option<i32>) =
        sqlx::query_as(
            "SELECT item_kind, identification_state, title, external_ids, year
             FROM media_items WHERE id = $1",
        )
        .bind(item)
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(
        (kind.as_str(), state.as_str(), title.as_str()),
        ("unclassified_video", "uncategorized", "Fairies")
    );
    assert_eq!(ids, serde_json::json!({}));
    assert_eq!(year, None);
    let details: bool =
        sqlx::query_scalar("SELECT EXISTS (SELECT 1 FROM movie_details WHERE item_id = $1)")
            .bind(item)
            .fetch_one(&pool)
            .await
            .unwrap();
    assert!(!details);
    h.worker.shutdown().await;
}
