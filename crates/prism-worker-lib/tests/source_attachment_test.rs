mod common;

use std::process::Command;
use std::sync::atomic::Ordering;
use std::time::Duration;

use common::{probe_counts, wait_for_probes, Harness};
use prism_core::{DeliveryMode, RelPath};
use prism_db::repos::storage;
use prism_protocol::{
    CastLinkResponse, MediaItemDetailDto, OfflinePlanResponse, PlaybackSessionResponse,
};
use prism_worker_lib::identifier::apply_identification_to_item;
use reqwest::{StatusCode, Url};
use serde_json::{json, Value};
use tokio::time::{sleep, timeout};
use uuid::Uuid;

const PLAN: &str = "/api/v1/offline/plan?device_id=tablet";
const SUBTITLE: &str = "WEBVTT\n\n00:00.000 --> 00:00.900\nIn orbit.\n";

async fn movie(worker: &Harness, library: Uuid) -> (Uuid, Uuid) {
    timeout(Duration::from_secs(30), async {
        loop {
            let rows: Vec<(Uuid, Uuid)> = sqlx::query_as(
                "SELECT mi.id, mf.id FROM media_items mi JOIN media_files mf ON mf.item_id = mi.id
                 WHERE mi.library_id = $1 AND mi.item_kind = 'movie' AND mf.role = 'primary'
                   AND mf.video_codec = 'h264'",
            )
            .bind(library)
            .fetch_all(worker.worker.state.db.pool())
            .await
            .unwrap();
            if !rows.is_empty() {
                assert_eq!(rows.len(), 1);
                return rows[0];
            }
            sleep(Duration::from_millis(50)).await;
        }
    })
    .await
    .expect("the shared movie was not filed")
}

async fn plan_movies(worker: &Harness, items: [Uuid; 2]) {
    let playlist = worker
        .post(
            "/api/v1/playlists",
            json!({"name":"Travel", "kind":"manual"}),
        )
        .await;
    let target = playlist["playlist"]["id"].as_str().unwrap();
    worker
        .post(
            &format!("/api/v1/playlists/{target}/items"),
            json!({"item_ids":items}),
        )
        .await;
    worker
        .put(
            "/api/v1/offline/devices/tablet",
            json!({"device_name":"Tablet", "platform":"desktop"}),
        )
        .await;
    worker
        .post(
            "/api/v1/offline/devices/tablet/rules",
            json!({"kind":"playlist", "target_id":target, "item_count":2}),
        )
        .await;
}

async fn open(worker: &Harness, item: Uuid, container: &str) -> PlaybackSessionResponse {
    serde_json::from_value(
        worker
            .post(
                "/api/v1/playback/session",
                json!({
                    "item_id":item, "capabilities":{"video_codecs":["h264"], "audio_codecs":["aac"],
                    "containers":[container], "supports_s3_direct_decrypt":false}
                }),
            )
            .await,
    )
    .unwrap()
}

async fn range(worker: &Harness, path: &str) -> (StatusCode, Vec<u8>) {
    let response = worker
        .http
        .get(format!("{}{path}", worker.base))
        .bearer_auth(&worker.token)
        .header("Range", "bytes=4-67")
        .send()
        .await
        .unwrap();
    (response.status(), response.bytes().await.unwrap().to_vec())
}

async fn assert_assets(
    worker: &Harness,
    playlist: &str,
    subtitle: &str,
    cast: bool,
    expected: StatusCode,
) {
    let base = Url::parse(&worker.base).unwrap();
    let manifest = base.join(playlist).unwrap();
    assert!(manifest.path().ends_with("/index.m3u8"));
    for (asset, url) in [
        ("playlist", manifest.clone()),
        ("init", manifest.join("init.mp4").unwrap()),
        ("segment", manifest.join("seg_00000.m4s").unwrap()),
        ("subtitle", base.join(subtitle).unwrap()),
    ] {
        let request = worker.http.get(url);
        let request = if cast {
            request
        } else {
            request.bearer_auth(&worker.token)
        };
        let response = request
            .send()
            .await
            .map_err(reqwest::Error::without_url)
            .unwrap();
        assert_eq!(response.status(), expected, "{asset}, cast={cast}");
        if expected == StatusCode::OK {
            let data = response
                .bytes()
                .await
                .map_err(reqwest::Error::without_url)
                .unwrap();
            assert!(!data.is_empty());
            if asset == "subtitle" {
                assert_eq!(data, SUBTITLE);
            }
        }
    }
}

async fn share_source(worker: &Harness, name: &str) -> Uuid {
    let other = worker
        .post(
            "/api/v1/admin/libraries",
            json!({
                "name":name, "content_type":"mixed", "sources":worker.library.sources
            }),
        )
        .await;
    serde_json::from_value(other["id"].clone()).unwrap()
}

fn write_movie(path: &std::path::Path) -> Vec<u8> {
    write_clip(
        path,
        "160x90",
        3,
        &["-f", "lavfi", "-i", "sine=duration=3", "-c:a", "aac"],
    )
}

