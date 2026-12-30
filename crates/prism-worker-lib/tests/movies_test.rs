//! Watch > Movies: sorted, filtered and paged on the server, and "Part of" a title's collections.

mod common;

use std::path::Path;
use std::time::Duration;

use common::Harness;
use prism_protocol::{CollectionDetailResponse, MovieBrowseResponse};
use serde_json::json;
use uuid::Uuid;

fn make_video(path: &Path) {
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    let out = std::process::Command::new("ffmpeg")
        .args(["-hide_banner", "-loglevel", "error", "-nostdin", "-y"])
        .args([
            "-f",
            "lavfi",
            "-i",
            "testsrc2=size=160x90:rate=10:duration=1",
        ])
        .args([
            "-c:v",
            "libvpx-vp9",
            "-deadline",
            "realtime",
            "-cpu-used",
            "8",
        ])
        .arg(path)
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "ffmpeg: {}",
        String::from_utf8_lossy(&out.stderr)
    );
}

fn titles(r: &MovieBrowseResponse) -> Vec<&str> {
    r.items.iter().map(|i| i.title.as_str()).collect()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn movies_sort_filter_and_page_on_the_server() {
    let media = tempfile::tempdir().unwrap();
    for name in [
        "Bravo (2005)",
        "Alpha (1999)",
        "Delta (2013)",
        "Charlie (2012)",
    ] {
        make_video(&media.path().join(format!("Movies/{name}/{name}.webm")));
    }
    let h = Harness::start(media.path(), None).await;
    h.scan().await;
    let deadline = tokio::time::Instant::now() + Duration::from_secs(90);
    loop {
        let r: MovieBrowseResponse = h.get("/api/v1/watch/movies").await;
        if r.total == 4 {
            break;
        }
        assert!(
            tokio::time::Instant::now() < deadline,
            "movies never filed: {:?}",
            titles(&r)
        );
        tokio::time::sleep(Duration::from_millis(250)).await;
    }
    let hr = &h;
    let get = |q: &str| {
        let path = format!("/api/v1/watch/movies?{q}");
        async move { hr.get::<MovieBrowseResponse>(&path).await }
    };

    let r = get("").await;
    assert_eq!(
        titles(&r),
        ["Alpha", "Bravo", "Charlie", "Delta"],
        "A-Z by default"
    );
    assert_eq!(r.decades, [2010, 2000, 1990]);
    assert_eq!(
        titles(&get("sort=title&order=desc").await),
        ["Delta", "Charlie", "Bravo", "Alpha"]
    );
    assert_eq!(
        titles(&get("sort=year").await),
        ["Delta", "Charlie", "Bravo", "Alpha"],
        "newest first"
    );
    assert_eq!(
        titles(&get("sort=year&order=asc").await),
        ["Alpha", "Bravo", "Charlie", "Delta"]
    );
    let r = get("decade=2010").await;
    assert_eq!((titles(&r), r.total), (vec!["Charlie", "Delta"], 2));
    let page = get("limit=2&offset=2").await;
    assert_eq!(
        (titles(&page), page.total),
        (vec!["Charlie", "Delta"], 4),
        "second page, total over all pages"
    );
    let st = h
        .http
        .get(format!("{}/api/v1/watch/movies?sort=nope", h.base))
        .bearer_auth(&h.token)
        .send()
        .await
        .unwrap()
        .status();
    assert_eq!(st.as_u16(), 400);

    // Unwatched leaves out finished movies; a half-watched one stays, with its progress.
    let ids: std::collections::HashMap<String, Uuid> = get("")
        .await
        .items
        .into_iter()
        .map(|i| (i.title, i.id))
        .collect();
    let progress = |id: Uuid, done: bool| {
        let (http, url, t) = (
            h.http.clone(),
            format!("{}/api/v1/progress/{id}", h.base),
            h.token.clone(),
        );
        async move {
            http.put(url)
                .bearer_auth(t)
                .json(&json!({"position_ms": 500, "percent_complete": if done { 1.0 } else { 0.5 }, "playback_rate": null,
                               "completed": done, "selected_audio_stream": null, "selected_subtitle_stream": null}))
                .send()
                .await
                .unwrap()
                .error_for_status()
                .unwrap();
        }
    };
    progress(ids["Alpha"], true).await;
    progress(ids["Bravo"], false).await;
    let r = get("unwatched=true").await;
    assert_eq!(titles(&r), ["Bravo", "Charlie", "Delta"]);
    assert!(r.items[0]
        .progress
        .as_ref()
        .is_some_and(|p| p.percent_complete > 0.4));

    // Genres filter, and the menu lists what the library has.
    let pool = h.worker.state.db.pool();
    let genre = Uuid::now_v7();
    sqlx::query("INSERT INTO genres (id, name) VALUES ($1, 'Mystery')")
        .bind(genre)
        .execute(pool)
        .await
        .unwrap();
    for t in ["Charlie", "Alpha"] {
        sqlx::query("INSERT INTO media_tags (item_id, genre_id) VALUES ($1, $2)")
            .bind(ids[t])
            .bind(genre)
            .execute(pool)
            .await
            .unwrap();
    }
    let r = get("genre=mystery").await;
    assert_eq!(titles(&r), ["Alpha", "Charlie"]);
    assert_eq!(r.genres, ["Mystery"]);
    assert_eq!(
        titles(&get("genre=Mystery&unwatched=true&decade=2010").await),
        ["Charlie"]
    );

    // "Part of": the collections a title is in, each with its titles.
    let made = h
        .post(
            "/api/v1/collections",
            json!({"name": "Pair", "overview": null, "item_ids": [ids["Alpha"], ids["Bravo"]]}),
        )
        .await;
    let part: Vec<CollectionDetailResponse> = h
        .get(&format!("/api/v1/items/{}/collections", ids["Alpha"]))
        .await;
    assert_eq!(part.len(), 1);
    assert_eq!(
        part[0].collection.id.to_string(),
        made["collection"]["id"].as_str().unwrap()
    );
    assert_eq!(part[0].items.len(), 2);
    let none: Vec<CollectionDetailResponse> = h
        .get(&format!("/api/v1/items/{}/collections", ids["Delta"]))
        .await;
    assert!(none.is_empty());

    // Another user sees only libraries they were given.
    h.post(
        "/api/v1/admin/users",
        json!({"username": "bob", "display_name": "Bob", "password": "bob-password", "is_admin": false}),
    )
    .await;
    let bob: prism_protocol::AuthResponse = h
        .http
        .post(format!("{}/api/v1/auth/login", h.base))
        .json(&json!({"username": "bob", "password": "bob-password", "device_id": "dev-bob", "device_name": "t", "platform": "web"}))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let st = h
        .http
        .get(format!(
            "{}/api/v1/watch/movies?library_id={}",
            h.base, h.library.id
        ))
        .bearer_auth(&bob.access_token)
        .send()
        .await
        .unwrap()
        .status()
        .as_u16();
    assert_eq!(st, 403, "no permission on the library");
    let bobs: MovieBrowseResponse = common::get(
        &h.http,
        format!("{}/api/v1/watch/movies", h.base),
        &bob.access_token,
    )
    .await;
    assert_eq!((bobs.total, bobs.items.len(), bobs.genres.len()), (0, 0, 0));
    assert!(bobs.poster_previews.is_empty());
    h.worker.shutdown().await;
}
