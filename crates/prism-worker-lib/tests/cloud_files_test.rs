//! Cloud-only files (iCloud Drive and other macOS File Provider folders) against a live worker:
//! a scan catalogs them by name without downloading, then the cloud lane downloads them one at a
//! time, runs every analysis that needs each file during that single download (probe, intro
//! prints, keyframe hashes) and removes the download again. A file that was already downloaded
//! is analyzed in place and never evicted.
//!
//! This needs a real synced folder, so it only runs when `PRISM_TEST_CLOUD_DIR` names one, e.g.
//! `PRISM_TEST_CLOUD_DIR="$HOME/Library/Mobile Documents/com~apple~CloudDocs"`. The test creates
//! a hidden subfolder of small generated videos there and deletes it afterwards.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use axum::extract::{Path as AxPath, Query};
use axum::routing::get;
use axum::{Json, Router};
use prism_core::WorkerRuntimeConfig;
use prism_protocol::AuthResponse;
use prism_storage::cloud::{evict_blocking, is_cloud_placeholder};
use prism_worker_lib::PrismWorkerHandle;
use serde_json::{json, Value};

const CLOUD_MOVIES: [(&str, &str, i64); 3] = [
    ("Glacier Run (2019).mp4", "mandelbrot", 9101),
    ("Lantern Coast (2018).mp4", "testsrc2", 9102),
    (
        "Copper Valley (2021).mp4",
        "mandelbrot=start_x=-0.5:start_y=0.6:start_scale=2:end_scale=0.02",
        9103,
    ),
];
const LOCAL_MOVIE: &str = "Harbor Lights (2020).mp4";

fn ffmpeg(args: &[&str]) {
    let out = std::process::Command::new("ffmpeg")
        .args(["-hide_banner", "-loglevel", "error", "-nostdin", "-y"])
        .args(args)
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "ffmpeg {args:?}: {}",
        String::from_utf8_lossy(&out.stderr)
    );
}

fn make_movie(path: &Path, source: &str) {
    let sep = if source.contains('=') { ':' } else { '=' };
    ffmpeg(&[
        "-f",
        "lavfi",
        "-i",
        &format!("{source}{sep}size=320x240:rate=25"),
        "-f",
        "lavfi",
        "-i",
        "sine=frequency=330:duration=20",
        "-t",
        "20",
        "-c:v",
        "libx264",
        "-preset",
        "veryfast",
        "-crf",
        "24",
        "-pix_fmt",
        "yuv420p",
        "-c:a",
        "aac",
        "-b:a",
        "64k",
        "-shortest",
        path.to_str().unwrap(),
    ]);
}

fn tmdb_movie(id: i64) -> Option<Value> {
    let (title, year) = match id {
        9101 => ("Glacier Run", 2019),
        9102 => ("Lantern Coast", 2018),
        9103 => ("Copper Valley", 2021),
        9104 => ("Harbor Lights", 2020),
        _ => return None,
    };
    Some(
        json!({"id": id, "title": title, "release_date": format!("{year}-05-01"), "overview": format!("{title} overview"),
                "genres": [], "runtime": 1, "release_dates": {"results": []}}),
    )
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
                let results: Vec<Value> = (9101..=9104)
                    .filter_map(tmdb_movie)
                    .filter(|m| m["title"].as_str().unwrap().to_ascii_lowercase() == term.trim())
                    .map(|m| json!({"id": m["id"], "title": m["title"], "release_date": m["release_date"], "overview": m["overview"], "popularity": 5.0}))
                    .collect();
                Json(json!({"results": results}))
            }),
        )
        .route(
            "/movie/{id}",
            get(|AxPath(id): AxPath<i64>| async move { tmdb_movie(id).map(Json).ok_or(axum::http::StatusCode::NOT_FOUND) }),
        );
    tokio::spawn(async move {
        let _ = axum::serve(listener, app).await;
    });
    base
}

