//! The library picker follows the active profile's browse lists, including in mixed libraries.

mod common;

use common::Harness;
use prism_core::LibraryAccessLevel;
use prism_protocol::{
    ArtistSummaryDto, AuthResponse, GenreSummaryDto, LibraryDto, UserDto, WatchHomeResponse,
};
use reqwest::StatusCode;
use serde_json::json;
use uuid::Uuid;

async fn library(h: &Harness, name: &str, content_type: &str) -> Uuid {
    let row = h
        .post(
            "/api/v1/admin/libraries",
            json!({"name": name, "content_type": content_type, "sources": []}),
        )
        .await;
    serde_json::from_value::<LibraryDto>(row).unwrap().id
}

async fn choices(h: &Harness, section: &str, expected: &[Uuid]) -> Vec<LibraryDto> {
    let rows: Vec<LibraryDto> = h.get(&format!("/api/v1/libraries{section}")).await;
    assert_eq!(
        rows.iter().map(|l| l.id).collect::<Vec<_>>(),
        expected,
        "{section}"
    );
    rows
}

async fn read_only_member(h: &Harness) -> String {
    let guest = h
        .post(
            "/api/v1/admin/users",
            json!({
                "username": "guest", "display_name": "Guest",
                "password": "guest-password", "is_admin": false
            }),
        )
        .await;
    let id = guest["id"].as_str().unwrap();
    h.put(
        &format!("/api/v1/admin/users/{id}/permissions"),
        json!({"permissions": [{
            "library_id": h.library.id, "access_level": "read",
            "can_delete": false, "can_download": false
        }]}),
    )
    .await;
    let login = h
        .post(
            "/api/v1/auth/login",
            json!({
                "username": "guest", "password": "guest-password",
                "device_id": "guest", "device_name": "Guest", "platform": "web"
            }),
        )
        .await;
    serde_json::from_value::<AuthResponse>(login)
        .unwrap()
        .access_token
}

async fn select_child(h: &Harness) -> Uuid {
    let kid = h
        .post(
            "/api/v1/me/profiles",
            json!({"name":"Child","is_kids":true,"max_content_rating":"PG","allow_unrated":false}),
        )
        .await;
    h.post(
        "/api/v1/me/profiles/select",
        json!({"profile_id": kid["id"]}),
    )
    .await;
    serde_json::from_value(kid["id"].clone()).unwrap()
}