fn write_clip(path: &std::path::Path, size: &str, seconds: u32, options: &[&str]) -> Vec<u8> {
    let fixture = tempfile::tempdir().unwrap();
    let source = fixture.path().join("movie.mkv");
    assert!(Command::new("ffmpeg")
        .args([
            "-nostdin",
            "-v",
            "error",
            "-f",
            "lavfi",
            "-i",
            &format!("testsrc2=size={size}:rate=24:duration={seconds}"),
        ])
        .args(options)
        .args(["-c:v", "libx264"])
        .arg(&source)
        .status()
        .unwrap()
        .success());
    let original = std::fs::read(&source).unwrap();
    std::fs::rename(source, path).unwrap();
    original
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn late_attachment_recovers_after_linking_before_the_probe_was_queued() {
    let media = tempfile::tempdir().unwrap();
    let path = media.path().join("Orbit Run (2024).mkv");
    let original = write_movie(&path);
    std::fs::copy(&path, media.path().join("sample.mkv")).unwrap();
    let worker = Harness::start(media.path(), None).await;
    worker.scan().await;
    wait_for_probes(&worker, 2).await;
    let (first, file) = movie(&worker, worker.library.id).await;
    let state = &worker.worker.state;
    let pool = state.db.pool();
    sqlx::query("UPDATE media_items SET title = 'My edit', metadata_locked = TRUE WHERE id = $1")
        .bind(first)
        .execute(pool)
        .await
        .unwrap();

    state.jobs_paused.store(true, Ordering::Relaxed);
    let other = share_source(&worker, "Other").await;
    worker.scan().await;
    worker.scan().await;
    let pending: Vec<prism_protocol::PendingObjectDto> = worker.get("/api/v1/pending").await;
    let samples: Vec<_> = pending
        .iter()
        .filter(|entry| entry.filename == "sample.mkv")
        .map(|entry| entry.library_id)
        .collect();
    assert_eq!(samples, [Some(other)]);
    // The same source is still attached to both libraries. Home badges must
    // match the queue and respect the selected library.
    for tab in ["watch", "listen", "read"] {
        let home: Value = worker.get(&format!("/api/v1/{tab}/home")).await;
        assert_eq!(home["pending_count"], pending.len());
    }
    for library in [worker.library.id, other] {
        let home: Value = worker
            .get(&format!("/api/v1/watch/home?library_id={library}"))
            .await;
        let expected = pending
            .iter()
            .filter(|p| p.library_id == Some(library))
            .count();
        assert_eq!(home["pending_count"], expected);
    }
    let second = pending
        .iter()
        .find(|entry| entry.library_id == Some(other) && entry.filename == "Orbit Run (2024).mkv")
        .and_then(|entry| entry.item_id)
        .expect("the new library must have a playable item immediately");
    assert_ne!(first, second);
    let queued =
        sqlx::query("DELETE FROM jobs WHERE job_type = 'probe_object' AND state = 'queued'")
            .execute(pool)
            .await
            .unwrap()
            .rows_affected();
    worker.scan().await;
    worker.scan().await;
    let recovered = probe_counts(&worker).await;
    assert_eq!(queued, 2);
    assert_eq!(recovered, (2, 2));

    state.jobs_paused.store(false, Ordering::Relaxed);
    wait_for_probes(&worker, 4).await;
    state.jobs_paused.store(true, Ordering::Relaxed);
    worker.scan().await;
    let probes: Vec<(String, String, i64)> = sqlx::query_as(
        "SELECT so.filename, j.state, count(*) FROM jobs j
         JOIN source_objects so ON j.payload->>'source_object_id' = so.id::text
         WHERE j.job_type = 'probe_object' GROUP BY so.filename, j.state ORDER BY 1, 2",
    )
    .fetch_all(pool)
    .await
    .unwrap();
    assert_eq!(
        probes,
        [
            ("Orbit Run (2024).mkv".into(), "succeeded".into(), 2),
            ("sample.mkv".into(), "succeeded".into(), 2),
        ]
    );
    assert_eq!(probe_counts(&worker).await, (4, 0));
    state.jobs_paused.store(false, Ordering::Relaxed);
    let (identified, sibling) = movie(&worker, other).await;
    assert_eq!(identified, second);
    assert_ne!(file, sibling);
    assert_eq!(movie(&worker, worker.library.id).await, (first, file));
    let title: String = sqlx::query_scalar("SELECT title FROM media_items WHERE id = $1")
        .bind(first)
        .fetch_one(pool)
        .await
        .unwrap();
    assert_eq!(title, "My edit");
    let playback = open(&worker, second, "mkv").await;
    assert_eq!(playback.media_file_id, sibling);
    assert_eq!(
        range(&worker, &playback.stream_url).await,
        (StatusCode::PARTIAL_CONTENT, original[4..68].to_vec())
    );
    assert_eq!(std::fs::read(path).unwrap(), original);
    worker.worker.shutdown().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn sample_exclusion_survives_rescans_but_not_replacement_or_explicit_nfo() {
    let media = tempfile::tempdir().unwrap();
    let sample = media.path().join("sample.mkv");
    let original = write_movie(&sample);
    let worker = Harness::start(media.path(), None).await;
    let state = &worker.worker.state;
    worker.scan().await;
    wait_for_probes(&worker, 1).await;
    let nfo = sample.with_extension("nfo");
    std::fs::write(&nfo, "<movie><title>Unconfirmed</title></movie>").unwrap();
    state.jobs_paused.store(true, Ordering::Relaxed);
    worker.scan().await;
    worker.scan().await;
    assert_eq!(probe_counts(&worker).await, (1, 0));
    let pending: Vec<prism_protocol::PendingObjectDto> = worker.get("/api/v1/pending").await;
    assert!(pending.is_empty(), "{pending:?}");
    assert_eq!(std::fs::read(&sample).unwrap(), original);

    let replacement = write_clip(&sample, "240x136", 4, &[]);
    worker.scan().await;
    worker.scan().await;
    assert_eq!(probe_counts(&worker).await, (1, 1));
    state.jobs_paused.store(false, Ordering::Relaxed);
    wait_for_probes(&worker, 2).await;
    worker.scan().await;
    assert_eq!(probe_counts(&worker).await, (2, 0));

    std::fs::write(
        &nfo,
        "<movie><title>Field Sample</title><tmdbid>1111</tmdbid></movie>",
    )
    .unwrap();
    worker.scan().await;
    wait_for_probes(&worker, 3).await;
    let (item, file) = movie(&worker, worker.library.id).await;
    let detail: MediaItemDetailDto = worker.get(&format!("/api/v1/items/{item}")).await;
    assert_eq!(detail.summary.title, "Field Sample");
    assert_eq!(detail.external_ids["tmdb"], "1111");
    worker.scan().await;
    assert_eq!(movie(&worker, worker.library.id).await, (item, file));
    assert_eq!(probe_counts(&worker).await, (3, 0));
    assert_eq!(std::fs::read(sample).unwrap(), replacement);
    worker.worker.shutdown().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn excluding_a_shared_sample_preserves_the_other_librarys_locked_item() {
    let media = tempfile::tempdir().unwrap();
    let worker = Harness::start(media.path(), None).await;
    let state = &worker.worker.state;
    state.jobs_paused.store(true, Ordering::Relaxed);
    let original = write_movie(&media.path().join("sample.mkv"));
    let other = share_source(&worker, "Automatic").await;
    worker.scan().await;
    let locked: Uuid = sqlx::query_scalar(
        "UPDATE media_items SET metadata_locked = TRUE, title = 'Keep me'
         WHERE library_id = $1 RETURNING id",
    )
    .bind(worker.library.id)
    .fetch_one(state.db.pool())
    .await
    .unwrap();
    state.jobs_paused.store(false, Ordering::Relaxed);
    wait_for_probes(&worker, 1).await;
    state.jobs_paused.store(true, Ordering::Relaxed);
    worker.scan().await;
    assert_eq!(probe_counts(&worker).await, (1, 0));
    let excluded: Vec<Uuid> =
        sqlx::query_scalar("SELECT library_id FROM release_sample_exclusions")
            .fetch_all(state.db.pool())
            .await
            .unwrap();
    assert_eq!(excluded, [other]);
    let detail: MediaItemDetailDto = worker.get(&format!("/api/v1/items/{locked}")).await;
    assert_eq!(detail.summary.title, "Keep me");
    let playback = open(&worker, locked, "mkv").await;
    assert_eq!(
        range(&worker, &playback.stream_url).await,
        (StatusCode::PARTIAL_CONTENT, original[4..68].to_vec())
    );
    worker.worker.shutdown().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn attachment_during_a_probe_gets_the_stream_details_it_missed() {
    let media = tempfile::tempdir().unwrap();
    let worker = Harness::start(media.path(), None).await;
    let state = &worker.worker.state;
    state.jobs_paused.store(true, Ordering::Relaxed);
    write_movie(&media.path().join("Orbit Run (2024).mkv"));
    worker.scan().await;
    let mut hold_duration_update = state.db.pool().begin().await.unwrap();
    let first: Uuid = sqlx::query_scalar("SELECT id FROM media_items FOR NO KEY UPDATE")
        .fetch_one(&mut *hold_duration_update)
        .await
        .unwrap();
    state.jobs_paused.store(false, Ordering::Relaxed);
    timeout(Duration::from_secs(30), async {
        while !sqlx::query_scalar::<_, bool>(
            "SELECT EXISTS (SELECT 1 FROM media_files WHERE item_id = $1 AND video_codec = 'h264')",
        )
        .bind(first)
        .fetch_one(state.db.pool())
        .await
        .unwrap()
        {
            sleep(Duration::from_millis(50)).await;
        }
    })
    .await
    .expect("probe did not write the original stream details");
    let other = share_source(&worker, "While probing").await;
    worker.scan().await;
    worker.scan().await;
    let during = probe_counts(&worker).await;
    hold_duration_update.rollback().await.unwrap();
    assert_eq!(during, (0, 2));
    wait_for_probes(&worker, 2).await;
    assert_eq!(movie(&worker, worker.library.id).await.0, first);
    assert_ne!(movie(&worker, other).await.0, first);
    worker.worker.shutdown().await;
}

#[tokio::test]
async fn replacing_a_movie_in_overlapping_folders_recovers_after_a_queue_failure() {
    replace_in_overlapping_sources(None).await;
}

#[tokio::test]
async fn replacing_a_movie_in_overlapping_prefixes_recovers_after_a_queue_failure() {
    let Ok(endpoint) = std::env::var("PRISM_TEST_MINIO_ENDPOINT") else {
        eprintln!("Skipping overlapping S3 prefixes: set PRISM_TEST_MINIO_ENDPOINT");
        return;
    };
    replace_in_overlapping_sources(Some(&endpoint)).await;
}

async fn replace_in_overlapping_sources(endpoint: Option<&str>) {
    let media = tempfile::tempdir().unwrap();
    let folder = tempfile::tempdir().unwrap();
    let fixtures = tempfile::tempdir().unwrap();
    let clip = fixtures.path().join("fixture.mkv");
    let original = write_clip(
        &clip,
        "160x90",
        3,
        &[
            "-f",
            "lavfi",
            "-i",
            "sine=duration=3",
            "-c:a",
            "aac",
            "-x264-params",
            "colorprim=bt2020:transfer=smpte2084:colormatrix=bt2020nc",
        ],
    );
    let intermediate = write_clip(&clip, "240x136", 4, &[]);
    let latest = write_clip(&clip, "320x180", 5, &[]);
    let worker = Harness::start(media.path(), None).await;
    let state = &worker.worker.state;
    let pool = state.db.pool();
    let connection = if let Some(endpoint) = endpoint {
        let source =
            common::unattached_minio_source(&worker, endpoint, "prism-replace", "private").await;
        Some(source["storage_connection_id"].clone())
    } else {
        std::fs::create_dir_all(folder.path().join("Shared/Movies")).unwrap();
        None
    };
    let mut routes = Vec::new();
    let mut libraries = Vec::new();
    for prefix in ["Shared", "Shared/Movies"] {
        let request = match &connection {
            Some(id) => json!({
                "name":prefix, "driver_kind":"s3", "storage_connection_id":id,
                "root_path_or_prefix":prefix, "encrypt_s3":false,
                "access_mode":"read_only", "watch_enabled":false
            }),
            None => json!({
                "name":prefix, "driver_kind":"local_fs", "root_path_or_prefix":folder.path().join(prefix),
                "access_mode":"read_only", "watch_enabled":false
            }),
        };
        let source = worker.post("/api/v1/admin/sources", request).await;
        let mut attachment = worker.library.sources[0].clone();
        attachment.source_id = serde_json::from_value(source["id"].clone()).unwrap();
        routes.push(format!(
            "/api/v1/admin/sources/{}/scan",
            attachment.source_id
        ));
        let library = worker
            .post(
                "/api/v1/admin/libraries",
                json!({
                    "name":prefix, "content_type":"movies", "sources":[attachment]
                }),
            )
            .await;
        libraries.push(serde_json::from_value::<Uuid>(library["id"].clone()).unwrap());
    }
    let sources = storage::list_library_sources(pool, libraries[1])
        .await
        .unwrap();
    let nested = storage::get_source(pool, sources[0].source_id)
        .await
        .unwrap()
        .unwrap();
    let location = state.resolve_source_driver(&nested).await.unwrap();
    let driver = location.as_driver();
    let path = RelPath::parse("Orbit Run (2024).mkv").unwrap();
    driver.put_bytes(&path, original.into()).await.unwrap();
    for route in &routes {
        worker.post(route, json!({})).await;
    }
    wait_for_probes(&worker, 2).await;
    let mut originals = Vec::new();
    for library in libraries {
        let (item, file) = movie(&worker, library).await;
        let detail: MediaItemDetailDto = worker.get(&format!("/api/v1/items/{item}")).await;
        assert_eq!(detail.files[0].audio_codec.as_deref(), Some("aac"));
        assert_eq!(detail.files[0].hdr_format.as_deref(), Some("HDR10"));
        assert!((3000..3100).contains(&detail.summary.duration_ms.unwrap()));
        originals.push((library, item, file));
    }
    sqlx::query("UPDATE media_items SET title = 'My edit', metadata_locked = TRUE WHERE id = $1")
        .bind(originals[0].1)
        .execute(pool)
        .await
        .unwrap();

    state.jobs_paused.store(true, Ordering::Relaxed);
    driver.delete(&path).await.unwrap();
    driver.put_bytes(&path, intermediate.into()).await.unwrap();
    sqlx::query("ALTER TABLE jobs ADD CONSTRAINT reject_probe CHECK (job_type <> 'probe_object' OR state <> 'queued') NOT VALID")
        .execute(pool).await.unwrap();
    let failed = worker
        .http
        .post(format!("{}{}", worker.base, routes[0]))
        .bearer_auth(&worker.token)
        .json(&json!({}))
        .send()
        .await
        .unwrap();
    sqlx::query("ALTER TABLE jobs DROP CONSTRAINT reject_probe")
        .execute(pool)
        .await
        .unwrap();
    assert_eq!(failed.status(), StatusCode::INTERNAL_SERVER_ERROR);
    for route in &routes {
        let scan = worker.post(route, json!({})).await;
        assert_eq!(scan["newly_discovered"], 1);
    }
    let recovered = probe_counts(&worker).await;
    let delayed = sqlx::query(
        "UPDATE jobs SET attempts = 3, error_message = 'previous version', run_after = NOW() + interval '8 minutes'
         WHERE job_type = 'probe_object' AND state = 'queued'",
    )
    .execute(pool)
    .await
    .unwrap();
    assert_eq!(delayed.rows_affected(), 2);
    driver.delete(&path).await.unwrap();
    driver
        .put_bytes(&path, latest.clone().into())
        .await
        .unwrap();
    for route in &routes {
        worker.post(route, json!({})).await;
        worker.post(route, json!({})).await;
    }
    let coalesced = probe_counts(&worker).await;
    assert_eq!((recovered, coalesced), ((2, 2), (2, 2)));
    let fresh: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM jobs WHERE job_type = 'probe_object' AND state = 'queued'
           AND attempts = 0 AND error_message IS NULL AND run_after <= NOW()",
    )
    .fetch_one(pool)
    .await
    .unwrap();
    assert_eq!(fresh, 2);
    state.jobs_paused.store(false, Ordering::Relaxed);
    wait_for_probes(&worker, 4).await;
    for route in &routes {
        let scan = worker.post(route, json!({})).await;
        assert_eq!(scan["newly_discovered"], 0);
    }
    assert_eq!(probe_counts(&worker).await, (4, 0));
    for (library, item, file) in originals {
        assert_eq!(movie(&worker, library).await, (item, file));
        let detail: MediaItemDetailDto = worker.get(&format!("/api/v1/items/{item}")).await;
        assert_eq!(detail.files.len(), 1);
        assert_eq!(detail.files[0].width, Some(320));
        assert_eq!(detail.files[0].height, Some(180));
        assert_eq!(detail.files[0].size_bytes, latest.len() as i64);
        assert!(detail.files[0].audio_streams.is_empty());
        let audio: (Option<i32>, Option<i32>) =
            sqlx::query_as("SELECT channels, sample_rate FROM media_files WHERE id = $1")
                .bind(file)
                .fetch_one(pool)
                .await
                .unwrap();
        assert_eq!(audio, (None, None));
        let playback: PlaybackSessionResponse = serde_json::from_value(
            worker
                .post(
                    "/api/v1/playback/session",
                    json!({"item_id":item, "capabilities":{
                        "video_codecs":["h264"], "audio_codecs":["opus"], "containers":["mkv"],
                        "requires_sdr":true, "supports_s3_direct_decrypt":false
                    }}),
                )
                .await,
        )
        .unwrap();
        let delivery = if endpoint.is_some() {
            DeliveryMode::S3Direct
        } else {
            DeliveryMode::WorkerStream
        };
        assert_eq!(
            (
                detail.files[0].audio_codec.as_deref(),
                detail.files[0].hdr_format.as_deref(),
                detail.summary.duration_ms,
                playback.duration_ms,
                playback.delivery
            ),
            (None, None, Some(5000), Some(5000), delivery),
            "{}",
            playback.decision_reason
        );
        if delivery == DeliveryMode::S3Direct {
            let bytes = worker
                .http
                .get(&playback.stream_url)
                .send()
                .await
                .and_then(reqwest::Response::error_for_status)
                .map_err(reqwest::Error::without_url)
                .unwrap()
                .bytes()
                .await
                .map_err(reqwest::Error::without_url)
                .unwrap();
            assert_eq!(bytes.as_ref(), latest);
        }
        let response = worker
            .http
            .get(format!("{}/api/v1/stream/{file}", worker.base))
            .bearer_auth(&worker.token)
            .send()
            .await
            .unwrap()
            .error_for_status()
            .unwrap();
        assert_eq!(response.bytes().await.unwrap().as_ref(), latest);
    }
    let locked: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM media_items WHERE metadata_locked AND title = 'My edit'",
    )
    .fetch_one(pool)
    .await
    .unwrap();
    assert_eq!(locked, 1);
    assert_eq!(driver.list_prefix(&RelPath::root()).await.unwrap().len(), 1);
    assert_eq!(
        driver
            .read_range(&path, 0..latest.len() as u64)
            .await
            .unwrap()
            .as_ref(),
        latest
    );
    worker.worker.shutdown().await;
}

fn movie_match() -> prism_protocol::IdentifyItemRequest {
    serde_json::from_value(json!({
        "provider": "tmdb", "external_id": "42", "item_kind": "movie",
        "title": "Orbit Run", "year": 2024
    }))
    .unwrap()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn simultaneous_movie_versions_keep_their_files_subtitles_and_extras() {
    let media = tempfile::tempdir().unwrap();
    let original = write_movie(&media.path().join("Orbit Run - A.mkv"));
    for cut in ["B", "C", "D", "Trailer"] {
        std::fs::write(
            media.path().join(format!("Orbit Run - {cut}.mkv")),
            &original,
        )
        .unwrap();
    }
    std::fs::write(media.path().join("Orbit Run - C.en.vtt"), SUBTITLE).unwrap();
    let worker = Harness::start(media.path(), None).await;
    let state = &worker.worker.state;
    let pool = state.db.pool();
    state.jobs_paused.store(true, Ordering::Relaxed);
    worker.scan().await;
    let ids: Vec<Uuid> = sqlx::query_scalar(
        "SELECT mf.item_id FROM media_files mf JOIN source_objects so ON so.id = mf.source_object_id
         WHERE mf.role = 'primary' ORDER BY so.filename"
    ).fetch_all(pool).await.unwrap();
    let [a, b, c, curated, extra]: [Uuid; 5] = ids.try_into().unwrap();
    let req = movie_match();
    let identify = |id| apply_identification_to_item(state, id, &req, false);
    assert_eq!(identify(b).await.unwrap(), b);
    let mut edit = req.clone();
    edit.title = Some("My cut".into());
    assert_eq!(
        apply_identification_to_item(state, curated, &edit, true)
            .await
            .unwrap(),
        curated
    );

    // A was discovered before B but finishes identification later. Give A a bonus clip.
    sqlx::query("UPDATE media_items SET added_at = now() - interval '1 day' WHERE id = $1")
        .bind(a)
        .execute(pool)
        .await
        .unwrap();
    sqlx::query("UPDATE media_items SET item_kind = 'extra', parent_id = $1, identification_state = 'matched',
                 client_tab = 'watch' WHERE id = $2")
        .bind(a).bind(extra).execute(pool).await.unwrap();

    let mut art = Vec::new();
    for (name, kind) in [
        ("original", "poster"),
        ("alternate", "poster"),
        ("scene", "backdrop"),
    ] {
        let id = Uuid::now_v7();
        sqlx::query(
            "INSERT INTO content_artifacts (id, content_fingerprint, artifact_kind, mime_type, cache_path)
             VALUES ($1, $2, $3, 'image/webp', $2)",
        )
        .bind(id).bind(name).bind(kind).execute(pool).await.unwrap();
        art.push(id);
    }
    sqlx::query("UPDATE media_items SET poster_artifact_id = $2 WHERE id = $1")
        .bind(b)
        .bind(art[0])
        .execute(pool)
        .await
        .unwrap();
    sqlx::query(
        "UPDATE media_items SET poster_artifact_id = $2, backdrop_artifact_id = $3 WHERE id = $1",
    )
    .bind(a)
    .bind(art[1])
    .bind(art[2])
    .execute(pool)
    .await
    .unwrap();

    // Hold A's file while its merge into B is in progress. Before the fix C could
    // attach to the short-lived A after the file move had already taken its snapshot.
    let mut barrier = pool.begin().await.unwrap();
    let blocker: i32 = sqlx::query_scalar(
        "SELECT pg_backend_pid() FROM media_files WHERE item_id = $1 FOR UPDATE",
    )
    .bind(a)
    .fetch_one(&mut *barrier)
    .await
    .unwrap();
    let following = async {
        common::wait_for_blocked_writers(pool, blocker, 1).await;
        let mut next = std::pin::pin!(identify(c));
        let early = tokio::select! {
            result = &mut next => Some(result),
            () = common::wait_for_blocked_writers(pool, blocker, 2) => None,
        };
        barrier.commit().await.unwrap();
        match early {
            Some(result) => result,
            None => next.await,
        }
    };
    let (first, second) = tokio::join!(identify(a), following);
    let detail: MediaItemDetailDto = worker.get(&format!("/api/v1/items/{b}")).await;
    let mut roles: Vec<_> = detail.files.iter().map(|file| file.role.as_str()).collect();
    roles.sort_unstable();
    assert_eq!(roles, ["primary", "subtitle", "version", "version"]);
    assert_eq!((first.unwrap(), second.unwrap()), (b, b));
    assert_eq!(detail.summary.poster_artifact_id, Some(art[0]));
    assert_eq!(detail.summary.backdrop_artifact_id, Some(art[2]));
    assert_eq!(
        detail.extras.iter().map(|e| e.id).collect::<Vec<_>>(),
        [extra]
    );
    for file in &detail.files {
        if file.role == prism_core::MediaFileRole::Subtitle {
            assert_eq!(file.language.as_deref(), Some("en"));
        } else {
            assert!(file.version_label.is_some());
            assert_eq!(
                range(&worker, &format!("/api/v1/stream/{}", file.id)).await,
                (StatusCode::PARTIAL_CONTENT, original[4..68].to_vec())
            );
        }
    }

    // A provider response that arrives after a manual edit cannot absorb that cut.
    assert_eq!(identify(curated).await.unwrap(), curated);
    worker.scan().await;
    let saved: MediaItemDetailDto = worker.get(&format!("/api/v1/items/{curated}")).await;
    assert!(saved.metadata_locked);
    assert_eq!(saved.summary.title, "My cut");
    assert_eq!(saved.files.len(), 1);
    let rescanned: MediaItemDetailDto = worker.get(&format!("/api/v1/items/{b}")).await;
    assert_eq!(rescanned.files.len(), 4);
    assert_eq!(rescanned.extras.len(), 1);
    worker.worker.shutdown().await;
}

#[tokio::test]
async fn subtitle_discovered_during_a_version_merge_follows_the_video() {
    let media = tempfile::tempdir().unwrap();
    let bytes = write_movie(&media.path().join("Orbit Run.mkv"));
    std::fs::write(media.path().join("Orbit Run - Extended.mkv"), bytes).unwrap();
    let worker = Harness::start(media.path(), None).await;
    let state = &worker.worker.state;
    let pool = state.db.pool();
    state.jobs_paused.store(true, Ordering::Relaxed);
    worker.scan().await;
    let versions: Vec<Uuid> =
        sqlx::query_scalar("SELECT item_id FROM media_files WHERE role = 'primary' ORDER BY id")
            .fetch_all(pool)
            .await
            .unwrap();
    let [primary, other]: [Uuid; 2] = versions.try_into().unwrap();
    let req = movie_match();
    apply_identification_to_item(state, primary, &req, false)
        .await
        .unwrap();

    let mut barrier = pool.begin().await.unwrap();
    let (blocker, name): (i32, String) = sqlx::query_as(
        "SELECT pg_backend_pid(), so.filename FROM media_files mf JOIN source_objects so ON so.id = mf.source_object_id
         WHERE mf.item_id = $1 FOR UPDATE OF mf",
    )
    .bind(other).fetch_one(&mut *barrier).await.unwrap();
    std::fs::write(media.path().join(name).with_extension("fr.vtt"), SUBTITLE).unwrap();
    let rescan = async {
        common::wait_for_blocked_writers(pool, blocker, 1).await;
        worker.scan().await;
    };
    let release = async {
        common::wait_for_blocked_writers(pool, blocker, 2).await;
        barrier.commit().await.unwrap();
    };
    let (merged, (), ()) = tokio::join!(
        apply_identification_to_item(state, other, &req, false),
        rescan,
        release
    );
    assert_eq!(merged.unwrap(), primary);
    let detail: MediaItemDetailDto = worker.get(&format!("/api/v1/items/{primary}")).await;
    assert_eq!(detail.files.len(), 3);
    let sub = detail
        .files
        .iter()
        .find(|f| f.role == prism_core::MediaFileRole::Subtitle)
        .unwrap();
    assert_eq!(sub.language.as_deref(), Some("fr"));
    worker.worker.shutdown().await;
}

#[tokio::test]
async fn replacing_an_alternate_cut_keeps_the_primary_runtime_and_previews() {
    let media = tempfile::tempdir().unwrap();
    let worker = Harness::start(media.path(), None).await;
    let state = &worker.worker.state;
    let pool = state.db.pool();
    write_movie(&media.path().join("Orbit Run (2024).mkv"));
    worker.scan().await;
    wait_for_probes(&worker, 1).await;
    let (item, primary) = movie(&worker, worker.library.id).await;
    let path = format!("/api/v1/items/{item}");
    let before: MediaItemDetailDto = worker.get(&path).await;
    assert!(before.trickplay_vtt_artifact_id.is_some());
    assert!(before.trickplay_sprite_artifact_id.is_some());
    sqlx::query("UPDATE media_items SET identification_state = 'matched', external_ids = '{\"tmdb\":\"42\"}' WHERE id = $1")
        .bind(item)
        .execute(pool)
        .await
        .unwrap();
    let alternate = media.path().join("Orbit Run (2024) - Extended.mkv");
    write_clip(&alternate, "240x136", 4, &[]);
    worker.scan().await;
    wait_for_probes(&worker, 2).await;
    let (duplicate, version): (Uuid, Uuid) =
        sqlx::query_as("SELECT item_id, id FROM media_files WHERE id <> $1 AND role = 'primary'")
            .bind(primary)
            .fetch_one(pool)
            .await
            .unwrap();
    assert_eq!(
        apply_identification_to_item(state, duplicate, &movie_match(), false)
            .await
            .unwrap(),
        item
    );
    let replacement = write_clip(&alternate, "320x180", 6, &[]);
    worker.scan().await;
    wait_for_probes(&worker, 3).await;
    let after: MediaItemDetailDto = worker.get(&path).await;
    let playback: PlaybackSessionResponse = serde_json::from_value(worker.post(
        "/api/v1/playback/session",
        json!({"item_id":item,"media_file_id":version,"capabilities":{
            "video_codecs":["h264"],"audio_codecs":["aac"],"containers":["mkv"],"supports_s3_direct_decrypt":false
        }}),
    ).await).unwrap();
    assert_eq!(playback.media_file_id, version);
    assert_eq!(playback.duration_ms, Some(6000));
    assert_eq!(
        range(&worker, &playback.stream_url).await,
        (StatusCode::PARTIAL_CONTENT, replacement[4..68].to_vec())
    );
    assert_eq!(open(&worker, item, "mkv").await.media_file_id, primary);
    assert_eq!(after.summary.duration_ms, before.summary.duration_ms);
    assert_eq!(
        after.trickplay_vtt_artifact_id,
        before.trickplay_vtt_artifact_id
    );
    assert_eq!(
        after.trickplay_sprite_artifact_id,
        before.trickplay_sprite_artifact_id
    );
    worker.worker.shutdown().await;
}

#[tokio::test]
async fn a_damaged_book_stays_reviewable_without_reprobing_every_scan() {
    let media = tempfile::tempdir().unwrap();
    std::fs::write(media.path().join("Damaged.epub"), b"not an epub").unwrap();
    let worker = Harness::start(media.path(), None).await;
    worker.scan().await;
    wait_for_probes(&worker, 1).await;
    worker.scan().await;
    let pending: Vec<prism_protocol::PendingObjectDto> = worker.get("/api/v1/pending").await;
    let counts = probe_counts(&worker).await;
    worker.worker.shutdown().await;
    assert_eq!(pending.len(), 1);
    assert_eq!(pending[0].filename, "Damaged.epub");
    assert_eq!(counts, (1, 0));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn detaching_one_library_stops_existing_links_without_losing_the_shared_movie() {
    let media = tempfile::tempdir().unwrap();
    let worker = Harness::start(media.path(), None).await;
    let other_id = share_source(&worker, "Other").await;
    let name = "Orbit Run (2024).mkv";
    let sidecar = media.path().join("Orbit Run (2024).en.vtt");
    std::fs::write(&sidecar, SUBTITLE).unwrap();
    let original = write_movie(&media.path().join(name));
    worker.scan().await;
    let (first, file) = movie(&worker, worker.library.id).await;
    let (second, sibling) = movie(&worker, other_id).await;
    assert_ne!(first, second);
    assert_ne!(file, sibling);
    plan_movies(&worker, [first, second]).await;
    let before: OfflinePlanResponse = worker.get(PLAN).await;
    assert_eq!(before.files.len(), 2);
    assert_eq!(before.files[0].media_file_id, file);
    assert_eq!(before.files[1].media_file_id, sibling);
    worker
        .put(
            &format!("/api/v1/progress/{first}"),
            json!({"position_ms":1000, "percent_complete":0.33}),
        )
        .await;
    let first_url = open(&worker, first, "mkv").await.stream_url;
    let other_url = open(&worker, second, "mkv").await.stream_url;
    let expected = (StatusCode::PARTIAL_CONTENT, original[4..68].to_vec());
    assert_eq!(range(&worker, &first_url).await, expected);
    assert_eq!(range(&worker, &other_url).await, expected);
    let player = open(&worker, first, "mp4").await;
    let receiver: CastLinkResponse = serde_json::from_value(
        worker
            .post(
                "/api/v1/cast/links",
                json!({"item_id":first, "receiver":"chromecast"}),
            )
            .await,
    )
    .unwrap();
    let player_assets = |expected| {
        assert_assets(
            &worker,
            &player.stream_url,
            &player.subtitles[0].url,
            false,
            expected,
        )
    };
    let receiver_assets = |expected| {
        assert_assets(
            &worker,
            &receiver.url,
            &receiver.subtitles[0].url,
            true,
            expected,
        )
    };
    player_assets(StatusCode::OK).await;
    receiver_assets(StatusCode::OK).await;

    let sources = format!("/api/v1/admin/libraries/{}/sources", worker.library.id);
    worker.put(&sources, json!({"sources":[]})).await;
    assert_eq!(range(&worker, &first_url).await.0, StatusCode::NOT_FOUND);
    player_assets(StatusCode::NOT_FOUND).await;
    receiver_assets(StatusCode::UNAUTHORIZED).await;
    let path = format!("/api/v1/items/{first}");
    let detail: Value = worker.get(&path).await;
    assert!(detail["files"].as_array().unwrap().is_empty());
    let plan: OfflinePlanResponse = worker.get(PLAN).await;
    assert_eq!(plan.files.len(), 1);
    assert_eq!(plan.files[0].media_file_id, sibling);
    assert_eq!(plan.skipped.len(), 1);
    assert_eq!(plan.skipped[0].item_id, Some(first));
    assert_eq!(plan.skipped[0].reason, "no_file");
    assert_eq!(range(&worker, &other_url).await, expected);
    assert_eq!(open(&worker, second, "mkv").await.media_file_id, sibling);

    worker
        .put(&sources, json!({"sources":worker.library.sources}))
        .await;
    worker.scan().await;
    worker.scan().await;
    assert_eq!(movie(&worker, worker.library.id).await, (first, file));
    assert_eq!(movie(&worker, other_id).await, (second, sibling));
    let counts: (i64, i64) = sqlx::query_as(
        "SELECT (SELECT count(*) FROM source_objects), (SELECT count(*) FROM media_files)",
    )
    .fetch_one(worker.worker.state.db.pool())
    .await
    .unwrap();
    assert_eq!(counts, (2, 4));
    let restored: Value = worker.get(&path).await;
    assert_eq!(restored["summary"]["progress"]["position_ms"], 1000);
    assert_eq!(restored["files"].as_array().unwrap().len(), 2);
    let fresh = open(&worker, first, "mkv").await;
    assert_eq!(fresh.media_file_id, file);
    assert_eq!(range(&worker, &fresh.stream_url).await, expected);
    assert_eq!(std::fs::read(media.path().join(name)).unwrap(), original);
    assert_eq!(std::fs::read_to_string(sidecar).unwrap(), SUBTITLE);
    worker.worker.shutdown().await;
}
