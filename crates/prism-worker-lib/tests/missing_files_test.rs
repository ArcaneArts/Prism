//! Files that are renamed, deleted or on a drive that is away.

mod common;

use std::path::Path;
use std::process::Command;
use std::time::Duration;

use common::{write_mp3, Harness};
use serde_json::{json, Value};
use sqlx::PgPool;
use uuid::Uuid;

fn clip(path: &Path, seconds: u32, color: &str) {
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    let done = Command::new("ffmpeg")
        .args(["-nostdin", "-loglevel", "error", "-y", "-f", "lavfi", "-i"])
        .arg(format!(
            "color={color}:size=160x90:rate=10:duration={seconds}"
        ))
        .args(["-c:v", "libx264", "-pix_fmt", "yuv420p"])
        .arg(path)
        .status()
        .unwrap();
    assert!(done.success());
}

/// Scans and waits until every file found has been read and filed.
async fn scan(worker: &Harness) {
    worker.scan().await;
    let pool = worker.worker.state.db.pool();
    for _ in 0..1200 {
        let open: i64 = sqlx::query_scalar(
            "SELECT count(*) FROM jobs WHERE state IN ('queued', 'running')
             AND job_type IN ('scan_source', 'probe_object')",
        )
        .fetch_one(pool)
        .await
        .unwrap();
        if open == 0 {
            return;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    panic!("files were never filed");
}

async fn item_of(pool: &PgPool, filename: &str) -> Uuid {
    sqlx::query_scalar(
        "SELECT mf.item_id FROM media_files mf JOIN source_objects so ON so.id = mf.source_object_id
         WHERE so.filename = $1",
    )
    .bind(filename)
    .fetch_one(pool)
    .await
    .unwrap()
}

/// How each file was filed, for a failure message.
async fn filed(pool: &PgPool) -> Vec<(String, String, String, Option<String>)> {
    sqlx::query_as(
        "SELECT so.relative_path, item.item_kind, item.title, so.processing_error
         FROM source_objects so JOIN media_files file ON file.source_object_id = so.id
         JOIN media_items item ON item.id = file.item_id ORDER BY so.relative_path",
    )
    .fetch_all(pool)
    .await
    .unwrap()
}

async fn titles(worker: &Harness, path: &str, list: &str) -> Vec<String> {
    let body: Value = worker.get(path).await;
    let mut titles: Vec<String> = body
        .pointer(list)
        .unwrap_or_else(|| panic!("{path} has no {list}: {body}"))
        .as_array()
        .unwrap()
        .iter()
        .map(|item| item["title"].as_str().unwrap().to_string())
        .collect();
    titles.sort();
    titles
}

async fn played(worker: &Harness, item: Uuid) -> (Uuid, Vec<u8>) {
    let detail: Value = worker.get(&format!("/api/v1/items/{item}")).await;
    let file: Uuid = serde_json::from_value(detail["files"][0]["id"].clone()).unwrap();
    let response = worker
        .http
        .get(format!("{}/api/v1/stream/{file}", worker.base))
        .bearer_auth(&worker.token)
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap();
    (file, response.bytes().await.unwrap().to_vec())
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_renamed_file_keeps_its_title_progress_and_playlist() {
    let media = tempfile::tempdir().unwrap();
    let old = media.path().join("Movies/Tide Tables (2001).mp4");
    clip(&old, 2, "red");
    clip(
        &media.path().join("Movies/Second Film (2002).mp4"),
        3,
        "blue",
    );
    let song = media.path().join("Music/Overpass.mp3");
    std::fs::create_dir_all(song.parent().unwrap()).unwrap();
    write_mp3(&song, &[("title", "Overpass"), ("artist", "Blue Shoal")]);
    let worker = Harness::start(media.path(), None).await;
    let pool = worker.worker.state.db.pool();
    scan(&worker).await;
    let film = item_of(pool, "Tide Tables (2001).mp4").await;
    let track = item_of(pool, "Overpass.mp3").await;
    let (file, bytes) = played(&worker, film).await;
    worker
        .put(
            &format!("/api/v1/progress/{film}"),
            json!({"position_ms": 1200, "percent_complete": 0.6}),
        )
        .await;
    let playlist = worker
        .post(
            "/api/v1/playlists",
            json!({"name": "Road", "kind": "manual", "item_ids": [track]}),
        )
        .await;
    let playlist = format!(
        "/api/v1/playlists/{}",
        playlist["playlist"]["id"].as_str().unwrap()
    );

    let new = media.path().join("Films/Harbor Lights (2003).mp4");
    std::fs::create_dir_all(new.parent().unwrap()).unwrap();
    std::fs::rename(&old, &new).unwrap();
    std::fs::rename(&song, media.path().join("Music/01 Overpass.mp3")).unwrap();
    scan(&worker).await;

    assert_eq!(item_of(pool, "Harbor Lights (2003).mp4").await, film);
    assert_eq!(item_of(pool, "01 Overpass.mp3").await, track);
    assert_eq!(played(&worker, film).await, (file, bytes));
    let detail: Value = worker.get(&format!("/api/v1/items/{film}")).await;
    assert_eq!(
        detail["summary"]["title"], "Harbor Lights",
        "named by its new file name"
    );
    assert_eq!(detail["summary"]["progress"]["position_ms"], 1200);
    assert_eq!(
        titles(&worker, "/api/v1/watch/home", "/recent_movies").await,
        ["Harbor Lights", "Second Film"]
    );
    let entries: Value = worker.get(&playlist).await;
    assert_eq!(
        entries["entries"].as_array().map(Vec::len),
        Some(1),
        "{entries}"
    );
    let files: i64 = sqlx::query_scalar("SELECT count(*) FROM source_objects")
        .fetch_one(pool)
        .await
        .unwrap();
    assert_eq!(files, 3);
    worker.worker.shutdown().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_deleted_file_leaves_the_lists_until_it_returns() {
    let root = tempfile::tempdir().unwrap();
    let media = root.path().join("media");
    let film = media.join("Movies/Tide Tables (2001)/Tide Tables (2001).mp4");
    let cut = media.join("Movies/Tide Tables (2001)/Tide Tables (2001) - Director's Cut.mp4");
    // Tagged, because no provider confirms the show here.
    let episode = |season: u32, number: u32| {
        media.join(format!(
            "TV/Low Water {{tmdb-9600}}/Season {season:02}/Low Water - S{season:02}E{number:02}.mp4"
        ))
    };
    clip(&film, 2, "red");
    clip(&cut, 4, "green");
    clip(&episode(1, 1), 3, "blue");
    let worker = Harness::start(&media, None).await;
    let pool = worker.worker.state.db.pool();
    scan(&worker).await;
    let movie = item_of(pool, "Tide Tables (2001).mp4").await;
    assert_eq!(
        item_of(pool, "Tide Tables (2001) - Director's Cut.mp4").await,
        movie
    );
    worker
        .put(
            &format!("/api/v1/progress/{movie}"),
            json!({"position_ms": 900, "percent_complete": 0.4}),
        )
        .await;
    let movies = async || titles(&worker, "/api/v1/watch/home", "/recent_movies").await;
    let shows = async || titles(&worker, "/api/v1/watch/home", "/recent_series").await;
    let hidden = async || -> i64 {
        sqlx::query_scalar("SELECT count(*) FROM missing_items")
            .fetch_one(pool)
            .await
            .unwrap()
    };
    assert_eq!(
        (movies().await, shows().await),
        (vec!["Tide Tables".to_string()], vec!["Low Water".into()]),
        "{:?}",
        filed(pool).await
    );

    // The version that is left plays, even if the other one was the default.
    let (_, first) = played(&worker, movie).await;
    let (gone, left) = if first == std::fs::read(&film).unwrap() {
        (&film, &cut)
    } else {
        (&cut, &film)
    };
    let kept = root.path().join("kept.mp4");
    std::fs::rename(gone, &kept).unwrap();
    scan(&worker).await;
    assert_eq!(played(&worker, movie).await.1, std::fs::read(left).unwrap());
    assert_eq!((movies().await.len(), hidden().await), (1, 0));

    // Nothing left of the film, nor of the show's only season.
    std::fs::remove_file(left).unwrap();
    let saved = std::fs::read(episode(1, 1)).unwrap();
    std::fs::remove_file(episode(1, 1)).unwrap();
    clip(&media.join("Movies/Second Film (2002).mp4"), 3, "white");
    scan(&worker).await;
    assert_eq!(
        (movies().await, shows().await),
        (vec!["Second Film".to_string()], vec![])
    );
    assert_eq!(hidden().await, 4, "film, episode, season and show");
    let found: Value = worker.get("/api/v1/search?q=Tide").await;
    assert!(!found.to_string().contains("Tide Tables"), "{found}");

    // A new season brings the show back without the one that is gone.
    clip(&episode(2, 1), 5, "yellow");
    scan(&worker).await;
    assert_eq!(shows().await, ["Low Water"]);
    assert_eq!(hidden().await, 3);
    std::fs::write(episode(1, 1), saved).unwrap();
    std::fs::rename(&kept, gone).unwrap();
    scan(&worker).await;
    assert_eq!(hidden().await, 0);
    assert_eq!(movies().await, ["Second Film", "Tide Tables"]);
    let detail: Value = worker.get(&format!("/api/v1/items/{movie}")).await;
    assert_eq!(detail["summary"]["progress"]["position_ms"], 900);

    // An unmounted drive leaves an empty folder behind. That hides nothing.
    let away = root.path().join("away");
    std::fs::rename(&media, &away).unwrap();
    std::fs::create_dir(&media).unwrap();
    scan(&worker).await;
    assert_eq!(hidden().await, 0);
    assert_eq!(movies().await.len(), 2);
    worker.worker.shutdown().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn alike_files_are_not_mistaken_for_each_other() {
    let media = tempfile::tempdir().unwrap();
    let path = |name: &str| media.path().join(name);
    write_mp3(&path("a.mp3"), &[("title", "Same")]);
    std::fs::copy(path("a.mp3"), path("b.mp3")).unwrap();
    let time = std::fs::metadata(path("a.mp3"))
        .unwrap()
        .modified()
        .unwrap();
    let stamp = |name: &str| {
        let file = std::fs::File::options()
            .write(true)
            .open(path(name))
            .unwrap();
        file.set_modified(time).unwrap();
    };
    stamp("a.mp3");
    stamp("b.mp3");
    let worker = Harness::start(media.path(), None).await;
    let pool = worker.worker.state.db.pool();
    scan(&worker).await;
    let ids = [item_of(pool, "a.mp3").await, item_of(pool, "b.mp3").await];
    for (old, new) in [("a.mp3", "c.mp3"), ("b.mp3", "d.mp3")] {
        std::fs::rename(path(old), path(new)).unwrap();
    }
    scan(&worker).await;
    // Either could be either, so both are new and the old entries only wait for their files.
    for name in ["c.mp3", "d.mp3"] {
        assert!(!ids.contains(&item_of(pool, name).await), "{name}");
    }
    let missing: Vec<String> = sqlx::query_scalar(
        "SELECT filename FROM source_objects WHERE is_missing ORDER BY filename",
    )
    .fetch_all(pool)
    .await
    .unwrap();
    assert_eq!(missing, ["a.mp3", "b.mp3"]);
    worker.worker.shutdown().await;
}
