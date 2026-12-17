//! Cloud-only music and ebooks (iCloud Drive and other macOS File Provider folders): a scan files
//! them by name right away, without downloading. A source that allows downloads then has the
//! cloud lane read their tags (and evict the download again); a source with the switch off never
//! downloads them, and neither does re-identify.
//!
//! This needs a real synced folder, so it only runs when `PRISM_TEST_CLOUD_DIR` names one, e.g.
//! `PRISM_TEST_CLOUD_DIR="$HOME/Library/Mobile Documents/com~apple~CloudDocs"`. The test creates
//! a hidden subfolder of tiny generated files there and deletes it afterwards.

mod common;

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use common::{write_mp3, write_pdf};
use prism_core::WorkerRuntimeConfig;
use prism_protocol::AuthResponse;
use prism_storage::cloud::{evict_blocking, is_cloud_placeholder};
use prism_worker_lib::PrismWorkerHandle;
use serde_json::{json, Value};

/// Removes the test folder from the synced drive, whatever happens.
struct RemoveOnDrop(PathBuf);
impl Drop for RemoveOnDrop {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn evict_all(files: &[PathBuf]) {
    let deadline = std::time::Instant::now() + Duration::from_secs(300);
    for p in files {
        while evict_blocking(p).is_err() || !is_cloud_placeholder(p) {
            assert!(
                std::time::Instant::now() < deadline,
                "{} never uploaded / could not be evicted",
                p.display()
            );
            std::thread::sleep(Duration::from_secs(1));
        }
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn cloud_only_music_and_books_are_filed_by_name_and_downloaded_only_when_allowed() {
    let Ok(cloud_root) = std::env::var("PRISM_TEST_CLOUD_DIR") else {
        eprintln!("skipped: set PRISM_TEST_CLOUD_DIR to a folder inside iCloud Drive (or another synced drive)");
        return;
    };
    let root = Path::new(&cloud_root).join(format!(
        ".prism-cloud-names-test-{}",
        uuid::Uuid::new_v4().simple()
    ));
    let _cleanup = RemoveOnDrop(root.clone());
    // Source "kept": downloads off. Source "fetched": downloads on.
    let kept = root.join("kept");
    let fetched = root.join("fetched");
    for dir in [&kept, &fetched] {
        std::fs::create_dir_all(dir.join("Music/Singles")).unwrap();
        std::fs::create_dir_all(dir.join("Books")).unwrap();
    }
    let tags = [("artist", "Tagged Artist"), ("title", "Tagged Title")];
    let kept_song = kept.join("Music/Singles/EDRO - Subliminal.mp3");
    let kept_book = kept.join("Books/Field Notes.pdf");
    let fetched_song = fetched.join("Music/Singles/Lookas - Genesis.mp3");
    let fetched_book = fetched.join("Books/Old Name.pdf");
    write_mp3(&kept_song, &tags);
    write_pdf(
        &kept_book,
        &[(20, "Inside Title")],
        &[("Title", "Inside Title")],
    );
    write_mp3(&fetched_song, &tags);
    write_pdf(
        &fetched_book,
        &[(20, "Real Book Title")],
        &[("Title", "Real Book Title")],
    );
    let all = vec![
        kept_song.clone(),
        kept_book.clone(),
        fetched_song.clone(),
        fetched_book.clone(),
    ];
    evict_all(&all);

    // Record every moment a file is local.
    let downloaded: Arc<Mutex<Vec<PathBuf>>> = Arc::default();
    let stop = Arc::new(AtomicBool::new(false));
    let sampler = {
        let (downloaded, stop, files) = (downloaded.clone(), stop.clone(), all.clone());
        std::thread::spawn(move || {
            while !stop.load(Ordering::SeqCst) {
                for p in &files {
                    if !is_cloud_placeholder(p) {
                        let mut d = downloaded.lock().unwrap();
                        if !d.contains(p) {
                            d.push(p.clone());
                        }
                    }
                }
                std::thread::sleep(Duration::from_millis(20));
            }
        })
    };

    let data_dir = tempfile::tempdir().unwrap();
    let handle = PrismWorkerHandle::start(
        WorkerRuntimeConfig {
            bind_addr: "127.0.0.1:0".parse().unwrap(),
            data_dir: data_dir.path().to_path_buf(),
            database_url: None,
            display_name: "Cloud Names Test".into(),
            // Metadata providers point nowhere: tests never call the real services.
            tmdb_api_base_url: Some("http://127.0.0.1:9".into()),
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
    let call = |method: reqwest::Method, path: String, body: Value| {
        let req = http
            .request(method, format!("{base}{path}"))
            .bearer_auth(&admin.access_token)
            .json(&body);
        async move {
            let r = req.send().await.unwrap();
            let status = r.status();
            let text = r.text().await.unwrap();
            assert!(status.is_success(), "{status} {text}");
            serde_json::from_str::<Value>(&text).unwrap_or(Value::Null)
        }
    };
    let mut source_ids = Vec::new();
    for (name, dir, download) in [("kept", &kept, false), ("fetched", &fetched, true)] {
        let src = call(reqwest::Method::POST, "/api/v1/admin/sources".into(), json!({
            "name": name, "driver_kind": "local_fs", "storage_connection_id": null, "encrypt_s3": false,
            "s3_filename_mode": "plaintext", "root_path_or_prefix": dir.to_str().unwrap(),
            "access_mode": "read_only", "watch_enabled": false
        })).await;
        let id = src["id"].as_str().unwrap().to_string();
        let updated = call(
            reqwest::Method::PATCH,
            format!("/api/v1/admin/sources/{id}"),
            json!({ "cloud_download_enabled": download }),
        )
        .await;
        assert_eq!(updated["cloud_download_enabled"], download);
        source_ids.push(id);
    }
    let lib = call(reqwest::Method::POST, "/api/v1/admin/libraries".into(), json!({
        "name": "Everything", "content_type": "mixed", "description": null, "default_upload_source_id": null,
        "default_upload_subpath": null,
        "sources": source_ids.iter().map(|id| json!({"source_id": id, "priority": 0, "include_globs": [], "exclude_globs": [], "allow_uploads": false})).collect::<Vec<_>>()
    })).await;
    let lib_id = lib["id"].as_str().unwrap().to_string();
    for id in &source_ids {
        call(
            reqwest::Method::POST,
            format!("/api/v1/admin/sources/{id}/scan"),
            json!({}),
        )
        .await;
    }

    let pool = handle.state.db.pool().clone();
    let track = |file: &'static str| {
        let pool = pool.clone();
        async move {
            sqlx::query_as::<_, (String, Option<String>)>(
                "SELECT i.title, mt.artist_name FROM media_items i
                 JOIN music_track_details mt ON mt.item_id = i.id
                 JOIN media_files mf ON mf.item_id = i.id
                 JOIN source_objects so ON so.id = mf.source_object_id
                 WHERE so.filename = $1",
            )
            .bind(file)
            .fetch_optional(&pool)
            .await
            .unwrap()
        }
    };
    let book = |file: &'static str| {
        let pool = pool.clone();
        async move {
            sqlx::query_scalar::<_, String>(
                "SELECT i.title FROM media_items i JOIN media_files mf ON mf.item_id = i.id
                 JOIN source_objects so ON so.id = mf.source_object_id WHERE so.filename = $1",
            )
            .bind(file)
            .fetch_optional(&pool)
            .await
            .unwrap()
        }
    };

    // The fetched source's files: first filed by name, then the cloud lane reads their tags.
    let deadline = tokio::time::Instant::now() + Duration::from_secs(180);
    loop {
        let song = track("Lookas - Genesis.mp3").await;
        let title = book("Old Name.pdf").await;
        if song.as_ref().map(|(t, _)| t.as_str()) == Some("Tagged Title")
            && title.as_deref() == Some("Real Book Title")
        {
            assert_eq!(song.unwrap().1.as_deref(), Some("Tagged Artist"));
            break;
        }
        assert!(
            tokio::time::Instant::now() < deadline,
            "cloud lane never read the tags: {song:?} {title:?}"
        );
        tokio::time::sleep(Duration::from_millis(250)).await;
    }

    // The kept source's files: filed by name only.
    assert_eq!(
        track("EDRO - Subliminal.mp3").await,
        Some(("Subliminal".to_string(), Some("EDRO".to_string())))
    );
    assert_eq!(
        book("Field Notes.pdf").await.as_deref(),
        Some("Field Notes")
    );

    // The analysis downloads are removed again.
    let deadline = std::time::Instant::now() + Duration::from_secs(60);
    while !(is_cloud_placeholder(&fetched_song) && is_cloud_placeholder(&fetched_book)) {
        assert!(
            std::time::Instant::now() < deadline,
            "analysis downloads were not removed: song cloud-only={} book cloud-only={}",
            is_cloud_placeholder(&fetched_song),
            is_cloud_placeholder(&fetched_book)
        );
        std::thread::sleep(Duration::from_millis(500));
    }

    // Re-identify the library: nothing is downloaded.
    let before_reidentify = downloaded.lock().unwrap().clone();
    let job = call(
        reqwest::Method::POST,
        format!("/api/v1/admin/libraries/{lib_id}/reidentify"),
        json!({}),
    )
    .await;
    let job_id = job["job_id"].clone();
    let deadline = tokio::time::Instant::now() + Duration::from_secs(60);
    loop {
        let jobs = call(
            reqwest::Method::GET,
            "/api/v1/admin/jobs".into(),
            Value::Null,
        )
        .await;
        let done = jobs
            .as_array()
            .unwrap()
            .iter()
            .any(|j| j["id"] == job_id && j["state"] == "succeeded");
        if done {
            break;
        }
        assert!(
            tokio::time::Instant::now() < deadline,
            "re-identify never finished"
        );
        tokio::time::sleep(Duration::from_millis(250)).await;
    }
    tokio::time::sleep(Duration::from_secs(3)).await;
    stop.store(true, Ordering::SeqCst);
    sampler.join().unwrap();

    let downloaded = downloaded.lock().unwrap().clone();
    assert!(
        !downloaded.contains(&kept_song) && !downloaded.contains(&kept_book),
        "the kept source downloaded: {downloaded:?}"
    );
    assert_eq!(
        downloaded, before_reidentify,
        "re-identify downloaded nothing"
    );
    assert!(
        downloaded.contains(&fetched_song) && downloaded.contains(&fetched_book),
        "{downloaded:?}"
    );
    // The analysis downloads are removed again.
    let deadline = std::time::Instant::now() + Duration::from_secs(60);
    while !(is_cloud_placeholder(&fetched_song) && is_cloud_placeholder(&fetched_book)) {
        assert!(
            std::time::Instant::now() < deadline,
            "analysis downloads were not removed: song cloud-only={} book cloud-only={}",
            is_cloud_placeholder(&fetched_song),
            is_cloud_placeholder(&fetched_book)
        );
        std::thread::sleep(Duration::from_millis(500));
    }
    // Re-identify kept the tag-based titles of the fetched files (no download, no regression).
    assert_eq!(
        track("Lookas - Genesis.mp3")
            .await
            .map(|(t, _)| t)
            .as_deref(),
        Some("Tagged Title")
    );

    handle.shutdown().await;
}