#[tokio::test]
async fn library_choices_follow_visible_items_in_each_section() {
    let media = tempfile::tempdir().unwrap();
    let mut h = Harness::start(media.path(), None).await;
    let pool = h.worker.state.db.pool();
    let mixed = h.library.id;
    let tv = library(&h, "Television", "tv").await;
    let video = library(&h, "Video", "podcasts").await;
    let audio = library(&h, "Audio", "podcasts").await;
    let albums = library(&h, "Albums", "music").await;
    let spoken = library(&h, "Narration", "audiobooks").await;
    let adult = library(&h, "Late night", "movies").await;
    let other = library(&h, "Other", "mixed").await;
    let empty = library(&h, "Empty", "movies").await;
    for (lib, tab, kind, rating) in [
        (mixed, "watch", "movie", Some("PG")),
        (mixed, "listen", "track", Some("PG")),
        (tv, "watch", "series", Some("TV-G")),
        (tv, "read", "ebook", Some("G")),
        (video, "watch", "podcast_episode", Some("G")),
        (audio, "listen", "podcast_episode", Some("G")),
        (albums, "listen", "album", Some("G")),
        (spoken, "listen", "audiobook", None),
        (adult, "watch", "movie", Some("R")),
        // None of these can populate a section, even for the owner.
        (other, "watch", "episode", Some("G")),
        (other, "watch", "extra", Some("G")),
        (other, "listen", "podcast_show", Some("G")),
        (other, "listen", "movie", Some("G")),
        (other, "pending", "series", Some("G")),
        (other, "watch", "track", Some("G")),
        (other, "watch", "ebook", Some("G")),
        (other, "read", "podcast_episode", Some("G")),
    ] {
        sqlx::query(
            "INSERT INTO media_items (id, library_id, client_tab, item_kind, title, sort_title, content_rating, identification_state)
             VALUES (gen_random_uuid(), $1, $2, $3, $3, $3, $4, 'matched')",
        )
        .bind(lib)
        .bind(tab)
        .bind(kind)
        .bind(rating)
        .execute(pool)
        .await
        .unwrap();
    }
    sqlx::query(
        "WITH gone AS (
             INSERT INTO media_items (id, library_id, client_tab, item_kind, title, sort_title, content_rating)
             VALUES (gen_random_uuid(), $1, 'watch', 'movie', 'Gone', 'gone', 'G') RETURNING id
         ) INSERT INTO missing_items (item_id) SELECT id FROM gone",
    )
    .bind(other)
    .execute(pool)
    .await
    .unwrap();

    let all = [mixed, tv, video, audio, albums, spoken, adult, other, empty];
    let original = choices(&h, "", &all).await;
    let watch = choices(&h, "?browse=watch", &[mixed, tv, video, adult]).await;
    assert_eq!(json!(watch[0]), json!(h.library));
    assert!(watch[1].sources.is_empty());
    choices(&h, "?browse=movies", &[mixed, adult]).await;
    choices(&h, "?browse=shows", &[tv]).await;
    choices(&h, "?browse=video_podcasts", &[video]).await;
    choices(&h, "?browse=listen", &[mixed, audio, albums, spoken]).await;
    choices(&h, "?browse=albums", &[albums]).await;
    choices(&h, "?browse=songs", &[mixed]).await;
    choices(&h, "?browse=artists", &[]).await;
    choices(&h, "?browse=genres", &[]).await;
    choices(&h, "?browse=audiobooks", &[spoken]).await;
    choices(&h, "?browse=audio_podcasts", &[audio]).await;
    choices(&h, "?browse=read", &[tv]).await;

    let url = format!("{}/api/v1/libraries", h.base);
    let response = h
        .http
        .get(format!("{url}?browse=watch"))
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::UNAUTHORIZED);
    for unknown in ["", "Watch", "podcasts", "music"] {
        let response = h
            .http
            .get(format!("{url}?browse={unknown}"))
            .bearer_auth(&h.token)
            .send()
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::BAD_REQUEST);
    }

    let guest_token = read_only_member(&h).await;
    select_child(&h).await;
    choices(&h, "?browse=movies", &[mixed]).await;
    choices(&h, "?browse=watch", &[mixed, tv, video]).await;
    choices(&h, "?browse=audiobooks", &[]).await;
    choices(&h, "?browse=listen", &[mixed, audio, albums]).await;
    assert_eq!(json!(choices(&h, "", &all).await), json!(original));

    h.token = guest_token;
    // A guest can retain history for a library they no longer have permission to open.
    let guest: UserDto = h.get("/api/v1/auth/me").await;
    sqlx::query(
        "INSERT INTO playback_progress (user_id, item_id, position_ms)
         SELECT $1, id, 1000 FROM media_items WHERE library_id = $2 AND item_kind = 'episode'",
    )
    .bind(guest.id)
    .bind(other)
    .execute(pool)
    .await
    .unwrap();
    let member = choices(&h, "", &[mixed]).await;
    assert_eq!(member[0].user_access, Some(LibraryAccessLevel::Read));
    assert_eq!(
        json!(choices(&h, "?browse=watch", &[mixed]).await),
        json!(member)
    );
    choices(&h, "?browse=read", &[]).await;
    h.worker.shutdown().await;
}

#[tokio::test]
async fn artists_and_genres_require_visible_credits_and_tags() {
    let media = tempfile::tempdir().unwrap();
    let h = Harness::start(media.path(), None).await;
    h.wait_for_initial_scan().await;
    let pool = h.worker.state.db.pool();
    let songs = h.library.id;
    let compilation = library(&h, "Compilations", "music").await;
    let albums = library(&h, "Albums", "music").await;
    sqlx::query(
        "WITH albums AS (
             INSERT INTO media_items (id, library_id, item_kind, client_tab, title, sort_title, content_rating)
             SELECT gen_random_uuid(), lib, 'album', 'listen', artist, artist, rating
             FROM (VALUES ($1::uuid, '  Various ARTISTS ', 'G'), ($1, 'unknown Artist', 'G'),
                          ($1, '  ', 'G'), ($2, 'The Band', 'R')) names(lib, artist, rating)
             RETURNING id, title
         ) INSERT INTO music_album_details (item_id, artist_name) SELECT id, title FROM albums",
    )
    .bind(compilation)
    .bind(albums)
    .execute(pool)
    .await
    .unwrap();

    // Only the higher-ID copy has a genre. It becomes the preferred song for a child
    // who cannot see the lower-ID copy.
    let first = Uuid::from_u128(1);
    let second = Uuid::from_u128(2);
    sqlx::query(
        "WITH songs AS (
             INSERT INTO media_items (id, library_id, item_kind, client_tab, title, sort_title, content_rating)
             VALUES ($1, $3, 'track', 'listen', 'Song', 'song', 'R'),
                    ($2, $3, 'track', 'listen', 'Song', 'song', 'G')
             RETURNING id
         ), objects AS (
             INSERT INTO source_objects (id, source_id, relative_path, storage_key, filename, content_fingerprint)
             SELECT gen_random_uuid(), $4, id::text, id::text, id::text, 'same song' FROM songs
             RETURNING id, relative_path
         ) INSERT INTO media_files (id, item_id, source_object_id)
           SELECT gen_random_uuid(), relative_path::uuid, id FROM objects",
    )
    .bind(first)
    .bind(second)
    .bind(songs)
    .bind(h.source.id)
    .execute(pool)
    .await
    .unwrap();
    sqlx::query(
        "WITH genre AS (INSERT INTO genres (id, name) VALUES (gen_random_uuid(), 'Folk') RETURNING id)
         INSERT INTO media_tags (item_id, genre_id)
         SELECT mi.id, genre.id FROM media_items mi CROSS JOIN genre
         WHERE mi.id = $1 OR mi.library_id = $2",
    )
    .bind(second)
    .bind(albums)
    .execute(pool)
    .await
    .unwrap();

    choices(&h, "?browse=albums", &[compilation, albums]).await;
    choices(&h, "?browse=songs", &[songs]).await;
    choices(&h, "?browse=artists", &[albums]).await;
    choices(&h, "?browse=genres", &[albums]).await;
    let artists: Vec<ArtistSummaryDto> = h.get("/api/v1/listen/artists").await;
    assert_eq!(artists.len(), 1);
    assert_eq!(artists[0].name, "The Band");
    let path = format!("/api/v1/listen/genres?library_id={songs}");
    assert!(h.get::<Vec<GenreSummaryDto>>(&path).await.is_empty());

    select_child(&h).await;
    choices(&h, "?browse=albums", &[compilation]).await;
    choices(&h, "?browse=songs", &[songs]).await;
    choices(&h, "?browse=artists", &[]).await;
    choices(&h, "?browse=genres", &[songs]).await;
    assert_eq!(h.get::<Vec<GenreSummaryDto>>(&path).await[0].name, "Folk");
    h.worker.shutdown().await;
}