/// Removes the test folder from the synced drive, whatever happens.
struct RemoveOnDrop(PathBuf);
impl Drop for RemoveOnDrop {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// Samples the cloud files' download state every 20 ms.
#[derive(Default)]
struct DownloadLog {
    max_local_at_once: usize,
    downloads: HashMap<PathBuf, usize>,
}

fn size_and_mtime(p: &Path) -> (u64, std::time::SystemTime) {
    let md = std::fs::metadata(p).unwrap();
    (md.len(), md.modified().unwrap())
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn cloud_only_files_are_cataloged_without_download_then_analyzed_one_at_a_time() {
    let Ok(cloud_root) = std::env::var("PRISM_TEST_CLOUD_DIR") else {
        eprintln!("skipped: set PRISM_TEST_CLOUD_DIR to a folder inside iCloud Drive (or another synced drive)");
        return;
    };
    let root = Path::new(&cloud_root).join(format!(
        ".prism-cloud-test-{}",
        uuid::Uuid::new_v4().simple()
    ));
    let _cleanup = RemoveOnDrop(root.clone());
    let movies = root.join("Movies");
    std::fs::create_dir_all(&movies).unwrap();
    let cloud_files: Vec<PathBuf> = CLOUD_MOVIES
        .iter()
        .map(|(name, _, _)| movies.join(name))
        .collect();
    for ((_, source, _), path) in CLOUD_MOVIES.iter().zip(&cloud_files) {
        make_movie(path, source);
    }
    let local_file = movies.join(LOCAL_MOVIE);
    make_movie(&local_file, "testsrc");

    // Wait for the uploads, then make the three cloud files cloud-only (Finder's Remove Download).
    let deadline = std::time::Instant::now() + Duration::from_secs(300);
    for p in &cloud_files {
        while evict_blocking(p).is_err() || !is_cloud_placeholder(p) {
            assert!(
                std::time::Instant::now() < deadline,
                "{} never uploaded / could not be evicted",
                p.display()
            );
            std::thread::sleep(Duration::from_secs(1));
        }
    }
    assert!(!is_cloud_placeholder(&local_file));
    let before: Vec<_> = cloud_files
        .iter()
        .chain([&local_file])
        .map(|p| size_and_mtime(p))
        .collect();

    let log = Arc::new(Mutex::new(DownloadLog::default()));
    let stop = Arc::new(AtomicBool::new(false));
    let sampler = {
        let (log, stop, files) = (log.clone(), stop.clone(), cloud_files.clone());
        std::thread::spawn(move || {
            let mut was_local = vec![false; files.len()];
            while !stop.load(Ordering::SeqCst) {
                let now: Vec<bool> = files.iter().map(|p| !is_cloud_placeholder(p)).collect();
                let mut l = log.lock().unwrap();
                l.max_local_at_once = l.max_local_at_once.max(now.iter().filter(|x| **x).count());
                for (i, p) in files.iter().enumerate() {
                    if now[i] && !was_local[i] {
                        *l.downloads.entry(p.clone()).or_default() += 1;
                    }
                }
                was_local = now;
                drop(l);
                std::thread::sleep(Duration::from_millis(20));
            }
        })
    };

    let tmdb = start_mock_tmdb().await;
    let data_dir = tempfile::tempdir().unwrap();
    let handle = PrismWorkerHandle::start(
        WorkerRuntimeConfig {
            bind_addr: "127.0.0.1:0".parse().unwrap(),
            data_dir: data_dir.path().to_path_buf(),
            database_url: None,
            display_name: "Cloud Test".into(),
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
    let base = format!("http://{}", handle.local_addr);
    let http = reqwest::Client::new();
    let admin: AuthResponse = http
        .post(format!("{base}/api/v1/auth/bootstrap"))
        .json(&json!({"setup_token": null, "username": "alice", "display_name": "Alice", "password": "alice-password", "worker_display_name": null}))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let call = |method: reqwest::Method, path: &str, body: Value| {
        http.request(method, format!("{base}{path}"))
            .bearer_auth(&admin.access_token)
            .json(&body)
            .send()
    };
    let ok = |r: reqwest::Response| async move {
        let status = r.status();
        let text = r.text().await.unwrap();
        assert!(status.is_success(), "{status} {text}");
        serde_json::from_str::<Value>(&text).unwrap_or(Value::Null)
    };
    ok(call(
        reqwest::Method::PUT,
        "/api/v1/admin/settings/providers",
        json!({"tmdb_configured": true, "tmdb_api_key": "mock"}),
    )
    .await
    .unwrap())
    .await;
    // Intro detection is on by default; keyframe hashing is opt-in. Both need the file contents.
    ok(call(
        reqwest::Method::PUT,
        "/api/v1/admin/settings/features",
        json!({"keyframe_hashing_enabled": true}),
    )
    .await
    .unwrap())
    .await;
    let src = ok(call(reqwest::Method::POST, "/api/v1/admin/sources", json!({
        "name": "iCloud", "driver_kind": "local_fs", "storage_connection_id": null, "encrypt_s3": false,
        "s3_filename_mode": "plaintext", "root_path_or_prefix": root.to_str().unwrap(),
        "access_mode": "read_only", "watch_enabled": false
    })).await.unwrap()).await;
    let src_id = src["id"].as_str().unwrap().to_string();
    ok(call(reqwest::Method::POST, "/api/v1/admin/libraries", json!({
        "name": "Movies", "content_type": "mixed", "description": null, "default_upload_source_id": null,
        "default_upload_subpath": null,
        "sources": [{"source_id": src_id, "priority": 0, "include_globs": [], "exclude_globs": [], "allow_uploads": false}]
    })).await.unwrap()).await;
    ok(call(
        reqwest::Method::POST,
        &format!("/api/v1/admin/sources/{src_id}/scan"),
        json!({}),
    )
    .await
    .unwrap())
    .await;

    let pool = handle.state.db.pool().clone();
    let tmdb_ids = || async {
        sqlx::query_scalar::<_, String>(
            "SELECT external_ids->>'tmdb' FROM media_items WHERE item_kind = 'movie' AND external_ids ? 'tmdb' ORDER BY 1",
        )
        .fetch_all(&pool)
        .await
        .unwrap()
    };

    // 1. Everything is identified by name; the cloud files are still cloud-only at that point
    //    unless the cloud lane has already started on one of them.
    let deadline = tokio::time::Instant::now() + Duration::from_secs(60);
    loop {
        let ids = tmdb_ids().await;
        if ids.len() >= 4 {
            let local_now = cloud_files
                .iter()
                .filter(|p| !is_cloud_placeholder(p))
                .count();
            assert!(
                local_now <= 1,
                "identification must not download the files ({local_now} local)"
            );
            break;
        }
        assert!(
            tokio::time::Instant::now() < deadline,
            "movies were not identified by filename: {ids:?}"
        );
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    assert_eq!(tmdb_ids().await, ["9101", "9102", "9103", "9104"]);

    // 2. The cloud lane drains: every file probed, intro prints and keyframe hashes cached.
    let deadline = tokio::time::Instant::now() + Duration::from_secs(600);
    loop {
        let open: i64 =
            sqlx::query_scalar("SELECT COUNT(*) FROM jobs WHERE state IN ('queued', 'running')")
                .fetch_one(&pool)
                .await
                .unwrap();
        let probed: i64 =
            sqlx::query_scalar("SELECT COUNT(*) FROM media_files WHERE video_codec IS NOT NULL")
                .fetch_one(&pool)
                .await
                .unwrap();
        if open == 0 && probed == 4 {
            break;
        }
        assert!(
            tokio::time::Instant::now() < deadline,
            "cloud lane did not finish: {open} open jobs, {probed}/4 probed"
        );
        tokio::time::sleep(Duration::from_millis(250)).await;
    }
    let failed: Vec<(String, Option<String>)> =
        sqlx::query_as("SELECT job_type, error_message FROM jobs WHERE state = 'failed'")
            .fetch_all(&pool)
            .await
            .unwrap();
    assert!(failed.is_empty(), "failed jobs: {failed:?}");
    let cached = |kind: &'static str| {
        let pool = pool.clone();
        async move {
            sqlx::query_scalar::<_, String>(
                "SELECT so.filename FROM media_fingerprints f JOIN source_objects so ON so.id = f.source_object_id
                 WHERE f.fingerprint_kind = $1 AND (f.fingerprint_kind <> 'intro_audio' OR f.encoded IS NOT NULL) ORDER BY 1",
            )
            .bind(kind)
            .fetch_all(&pool)
            .await
            .unwrap()
        }
    };
    let mut all_names: Vec<&str> = CLOUD_MOVIES
        .iter()
        .map(|(n, _, _)| *n)
        .chain([LOCAL_MOVIE])
        .collect();
    all_names.sort();
    assert_eq!(
        cached("intro_audio").await,
        all_names,
        "intro prints + chapters cached for every movie"
    );
    assert_eq!(
        cached("keyframe_phash").await,
        all_names,
        "keyframe hashes for every movie"
    );

    stop.store(true, Ordering::SeqCst);
    sampler.join().unwrap();
    let (max_local_at_once, downloads) = {
        let l = log.lock().unwrap();
        (l.max_local_at_once, l.downloads.clone())
    };
    println!("downloads: {downloads:?}, max local at once: {max_local_at_once}");
    assert_eq!(
        max_local_at_once, 1,
        "cloud files must be downloaded one at a time"
    );
    for p in &cloud_files {
        assert_eq!(
            downloads.get(p),
            Some(&1),
            "{} should be downloaded exactly once",
            p.display()
        );
        assert!(
            is_cloud_placeholder(p),
            "{} should be cloud-only again",
            p.display()
        );
    }
    assert!(
        !is_cloud_placeholder(&local_file),
        "an already-downloaded file is never evicted"
    );
    // Prism never writes to the files. (iCloud itself hands back the modification time with
    // sub-microsecond jitter after a download + eviction, so times are compared to 1 ms.)
    let after: Vec<_> = cloud_files
        .iter()
        .chain([&local_file])
        .map(|p| size_and_mtime(p))
        .collect();
    for (p, ((len_a, t_a), (len_b, t_b))) in cloud_files
        .iter()
        .chain([&local_file])
        .zip(before.iter().zip(&after))
    {
        let drift = t_a
            .duration_since(*t_b)
            .or_else(|_| t_b.duration_since(*t_a))
            .unwrap();
        assert!(
            len_a == len_b && drift < Duration::from_millis(1),
            "{} changed: {drift:?}",
            p.display()
        );
    }

    // 3. A rescan sees the same files: nothing is re-queued and nothing is downloaded again.
    let analysis_jobs = || async {
        sqlx::query_scalar::<_, i64>("SELECT COUNT(*) FROM jobs WHERE job_type <> 'scan_source'")
            .fetch_one(&pool)
            .await
            .unwrap()
    };
    let jobs_before = analysis_jobs().await;
    ok(call(
        reqwest::Method::POST,
        &format!("/api/v1/admin/sources/{src_id}/scan"),
        json!({}),
    )
    .await
    .unwrap())
    .await;
    let deadline = tokio::time::Instant::now() + Duration::from_secs(5);
    while tokio::time::Instant::now() < deadline {
        assert!(
            cloud_files.iter().all(|p| is_cloud_placeholder(p)),
            "a rescan must not download anything"
        );
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    assert_eq!(
        analysis_jobs().await,
        jobs_before,
        "a rescan of unchanged files queues no work"
    );

    handle.shutdown().await;
}
