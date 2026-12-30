//! The library picker follows the active profile's browse lists, including in mixed libraries.

mod common;

use common::Harness;
use prism_core::LibraryAccessLevel;
use prism_protocol::{AuthResponse, LibraryDto};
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
    choices(&h, "?browse=music", &[mixed, albums]).await;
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
    for unknown in ["", "Watch", "podcasts"] {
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
    choices(&h, "?browse=movies", &[mixed]).await;
    choices(&h, "?browse=watch", &[mixed, tv, video]).await;
    choices(&h, "?browse=audiobooks", &[]).await;
    choices(&h, "?browse=listen", &[mixed, audio, albums]).await;
    assert_eq!(json!(choices(&h, "", &all).await), json!(original));

    h.token = guest_token;
    let member = choices(&h, "", &[mixed]).await;
    assert_eq!(member[0].user_access, Some(LibraryAccessLevel::Read));
    assert_eq!(
        json!(choices(&h, "?browse=watch", &[mixed]).await),
        json!(member)
    );
    choices(&h, "?browse=read", &[]).await;
    h.worker.shutdown().await;
}