#[tokio::test]
async fn watch_includes_only_this_profiles_resumable_videos() {
    let media = tempfile::tempdir().unwrap();
    let h = Harness::start(media.path(), None).await;
    let pool = h.worker.state.db.pool();
    let episodes = h.library.id;
    let videos = library(&h, "Videos", "mixed").await;
    let other = library(&h, "Other", "mixed").await;
    let owner: UserDto = h.get("/api/v1/auth/me").await;
    let child = select_child(&h).await;

    // The episode has its own rating even though its series is hidden.
    sqlx::query(
        "WITH series AS (
             INSERT INTO media_items (id, library_id, item_kind, client_tab, title, sort_title)
             VALUES (gen_random_uuid(), $1, 'series', 'watch', 'Show', 'show') RETURNING id
         ) INSERT INTO media_items (id, library_id, parent_id, item_kind, client_tab, title, sort_title, content_rating)
           SELECT gen_random_uuid(), $1, id, 'episode', 'watch', 'Episode', 'episode', 'G' FROM series",
    )
    .bind(episodes)
    .execute(pool)
    .await
    .unwrap();
    choices(&h, "?browse=watch", &[]).await;
    sqlx::query(
        "WITH items AS (
             INSERT INTO media_items (id, library_id, item_kind, client_tab, title, sort_title, content_rating)
             SELECT gen_random_uuid(), lib, kind, tab, title, title, rating
             FROM (VALUES ($1::uuid, 'unclassified_video', 'watch', 'Video', 'G'),
                          ($2, 'episode', 'watch', 'Parent only', 'G'),
                          ($2, 'episode', 'watch', 'Completed', 'G'),
                          ($2, 'episode', 'watch', 'Reset', 'G'),
                          ($2, 'episode', 'watch', 'Restricted', 'R'),
                          ($2, 'unclassified_video', 'pending', 'Pending', 'G'),
                          ($2, 'episode', 'watch', 'Missing', 'G')) data(lib, kind, tab, title, rating)
             RETURNING id, title
         ), missing AS (
             INSERT INTO missing_items (item_id) SELECT id FROM items WHERE title = 'Missing'
         ) INSERT INTO playback_progress (user_id, profile_id, item_id, position_ms, completed)
           SELECT $3, CASE WHEN title = 'Parent only' THEN NULL ELSE $4::uuid END, id,
                  CASE WHEN title = 'Reset' THEN 0 ELSE 1000 END, title = 'Completed'
           FROM items",
    )
    .bind(videos)
    .bind(other)
    .bind(owner.id)
    .bind(child)
    .execute(pool)
    .await
    .unwrap();
    choices(&h, "?browse=watch", &[videos]).await;

    sqlx::query(
        "INSERT INTO playback_progress (user_id, profile_id, item_id, position_ms)
         SELECT $1, $2, id, 1000 FROM media_items WHERE library_id = $3 AND item_kind = 'episode'",
    )
    .bind(owner.id)
    .bind(child)
    .bind(episodes)
    .execute(pool)
    .await
    .unwrap();
    choices(&h, "?browse=watch", &[episodes, videos]).await;
    choices(&h, "?browse=shows", &[]).await;
    let home: WatchHomeResponse = h.get("/api/v1/watch/home").await;
    let mut resumed: Vec<_> = home
        .continue_watching
        .iter()
        .map(|item| item.library_id)
        .collect();
    resumed.sort();
    let mut expected = [episodes, videos];
    expected.sort();
    assert_eq!(resumed, expected);
    h.worker.shutdown().await;
}
